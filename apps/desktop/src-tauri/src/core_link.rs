//! **Единственное место в APP, где живут вызовы `vs-core`.**
//!
//! Задача T23 (`docs/09-engineering-plan.md` §4.9): «одна команда = один вызов
//! `AppCore`, без логики». Все команды [`crate::commands`] делегируют сюда, а
//! [`CoreLink`] повторяет методы контракта §4.8 один к одному.
//!
//! # Почему слой, а не прямая ссылка в состоянии Tauri
//!
//! `AppCore::start` — асинхронный и падающий (`Problem`), а `tauri::State`
//! создаётся синхронно до окна. Поэтому `AppCore` стартует в `setup` и живёт
//! внутри `Arc`; остальное — тонкие делегаты. Если старт не удался, команды
//! получают типизированный `Problem` с причиной, а не пустую доску: врать в UI
//! запрещено (правило §10.3, риск R-4).
//!
//! # Что здесь есть от APP, а не от CORE
//!
//! Только два места: паump канала терминала ([`CoreLink::terminal_stream`]) —
//! перекладывание `AppEvent::PaneData` в `InvokeResponseBody::Raw`, и
//! `subagent_interrupt`, который в v0.1 честно отвечает
//! `RpcExperimentalUnavailable` (T38/T46 — M2/M3).

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::AppConfig;
use crate::dto::{ExitDto, SnapshotDto};
use crate::stream::StreamFrame;
use tauri::ipc::{Channel, InvokeResponseBody};
use tokio::sync::broadcast::{error::RecvError, Receiver};
use vs_core::{AppCore, AppEvent, Capabilities, CoreConfig, OpenResult, RpcMode};
use vs_model::{
    OpenMode, PaneId, Problem, ProblemCode, SessionId, SplitDir, TabId, TabKind, WorkspaceSnapshot,
};

/// Шов APP → `AppCore`.
#[derive(Debug)]
pub struct CoreLink {
    config: AppConfig,
    state: Mutex<LinkState>,
}

#[derive(Debug, Default)]
struct LinkState {
    core: Option<Arc<AppCore>>,
    start_problem: Option<Problem>,
}

impl CoreLink {
    /// Создаёт шов с конфигурацией окружения. Сам `AppCore` ещё не стартует.
    #[must_use]
    pub fn new(config: AppConfig) -> Self {
        Self {
            config,
            state: Mutex::new(LinkState::default()),
        }
    }

    /// Конфигурация, из которой собирается `CoreConfig` (§4.8).
    #[must_use]
    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    /// Конфигурация ядра для `AppCore::start`.
    #[must_use]
    pub fn core_config(&self) -> CoreConfig {
        core_config_for(&self.config)
    }

    /// Стартует `AppCore` (единственный вызов `AppCore::start` в крейте).
    ///
    /// Ошибка не роняет приложение: доска без демона — штатное состояние
    /// (инвариант 4 §4.8), а причина уходит в `Health::warnings` и в `Problem`
    /// каждой команде, пока ядро не поднялось.
    pub async fn start(&self) -> Result<(), Problem> {
        match AppCore::start(self.core_config()).await {
            Ok(core) => {
                self.with_state(|state| {
                    state.core = Some(Arc::new(core));
                    state.start_problem = None;
                });
                Ok(())
            }
            Err(problem) => {
                self.with_state(|state| state.start_problem = Some(problem.clone()));
                Err(problem)
            }
        }
    }

