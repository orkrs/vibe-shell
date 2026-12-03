//! DTO границы APP → WEB (§4.9).
//!
//! `Capabilities` и `OpenResult` живут в `vs-core` (§4.8) и отдаются как есть.
//! Здесь только `SnapshotDto` (то, что §4.9 называет типом APP) и `ExitDto`
//! (`vs-pty::ExitInfo` без зависимости на `vs-pty`).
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
}
