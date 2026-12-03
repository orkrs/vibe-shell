//! Мост событий APP → WEB (§4.9): `"vs://board"`, `"vs://status"`,
//! `"vs://health"`, `"vs://exit"`, `"vs://subagents"`, `"vs://problem"`.
//!
//! Данные терминала идут **не** здесь, а каналом [`crate::stream`]: события —
//! только для контроля (доска, статус, здоровье, выход панели, вложения).
//!
//! Шестое имя, `vs://problem`, добавлено осознанно: `AppEvent::Problem` есть в
//! контракте §4.8, а в §4.9 имени для него нет. Молча выбрасывать проблему
//! нельзя (UI обязан показать `Problem`), поэтому она уходит отдельным
//! событием — см. NEED-CHANGE в отчёте T23 (ARCH: дописать имя в §4.9).
//!
//! Имена событий ограничены Tauri 2: только `[A-Za-z0-9]`, `-`, `/`, `:`, `_`
//! (иначе `IllegalEventName`). Правило воспроизведено в [`is_valid_event_name`]
//! и зафиксировано тестом.

use std::sync::Arc;

use crate::core_link::CoreLink;
use crate::dto::ExitDto;
use crate::error::AppError;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tokio::sync::broadcast::error::RecvError;
use vs_core::AppEvent;
use vs_model::{
    DaemonHealth, Health, ObservedStatus, PaneId, Problem, ProblemCode, RpcHealth, SessionId,
    Subagent, WorkspaceSnapshot,
};

/// Доска: полный снимок (`WorkspaceSnapshot`) после пересборки.
pub const EVENT_BOARD: &str = "vs://board";
/// Статус одной сессии (`StatusEvent`).
pub const EVENT_STATUS: &str = "vs://status";
/// Здоровье (`Health`): демон, RPC, предупреждения.
pub const EVENT_HEALTH: &str = "vs://health";
/// Выход процесса панели (`ExitEvent`).
pub const EVENT_EXIT: &str = "vs://exit";
/// Вложения сессии (`SubagentsEvent`).
pub const EVENT_SUBAGENTS: &str = "vs://subagents";
/// Проблема для человека (`Problem`); шестое имя, см. документацию модуля.
pub const EVENT_PROBLEM: &str = "vs://problem";

/// Перечисление имён событий — единственный источник правды для WEB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventName {
    /// См. [`EVENT_BOARD`].
    Board,
    /// См. [`EVENT_STATUS`].
    Status,
    /// См. [`EVENT_HEALTH`].
    Health,
    /// См. [`EVENT_EXIT`].
    Exit,
    /// См. [`EVENT_SUBAGENTS`].
    Subagents,
    /// См. [`EVENT_PROBLEM`].
    Problem,
}

impl EventName {
    /// Все имена в том порядке, в котором их ждёт фронт.
    pub const ALL: [EventName; 6] = [
        EventName::Board,
        EventName::Status,
        EventName::Health,
        EventName::Exit,
        EventName::Subagents,
        EventName::Problem,
    ];

    /// Строковое имя для `listen(...)` на фронте.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            EventName::Board => EVENT_BOARD,
            EventName::Status => EVENT_STATUS,
            EventName::Health => EVENT_HEALTH,
            EventName::Exit => EVENT_EXIT,
            EventName::Subagents => EVENT_SUBAGENTS,
            EventName::Problem => EVENT_PROBLEM,
        }
    }
}

/// Правило Tauri 2 для имён событий (см. документацию модуля).
#[must_use]
pub fn is_valid_event_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '/' || c == ':' || c == '_')
}

/// Полезная нагрузка `vs://status`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StatusEvent {
    /// Чья это сессия.
    pub session_id: SessionId,
    /// Статус и его источник (`ObservedStatus::source` обязателен, §4.1).
    pub status: ObservedStatus,
}

/// Полезная нагрузка `vs://exit`.
///
/// Вложенность `{pane, exit:{code,signal}}` — форма, которую читает
/// `dispatchEvent` в `apps/desktop/web/src/ipc.ts` (WEB-TERM).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExitEvent {
    /// Панель, чей процесс завершился.
    pub pane: PaneId,
    /// Код/сигнал завершения.
    pub exit: ExitDto,
}

/// Полезная нагрузка `vs://subagents`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubagentsEvent {
    /// Сессия-родитель.
    pub session_id: SessionId,
    /// Вложения (глубина 1, И3).
    pub items: Vec<Subagent>,
}

