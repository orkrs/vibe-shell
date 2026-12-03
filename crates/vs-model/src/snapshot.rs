//! DTO для фронта: проект, вложение, снимок доски, здоровье (контракт §4.1).
//!
//! Снимок целиком сериализуется в JSON (`snake_case` ключи, enum'ы тегированы
//! снаружи: `{"Running":{"active_turn":null}}`, `"Idle"`). Форма зафиксирована
//! golden-файлом `tests/golden/workspace_snapshot.json` (T03).

use crate::ids::{ProjectId, SessionId};
use crate::layout::SessionLayout;
use crate::session::{Session, Tokens};
use crate::tabs::Tab;
use serde::{Deserialize, Serialize};

/// Проект — папка в дереве (нормализованный `metadata.cwd`, факт §1).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    /// Нормализованный путь как ключ.
    pub id: ProjectId,
    /// Путь для показа человеку.
    pub path: String,
    /// Имя папки (последний компонент пути).
    pub name: String,
    /// Локальный пин папки.
    pub pinned: bool,
    /// Корневые сессии проекта (дети сюда не попадают, И2).
    pub session_ids: Vec<SessionId>,
    /// Сколько сессий проекта ждут ответа человека.
    pub blocked_count: u32,
    /// Сколько сессий проекта работают.
    pub running_count: u32,
}

/// Состояние вложения-субагента.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubagentState {
    /// Данных нет.
    Unknown,
    /// Работает.
    Running,
    /// Ждёт ввода/ответа.
    Waiting,
    /// Прерван человеком.
    Interrupted,
    /// Завершился ошибкой.
    Failed,
    /// Завершился успешно.
    Done,
    /// Закрыт (есть в `subagents-closed.jsonl`).
    Closed,
}

/// Источник данных о вложении (файлы vs экспериментальный RPC, факт §5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubagentSource {
    /// Только файлы: `model/cost_usd/steps` отсутствуют (всегда `None`).
    FilesOnly,
    /// Только RPC.
    RpcOnly,
    /// Файлы + `session/subagents/read` (SP-5).
    FilesAndRpc,
}

/// Вложение — субагент сессии.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Subagent {
    /// Идентификатор ребёнка.
    pub session_id: SessionId,
    /// Родитель.
    pub parent_session_id: SessionId,
    /// Корень дерева.
    pub root_session_id: SessionId,
    /// Имя агента из `subagents-closed.jsonl`/RPC.
    pub agent_name: Option<String>,
    /// Тип агента.
    pub agent_type: Option<String>,
    /// Состояние.
    pub state: SubagentState,
    /// Модель: только из RPC, в файлах нет.
    pub model: Option<String>,
    /// Расход: только из RPC.
    pub usage: Option<Tokens>,
    /// Стоимость: только из RPC.
    pub cost_usd: Option<f64>,
    /// Число шагов: только из RPC.
    pub steps: Option<u32>,
    /// Каталог сессии в `~/.vibe/logs/session/unified/<id>`.
    pub session_dir: String,
    /// Откуда взяты данные.
    pub source: SubagentSource,
}

/// Здоровье демона PTY.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum DaemonHealth {
    /// Демон не запущен.
    Down,
    /// Идёт запуск/подключение.
    Starting,
    /// Готов: pid и число панелей.
    Ready {
        /// PID процесса `vsd`.
        pid: u32,
        /// Число живых панелей.
        panes: u32,
    },
    /// Подключён, но не отвечает.
    Unresponsive,
}

/// Здоровье плоскости RPC.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum RpcHealth {
    /// RPC выключен (`VIBE_SHELL_RPC=off`).
    Disabled,
    /// Идёт handshake.
    Connecting,
    /// Готов, версия сервера из `serverInfo.version` (факт §2).
    Ready {
        /// Версия `vibe-app-server`.
        server_version: String,
    },
    /// Работает в деградированном режиме.
    Degraded {
        /// Причина деградации.
        reason: String,
    },
}

/// Общее здоровье оболочки; UI строит индикаторы и подписи отсюда.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Health {
    /// Состояние демона.
    pub daemon: DaemonHealth,
    /// Состояние RPC.
    pub rpc: RpcHealth,
    /// Некритичные предупреждения для статусбара.
    pub warnings: Vec<String>,
}