    /// Подключено ли ядро (мост событий и `setup` спрашивают это).
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.with_state(|state| state.core.is_some())
    }

    /// Причина, по которой ядро не поднялось (для `Health::warnings`).
    #[must_use]
    pub fn start_problem(&self) -> Option<Problem> {
        self.with_state(|state| state.start_problem.clone())
    }

    /// Подписка на события ядра (нужна мосту и каналу терминала).
    pub fn events(&self) -> Result<Receiver<AppEvent>, Problem> {
        Ok(self.core()?.events())
    }

    /// Полный снимок доски (§4.8 `AppCore::snapshot`).
    pub async fn snapshot(&self) -> Result<WorkspaceSnapshot, Problem> {
        Ok(self.core()?.snapshot().await)
    }

    /// Доступность операций (§4.8 `AppCore::capabilities`).
    ///
    /// Единственная команда, которая **не** падает без ядра (шаг 6 плана MVP
    /// §6): если `AppCore` не поднялся (типичный случай — нет `~/.vibe` →
    /// `StoreUnavailable`), UI должен показать баннер «Нет ~/.vibe», а для
    /// этого ему нужны факты окружения. Поэтому без ядра возвращается
    /// деградированный `Capabilities`: все `can_*` — `false`, `reason` —
    /// причина неудачного старта, а `vibe_home_exists`/`vibe_bin` — из путей
    /// конфига через [`Capabilities::environment_facts`] (бинарь не
    /// запускается, проверяется только существование пути).
    pub async fn capabilities(&self) -> Result<Capabilities, Problem> {
        let core = self.with_state(|state| state.core.clone());
        match core {
            Some(core) => Ok(core.capabilities()),
            None => {
                let (vibe_home_exists, vibe_bin) =
                    Capabilities::environment_facts(&self.config.vibe_home, &self.config.vibe_bin);
                Ok(Capabilities {
                    can_open_session: false,
                    can_split: false,
                    can_interrupt_subagent: false,
                    can_use_rpc: false,
                    reason: self.start_problem(),
                    vibe_home_exists,
                    vibe_bin,
                })
            }
        }
    }

    /// Открывает сессию в панели (§4.8 `AppCore::open_session`).
    pub async fn open_session(&self, mode: OpenMode) -> Result<OpenResult, Problem> {
        self.core()?.open_session(mode).await
    }

    /// Закрывает панель (§4.8 `AppCore::close_pane`).
    pub async fn close_pane(&self, pane: PaneId) -> Result<(), Problem> {
        self.core()?.close_pane(pane).await
    }

    /// Пишет ввод в PTY (§4.8 `AppCore::pane_write`).
    pub async fn pane_write(&self, pane: PaneId, bytes: &[u8]) -> Result<(), Problem> {
        self.core()?.pane_write(pane, bytes).await
    }

    /// Меняет размер панели (§4.8 `AppCore::pane_resize`).
    pub async fn pane_resize(&self, pane: PaneId, rows: u16, cols: u16) -> Result<(), Problem> {
        self.core()?.pane_resize(pane, rows, cols).await
    }

    /// Возвращает кредит за прочитанные байты (§4.8 `AppCore::pane_ack`).
    pub async fn pane_ack(&self, pane: PaneId, bytes: u32) -> Result<(), Problem> {
        self.core()?.pane_ack(pane, bytes).await
    }

    /// Снапшот экрана для восстановления (§4.8 `AppCore::pane_snapshot`).
    pub async fn pane_snapshot(&self, pane: PaneId) -> Result<SnapshotDto, Problem> {
        let snapshot = self.core()?.pane_snapshot(pane).await?;
        Ok(SnapshotDto::from_snapshot(&snapshot))
    }

    /// Делит панель (§4.8 `AppCore::split_pane`): новая панель — та же сессия (И1).
    pub async fn split_pane(
        &self,
        at: PaneId,
        dir: SplitDir,
        ratio: f32,
    ) -> Result<PaneId, Problem> {
        self.core()?.split_pane(at, dir, ratio).await
    }

    /// Меняет `ratio` сплита (§4.8 `AppCore::set_ratio`).
    pub async fn set_ratio(&self, at: PaneId, ratio: f32) -> Result<(), Problem> {
        self.core()?.set_ratio(at, ratio).await
    }

    /// Добавляет вкладку (§4.8 `AppCore::tab_add`).
    pub async fn tab_add(&self, session_id: &SessionId, kind: TabKind) -> Result<TabId, Problem> {
        self.core()?.tab_add(session_id, kind).await
    }

    /// Закрывает вкладку (§4.8 `AppCore::tab_close`).
    pub async fn tab_close(&self, tab: TabId) -> Result<(), Problem> {
        self.core()?.tab_close(tab).await
    }

    /// Ставит/снимает пин (§4.8 `AppCore::set_pin`).
    pub async fn set_pin(&self, session_id: &SessionId, pinned: bool) -> Result<(), Problem> {
        self.core()?.set_pin(session_id, pinned).await
    }

    /// Задаёт алиас (§4.8 `AppCore::set_alias`).
    pub async fn set_alias(
        &self,
        session_id: &SessionId,
        alias: Option<String>,
    ) -> Result<(), Problem> {
        self.core()?.set_alias(session_id, alias).await
    }

    /// Прерывает вложение.
    ///
    /// `AppCore::subagent_interrupt` появится в M2 (T38, `crates/vs-core/src/subagents.rs`),
    /// а сам вызов требует `RpcHealth::Ready` (SP-1/SP-5, R-4). До этого — честный
    /// `RpcExperimentalUnavailable`, и `capabilities().can_interrupt_subagent == false`
    /// гарантирует, что UI кнопку не покажет (план §2.2, R-4).
    pub async fn subagent_interrupt(&self, child: &SessionId) -> Result<(), Problem> {
        // Ядро обязано быть живым: иначе ответ был бы про RPC, а не про демон.
        let _ = self.core()?;
        Err(Problem {
            code: ProblemCode::RpcExperimentalUnavailable,
            message: format!(
                "interrupt вложения {child} недоступен: RPC-плоскость выключена, \
                 `session/subagents/interrupt` включается вместе с T46 (M3, SP-5)"
            ),
            retryable: false,
            detail: Some("capabilities.can_interrupt_subagent = false".to_string()),
        })
    }

    /// Канал терминала (§4.9 `terminal_stream`).
    ///
    /// Подписывается на события ядра и перекладывает `PaneData` этой панели в
    /// `InvokeResponseBody::Raw` — xterm получает `ArrayBuffer` без base64.
    /// Кадры `exit`/`paused`/`problem` идут JSON-ом с полем `kind`
    /// (см. [`crate::stream`]). Цикл завершается, когда закрылся канал (окно/
    /// вкладка) или процесс панели: панель при этом **жива** (DoD-5).
    pub async fn terminal_stream(
        &self,
        pane: PaneId,
        channel: Channel<InvokeResponseBody>,
    ) -> Result<(), Problem> {
        let mut events = self.events()?;
        loop {
            match events.recv().await {
                Ok(event) => {
                    if let Some(frame) = frame_for_event(&event, pane) {
                        let stop = matches!(frame, StreamFrame::Exit(_) | StreamFrame::Problem(_));
                        send_frame(&channel, frame)?;
                        if stop {
                            return Ok(());
                        }
                    }
                }
                Err(RecvError::Lagged(skipped)) => {
                    // Байты потеряны: честный контрольный кадр вместо тишины (R-8).
                    send_frame(
                        &channel,
                        StreamFrame::Problem(Problem {
                            code: ProblemCode::DaemonProtocol,
                            message: format!(
                                "канал терминала отстал на {skipped} событий: часть вывода потеряна"
                            ),
                            retryable: true,
                            detail: Some("broadcast lag (R-8)".to_string()),
                        }),
                    )?;
                }
                Err(RecvError::Closed) => return Ok(()),
            }
        }
    }

    fn core(&self) -> Result<Arc<AppCore>, Problem> {
        let state_locked = self.with_state(|state| state.core.clone());
        match state_locked {
            Some(core) => Ok(core),
            None => {
                let mut problem = Problem {
                    code: ProblemCode::Internal,
                    message: "vs-core: AppCore не запущен".to_string(),
                    retryable: true,
                    detail: None,
                };
                if let Some(start) = self.start_problem() {
                    problem.detail = Some(start.to_string());
                }
                Err(problem)
            }
        }
    }

    fn with_state<T>(&self, f: impl FnOnce(&mut LinkState) -> T) -> T {
        // Отравленный мьютекс не должен превращаться в панику: состояние —
        // это лишь слот с `Arc`, и его содержимое после паники остаётся валидным.
        let mut guard = match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        f(&mut guard)
    }
}

