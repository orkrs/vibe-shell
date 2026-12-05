//! # vs-model — единственный источник типов оболочки vibe-shell
//!
//! Контракт: `docs/09-engineering-plan.md` §4.1. Крейт **без I/O**: только типы,
//! `serde` и `thiserror`. Никаких `std::fs`, процессов, сети, `tokio`.
//!
//! Инварианты модели:
//! 1. [`SessionStatus::Blocked`] приходит только из `Osc7501|WindowTitle|ScreenHeuristic`
//!    (факт §1, §5.1) — файловый источник его не даёт.
//! 2. [`PaneId`] — ключ панели, а не процесса: панели одной сессии делят один PTY (И1).
//! 3. Раскладка — только дерево сплитов с `ratio` (И5).
//! 4. [`TabKind::is_implemented_v01`] — единственный источник правды о вкладках v0.1.
//!
//! Форма JSON зафиксирована golden-файлом `tests/golden/workspace_snapshot.json`:
//! ключи `snake_case`, enum'ы тегированы снаружи (`"Idle"`, `{"Running":{…}}`).

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod ids;
mod layout;
mod open;
mod problem;
mod session;
mod snapshot;
mod tabs;

pub use ids::{PaneId, PaneIdParseError, ProjectId, SessionId, TabId};
pub use layout::{LayoutError, LayoutNode, SessionLayout, SplitDir, RATIO_MAX, RATIO_MIN};
pub use open::{OpenMode, PtyExtra, PtySpec};
pub use problem::{Problem, ProblemCode};
pub use session::{
    BlockKind, Identity, IdentityKind, ObservedStatus, Session, SessionMeta, SessionStatus,
    StatusSource, Tokens,
};
pub use snapshot::{
    DaemonHealth, Health, Project, RpcHealth, Subagent, SubagentSource, SubagentState,
    WorkspaceSnapshot,
};
pub use tabs::{Tab, TabKind};

/// Версия контракта между крейтами. Меняется только вместе с
/// `docs/contracts-changelog.md` (ARCH).
pub const CONTRACT_VERSION: u16 = 1;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_version_is_one() {
        assert_eq!(CONTRACT_VERSION, 1);
    }

    #[test]
    fn public_paths_are_reexported() {
        // Компиляционная проверка: все имена контракта §4.1 доступны из корня.
        let _ = PaneId {
            tab: TabId(0),
            leaf: 0,
        };
        let _ = ProjectId::from_cwd("/home/u/p");
        let _: SessionId = "s".to_string();
        let _ = ObservedStatus {
            status: SessionStatus::Idle,
            source: StatusSource::FileSummary,
            at_ms: 0,
        };
        let _ = SessionLayout::single(
            "s".to_string(),
            PaneId {
                tab: TabId(0),
                leaf: 0,
            },
        );
        let _ = SplitDir::Horizontal;
        let _ = (RATIO_MIN, RATIO_MAX);
        let _ = Problem {
            code: ProblemCode::Internal,
            message: "m".to_string(),
            retryable: false,
            detail: None,
        };
        let _ = IdentityKind::Root;
        let _ = Identity {
            kind: IdentityKind::Root,
            session_id: "s".to_string(),
            root_session_id: "s".to_string(),
            parent_session_id: None,
            depth: 0,
        };
        let _ = SessionMeta::default();
        let _ = Tokens {
            input: 0,
            output: 0,
            total: 0,
            cached_input: None,
        };
        let _ = BlockKind::Permission;
        let _ = TabKind::Terminal.default_title();
        let _ = Tab {
            id: TabId(0),
            session_id: "s".to_string(),
            kind: TabKind::Terminal,
            title: TabKind::Terminal.default_title().to_string(),
            closeable: true,
        };
        let _ = SubagentState::Unknown;
        let _ = SubagentSource::FilesOnly;
        let _ = DaemonHealth::Down;
        let _ = RpcHealth::Disabled;
        let _ = Health {
            daemon: DaemonHealth::Down,
            rpc: RpcHealth::Disabled,
            warnings: Vec::new(),
        };
        let _ = LayoutNode::Leaf {
            pane: PaneId {
                tab: TabId(0),
                leaf: 0,
            },
        };
        let _ = LayoutError::LastPane;
        let _ = PtyExtra::default();
        let _ = PtySpec::for_mode(
            &OpenMode::New {
                cwd: "/home/u/p".to_string(),
                agent: None,
            },
            (24, 80),
            &PtyExtra {
                vibe_bin: std::path::PathBuf::from("/home/u/.local/bin/vibe"),
                ..PtyExtra::default()
            },
        )
        .expect("spec");
    }
}
