//! DTO границы APP → WEB (§4.9).
//!
//! `Capabilities` и `OpenResult` живут в `vs-core` (§4.8) и отдаются как есть.
//! Здесь — `SnapshotDto` (то, что §4.9 называет типом APP), `ExitDto`
//! (`vs-pty::ExitInfo` без зависимости на `vs-pty`) и DTO экрана Profiles
//! (шаг 4 плана MVP §4): в контракт `vs-model` они не входят.
//!
//! Форма `SnapshotDto` — та, которую читает `apps/desktop/web/src/ipc.ts`
//! (WEB-TERM): `{ansi_b64: string, rows, cols, truncated, reason}`, где `reason`
//! равен `"BudgetExceeded" | "NoParser" | null`. Байты идут base64 (P2, docs/13 §2.4):
//! `number[]` раздувал 2 MiB снапшот в ~8 MiB JSON.
//!
//! Правило: **ключи `snake_case`**, enum'ы тегированы снаружи — так же, как в
//! golden-файле `crates/vs-model/tests/golden/workspace_snapshot.json`.

use serde::{Deserialize, Serialize};
use vs_termstate::{Snapshot, SnapshotGap};

/// Снапшот экрана панели для восстановления в xterm.js (§4.9, T32).
///
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotDto {
    /// ANSI-поток в base64: JSON не умеет байты, а массив чисел раздувает
    /// бюджет снапшота (2 MiB, §4.6) вчетверо (P2, docs/13 §2.4).
    pub ansi_b64: String,
    /// Строк в снапшоте.
    pub rows: u16,
    /// Колонок в снапшоте.
    pub cols: u16,
    /// `true`, если отдан не весь экран (бюджет, §4.6).
    pub truncated: bool,
    /// Причина усечения, иначе `null` (§4.3 `SnapshotGap`).
    pub reason: Option<SnapshotGap>,
}

impl SnapshotDto {
    /// Переносит снапшот `vs-termstate` в форму для канала команд.
    #[must_use]
    pub fn from_snapshot(snapshot: &Snapshot) -> Self {
        use base64::Engine;
        Self {
            ansi_b64: base64::engine::general_purpose::STANDARD.encode(&snapshot.ansi),
            rows: snapshot.rows,
            cols: snapshot.cols,
            truncated: snapshot.truncated,
            reason: snapshot.reason,
        }
    }
}

/// Код выхода процесса панели (JSON-форма `ExitInfo`; `vs-pty` в APP не входит, §3.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExitDto {
    /// Код возврата, если процесс завершился сам.
    pub code: Option<i32>,
    /// Сигнал, если процесс убит.
    pub signal: Option<i32>,
}

// ── Экран Profiles (шаг 4 плана MVP, docs/14-mvp-plan.md §4) ────────────────
//
// Эти DTO — граница APP → WEB, как `SnapshotDto`: в контракт `vs-model` они не
// входят (проверка `scripts/check-contracts.mjs` их не видит и не должна).
// Владелец значений — `src/profiles.rs`; формы повторяет `src/ipc.ts` (WEB).

/// Агент пака: имя профиля и карточка для списка на экране Profiles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackAgentDto {
    /// Имя профиля (`vibe --agent <name>`).
    pub name: String,
    /// `display_name` из TOML агента (фолбэк — имя файла).
    pub display_name: String,
    /// Краткое описание (лимит Vibe: 1–300 символов).
    pub description: String,
}

/// Промпт пака: `system_prompt_id` → `~/.vibe/prompts/<id>.md`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackPromptDto {
    /// Идентификатор промпта (стем имени файла).
    pub id: String,
}

/// Один пак для экрана Profiles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackDto {
    /// Имя пака (каталог в `packs/`).
    pub name: String,
    /// Первый абзац README пака.
    pub about: String,
    /// Агенты пака, отсортированы по имени.
    pub agents: Vec<PackAgentDto>,
    /// Промпты пака.
    pub prompts: Vec<PackPromptDto>,
    /// Сырой текст `config-snippet.toml` (превью сниппета в UI).
    pub snippet: String,
}

/// Бэкап одной установки (для Uninstall): каталог в `~/.vibe-shell/backups/`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupDto {
    /// Имя каталога бэкапа; его же принимает `profiles_uninstall`.
    pub ts: String,
    /// Какой пак ставился.
    pub pack: String,
    /// Момент установки, unix-миллисекунды.
    pub created_at_ms: u64,
    /// Затронутые файлы (пути относительно `~/.vibe`).
    pub files: Vec<String>,
}

/// Ответ `profiles_pack`: паки для установки + бэкапы для восстановления.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfilesDto {
    /// Паки из каталога `packs/`.
    pub packs: Vec<PackDto>,
    /// Бэкапы, новые сверху.
    pub backups: Vec<BackupDto>,
}

