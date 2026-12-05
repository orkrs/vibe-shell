//! Файлы рабочей области оркестратора (шаг 5e плана MVP, `docs/14-mvp-plan.md` §5e).
//!
//! Промпт профиля `orchestrator` велит агенту писать в `<cwd>/.vibe-shell/`:
//! * `goal.md` — одна строка цели, критерий готовности и предложенный бюджет
//!   токенов;
//! * `plan.md` — этапы с чекбоксами.
//!
//! Оболочка эти файлы **только читает** — никаких записей в каталог проекта
//! (файлы пишет сам агент по промпту; правило §10.4 тут даже не при чём).
//! Отсутствие файла — не ошибка: у сессии просто нет цели/плана, поля
//! `None`/`0`. Временные неудачи чтения тоже молча дают «файла нет»:
//! агент может писать файл в момент опроса (атомарный rename или прямой
//! write), следующий тик через 30 с (троттлинг на фронте) прочитает уже
//! готовый файл.
//!
//! Весь модуль — чистые функции над путями, поэтому тесты гоняют его во
//! временном каталоге, не трогая ни реальный `~/.vibe`, ни живой проект.

use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use vs_model::{Problem, ProblemCode, WorkspaceSnapshot};

use crate::dto::WorkspaceFilesDto;

/// Подкаталог в `cwd` сессии, куда оркестратор пишет план и цель.
pub const WORKSPACE_DIR: &str = ".vibe-shell";

/// Файл цели: строка цели + критерий готовности + бюджет.
pub const GOAL_FILE: &str = "goal.md";

/// Файл плана: этапы с чекбоксами.
pub const PLAN_FILE: &str = "plan.md";

/// Один файл рабочей области: текст и mtime (0 — файла нет).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct WorkspaceEntry {
    md: Option<String>,
    mtime_ms: u64,
}

/// Читает один файл: нет файла / нечитаемые байты / mtime недоступны —
/// «файла нет» (`None`/`0`), не ошибка (см. шапку модуля).
fn read_entry(path: &Path) -> WorkspaceEntry {
    let Ok(metadata) = fs::metadata(path) else {
        return WorkspaceEntry::default();
    };
    let mtime_ms = metadata
        .modified()
        .ok()
        .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    let Ok(bytes) = fs::read(path) else {
        return WorkspaceEntry::default();
    };
    match String::from_utf8(bytes) {
        Ok(text) => WorkspaceEntry {
            md: Some(text),
            mtime_ms,
        },
        // Бинарный `goal.md` в валидной работе оркестратора не появляется;
        // показывать пользователю мусор вместо цели нечестно — молча ждём
        // следующей перезаписи файла.
        Err(_) => WorkspaceEntry::default(),
    }
}

/// Читает `goal.md`/`plan.md` в `<cwd>/.vibe-shell/`.
pub fn read_workspace_files(cwd: &Path) -> WorkspaceFilesDto {
    let dir = cwd.join(WORKSPACE_DIR);
    let goal = read_entry(&dir.join(GOAL_FILE));
    let plan = read_entry(&dir.join(PLAN_FILE));
    WorkspaceFilesDto {
        goal_md: goal.md,
        plan_md: plan.md,
        goal_mtime_ms: goal.mtime_ms,
        plan_mtime_ms: plan.mtime_ms,
    }
}

/// `cwd` сессии из снимка доски. `None` — сессии в снимке нет (её мог закрыть
/// другой процесс) или `meta.cwd` пуст (старые файлы Vibe, факт §1).
pub fn session_cwd<'a>(snapshot: &'a WorkspaceSnapshot, session_id: &str) -> Option<&'a str> {
    let cwd = snapshot
        .sessions
        .iter()
        .find(|session| session.id == session_id)
        .map(|session| session.meta.cwd.as_str())?;
    (!cwd.is_empty()).then_some(cwd)
}

/// `session_cwd` → `Problem::NotFound`: сессия пропала из снимка — это не
/// ошибка чтения, а нормальная гонка жизни доски; фронт покажет её как
/// обычную проблему и попробует на следующем тике.
fn cwd_problem(session_id: &str) -> Problem {
    Problem {
        code: ProblemCode::NotFound,
        message: format!("сессия {session_id} в снимке доски не найдена или без cwd"),
        retryable: true,
        detail: None,
    }
}

