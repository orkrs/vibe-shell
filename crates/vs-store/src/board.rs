//! `build_board` — чистое преобразование разобранных файлов в модель (контракт §4.2).
//!
//! Про вкладки, раскладку и `Health` не знает — это CORE. Инварианты:
//! * `Blocked` не порождается никогда: источник статуса всегда `FileSummary`,
//!   а в файлах есть только `idle | running | failed` (факт §1);
//! * дети (`depth != 0`) не попадают в `Project::session_ids` и в `BoardParts::sessions`,
//!   только в `Session::subagent_ids` родителя и в `BoardParts::subagents` (И2/И3);
//! * `title == null` → `display_name` из первой строки `preview` (инвариант 4);
//! * `meta.json::child_sessions` не используется (инвариант 3).

use std::collections::{BTreeMap, BTreeSet};

use vs_model::{
    Identity, IdentityKind, ObservedStatus, Project, ProjectId, Session, SessionId, SessionMeta,
    SessionStatus, StatusSource, Subagent, SubagentSource, SubagentState, Tokens,
};

use crate::summary::{FileEntry, FileMetadata, FileSession, FileStatus, FileTokens};
use crate::RawBoard;

/// Максимум символов в производном от `preview` имени (одна строка карточки).
const MAX_DISPLAY_NAME_CHARS: usize = 120;
/// Максимум символов в тексте ошибки: `failed.message` в реальных данных содержит
/// целую HTML-страницу Cloudflare (факт §1), её нельзя тащить в снимок.
const MAX_FAILED_MESSAGE_CHARS: usize = 300;

/// Результат преобразования файлов в модель. Вкладки/раскладка/`Health` — CORE.
#[derive(Clone, Debug, Default)]
pub struct BoardParts {
    pub projects: Vec<Project>,
    pub sessions: Vec<Session>,
    pub subagents: Vec<Subagent>,
    pub warnings: Vec<String>,
}