/// Что именно уходит во фронт: тип полезной нагрузки по имени события.
///
/// `untagged` — на провод уходит **сама** нагрузка (`{"session_id":…,…}`), без
/// обёртки именем варианта: фронт не должен разбирать внутреннюю форму Rust.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum Outgoing {
    /// `vs://board`.
    Board(WorkspaceSnapshot),
    /// `vs://status`.
    Status(StatusEvent),
    /// `vs://health`.
    Health(Health),
    /// `vs://exit`.
    Exit(ExitEvent),
    /// `vs://subagents`.
    Subagents(SubagentsEvent),
    /// `vs://problem`.
    Problem(Problem),
}

/// Чистое отображение события ядра в событие фронта.
///
/// `None` — событие не идёт событиями (`PaneData` уходит каналом терминала).
/// Вынесено отдельно, чтобы правило «что видит WEB» проверялось тестом без окна.
#[must_use]
pub fn payload_of(event: &AppEvent) -> Option<(EventName, Outgoing)> {
    match event {
        AppEvent::Board(snapshot) => Some((EventName::Board, Outgoing::Board(snapshot.clone()))),
        AppEvent::Status { session_id, status } => Some((
            EventName::Status,
            Outgoing::Status(StatusEvent {
                session_id: session_id.clone(),
                status: status.clone(),
            }),
        )),
        AppEvent::PaneExit { pane, exit } => Some((
            EventName::Exit,
            Outgoing::Exit(ExitEvent {
                pane: *pane,
                exit: ExitDto {
                    code: exit.code,
                    signal: exit.signal,
                },
            }),
        )),
        AppEvent::Subagents { session_id, items } => Some((
            EventName::Subagents,
            Outgoing::Subagents(SubagentsEvent {
                session_id: session_id.clone(),
                items: items.clone(),
            }),
        )),
        AppEvent::Health(health) => Some((EventName::Health, Outgoing::Health(health.clone()))),
        AppEvent::Problem(problem) => {
            Some((EventName::Problem, Outgoing::Problem(problem.clone())))
        }
        AppEvent::PaneData { .. } => None,
    }
}

/// Здоровье на старте, пока `AppCore` не отдал своё.
///
/// Ничего не выдумывает: демон и RPC недоступны, причина — в `warnings`, чтобы
/// статусбар показал «управление недоступно» (§4.8 п.5, R-4).
#[must_use]
pub fn boot_health(reason: &str) -> Health {
    Health {
        daemon: DaemonHealth::Down,
        rpc: RpcHealth::Disabled,
        warnings: vec![reason.to_string()],
    }
}

/// Проблема «ядро не поднялось» — с ней APP стартует честно.
#[must_use]
pub fn core_not_connected(op: &str) -> Problem {
    Problem {
        code: ProblemCode::Internal,
        message: format!(
            "vs-app: {op} недоступен — AppCore (vs-core) не запущен; \
             причина в Health::warnings"
        ),
        retryable: true,
        detail: None,
    }
}

/// Отправляет событие во все окна.
pub fn emit<T: Serialize + Clone>(
    app: &AppHandle,
    name: EventName,
    payload: T,
) -> Result<(), AppError> {
    app.emit(name.as_str(), payload).map_err(AppError::Tauri)
}

/// Публикует событие ядра во фронт.
pub fn forward(app: &AppHandle, event: &AppEvent) -> Result<(), AppError> {
    match payload_of(event) {
        Some((name, Outgoing::Board(snapshot))) => emit(app, name, snapshot),
        Some((name, Outgoing::Status(status))) => emit(app, name, status),
        Some((name, Outgoing::Health(health))) => emit(app, name, health),
        Some((name, Outgoing::Exit(exit))) => emit(app, name, exit),
        Some((name, Outgoing::Subagents(subagents))) => emit(app, name, subagents),
        Some((name, Outgoing::Problem(problem))) => emit(app, name, problem),
        None => Ok(()),
    }
}