/// Снимок доски + id сессии → файлы рабочей области. Единственная функция,
/// которую зовёт команда (`commands.rs::workspace_files`).
pub fn files_for(
    snapshot: &WorkspaceSnapshot,
    session_id: &str,
) -> Result<WorkspaceFilesDto, Problem> {
    let cwd = session_cwd(snapshot, session_id).ok_or_else(|| cwd_problem(session_id))?;
    Ok(read_workspace_files(Path::new(cwd)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    use vs_model::{
        Health, Identity, IdentityKind, ObservedStatus, RpcHealth, Session, SessionMeta,
        SessionStatus, StatusSource,
    };

    /// Уникальный временный каталог: `std::env::temp_dir` + pid + счётчик
    /// (сторонних крейтов не подключаем — как `profiles.rs`).
    fn temp_root(label: &str) -> std::path::PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "vs-app-workspace-{}-{}-{n}",
            label,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("временный каталог");
        dir
    }

    fn write_file(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().expect("родитель")).expect("каталог");
        fs::write(path, text).expect("файл");
    }

    /// Минимальная сессия с заданным `cwd` (остальные поля — дефолтные).
    fn make_session(id: &str, cwd: &str) -> Session {
        Session {
            id: id.to_string(),
            project_id: vs_model::ProjectId::from_cwd(cwd),
            identity: Identity {
                kind: IdentityKind::Root,
                session_id: id.to_string(),
                root_session_id: id.to_string(),
                parent_session_id: None,
                depth: 0,
            },
            title: None,
            display_name: format!("сессия {id}"),
            preview: String::new(),
            status: ObservedStatus {
                status: SessionStatus::Idle,
                source: StatusSource::FileSummary,
                at_ms: 0,
            },
            tokens: None,
            context: None,
            meta: SessionMeta {
                cwd: cwd.to_string(),
                origin_cwd: None,
                active_model: None,
                agent_name: None,
                approval_policy: None,
                reasoning_effort: None,
            },
            pinned: false,
            archived: false,
            subagent_ids: Vec::new(),
            created_at_ms: 0,
            updated_at_ms: 0,
        }
    }

    /// Снимок с двумя сессиями в разных каталогах.
    fn make_snapshot(cwd1: &str, cwd2: &str) -> WorkspaceSnapshot {
        WorkspaceSnapshot {
            contract_version: 1,
            generated_at_ms: 0,
            projects: Vec::new(),
            sessions: vec![make_session("s1", cwd1), make_session("s2", cwd2)],
            subagents: Vec::new(),
            tabs: Vec::new(),
            layouts: Vec::new(),
            health: Health {
                daemon: vs_model::DaemonHealth::Down,
                rpc: RpcHealth::Disabled,
                warnings: Vec::new(),
            },
        }
    }

    #[test]
    fn reads_goal_and_plan_from_cwd() {
        let root = temp_root("read");
        write_file(&root, ".vibe-shell/goal.md", "Сделать MVP\nбюджет 300k\n");
        write_file(&root, ".vibe-shell/plan.md", "# План\n- [ ] шаг 1\n");
        let files = read_workspace_files(&root);
        assert_eq!(files.goal_md.as_deref(), Some("Сделать MVP\nбюджет 300k\n"));
        assert_eq!(files.plan_md.as_deref(), Some("# План\n- [ ] шаг 1\n"));
        assert!(files.goal_mtime_ms > 0, "mtime цели обязан быть живой");
        assert!(files.plan_mtime_ms > 0, "mtime плана обязан быть живой");
    }

    #[test]
    fn missing_files_and_dir_are_not_errors() {
        // Ни каталога, ни файлов — пустой DTO, а не Problem.
        let root = temp_root("missing");
        let files = read_workspace_files(&root);
        assert_eq!(files, WorkspaceFilesDto::default());

        // Каталог есть, файлов нет; затем один файл появился.
        fs::create_dir_all(root.join(WORKSPACE_DIR)).expect("каталог");
        write_file(&root, ".vibe-shell/goal.md", "цель\n");
        let files = read_workspace_files(&root);
        assert_eq!(files.goal_md.as_deref(), Some("цель\n"));
        assert_eq!(files.plan_md, None);
        assert_eq!(files.plan_mtime_ms, 0);
    }

    #[test]
    fn non_utf8_file_is_treated_as_missing() {
        let root = temp_root("binary");
        fs::create_dir_all(root.join(WORKSPACE_DIR)).expect("каталог");
        fs::write(root.join(WORKSPACE_DIR).join(GOAL_FILE), [0xffu8, 0xfe]).expect("файл");
        let files = read_workspace_files(&root);
        assert_eq!(files.goal_md, None);
        assert_eq!(files.goal_mtime_ms, 0);
    }

    #[test]
    fn files_for_resolves_cwd_from_snapshot() {
        let root1 = temp_root("proj1");
        let root2 = temp_root("proj2");
        write_file(&root1, ".vibe-shell/goal.md", "цель проекта 1\n");
        write_file(&root2, ".vibe-shell/goal.md", "цель проекта 2\n");

        let snapshot = make_snapshot(
            root1.to_str().expect("utf-8"),
            root2.to_str().expect("utf-8"),
        );
        let files = files_for(&snapshot, "s2").expect("файлы");
        assert_eq!(files.goal_md.as_deref(), Some("цель проекта 2\n"));
        assert_eq!(files.plan_md, None);

        // Файлы лежат в каталоге сессии, а не в каком-то общем месте.
        let other = files_for(&snapshot, "s1").expect("файлы");
        assert_eq!(other.goal_md.as_deref(), Some("цель проекта 1\n"));
    }

    #[test]
    fn files_for_rejects_unknown_session_and_empty_cwd() {
        let root = temp_root("unknown");
        let snapshot = make_snapshot(root.to_str().expect("utf-8"), "");
        let problem = files_for(&snapshot, "nope").expect_err("сессии нет");
        assert_eq!(problem.code, ProblemCode::NotFound);
        assert!(problem.retryable);
        // Пустой cwd (старые файлы Vibe) — тоже NotFound, а не паника.
        let problem = files_for(&snapshot, "s2").expect_err("cwd пуст");
        assert_eq!(problem.code, ProblemCode::NotFound);
    }
}