/// Полный снимок доски для фронта (единственный DTO, который тянет UI).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    /// Версия контракта `vs-model` ([`crate::CONTRACT_VERSION`]).
    pub contract_version: u16,
    /// Момент сборки снимка (unix ms).
    pub generated_at_ms: i64,
    /// Папки.
    pub projects: Vec<Project>,
    /// Сессии (корни и дети).
    pub sessions: Vec<Session>,
    /// Вложения.
    pub subagents: Vec<Subagent>,
    /// Вкладки.
    pub tabs: Vec<Tab>,
    /// Раскладки по сессиям.
    pub layouts: Vec<SessionLayout>,
    /// Здоровье.
    pub health: Health,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::TabId;
    use crate::layout::{LayoutNode, SplitDir};

    #[test]
    fn health_shapes() {
        let health = Health {
            daemon: DaemonHealth::Ready {
                pid: 4242,
                panes: 2,
            },
            rpc: RpcHealth::Degraded {
                reason: "conflict: resume first".to_string(),
            },
            warnings: vec!["lease: child-1 is stale".to_string()],
        };
        let json = serde_json::to_string(&health).unwrap();
        assert!(
            json.contains(r#"{"Ready":{"pid":4242,"panes":2}}"#),
            "{json}"
        );
        assert!(
            json.contains(r#"{"Degraded":{"reason":"conflict: resume first"}}"#),
            "{json}"
        );
        let back: Health = serde_json::from_str(&json).unwrap();
        assert_eq!(back.warnings, health.warnings);
    }

    #[test]
    fn subagent_source_states_serde() {
        assert_eq!(
            serde_json::to_string(&SubagentSource::FilesOnly).unwrap(),
            r#""FilesOnly""#
        );
        assert_eq!(
            serde_json::to_string(&SubagentState::Closed).unwrap(),
            r#""Closed""#
        );
        assert_eq!(
            serde_json::to_string(&DaemonHealth::Unresponsive).unwrap(),
            r#""Unresponsive""#
        );
        assert_eq!(
            serde_json::to_string(&RpcHealth::Disabled).unwrap(),
            r#""Disabled""#
        );
    }

    #[test]
    fn files_only_subagent_has_no_rpc_fields() {
        // Инвариант факта §5.2: в файлах нет model/cost_usd/steps.
        let subagent = Subagent {
            session_id: "child-1a2b3c4d".to_string(),
            parent_session_id: "ad589cf8".to_string(),
            root_session_id: "ad589cf8".to_string(),
            agent_name: Some("explorer".to_string()),
            agent_type: Some("subagent".to_string()),
            state: SubagentState::Closed,
            model: None,
            usage: None,
            cost_usd: None,
            steps: None,
            session_dir: "/home/u/.vibe/logs/session/unified/child-1a2b3c4d".to_string(),
            source: SubagentSource::FilesOnly,
        };
        let json = serde_json::to_string(&subagent).unwrap();
        assert!(json.contains(r#""model":null"#), "{json}");
        assert!(json.contains(r#""cost_usd":null"#), "{json}");
        assert!(json.contains(r#""source":"FilesOnly""#), "{json}");
    }

    #[test]
    fn snapshot_roundtrip_keeps_layout() {
        let snapshot = WorkspaceSnapshot {
            contract_version: crate::CONTRACT_VERSION,
            generated_at_ms: 1_767_225_600_000,
            projects: vec![Project {
                id: ProjectId::from_cwd("/home/u/proj1/"),
                path: "/home/u/proj1".to_string(),
                name: "proj1".to_string(),
                pinned: false,
                session_ids: vec!["ad589cf8".to_string()],
                blocked_count: 0,
                running_count: 1,
            }],
            sessions: Vec::new(),
            subagents: Vec::new(),
            tabs: Vec::new(),
            layouts: vec![SessionLayout {
                session_id: "ad589cf8".to_string(),
                root: LayoutNode::Split {
                    dir: SplitDir::Horizontal,
                    ratio: 0.5,
                    first: Box::new(LayoutNode::Leaf {
                        pane: crate::ids::PaneId {
                            tab: TabId(0),
                            leaf: 0,
                        },
                    }),
                    second: Box::new(LayoutNode::Leaf {
                        pane: crate::ids::PaneId {
                            tab: TabId(0),
                            leaf: 1,
                        },
                    }),
                },
            }],
            health: Health {
                daemon: DaemonHealth::Down,
                rpc: RpcHealth::Disabled,
                warnings: Vec::new(),
            },
        };
        let json = serde_json::to_string(&snapshot).unwrap();
        let back: WorkspaceSnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(back.contract_version, crate::CONTRACT_VERSION);
        assert_eq!(back.projects[0].id.as_str(), "/home/u/proj1");
        assert_eq!(back.layouts[0].panes().len(), 2);
    }
}