/// Строит доску из файлов. `now_ms` инъектируется, чтобы результат был детерминированным.
pub fn build_board(board: &RawBoard, now_ms: i64) -> BoardParts {
    let mut warnings = board.warnings.clone();

    let mut roots: Vec<&FileEntry> = Vec::new();
    let mut children_by_parent: BTreeMap<String, Vec<&FileEntry>> = BTreeMap::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    for entry in &board.entries {
        let id = entry.session_id().to_string();
        if id.is_empty() {
            warnings.push(format!(
                "{}: empty session_id, entry skipped",
                entry
                    .session_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<no dir>".to_string())
            ));
            continue;
        }
        if !seen.insert(id.clone()) {
            warnings.push(format!("{id}: duplicate listing-summary, entry skipped"));
            continue;
        }
        if entry.is_root() {
            roots.push(entry);
        } else {
            match parent_id(entry) {
                Some(parent) => children_by_parent.entry(parent).or_default().push(entry),
                None => warnings.push(format!("{id}: child without parent_session_id")),
            }
        }
    }

    let root_ids: BTreeSet<String> = roots.iter().map(|e| e.session_id().to_string()).collect();
    for (parent, kids) in &children_by_parent {
        if !root_ids.contains(parent) {
            for kid in kids {
                warnings.push(format!(
                    "{}: parent {parent} not in board, child skipped",
                    kid.session_id()
                ));
            }
        }
    }

    let mut rows: Vec<(String, Session)> = Vec::with_capacity(roots.len());
    let mut subagents: Vec<Subagent> = Vec::new();

    for entry in &roots {
        let id = entry.session_id().to_string();
        let cwd = entry.entry.metadata.cwd.trim();
        let cwd = if cwd.is_empty() {
            warnings.push(format!(
                "{id}: metadata.cwd is empty, project \"/\" assumed"
            ));
            "/"
        } else {
            cwd
        };
        let project_id = ProjectId::from_cwd(cwd);
        let project_path = project_id.as_str().to_string();

        let mut kids: Vec<&FileEntry> = children_by_parent.get(&id).cloned().unwrap_or_default();
        kids.sort_by(|a, b| {
            a.entry
                .session
                .created_at
                .cmp(&b.entry.session.created_at)
                .then_with(|| a.session_id().cmp(b.session_id()))
        });

        let mut subagent_ids = Vec::with_capacity(kids.len());
        for kid in kids {
            let child_id = kid.session_id().to_string();
            let closed = entry
                .closed_subagents
                .iter()
                .find(|c| c.child_session_id == child_id);
            let agent_name = closed
                .and_then(|c| c.agent_name.clone())
                .or_else(|| non_empty(kid.entry.metadata.agent_name.as_deref()));
            let agent_type = closed.and_then(|c| c.agent_type.clone());
            let state = if closed.is_some() {
                SubagentState::Closed
            } else {
                subagent_state(&kid.entry.session.status)
            };
            let root_session_id = if kid.entry.identity.root_session_id.is_empty() {
                id.clone()
            } else {
                kid.entry.identity.root_session_id.clone()
            };
            subagents.push(Subagent {
                session_id: child_id.clone(),
                parent_session_id: id.clone(),
                root_session_id,
                agent_name,
                agent_type,
                state,
                // В файлах этих полей нет (факт §5.2) — их даёт только RPC `session/subagents/read`.
                model: None,
                usage: kid.entry.session.token_usage.map(tokens_from),
                cost_usd: None,
                steps: None,
                session_dir: kid
                    .session_dir
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                source: SubagentSource::FilesOnly,
            });
            subagent_ids.push(child_id);
        }

        let file_session = &entry.entry.session;
        let title = non_empty(file_session.title.as_deref());
        let display_name = display_name(&id, title.as_deref(), &file_session.preview);
        let identity = Identity {
            kind: IdentityKind::Root,
            session_id: id.clone(),
            root_session_id: if entry.entry.identity.root_session_id.is_empty() {
                id.clone()
            } else {
                entry.entry.identity.root_session_id.clone()
            },
            parent_session_id: entry.entry.identity.parent_session_id.clone(),
            depth: entry.entry.identity.depth,
        };
        rows.push((
            project_path,
            session_from(
                id,
                project_id,
                identity,
                title,
                display_name,
                file_session,
                &entry.entry.metadata,
                subagent_ids,
                now_ms,
            ),
        ));
    }

    // Порядок сессий: проект (по пути), затем свежие сверху, затем id — детерминированно.
    rows.sort_by(|(pa, a), (pb, b)| {
        pa.cmp(pb)
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut grouped: BTreeMap<&str, Vec<&Session>> = BTreeMap::new();
    for (path, session) in &rows {
        grouped.entry(path.as_str()).or_default().push(session);
    }

    let mut projects = Vec::with_capacity(grouped.len());
    for (path, sessions) in &grouped {
        projects.push(Project {
            id: ProjectId::from_cwd(path),
            path: (*path).to_string(),
            name: project_name(path),
            // Пины/архив в v0.1 живут в `state.json` (CORE); файлы Vibe их не источник.
            pinned: false,
            session_ids: sessions.iter().map(|s| s.id.clone()).collect(),
            blocked_count: sessions.iter().filter(|s| s.status.is_blocked()).count() as u32,
            running_count: sessions
                .iter()
                .filter(|s| matches!(s.status.status, SessionStatus::Running { .. }))
                .count() as u32,
        });
    }

    subagents.sort_by(|a, b| {
        a.parent_session_id
            .cmp(&b.parent_session_id)
            .then_with(|| a.session_id.cmp(&b.session_id))
    });

    BoardParts {
        projects,
        sessions: rows.into_iter().map(|(_, session)| session).collect(),
        subagents,
        warnings,
    }
}

#[allow(clippy::too_many_arguments)]
fn session_from(
    id: SessionId,
    project_id: ProjectId,
    identity: Identity,
    title: Option<String>,
    display_name: String,
    file_session: &FileSession,
    metadata: &FileMetadata,
    subagent_ids: Vec<SessionId>,
    now_ms: i64,
) -> Session {
    Session {
        id,
        project_id,
        identity,
        title,
        display_name,
        preview: file_session.preview.clone(),
        status: ObservedStatus {
            status: status_from(&file_session.status),
            source: StatusSource::FileSummary,
            at_ms: now_ms,
        },
        tokens: file_session.token_usage.map(tokens_from),
        context: file_session.context_usage.map(tokens_from),
        meta: SessionMeta {
            cwd: metadata.cwd.trim().to_string(),
            origin_cwd: non_empty(metadata.origin_cwd.as_deref()),
            active_model: non_empty(metadata.active_model.as_deref()),
            agent_name: non_empty(metadata.agent_name.as_deref()),
            approval_policy: non_empty(metadata.approval_policy.as_deref()),
            reasoning_effort: non_empty(metadata.reasoning_effort.as_deref()),
        },
        pinned: false,
        archived: false,
        subagent_ids,
        created_at_ms: file_session.created_at,
        updated_at_ms: file_session.updated_at,
    }
}

/// Файловый статус → модель. `Blocked` не порождается (инвариант 1).
fn status_from(status: &FileStatus) -> SessionStatus {
    match status {
        FileStatus::Idle => SessionStatus::Idle,
        FileStatus::Running { active_turn_id } => SessionStatus::Running {
            active_turn: active_turn_id.clone(),
        },
        FileStatus::Failed { message } => SessionStatus::Failed {
            message: truncate(message, MAX_FAILED_MESSAGE_CHARS),
        },
        FileStatus::Unknown => SessionStatus::Unknown,
    }
}

/// Состояние вложения по файлам. `Closed` ставит только `subagents-closed.jsonl`.
fn subagent_state(status: &FileStatus) -> SubagentState {
    match status {
        FileStatus::Running { .. } => SubagentState::Running,
        FileStatus::Failed { .. } => SubagentState::Failed,
        // idle в файле не говорит, закрыт ребёнок или ждёт → честно `Unknown`.
        FileStatus::Idle | FileStatus::Unknown => SubagentState::Unknown,
    }
}

fn tokens_from(tokens: FileTokens) -> Tokens {
    Tokens {
        input: tokens.input_tokens,
        output: tokens.output_tokens,
        total: tokens.total_tokens,
        cached_input: tokens.cached_input_tokens,
    }
}

fn parent_id(entry: &FileEntry) -> Option<String> {
    [
        entry.entry.identity.parent_session_id.clone(),
        entry.entry.session.parent_session_id.clone(),
        entry.entry.metadata.parent_session_id.clone(),
    ]
    .into_iter()
    .flatten()
    .find(|id| !id.is_empty())
}

/// `title || первая строка preview || "сессия <8 hex>"` (инвариант 4).
fn display_name(id: &str, title: Option<&str>, preview: &str) -> String {
    if let Some(title) = title {
        return title.to_string();
    }
    let line = first_line(preview);
    if line.is_empty() {
        format!("сессия {}", short_id(id))
    } else {
        truncate(line, MAX_DISPLAY_NAME_CHARS)
    }
}

fn first_line(preview: &str) -> &str {
    preview
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
}

fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn project_name(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    trimmed.rsplit('/').next().unwrap_or(trimmed).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::summary::{FileEntry, SummaryEntry};
    use crate::testutil::{fixture, install_fixture, make_home, write_file};
    use crate::VibeStore;

    const NOW: i64 = 1_700_000_000_000;

    fn harvested() -> BoardParts {
        let store = VibeStore::open(&fixture("harvested")).expect("open harvested");
        let raw = store.scan().expect("scan harvested");
        build_board(&raw, NOW)
    }

    fn blank_entry(id: &str) -> FileEntry {
        let mut entry = FileEntry {
            summary_version: 1,
            entry: SummaryEntry::default(),
            session_dir: None,
            closed_subagents: Vec::new(),
        };
        entry.entry.session_id = id.to_string();
        entry
    }

    #[test]
    fn builds_four_projects_and_ten_roots_from_harvest() {
        let parts = harvested();
        assert_eq!(
            parts.projects.len(),
            4,
            "папки: {:?}",
            project_paths(&parts)
        );
        assert_eq!(parts.sessions.len(), 10, "корней в фикстуре");
        assert_eq!(parts.subagents.len(), 108, "детей в фикстуре");
        assert!(parts.warnings.is_empty(), "warnings: {:?}", parts.warnings);

        let home = parts
            .projects
            .iter()
            .find(|p| p.path == "/home/u")
            .expect("project /home/u");
        assert_eq!(home.name, "u");
        assert_eq!(
            home.session_ids.len(),
            5,
            "5 корней в /home/u (реальные данные)"
        );
        assert_eq!(home.running_count, 1);
        assert_eq!(home.blocked_count, 0);
        assert!(!home.pinned);

        let repo = parts
            .projects
            .iter()
            .find(|p| p.path == "/home/u/vibe-shell")
            .expect("project vibe-shell");
        assert_eq!(repo.name, "vibe-shell");
        assert_eq!(repo.session_ids.len(), 1);
        assert_eq!(repo.running_count, 1);

        let total: usize = parts.projects.iter().map(|p| p.session_ids.len()).sum();
        assert_eq!(total, parts.sessions.len());
    }

    #[test]
    fn never_blocked() {
        // harvested: все 118 сессий реального снимка
        check_never_blocked(&harvested());
        // отдельные файлы: корень, ребёнок, failed
        let tmp = make_home("board-never-blocked");
        install_fixture(
            tmp.path(),
            "ad589cf8-5f42-e4a0-93d6-dea38083092a",
            "listing-summary.root.json",
        );
        install_fixture(
            tmp.path(),
            "23302c45-c29d-b519-dc59-b15910ed6711",
            "listing-summary.failed.json",
        );
        write_file(
            &tmp.path()
                .join("logs/session/unified/child-solo/listing-summary.json"),
            concat!(
                r#"{"summary_version":1,"entry":{"session_id":"child-solo","#,
                r#""identity":{"kind":"subagent","depth":1,"#,
                r#""parent_session_id":"ad589cf8-5f42-e4a0-93d6-dea38083092a"},"#,
                r#""metadata":{"cwd":"/home/u"},"session":{"id":"child-solo","#,
                r#""status":{"type":"idle"}}}}"#
            ),
        );
        let store = VibeStore::open(tmp.path()).expect("open");
        let parts = build_board(&store.scan().expect("scan"), NOW);
        assert_eq!(parts.sessions.len(), 2);
        check_never_blocked(&parts);
    }

    fn check_never_blocked(parts: &BoardParts) {
        for session in &parts.sessions {
            assert!(
                !matches!(session.status.status, SessionStatus::Blocked { .. }),
                "{} has blocked from files",
                session.id
            );
            assert_eq!(session.status.source, StatusSource::FileSummary);
            assert_eq!(session.status.at_ms, NOW);
            assert!(!session.status.is_blocked());
            assert!(!session.status.heuristic());
            match &session.status.status {
                SessionStatus::Idle
                | SessionStatus::Running { .. }
                | SessionStatus::Failed { .. } => {}
                other => panic!("unexpected status from files: {other:?}"),
            }
        }
    }

    #[test]
    fn children_never_reach_projects_or_sessions() {
        let parts = harvested();
        let session_ids: BTreeSet<&str> = parts.sessions.iter().map(|s| s.id.as_str()).collect();
        for project in &parts.projects {
            for id in &project.session_ids {
                assert!(
                    session_ids.contains(id.as_str()),
                    "{id} в проекте, но не в sessions"
                );
            }
        }
        let subagent_ids: BTreeSet<&str> = parts
            .subagents
            .iter()
            .map(|s| s.session_id.as_str())
            .collect();
        assert_eq!(subagent_ids.len(), 108);
        for project in &parts.projects {
            for id in &project.session_ids {
                assert!(
                    !subagent_ids.contains(id.as_str()),
                    "ребёнок {id} попал в проект"
                );
            }
        }
        for session in &parts.sessions {
            assert_eq!(session.identity.depth, 0);
            assert_eq!(session.identity.kind, IdentityKind::Root);
        }
    }

    #[test]
    fn parent_gets_48_subagents() {
        let parts = harvested();
        let parent = parts
            .sessions
            .iter()
            .find(|s| s.id == "ad589cf8-5f42-e4a0-93d6-dea38083092a")
            .expect("parent session");
        assert_eq!(parent.subagent_ids.len(), 48, "48 детей (факт §6)");
        let children: Vec<&Subagent> = parts
            .subagents
            .iter()
            .filter(|s| s.parent_session_id == parent.id)
            .collect();
        assert_eq!(children.len(), 48);
        for child in &children {
            assert_eq!(child.root_session_id, parent.id);
            assert_eq!(child.source, SubagentSource::FilesOnly);
            assert!(child.model.is_none(), "model в файлах нет (факт §5.2)");
            assert!(child.cost_usd.is_none());
            assert!(child.steps.is_none());
            assert!(
                child.session_dir.ends_with(&child.session_id),
                "session_dir: {}",
                child.session_dir
            );
        }
        // subagent_ids идут по createdAt: id ребёнка должен присутствовать в subagents
        for id in &parent.subagent_ids {
            assert!(
                parts.subagents.iter().any(|s| &s.session_id == id),
                "{id} нет среди вложений"
            );
        }
    }

    #[test]
    fn closed_children_come_from_jsonl_and_get_names() {
        let parts = harvested();
        let closed: Vec<&Subagent> = parts
            .subagents
            .iter()
            .filter(|s| s.state == SubagentState::Closed)
            .collect();
        assert!(!closed.is_empty(), "tombstone-записи должны давать Closed");
        for child in &closed {
            assert!(child.agent_name.is_some(), "имя из subagents-closed.jsonl");
        }
        assert!(
            parts
                .subagents
                .iter()
                .any(|s| s.state == SubagentState::Running),
            "в фикстуре есть running-дети"
        );
    }

    #[test]
    fn display_name_prefers_title_then_preview() {
        let parts = harvested();
        let titled = parts
            .sessions
            .iter()
            .find(|s| s.title.is_some())
            .expect("корень с title");
        assert_eq!(titled.display_name, titled.title.clone().unwrap());

        let untitled = parts
            .sessions
            .iter()
            .find(|s| s.title.is_none() && !s.preview.trim().is_empty())
            .expect("корень без title");
        assert_eq!(untitled.display_name, first_line(&untitled.preview));
        assert_eq!(untitled.title, None);
    }

    #[test]
    fn display_name_falls_back_to_session_id() {
        let raw = RawBoard {
            entries: vec![blank_entry("deadbeefcafe1234")],
            ..RawBoard::default()
        };
        let parts = build_board(&raw, NOW);
        assert_eq!(parts.sessions.len(), 1);
        assert_eq!(parts.sessions[0].display_name, "сессия deadbeef");
        assert_eq!(parts.sessions[0].preview, "");
    }

    #[test]
    fn tokens_are_mapped() {
        let parts = harvested();
        let with_tokens = parts
            .sessions
            .iter()
            .find(|s| s.tokens.is_some())
            .expect("сессия с tokenUsage");
        let tokens = with_tokens.tokens.as_ref().expect("tokens");
        assert!(tokens.total >= tokens.input);
        assert!(with_tokens.context.is_some());
    }

    #[test]
    fn failed_message_is_truncated() {
        let mut entry = blank_entry("sess-failed");
        entry.entry.metadata.cwd = "/home/u".to_string();
        entry.entry.session.status = FileStatus::Failed {
            message: "x".repeat(10_000),
        };
        let parts = build_board(
            &RawBoard {
                entries: vec![entry],
                ..RawBoard::default()
            },
            NOW,
        );
        match &parts.sessions[0].status.status {
            SessionStatus::Failed { message } => {
                assert!(message.chars().count() <= MAX_FAILED_MESSAGE_CHARS);
                assert!(message.ends_with('…'));
            }
            other => panic!("expected failed, got {other:?}"),
        }
    }

    #[test]
    fn empty_cwd_gets_warning_and_root_project() {
        let raw = RawBoard {
            entries: vec![blank_entry("sess-nocwd")],
            ..RawBoard::default()
        };
        let parts = build_board(&raw, NOW);
        assert_eq!(parts.projects.len(), 1);
        assert_eq!(parts.projects[0].path, "/");
        assert_eq!(parts.projects[0].name, "/");
        assert!(parts
            .warnings
            .iter()
            .any(|w| w.contains("metadata.cwd is empty")));
    }

    #[test]
    fn orphan_child_is_warned_and_skipped() {
        let mut child = blank_entry("child-orphan");
        child.entry.identity.depth = 1;
        child.entry.identity.parent_session_id = Some("absent-root".to_string());
        let parts = build_board(
            &RawBoard {
                entries: vec![child],
                ..RawBoard::default()
            },
            NOW,
        );
        assert!(parts.sessions.is_empty());
        assert!(parts.subagents.is_empty());
        assert!(parts
            .warnings
            .iter()
            .any(|w| w.contains("parent absent-root not in board")));
    }

    #[test]
    fn child_without_parent_is_warned_and_skipped() {
        let mut child = blank_entry("child-lonely");
        child.entry.identity.depth = 1;
        let parts = build_board(
            &RawBoard {
                entries: vec![child],
                ..RawBoard::default()
            },
            NOW,
        );
        assert!(parts.subagents.is_empty());
        assert!(parts
            .warnings
            .iter()
            .any(|w| w.contains("child without parent_session_id")));
    }

    #[test]
    fn duplicate_entries_are_skipped_with_warning() {
        let raw = RawBoard {
            entries: vec![blank_entry("sess-dup"), blank_entry("sess-dup")],
            ..RawBoard::default()
        };
        let parts = build_board(&raw, NOW);
        assert_eq!(parts.sessions.len(), 1);
        assert!(parts.warnings.iter().any(|w| w.contains("duplicate")));
    }

    #[test]
    fn child_sessions_field_is_not_the_source_of_children() {
        // meta.json с child_sessions=["child-ghost-0001","child-ghost-0002"] + один реальный ребёнок.
        let tmp = make_home("board-ghost");
        let root_id = "ad589cf8-5f42-e4a0-93d6-dea38083092a";
        install_fixture(tmp.path(), root_id, "listing-summary.root.json");
        install_fixture(tmp.path(), root_id, "meta.with-ghost-children.json");
        install_fixture(tmp.path(), root_id, "subagents-closed.jsonl");
        write_file(
            &tmp.path()
                .join("logs/session/unified/child-real/listing-summary.json"),
            concat!(
                r#"{"summary_version":1,"entry":{"session_id":"child-real","#,
                r#""identity":{"kind":"subagent","session_id":"child-real","#,
                r#""root_session_id":"ad589cf8-5f42-e4a0-93d6-dea38083092a","#,
                r#""parent_session_id":"ad589cf8-5f42-e4a0-93d6-dea38083092a","depth":1},"#,
                r#""metadata":{"cwd":"/home/u"},"session":{"id":"child-real","#,
                r#""status":{"type":"idle"}}}}"#
            ),
        );
        let store = VibeStore::open(tmp.path()).expect("open");
        let meta = store
            .read_meta(&root_id.to_string())
            .expect("meta")
            .expect("present");
        assert_eq!(meta.child_sessions.len(), 2, "в meta.json есть призраки");

        let parts = build_board(&store.scan().expect("scan"), NOW);
        assert_eq!(parts.sessions.len(), 1);
        assert_eq!(
            parts.sessions[0].subagent_ids,
            vec!["child-real".to_string()],
            "дети — только каталоги с depth==1"
        );
        assert_eq!(parts.subagents.len(), 1);
    }

    #[test]
    fn subagent_state_mapping_is_honest() {
        assert_eq!(
            subagent_state(&FileStatus::Running {
                active_turn_id: None
            }),
            SubagentState::Running
        );
        assert_eq!(
            subagent_state(&FileStatus::Failed {
                message: String::new()
            }),
            SubagentState::Failed
        );
        // idle не говорит, закрыт ребёнок или ждёт → Unknown, а не придуманный Done/Closed
        assert_eq!(subagent_state(&FileStatus::Idle), SubagentState::Unknown);
        assert_eq!(subagent_state(&FileStatus::Unknown), SubagentState::Unknown);
    }

    #[test]
    fn sessions_are_sorted_by_project_then_recency() {
        let parts = harvested();
        let mut previous: Option<(&str, i64)> = None;
        for session in &parts.sessions {
            let current = (session.project_id.as_str(), session.updated_at_ms);
            if let Some(prev) = previous {
                assert!(
                    prev.0 < current.0 || (prev.0 == current.0 && prev.1 >= current.1),
                    "порядок нарушен: {prev:?} -> {current:?}"
                );
            }
            previous = Some(current);
        }
    }

    #[test]
    fn empty_string_metadata_becomes_none() {
        let parts = harvested();
        for session in &parts.sessions {
            assert_ne!(session.meta.approval_policy.as_deref(), Some(""));
            assert_ne!(session.meta.agent_name.as_deref(), Some(""));
            assert_ne!(session.meta.active_model.as_deref(), Some(""));
        }
    }

    #[test]
    fn live_board_reads_real_vibe_when_asked() {
        if std::env::var("VIBE_SHELL_LIVE").as_deref() != Ok("1") {
            eprintln!("SKIP: VIBE_SHELL_LIVE != 1");
            return;
        }
        let Some(home) = std::env::var_os("HOME") else {
            eprintln!("SKIP: no HOME");
            return;
        };
        let vibe_home = std::path::PathBuf::from(home).join(".vibe");
        let Ok(store) = VibeStore::open(&vibe_home) else {
            eprintln!("SKIP: {} not found", vibe_home.display());
            return;
        };
        let raw = store.scan().expect("scan real ~/.vibe");
        assert!(!raw.entries.is_empty(), "в ~/.vibe есть сессии");
        let parts = build_board(&raw, crate::now_ms());
        assert!(!parts.projects.is_empty());
        assert!(parts.sessions.iter().all(|s| !s.status.is_blocked()));
        let roots: usize = parts.projects.iter().map(|p| p.session_ids.len()).sum();
        assert_eq!(roots, parts.sessions.len());
        eprintln!(
            "live: {} сессий, {} папок, {} вложений, {} лизов",
            parts.sessions.len(),
            parts.projects.len(),
            parts.subagents.len(),
            raw.leases.len()
        );
    }

    fn project_paths(parts: &BoardParts) -> Vec<&str> {
        parts.projects.iter().map(|p| p.path.as_str()).collect()
    }
}