/// Ответ `workspace_files` (шаг 5e плана MVP §5e): `goal.md`/`plan.md` из
/// `<cwd сессии>/.vibe-shell/` — их пишет сам оркестратор по промпту профиля;
/// оболочка только читает. Отсутствие файла — не ошибка (`null`/`0`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFilesDto {
    /// Текст `goal.md`, если файл есть и читается.
    pub goal_md: Option<String>,
    /// Текст `plan.md`, если файл есть и читается.
    pub plan_md: Option<String>,
    /// mtime `goal.md`, unix-мс; `0` — файла нет (фронт ловит изменения по нему).
    pub goal_mtime_ms: u64,
    /// mtime `plan.md`, unix-мс; `0` — файла нет.
    pub plan_mtime_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_roundtrips_ansi_bytes() {
        use base64::Engine;
        let snapshot = Snapshot {
            ansi: b"\x1b[2J\x1b[Hhello \xff\xfe".to_vec(),
            rows: 24,
            cols: 80,
            truncated: false,
            reason: None,
        };
        let dto = SnapshotDto::from_snapshot(&snapshot);
        assert_eq!(dto.rows, 24);
        assert_eq!(dto.cols, 80);
        assert!(!dto.truncated);
        assert_eq!(dto.reason, None);
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(&dto.ansi_b64)
            .unwrap();
        assert_eq!(decoded, snapshot.ansi);
    }

    #[test]
    fn snapshot_reports_gap_reason() {
        let snapshot = Snapshot {
            ansi: Vec::new(),
            rows: 0,
            cols: 0,
            truncated: true,
            reason: Some(SnapshotGap::BudgetExceeded),
        };
        assert_eq!(
            SnapshotDto::from_snapshot(&snapshot).reason,
            Some(SnapshotGap::BudgetExceeded)
        );
        let snapshot = Snapshot {
            reason: Some(SnapshotGap::NoParser),
            ..snapshot
        };
        assert_eq!(
            SnapshotDto::from_snapshot(&snapshot).reason,
            Some(SnapshotGap::NoParser)
        );
    }

    #[test]
    fn snapshot_json_shape_is_stable() {
        // Форма обязана совпадать с `PaneSnapshot` из `apps/desktop/web/src/ipc.ts`.
        use base64::Engine;
        let dto = SnapshotDto {
            ansi_b64: base64::engine::general_purpose::STANDARD.encode([27, 91, 50, 74]),
            rows: 2,
            cols: 3,
            truncated: true,
            reason: Some(SnapshotGap::BudgetExceeded),
        };
        let json = serde_json::to_string(&dto).expect("serialize");
        let expected = format!(
            r#"{{"ansi_b64":"{}","rows":2,"cols":3,"truncated":true,"reason":"BudgetExceeded"}}"#,
            base64::engine::general_purpose::STANDARD.encode([27, 91, 50, 74])
        );
        assert_eq!(json, expected);
        let back: SnapshotDto = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, dto);
    }

    #[test]
    fn exit_dto_json_shape_is_stable() {
        let exit = ExitDto {
            code: None,
            signal: Some(9),
        };
        assert_eq!(
            serde_json::to_string(&exit).expect("serialize"),
            r#"{"code":null,"signal":9}"#
        );
        assert_eq!(
            ExitDto::default(),
            ExitDto {
                code: None,
                signal: None
            }
        );
    }

    #[test]
    fn profiles_dto_json_shape_is_stable() {
        // Форма обязана совпадать с `ProfilesListing` из `apps/desktop/web/src/ipc.ts`:
        // ключи snake_case, как у `SnapshotDto`.
        let dto = ProfilesDto {
            packs: vec![PackDto {
                name: "default".to_string(),
                about: "Профили экономии".to_string(),
                agents: vec![PackAgentDto {
                    name: "scout".to_string(),
                    display_name: "Скаут".to_string(),
                    description: "Только чтение".to_string(),
                }],
                prompts: vec![PackPromptDto {
                    id: "orchestrator".to_string(),
                }],
                snippet: "disabled_tools = []".to_string(),
            }],
            backups: vec![BackupDto {
                ts: "20261205T120000Z-123".to_string(),
                pack: "default".to_string(),
                created_at_ms: 1_796_472_000_123,
                files: vec!["config.toml".to_string()],
            }],
        };
        let json = serde_json::to_string(&dto).expect("serialize");
        assert!(json.contains(r#""packs":[{"name":"default""#), "{json}");
        assert!(json.contains(r#""display_name":"Скаут""#), "{json}");
        assert!(
            json.contains(r#""backups":[{"ts":"20261205T120000Z-123""#),
            "{json}"
        );
        let back: ProfilesDto = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, dto);
    }

    #[test]
    fn workspace_files_dto_json_shape_is_stable() {
        // Форма обязана совпадать с `WorkspaceFiles` из `apps/desktop/web/src/ipc.ts`
        // (§5e): ключи snake_case, отсутствующий файл — `null` + `0`.
        let dto = WorkspaceFilesDto {
            goal_md: Some("Сделать MVP\nбюджет 300k".to_string()),
            plan_md: None,
            goal_mtime_ms: 1_796_472_000_123,
            plan_mtime_ms: 0,
        };
        let json = serde_json::to_string(&dto).expect("serialize");
        assert!(json.contains(r#""goal_mtime_ms":1796472000123"#), "{json}");
        assert!(json.contains(r#""plan_md":null"#), "{json}");
        assert!(json.contains(r#""plan_mtime_ms":0"#), "{json}");
        let back: WorkspaceFilesDto = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, dto);
        // Пустой ответ (нет каталога .vibe-shell) — валиден: null/0, не ошибка.
        assert_eq!(
            serde_json::to_string(&WorkspaceFilesDto::default()).expect("serialize"),
            r#"{"goal_md":null,"plan_md":null,"goal_mtime_ms":0,"plan_mtime_ms":0}"#
        );
    }
}