/// Кадр канала для события ядра: `None` — событие не про эту панель.
///
/// Вынесено из [`CoreLink::terminal_stream`], чтобы правило «что уходит в
/// xterm» проверялось тестом без окна и без PTY.
#[must_use]
pub fn frame_for_event(event: &AppEvent, pane: PaneId) -> Option<StreamFrame> {
    match event {
        AppEvent::PaneData {
            pane: event_pane,
            bytes,
            ..
        } if *event_pane == pane => Some(StreamFrame::Data(bytes.clone())),
        AppEvent::PaneExit {
            pane: event_pane,
            exit,
        } if *event_pane == pane => Some(StreamFrame::Exit(ExitDto {
            code: exit.code,
            signal: exit.signal,
        })),
        _ => None,
    }
}

fn send_frame(channel: &Channel<InvokeResponseBody>, frame: StreamFrame) -> Result<(), Problem> {
    channel.send(frame.into_body()).map_err(|err| Problem {
        code: ProblemCode::Internal,
        message: "канал терминала закрыт".to_string(),
        retryable: true,
        detail: Some(err.to_string()),
    })
}

/// `SystemTime::now` в unix-миллисекундах — инъекция времени для `CoreConfig`.
#[must_use]
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Собирает [`CoreConfig`] (§4.8) из окружения APP.
///
/// Единственная точка, где решается режим RPC: `VIBE_SHELL_RPC=off` (или
/// отсутствие значения) → [`RpcMode::Disabled`], иначе — `Managed` с путём к
/// `vibe-app-server` (включается вместе с T44–T47, M3).
#[must_use]
pub fn core_config_for(config: &AppConfig) -> CoreConfig {
    CoreConfig {
        vibe_home: config.vibe_home.clone(),
        state_path: config.state_path.clone(),
        vibe_bin: config.vibe_bin.clone(),
        daemon_socket: config.daemon_socket.clone(),
        daemon_token: config.daemon_token.clone(),
        daemon_bin: config.daemon_bin.clone(),
        rpc: if config.rpc_enabled {
            RpcMode::Managed {
                bin: config.vibe_server_bin.clone(),
            }
        } else {
            RpcMode::Disabled
        },
        snapshot_budget_bytes: config.snapshot_budget_bytes,
        board_refresh_ms: config.board_refresh_ms,
        now_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use vs_model::{ObservedStatus, SessionStatus, StatusSource, TabId};
    use vs_pty::ExitInfo;

    fn link() -> CoreLink {
        let config = AppConfig::from_lookup(|_| None, Path::new("/home/u")).expect("config");
        CoreLink::new(config)
    }

    fn pane(tab: u32, leaf: u16) -> PaneId {
        PaneId {
            tab: TabId(tab),
            leaf,
        }
    }

    #[test]
    fn commands_report_missing_core_with_reason() {
        tauri::async_runtime::block_on(async {
            let link = link();
            assert!(!link.is_connected());
            let problem = link.snapshot().await.expect_err("без AppCore снимка нет");
            assert_eq!(problem.code, ProblemCode::Internal);
            assert!(problem.message.contains("AppCore"), "{}", problem.message);
            let problem = link
                .open_session(OpenMode::Resume {
                    session_id: "ad589cf8".to_string(),
                })
                .await
                .expect_err("без AppCore сессии не открываются");
            assert!(problem.retryable);
        });
    }

    #[test]
    fn core_config_maps_rpc_switch() {
        let link = link();
        let cfg = link.core_config();
        assert_eq!(cfg.rpc, RpcMode::Disabled);
        assert_eq!(
            cfg.snapshot_budget_bytes,
            AppConfig::DEFAULT_SNAPSHOT_BUDGET_BYTES
        );
        assert_eq!(cfg.vibe_home, std::path::PathBuf::from("/home/u/.vibe"));
        // `state_path` не внутри ~/.vibe (иначе CORE отвергнет, §10.4)
        assert!(!cfg.state_path.starts_with(&cfg.vibe_home));
    }

    #[test]
    fn pane_data_is_raw_and_only_for_its_pane() {
        let target = pane(7, 0);
        let data = AppEvent::PaneData {
            pane: target,
            seq: 3,
            bytes: b"\x1b[2Jhi\xff".to_vec(),
        };
        match frame_for_event(&data, target) {
            Some(StreamFrame::Data(bytes)) => assert_eq!(bytes, b"\x1b[2Jhi\xff"),
            other => panic!("ожидались байты, пришло {other:?}"),
        }
        assert!(
            frame_for_event(&data, pane(7, 1)).is_none(),
            "чужая панель не должна получать байты"
        );
    }

    #[test]
    fn pane_exit_is_a_control_frame() {
        let target = pane(2, 0);
        let event = AppEvent::PaneExit {
            pane: target,
            exit: ExitInfo {
                code: None,
                signal: Some(9),
            },
        };
        match frame_for_event(&event, target) {
            Some(StreamFrame::Exit(exit)) => {
                assert_eq!(exit.code, None);
                assert_eq!(exit.signal, Some(9));
            }
            other => panic!("ожидался кадр exit, пришло {other:?}"),
        }
    }

    #[test]
    fn board_events_do_not_enter_terminal_channel() {
        let event = AppEvent::Status {
            session_id: "s".to_string(),
            status: ObservedStatus {
                status: SessionStatus::Idle,
                source: StatusSource::Osc7501,
                at_ms: 0,
            },
        };
        assert!(frame_for_event(&event, pane(1, 0)).is_none());
    }

    #[test]
    fn interrupt_is_experimental_until_m3() {
        tauri::async_runtime::block_on(async {
            let link = link();
            let problem = link
                .subagent_interrupt(&"child-1".to_string())
                .await
                .expect_err("interrupt недоступен");
            // Ядра нет — сначала честная причина про AppCore, а не про RPC.
            assert_eq!(problem.code, ProblemCode::Internal);
        });
    }

    // ── Шаг 6 плана MVP §6: capabilities без ядра (баннеры пустых состояний) ──

    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Уникальный временный каталог: `std::env::temp_dir` + pid + счётчик
    /// (сторонних крейтов не подключаем — как `profiles.rs`).
    fn temp_root(label: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "vs-app-corelink-{}-{}-{n}",
            label,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("временный каталог");
        dir
    }

    /// Конфиг на временном «доме»: `VIBE_HOME`/`VIBE_SHELL_VIBE_BIN` заданы,
    /// остальное — дефолты `from_lookup`.
    fn config_for(home: &std::path::Path) -> AppConfig {
        let vibe_home = home.join(".vibe");
        let vibe_bin = home.join(".local").join("bin").join("vibe");
        AppConfig::from_lookup(
            |name| match name {
                "VIBE_HOME" => Some(vibe_home.to_string_lossy().into_owned()),
                "VIBE_SHELL_VIBE_BIN" => Some(vibe_bin.to_string_lossy().into_owned()),
                _ => None,
            },
            home,
        )
        .expect("config")
    }

    #[test]
    fn capabilities_without_core_report_environment_facts() {
        // Ядро не стартовало (его в тесте и не поднимают): capabilities —
        // единственная команда, которая обязана отвечать Ok, иначе UI не
        // сможет показать баннеры «Нет ~/.vibe» / «vibe не найден» (§6).
        tauri::async_runtime::block_on(async {
            let home = temp_root("caps-no-core");
            let link = CoreLink::new(config_for(&home));
            assert!(!link.is_connected());
            let caps = link.capabilities().await.expect("capabilities без ядра");
            assert!(!caps.can_open_session, "нечего открывать без демона");
            assert!(!caps.can_split);
            assert!(!caps.can_use_rpc);
            assert!(
                caps.reason.is_none(),
                "start ещё не пробовали — причины нет"
            );
            assert!(!caps.vibe_home_exists, "~/.vibe в пустом доме нет");
            assert_eq!(caps.vibe_bin, None, "бинаря vibe нет");
        });
    }

    #[test]
    fn capabilities_fallback_sees_real_environment() {
        // `~/.vibe` и бинарь существуют → факты окружения честные, даже когда
        // ядро не поднялось (например, демон недоступен, а стор жив).
        tauri::async_runtime::block_on(async {
            let home = temp_root("caps-env");
            std::fs::create_dir_all(home.join(".vibe").join("logs").join("session"))
                .expect("vibe home");
            let bin = home.join(".local").join("bin").join("vibe");
            std::fs::create_dir_all(bin.parent().expect("bin dir")).expect("bin dir");
            std::fs::write(&bin, b"#!/bin/sh\n").expect("бинарь");

            let link = CoreLink::new(config_for(&home));
            let caps = link.capabilities().await.expect("capabilities");
            assert!(caps.vibe_home_exists);
            assert_eq!(
                caps.vibe_bin,
                Some(bin.to_string_lossy().into_owned()),
                "путь к существующему бинарю отдаётся как есть"
            );
        });
    }

    #[test]
    fn capabilities_fallback_keeps_start_problem_reason() {
        // Нет `~/.vibe` → `AppCore::start` падает `StoreUnavailable`; после
        // этого capabilities всё ещё Ok, а `reason` несёт причину старта —
        // UI показывает «Нет ~/.vibe», а не безымянную деградацию.
        tauri::async_runtime::block_on(async {
            let home = temp_root("caps-start-fail");
            let link = CoreLink::new(config_for(&home));
            let problem = link.start().await.expect_err("без ~/.vibe старт падает");
            assert_eq!(problem.code, ProblemCode::StoreUnavailable);
            let caps = link
                .capabilities()
                .await
                .expect("capabilities после ошибки");
            assert!(!caps.vibe_home_exists);
            let reason = caps.reason.expect("причина неудачного старта");
            assert_eq!(reason.code, ProblemCode::StoreUnavailable);
            assert!(!caps.can_open_session);
        });
    }
}