/// Поднимает фоновый мост `AppCore::events()` → события Tauri.
///
/// Возвращает ошибку, если ядро не запущено: подписываться не на что.
pub fn spawn_bridge(app: AppHandle, core: Arc<CoreLink>) -> Result<(), AppError> {
    let mut events = core.events().map_err(AppError::Problem)?;
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    if let Err(err) = forward(&app, &event) {
                        // Мост не должен падать из-за одного события: окно могло закрыться.
                        eprintln!("vs-app: событие не доставлено: {err}");
                    }
                }
                Err(RecvError::Lagged(skipped)) => {
                    if let Err(err) = emit(
                        &app,
                        EventName::Problem,
                        Problem {
                            code: ProblemCode::Internal,
                            message: format!("мост событий отстал на {skipped} событий"),
                            retryable: true,
                            detail: Some("broadcast lag".to_string()),
                        },
                    ) {
                        eprintln!("vs-app: проблема о lag не доставлена: {err}");
                        return;
                    }
                }
                Err(RecvError::Closed) => return,
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use vs_model::{BlockKind, SessionStatus, StatusSource, TabId};
    use vs_pty::ExitInfo;

    fn pane(tab: u32, leaf: u16) -> PaneId {
        PaneId {
            tab: TabId(tab),
            leaf,
        }
    }

    #[test]
    fn event_names_are_unique_and_valid() {
        let mut seen = BTreeSet::new();
        for name in EventName::ALL {
            let raw = name.as_str();
            assert!(is_valid_event_name(raw), "Tauri отвергнет {raw}");
            assert!(
                raw.starts_with("vs://"),
                "имя вне пространства vs://: {raw}"
            );
            assert!(seen.insert(raw), "дубль имени {raw}");
        }
        assert_eq!(seen.len(), 6);
    }

    #[test]
    fn event_name_rejects_forbidden_chars() {
        assert!(!is_valid_event_name(""));
        assert!(!is_valid_event_name("vs board"));
        assert!(!is_valid_event_name("vs://board\n"));
        // Правило Tauri 2 — `char::is_alphanumeric`, поэтому буквы вне ASCII
        // допустимы: это не наша политика, и ужесточать её нельзя.
        assert!(is_valid_event_name("vs://böard"));
    }

    #[test]
    fn pane_data_goes_to_channel_not_events() {
        let event = AppEvent::PaneData {
            pane: pane(1, 0),
            seq: 0,
            bytes: b"hi".to_vec(),
        };
        assert!(
            payload_of(&event).is_none(),
            "байты терминала не должны дублироваться событием"
        );
    }

    #[test]
    fn status_event_shape() {
        let event = AppEvent::Status {
            session_id: "ad589cf8".to_string(),
            status: ObservedStatus {
                status: SessionStatus::Blocked {
                    kind: BlockKind::Permission,
                },
                source: StatusSource::Osc7501,
                at_ms: 1,
            },
        };
        let (name, outgoing) = payload_of(&event).expect("событие статуса");
        assert_eq!(name, EventName::Status);
        let json = serde_json::to_value(&outgoing).expect("serialize");
        assert_eq!(json["session_id"], "ad589cf8");
        assert_eq!(json["status"]["source"], "Osc7501");
        assert!(json["status"]["status"]["Blocked"].is_object());
    }

    #[test]
    fn exit_event_nests_exit_fields() {
        let event = AppEvent::PaneExit {
            pane: pane(3, 1),
            exit: ExitInfo {
                code: Some(0),
                signal: None,
            },
        };
        let (name, outgoing) = payload_of(&event).expect("событие выхода");
        assert_eq!(name, EventName::Exit);
        let json = serde_json::to_value(&outgoing).expect("serialize");
        assert_eq!(json["pane"]["tab"], 3);
        assert_eq!(json["pane"]["leaf"], 1);
        assert_eq!(json["exit"]["code"], 0);
        assert_eq!(json["exit"]["signal"], serde_json::Value::Null);
    }

    #[test]
    fn subagents_and_problem_events() {
        let event = AppEvent::Subagents {
            session_id: "root-1".to_string(),
            items: Vec::new(),
        };
        let (name, outgoing) = payload_of(&event).expect("событие вложений");
        assert_eq!(name, EventName::Subagents);
        let json = serde_json::to_value(&outgoing).expect("serialize");
        assert_eq!(json["session_id"], "root-1");

        let problem = Problem {
            code: ProblemCode::DaemonDown,
            message: "демон не поднялся".to_string(),
            retryable: true,
            detail: None,
        };
        let (name, outgoing) = payload_of(&AppEvent::Problem(problem.clone())).expect("проблема");
        assert_eq!(name, EventName::Problem);
        let json = serde_json::to_value(&outgoing).expect("serialize");
        assert_eq!(json["code"], "DaemonDown");
        assert_eq!(json["message"], problem.message);
    }

    #[test]
    fn health_event_keeps_warnings() {
        let event = AppEvent::Health(boot_health("нет демона"));
        let (name, outgoing) = payload_of(&event).expect("здоровье");
        assert_eq!(name, EventName::Health);
        let json = serde_json::to_value(&outgoing).expect("serialize");
        assert_eq!(json["daemon"], "Down");
        assert_eq!(json["rpc"], "Disabled");
        assert_eq!(json["warnings"][0], "нет демона");
    }

    #[test]
    fn boot_health_demands_no_assumptions() {
        let health = boot_health("нет данных RPC");
        assert_eq!(health.warnings, vec!["нет данных RPC".to_string()]);
    }

    #[test]
    fn not_connected_problem_names_operation() {
        let problem = core_not_connected("open_session");
        assert_eq!(problem.code, ProblemCode::Internal);
        assert!(problem.message.contains("open_session"));
        assert!(problem.retryable);
    }
}
