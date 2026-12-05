//! # vs-core — единственное место склейки оболочки (контракт §4.8, задачи T21–T22, T28–T29)
//!
//! Крейт соединяет плоскости, но не подменяет их:
//!
//! * файлы читает только [`vs_store::VibeStore`] (CORE не парсит `~/.vibe` сам);
//! * кадры демона собирает только [`vs_ipc`] (CORE не знает про magic/opcodes);
//! * RPC вызывает только `vs-rpc` (в M0 — ни одного вызова, `Health::rpc = Disabled`);
//! * `state.json` — **единственная** запись, которую делает CORE, и она атомарная
//!   (`tmp → rename`, модуль [`state`]).
//!
//! # Инварианты CORE (plan §4.8)
//!
//! 1. Единственный владелец `state.json` (вкладки/раскладка/пины/алиасы/архив).
//! 2. `open_session` при `LeaseState::Alive` **чужого** pid отказывает
//!    `ProblemCode::LeaseConflict`; при своей живой панели — переиспользует её (R-2).
//! 3. `Session::status`: `PaneStatus` демона > файлового > `Unknown`, источник всегда виден
//!    (`StatusSource`).
//! 4. При `DaemonHealth::Down` доска работает из файлов, `open_session` отдаёт
//!    `DaemonDown { retryable: true }`.
//! 5. [`AppCore::capabilities`] — единственный источник правды о доступности кнопок (R-4).
//!
//! # Чего в крейте нет
//!
//! Ни одного `config/write` (R-6), ни одной записи в `~/.vibe` (правило §10.4, R-10):
//! `state_path` внутри `vibe_home` отвергается [`CoreError::StateInVibeHome`].
//! `ESC]7501;?` не отправляется никогда (ADR-0004) — ответ на него живёт в TERM.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod state;
mod tabs;
mod terminal;

#[cfg(test)]
mod testkit;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::sync::broadcast;

use vs_model::{
    DaemonHealth, Health, ObservedStatus, PaneId, Problem, ProblemCode, RpcHealth, Session,
    SessionId, SessionStatus, SplitDir, Subagent, TabId, TabKind, WorkspaceSnapshot,
    CONTRACT_VERSION,
};
use vs_store::{build_board, BoardParts, VibeStore};

pub use terminal::map_rpc_error;

/// Ёмкость широковещательного канала событий CORE (по числу кадров демона, как в IPC).
pub const EVENT_CHANNEL_CAPACITY: usize = 1024;

/// Размер PTY по умолчанию для новой панели (M0).
///
/// UI присылает настоящий размер через [`AppCore::pane_resize`] (`FitAddon`), а до первого
/// `fit` контракт §4.8 размера не содержит — поэтому 24×80, как у терминала по умолчанию.
pub const DEFAULT_PTY_SIZE: (u16, u16) = (24, 80);

/// Сколько предупреждений хранится в `Health::warnings` (статусбар не должен распухать).
const MAX_WARNINGS: usize = 16;

/// Предел ожидания ответа демона на запрос панели, секунды/миллисекунды.
const DAEMON_CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// Создание панели включает спавн процесса — ждём дольше.
const DAEMON_CREATE_TIMEOUT: Duration = Duration::from_secs(15);
/// Сколько ждём подъёма `vsd` при первом обращении.
const DAEMON_START_TIMEOUT: Duration = Duration::from_secs(5);

/// Конфигурация ядра. Собирается APP (`apps/desktop/src-tauri`) из окружения.
#[derive(Clone)]
pub struct CoreConfig {
    /// Каталог `~/.vibe` (только чтение, через [`vs_store::VibeStore`]).
    pub vibe_home: PathBuf,
    /// Файл UI-состояния `state.json`; **вне** `vibe_home` (инвариант И6).
    pub state_path: PathBuf,
    /// Бинарь `vibe` (`/home/<u>/.local/bin/vibe`).
    pub vibe_bin: PathBuf,
    /// Unix-сокет демона `vsd` (`$XDG_RUNTIME_DIR/vibe-shell/vsd.sock`).
    pub daemon_socket: PathBuf,
    /// Файл токена демона (0600).
    pub daemon_token: PathBuf,
    /// Бинарь `vsd`; `None` — демон не сконфигурирован → `DaemonHealth::Down`.
    pub daemon_bin: Option<PathBuf>,
    /// Режим плоскости RPC (`VIBE_SHELL_RPC=off` → [`RpcMode::Disabled`]).
    pub rpc: RpcMode,
    /// Бюджет снапшота панели в байтах (по умолчанию 2 MiB, §4.6).
    pub snapshot_budget_bytes: usize,
    /// Период фонового обновления доски, мс; `0` — фонового потока нет.
    pub board_refresh_ms: u64,
    /// Инъекция времени (unix ms) — тесты не зависят от часов.
    pub now_ms: fn() -> i64,
}

impl std::fmt::Debug for CoreConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreConfig")
            .field("vibe_home", &self.vibe_home)
            .field("state_path", &self.state_path)
            .field("vibe_bin", &self.vibe_bin)
            .field("daemon_socket", &self.daemon_socket)
            .field("daemon_token", &self.daemon_token)
            .field("daemon_bin", &self.daemon_bin)
            .field("rpc", &self.rpc)
            .field("snapshot_budget_bytes", &self.snapshot_budget_bytes)
            .field("board_refresh_ms", &self.board_refresh_ms)
            .finish_non_exhaustive()
    }
}

/// Режим плоскости RPC. В M0 — [`RpcMode::Disabled`] (факт §2: без `session/resume`
/// управляющие методы отвечают `conflict`, а сосуществование с PTY закрыто SP-1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RpcMode {
    /// RPC не используется: ни одного вызова, `RpcHealth::Disabled`.
    Disabled,
    /// Управляемый запуск `vibe-app-server` (M3, T44–T47).
    Managed {
        /// Бинарь `vibe-app-server`.
        bin: PathBuf,
    },
}

/// Учесть `VIBE_SHELL_RPC=off` (план §4.8) в сконфигурированном режиме RPC.
///
/// Чистая функция (значение окружения передаётся снаружи): `"off"` в любом регистре
/// выключает плоскость RPC целиком — при [`RpcMode::Disabled`] не делается ни одного
/// вызова (инвариант §4.7 (5)). APP передаёт сюда `std::env::var("VIBE_SHELL_RPC")`.
pub fn rpc_mode_with_override(configured: RpcMode, env_value: Option<&str>) -> RpcMode {
    match env_value {
        Some(value) if value.trim().eq_ignore_ascii_case("off") => RpcMode::Disabled,
        _ => configured,
    }
}

/// Результат открытия сессии в панели.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct OpenResult {
    /// Панель, в которой живёт терминал.
    pub pane: PaneId,
    /// Сессия Vibe.
    ///
    /// Для [`vs_model::OpenMode::Resume`] — id, к которому привязан `--resume`.
    /// Для `New`/`Continue` id ещё неизвестен (каталог `unified/<id>` появится после старта
    /// TUI) и приходит пустой строкой: подставлять вымышленный id запрещено (DoD-2 требует
    /// совпадения с каталогом). Привязка панели к появившейся сессии — по лизу (T42/T52).
    pub session_id: SessionId,
}

/// Что оболочка умеет **сейчас**; UI строится из этого, а не из хардкода кнопок (R-4).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Capabilities {
    /// Можно ли открыть сессию в панели (нужен живой демон).
    pub can_open_session: bool,
    /// Можно ли делить панель (нужны вкладки/раскладка и живая панель).
    pub can_split: bool,
    /// Можно ли прервать субагента (только при `RpcHealth::Ready`, SP-5).
    pub can_interrupt_subagent: bool,
    /// Доступна ли плоскость RPC вообще.
    pub can_use_rpc: bool,
    /// Причина, по которой что-то недоступно (первая по важности).
    pub reason: Option<Problem>,
    /// Существует ли каталог `vibe_home` (`~/.vibe`): без него нет ни сессий,
    /// ни конфига — UI показывает баннер «Нет ~/.vibe» (шаг 6 плана MVP §6).
    pub vibe_home_exists: bool,
    /// Путь к найденному бинарю `vibe`; `None` — не найден по настроенному
    /// пути (`VIBE_SHELL_VIBE_BIN` или `~/.local/bin/vibe`) — UI показывает
    /// баннер «vibe не найден». Бинарь НЕ запускается: только существование
    /// пути (запуск чужих процессов из capabilities запрещён §4.9).
    pub vibe_bin: Option<String>,
}

impl Capabilities {
    /// Факты окружения для пустых состояний (шаг 6 плана MVP §6): существует
    /// ли `~/.vibe` и найден ли бинарь `vibe`. Чистая функция над путями из
    /// конфига; используется и живым ядром, и APP-фолбэком, когда ядро не
    /// поднялось (нет `~/.vibe` → `AppCore::start` падает `StoreUnavailable`).
    #[must_use]
    pub fn environment_facts(vibe_home: &Path, vibe_bin: &Path) -> (bool, Option<String>) {
        let bin = if vibe_bin.is_file() {
            Some(vibe_bin.to_string_lossy().into_owned())
        } else {
            None
        };
        (vibe_home.exists(), bin)
    }
}

/// Событие ядра для UI. Данные терминала идут отдельно — каналом (`AppEvent::PaneData`).
#[derive(Clone, Debug)]
pub enum AppEvent {
    /// Обновилась доска (полный снимок: дерево, счётчики, вкладки, здоровье).
    Board(WorkspaceSnapshot),
    /// Изменился наблюдаемый статус сессии (источник внутри).
    Status {
        /// Сессия.
        session_id: SessionId,
        /// Статус с источником и временем.
        status: ObservedStatus,
    },
    /// Порция вывода панели: APP пересылает как raw-байты в `xterm.write`.
    PaneData {
        /// Панель.
        pane: PaneId,
        /// Монотонный номер порции.
        seq: u32,
        /// Сырые байты терминала.
        bytes: Vec<u8>,
    },
    /// Процесс панели завершился.
    PaneExit {
        /// Панель.
        pane: PaneId,
        /// Код/сигнал завершения.
        exit: vs_pty::ExitInfo,
    },
    /// Обновились вложения сессии (M2; в M0 не приходит).
    Subagents {
        /// Сессия-родитель.
        session_id: SessionId,
        /// Вложения.
        items: Vec<Subagent>,
    },
    /// Изменилось здоровье оболочки.
    Health(Health),
    /// Проблема, которую надо показать человеку.
    Problem(Problem),
}

/// Ошибка внутри CORE. На границу UI выходит только [`Problem`] (правило §10.11).
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// Ошибка чтения `~/.vibe`.
    #[error("store: {0}")]
    Store(#[from] vs_store::StoreError),
    /// Ошибка протокола демона.
    #[error("ipc: {0}")]
    Ipc(#[from] vs_ipc::IpcError),
    /// Ошибка ввода-вывода вне файла состояния (потоки, спавн).
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// Не удалось прочитать/записать файл состояния.
    #[error("state {path}: {source}")]
    StateIo {
        /// Путь файла.
        path: PathBuf,
        /// Ошибка ввода-вывода.
        source: std::io::Error,
    },
    /// Файл состояния не разбирается.
    #[error("state {path}: {source}")]
    StateJson {
        /// Путь файла.
        path: PathBuf,
        /// Ошибка JSON.
        source: serde_json::Error,
    },
    /// Неизвестная схема `state.json`.
    #[error("unsupported state schema {found}")]
    UnsupportedStateSchema {
        /// Найденная версия.
        found: u32,
    },
    /// `state_path` указывает внутрь `~/.vibe` — писать туда запрещено (правило §10.4).
    #[error("state path {path} is inside the vibe home")]
    StateInVibeHome {
        /// Отвергнутый путь.
        path: PathBuf,
    },
    /// Операция не реализована в v0.1.
    #[error("unsupported in v0.1: {0}")]
    Unsupported(&'static str),
    /// Некорректный запрос (нарушен инвариант модели).
    #[error("invalid request: {0}")]
    Invalid(String),
    /// Запрошенного объекта нет.
    #[error("not found: {0}")]
    NotFound(String),
}

impl From<CoreError> for Problem {
    fn from(err: CoreError) -> Self {
        match err {
            CoreError::Store(e) => Problem {
                code: ProblemCode::StoreUnavailable,
                message: e.to_string(),
                retryable: false,
                detail: Some("store".to_string()),
            },
            CoreError::Ipc(e) => terminal::ipc_problem(e),
            CoreError::Io(source) => Problem {
                code: ProblemCode::Io,
                message: source.to_string(),
                retryable: true,
                detail: Some("io".to_string()),
            },
            CoreError::StateIo { path, source } => Problem {
                code: ProblemCode::Io,
                message: format!("{}: {source}", path.display()),
                retryable: false,
                detail: Some("state_io".to_string()),
            },
            CoreError::StateJson { path, source } => Problem {
                code: ProblemCode::Internal,
                message: format!("{}: {source}", path.display()),
                retryable: false,
                detail: Some("state_json".to_string()),
            },
            CoreError::UnsupportedStateSchema { found } => Problem {
                code: ProblemCode::Internal,
                message: format!("неизвестная схема state.json: {found}"),
                retryable: false,
                detail: Some("state_schema".to_string()),
            },
            CoreError::StateInVibeHome { path } => Problem {
                code: ProblemCode::Internal,
                message: format!(
                    "путь состояния {} внутри ~/.vibe: запись туда запрещена",
                    path.display()
                ),
                retryable: false,
                detail: Some("state_in_vibe_home".to_string()),
            },
            CoreError::Unsupported(what) => Problem {
                code: ProblemCode::Internal,
                message: format!("не реализовано в v0.1: {what}"),
                retryable: false,
                detail: Some("unsupported".to_string()),
            },
            CoreError::Invalid(what) => Problem {
                code: ProblemCode::Internal,
                message: what,
                retryable: false,
                detail: Some("invalid".to_string()),
            },
            CoreError::NotFound(what) => Problem {
                code: ProblemCode::NotFound,
                message: what,
                retryable: false,
                detail: None,
            },
        }
    }
}

/// Захват мьютекса без паники: отравленный мьютекс — это состояние после паники
/// чужого потока, а не повод уронить UI (правило §10: никаких `unwrap` на границе).
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Кэш доски и UI-состояние под одним мьютексом: снимок всегда согласован.
pub(crate) struct CoreState {
    /// Кэш `BoardParts` (последний `build_board` с наложенными статусами панелей).
    pub(crate) board: BoardParts,
    /// Здоровье демона.
    pub(crate) daemon: DaemonHealth,
    /// Здоровье RPC.
    pub(crate) rpc: RpcHealth,
    /// Предупреждения STORE (из `scan`/`build_board`).
    pub(crate) store_warnings: Vec<String>,
    /// Предупреждения рантайма (демон, состояние).
    pub(crate) runtime_warnings: Vec<String>,
    /// Наши панели: `session_id → pane` (для переиспользования, инвариант 2).
    pub(crate) panes: BTreeMap<SessionId, PaneId>,
    /// Живой статус панели (приоритет над файловым, инвариант 3).
    pub(crate) panel_status: BTreeMap<SessionId, ObservedStatus>,
    /// UI-мета из `state.json` (T28).
    pub(crate) ui: state::UiState,
    /// Когда доска читалась последний раз.
    pub(crate) scanned_at_ms: i64,
}

impl CoreState {
    fn health(&self) -> Health {
        let mut warnings = self.store_warnings.clone();
        warnings.extend(self.runtime_warnings.iter().cloned());
        warnings.truncate(MAX_WARNINGS);
        Health {
            daemon: self.daemon.clone(),
            rpc: self.rpc.clone(),
            warnings,
        }
    }
}

/// Внутреннее состояние ядра; `Arc`, потому что его видят фоновые потоки.
pub(crate) struct Inner {
    pub(crate) cfg: CoreConfig,
    pub(crate) store: VibeStore,
    pub(crate) events: broadcast::Sender<AppEvent>,
    pub(crate) transport: Mutex<Box<dyn terminal::PaneTransport>>,
    pub(crate) core: Mutex<CoreState>,
}

impl std::fmt::Debug for Inner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inner").field("cfg", &self.cfg).finish()
    }
}

impl Inner {
    /// Текущее время по инъекции (`CoreConfig::now_ms`).
    pub(crate) fn now(&self) -> i64 {
        (self.cfg.now_ms)()
    }

    /// Отправить событие подписчикам; отсутствие подписчиков — не ошибка.
    pub(crate) fn emit(&self, event: AppEvent) {
        let _ = self.events.send(event);
    }

    /// Добавить предупреждение рантайма (список ограничен [`MAX_WARNINGS`]).
    pub(crate) fn push_warning(&self, warning: String) {
        let mut core = lock(&self.core);
        if core.runtime_warnings.len() >= MAX_WARNINGS {
            core.runtime_warnings.remove(0);
        }
        core.runtime_warnings.push(warning);
    }

    /// Перечитать доску из файлов и обновить кэш (T21).
    pub(crate) fn refresh(&self) -> Result<(), Problem> {
        let raw = self.store.scan().map_err(CoreError::from)?;
        let now = self.now();
        let mut parts = build_board(&raw, now);
        {
            let mut core = lock(&self.core);
            overlay_panel_status(&mut parts, &core.panel_status);
            recount_projects(&mut parts);
            core.store_warnings = parts.warnings.clone();
            core.store_warnings.truncate(MAX_WARNINGS);
            core.board = parts;
            core.scanned_at_ms = now;
        }
        self.emit(AppEvent::Board(self.snapshot()));
        Ok(())
    }

    /// Снимок из кэша. Никогда не падает: доска к этому моменту уже прочитана.
    pub(crate) fn snapshot(&self) -> WorkspaceSnapshot {
        let core = lock(&self.core);
        let projects = core.board.projects.clone();
        let mut sessions = core.board.sessions.clone();
        apply_ui_overlay(&core.ui, &mut sessions);
        WorkspaceSnapshot {
            contract_version: CONTRACT_VERSION,
            generated_at_ms: self.now(),
            projects,
            sessions,
            subagents: core.board.subagents.clone(),
            tabs: core.ui.tabs.clone(),
            layouts: core.ui.layouts.clone(),
            health: core.health(),
        }
    }

    /// Сохранить UI-состояние (единственная запись CORE, атомарная).
    pub(crate) fn save_ui(&self) -> Result<(), Problem> {
        let ui = lock(&self.core).ui.clone();
        ui.save(&self.cfg.state_path, &self.cfg.vibe_home)
            .map_err(Problem::from)
    }

    /// Обновить `DaemonHealth` и карту наших панелей по реестру демона (R-9).
    ///
    /// `ListPanes` — единственный источник правды о том, какие панели живы: после
    /// перезапуска UI (или падения демона) карта `session_id → pane` восстанавливается
    /// из него, поэтому «своя» панель не теряется и не дублируется (R-2).
    pub(crate) fn refresh_daemon_health(&self) {
        let probed = {
            let mut transport = lock(&self.transport);
            match transport.ensure() {
                Ok(health) => match transport.list_panes() {
                    // S7 (docs/13 §2.3): ошибка демона — не «0 панелей», а явная проблема.
                    Ok(panes) => Ok((health, panes)),
                    Err(problem) => Err(problem),
                },
                Err(problem) => Err(problem),
            }
        };
        let mut core = lock(&self.core);
        match probed {
            Ok((health, panes)) => {
                core.daemon = health;
                core.panes = panes
                    .into_iter()
                    .map(|info| (info.session_id, info.pane))
                    .collect();
            }
            Err(problem) => {
                core.daemon = DaemonHealth::Down;
                drop(core);
                self.push_warning(format!("демон: {}", problem.message));
            }
        }
    }

    /// Обработка события демона (мост `Event` → [`AppEvent`], T21/T22).
    pub(crate) fn handle_daemon_event(&self, event: vs_ipc::Event) {
        match event {
            vs_ipc::Event::PaneData { pane, seq, bytes } => {
                self.emit(AppEvent::PaneData { pane, seq, bytes });
            }
            vs_ipc::Event::PaneStatus {
                session_id, status, ..
            } => {
                {
                    let mut core = lock(&self.core);
                    core.panel_status.insert(session_id.clone(), status.clone());
                    if let Some(session) = core
                        .board
                        .sessions
                        .iter_mut()
                        .find(|session| session.id == session_id)
                    {
                        session.status = status.clone();
                    }
                    recount_projects(&mut core.board);
                }
                self.emit(AppEvent::Status {
                    session_id: session_id.clone(),
                    status,
                });
                self.emit(AppEvent::Board(self.snapshot()));
            }
            vs_ipc::Event::PaneExited { pane, exit } => {
                {
                    let mut core = lock(&self.core);
                    let session_id = core
                        .panes
                        .iter()
                        .find(|(_, mapped)| **mapped == pane)
                        .map(|(session_id, _)| session_id.clone());
                    if let Some(session_id) = session_id {
                        core.panes.remove(&session_id);
                        let status = ObservedStatus {
                            status: SessionStatus::Exited {
                                code: exit.code,
                                signal: exit.signal,
                            },
                            source: vs_model::StatusSource::PaneExit,
                            at_ms: self.now(),
                        };
                        core.panel_status.insert(session_id.clone(), status.clone());
                        if let Some(session) = core
                            .board
                            .sessions
                            .iter_mut()
                            .find(|session| session.id == session_id)
                        {
                            session.status = status;
                        }
                        recount_projects(&mut core.board);
                    }
                }
                self.emit(AppEvent::PaneExit { pane, exit });
            }
            vs_ipc::Event::Paused {
                pane,
                dropped_bytes,
            } => {
                self.push_warning(format!(
                    "поток панели {pane} урезан по кредитам: отброшено {dropped_bytes} Б (R-8)"
                ));
            }
            vs_ipc::Event::Problem(problem) => self.emit(AppEvent::Problem(problem)),
        }
    }
}

/// Ядро оболочки: единственная точка входа для команд APP (§4.9).
pub struct AppCore {
    inner: Arc<Inner>,
    refresher: Mutex<Option<JoinHandle<()>>>,
    stop: Arc<AtomicBool>,
}

impl std::fmt::Debug for AppCore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppCore")
            .field("cfg", &self.inner.cfg)
            .finish_non_exhaustive()
    }
}

impl AppCore {
    /// S2 (docs/13 §2.3): блокирующее тело выполняется на пуле `spawn_blocking`,
    /// а не на рабочем потоке tokio — скан `~/.vibe`, fsync `state.json` и синхронные
    /// вызовы демона с таймаутами (до 15 с) не должны занимать воркеры рантайма.
    pub(crate) async fn offload<T, F>(&self, f: F) -> Result<T, Problem>
    where
        T: Send + 'static,
        F: FnOnce(Arc<Inner>) -> Result<T, Problem> + Send + 'static,
    {
        let inner = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || f(inner))
            .await
            .map_err(|err| Problem {
                code: ProblemCode::Internal,
                message: format!("spawn_blocking join: {err}"),
                retryable: true,
                detail: None,
            })?
    }

    /// Собрать ядро на реальном транспорте демона (T21).
    ///
    /// Демон поднимается лениво: если `daemon_bin == None` или `vsd` не отвечает,
    /// ядро всё равно стартует с `DaemonHealth::Down` и работающей файловой доской
    /// (инвариант 4). Ошибка возможна только при недоступном `~/.vibe`.
    pub async fn start(mut cfg: CoreConfig) -> Result<Self, Problem> {
        // `VIBE_SHELL_RPC=off` сильнее конфигурации: в M0 это состояние по умолчанию.
        cfg.rpc = rpc_mode_with_override(cfg.rpc, std::env::var("VIBE_SHELL_RPC").ok().as_deref());
        let transport = terminal::DaemonTransport::from_config(&cfg);
        Self::start_with(cfg, Box::new(transport)).await
    }

    /// Старт с подставным транспортом: точка инъекции для тестов и для APP в M0.
    pub(crate) async fn start_with(
        cfg: CoreConfig,
        transport: Box<dyn terminal::PaneTransport>,
    ) -> Result<Self, Problem> {
        let store = VibeStore::open(&cfg.vibe_home).map_err(CoreError::from)?;

        let mut runtime_warnings = Vec::new();
        let ui = match state::UiState::load(&cfg.state_path) {
            Ok(ui) => ui,
            Err(err) => {
                runtime_warnings.push(format!("state.json: {err}"));
                state::UiState::default()
            }
        };
        let rpc = match &cfg.rpc {
            RpcMode::Disabled => RpcHealth::Disabled,
            RpcMode::Managed { .. } => RpcHealth::Connecting,
        };
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let inner = Arc::new(Inner {
            core: Mutex::new(CoreState {
                board: BoardParts::default(),
                daemon: DaemonHealth::Down,
                rpc,
                store_warnings: Vec::new(),
                runtime_warnings,
                panes: BTreeMap::new(),
                panel_status: BTreeMap::new(),
                ui,
                scanned_at_ms: 0,
            }),
            cfg,
            store,
            events,
            transport: Mutex::new(transport),
        });

        // Доска из файлов: снимок обязан быть доступен до любого обращения к демону.
        inner.refresh()?;

        // Демон: подъём ленивый, ошибка не мешает доске (инвариант 4).
        let daemon = {
            let mut transport = lock(&inner.transport);
            transport.ensure()
        };
        match daemon {
            Ok(health) => {
                let panes = {
                    let mut transport = lock(&inner.transport);
                    // S7: при ошибке — предупреждение, а не молчаливый пустой список.
                    match transport.list_panes() {
                        Ok(panes) => panes,
                        Err(problem) => {
                            inner.push_warning(format!("демон list_panes: {}", problem.message));
                            Vec::new()
                        }
                    }
                };
                let mut core = lock(&inner.core);
                core.daemon = health;
                for info in panes {
                    core.panes.insert(info.session_id, info.pane);
                }
            }
            Err(problem) => {
                inner.push_warning(format!("демон: {}", problem.message));
            }
        }

        // Мост событий демона → события UI.
        {
            let mut rx = lock(&inner.transport).events();
            let bridge = Arc::clone(&inner);
            std::thread::Builder::new()
                .name("vs-core-events".to_string())
                .spawn(move || loop {
                    match rx.blocking_recv() {
                        Ok(event) => bridge.handle_daemon_event(event),
                        Err(broadcast::error::RecvError::Lagged(skipped)) => bridge
                            .push_warning(format!("события демона отстают на {skipped} кадров")),
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                })
                .map_err(|source| Problem::from(CoreError::from(source)))?;
        }

        let stop = Arc::new(AtomicBool::new(false));
        let refresher = spawn_refresher(&inner, &stop);
        Ok(Self {
            inner,
            refresher: Mutex::new(refresher),
            stop,
        })
    }

    /// Текущий снимок доски (T21). Читается из кэша, файлы не перечитываются.
    pub async fn snapshot(&self) -> WorkspaceSnapshot {
        self.inner.snapshot()
    }

    /// Подписка на события ядра.
    pub fn events(&self) -> broadcast::Receiver<AppEvent> {
        self.inner.events.subscribe()
    }

    /// Перечитать доску из `~/.vibe` явно (`Mod+R`, восстановление после ошибки).
    pub async fn refresh_board(&self) -> Result<(), Problem> {
        self.offload(|inner| inner.refresh()).await
    }

    /// Что доступно в UI сейчас (R-4).
    pub fn capabilities(&self) -> Capabilities {
        let core = lock(&self.inner.core);
        let daemon_ready = matches!(core.daemon, DaemonHealth::Ready { .. });
        let rpc_ready = matches!(core.rpc, RpcHealth::Ready { .. });
        let mut reason = None;
        if !daemon_ready {
            reason = Some(Problem {
                code: ProblemCode::DaemonDown,
                message: "демон панелей не запущен: терминал открыть нельзя".to_string(),
                retryable: true,
                detail: Some("daemon".to_string()),
            });
        } else if !rpc_ready {
            reason = Some(Problem {
                code: ProblemCode::RpcUnavailable,
                message: "плоскость RPC недоступна: вложения и interrupt без данных".to_string(),
                retryable: false,
                detail: Some("rpc".to_string()),
            });
        }
        let (vibe_home_exists, vibe_bin) =
            Capabilities::environment_facts(&self.inner.cfg.vibe_home, &self.inner.cfg.vibe_bin);
        Capabilities {
            can_open_session: daemon_ready,
            can_split: daemon_ready,
            can_interrupt_subagent: rpc_ready,
            can_use_rpc: !matches!(self.inner.cfg.rpc, RpcMode::Disabled) && rpc_ready,
            reason,
            vibe_home_exists,
            vibe_bin,
        }
    }

    /// Зафиксировать пин сессии (`pin` в v0.1 — локальный, факт §5.5/план §2.2).
    pub async fn set_pin(&self, session_id: &SessionId, pinned: bool) -> Result<(), Problem> {
        let session_id = session_id.clone();
        self.offload(move |inner| {
            lock(&inner.core).ui.set_pinned(&session_id, pinned);
            inner.save_ui()?;
            inner.emit(AppEvent::Board(inner.snapshot()));
            Ok(())
        })
        .await
    }

    /// Задать алиас сессии (`None` — снять). Хранится только в `state.json`.
    pub async fn set_alias(
        &self,
        session_id: &SessionId,
        alias: Option<String>,
    ) -> Result<(), Problem> {
        let session_id = session_id.clone();
        self.offload(move |inner| {
            lock(&inner.core).ui.set_alias(&session_id, alias);
            inner.save_ui()?;
            inner.emit(AppEvent::Board(inner.snapshot()));
            Ok(())
        })
        .await
    }

    /// Пометить сессию архивной локально (файлы Vibe не трогаются).
    pub async fn set_archived(
        &self,
        session_id: &SessionId,
        archived: bool,
    ) -> Result<(), Problem> {
        let session_id = session_id.clone();
        self.offload(move |inner| {
            lock(&inner.core).ui.set_archived(&session_id, archived);
            inner.save_ui()?;
            inner.emit(AppEvent::Board(inner.snapshot()));
            Ok(())
        })
        .await
    }

    /// Добавить вкладку сессии (T29).
    pub async fn tab_add(&self, session_id: &SessionId, kind: TabKind) -> Result<TabId, Problem> {
        let session_id = session_id.clone();
        self.offload(move |inner| {
            let has_children = {
                let core = lock(&inner.core);
                session_has_children(&core, &session_id)
            };
            let id = {
                let mut core = lock(&inner.core);
                tabs::add(&mut core.ui, &session_id, kind, has_children).map_err(Problem::from)?
            };
            inner.save_ui()?;
            inner.emit(AppEvent::Board(inner.snapshot()));
            Ok(id)
        })
        .await
    }

    /// Закрыть вкладку (T29). Последнюю вкладку сессии закрыть нельзя.
    pub async fn tab_close(&self, tab: TabId) -> Result<(), Problem> {
        self.offload(move |inner| {
            {
                let mut core = lock(&inner.core);
                tabs::close(&mut core.ui, tab).map_err(Problem::from)?;
            }
            inner.save_ui()?;
            inner.emit(AppEvent::Board(inner.snapshot()));
            Ok(())
        })
        .await
    }

    /// Разделить панель: новая панель — представление **той же** сессии (И1, T30).
    pub async fn split_pane(
        &self,
        at: PaneId,
        dir: SplitDir,
        ratio: f32,
    ) -> Result<PaneId, Problem> {
        self.offload(move |inner| {
            let new_pane = {
                let mut core = lock(&inner.core);
                tabs::split(&mut core.ui, at, dir, ratio).map_err(Problem::from)?
            };
            inner.save_ui()?;
            inner.emit(AppEvent::Board(inner.snapshot()));
            Ok(new_pane)
        })
        .await
    }

    /// Изменить `ratio` ближайшего сплита (И5, T30).
    pub async fn set_ratio(&self, at: PaneId, ratio: f32) -> Result<(), Problem> {
        self.offload(move |inner| {
            {
                let mut core = lock(&inner.core);
                tabs::set_ratio(&mut core.ui, at, ratio).map_err(Problem::from)?;
            }
            inner.save_ui()?;
            inner.emit(AppEvent::Board(inner.snapshot()));
            Ok(())
        })
        .await
    }

    /// Остановить ядро: фоновое обновление доски останавливается, соединение с демоном
    /// закрывается (поток-мост событий завершается сам, когда закрывается канал транспорта).
    ///
    /// Демон и его панели **не** гасятся (DoD-5): панель живёт вне UI-процесса,
    /// поэтому следующий запуск UI находит её через `ListPanes`.
    pub async fn shutdown(self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = lock(&self.refresher).take() {
            let _ = handle.join();
        }
        let transport = {
            let mut guard = lock(&self.inner.transport);
            std::mem::replace(&mut *guard, Box::new(terminal::NullTransport::default()))
        };
        drop(transport);
    }
}

/// Фоновое обновление доски: один поток на ядро, шаг — `board_refresh_ms`.
fn spawn_refresher(inner: &Arc<Inner>, stop: &Arc<AtomicBool>) -> Option<JoinHandle<()>> {
    let period = inner.cfg.board_refresh_ms;
    if period == 0 {
        return None;
    }
    let inner = Arc::clone(inner);
    let stop = Arc::clone(stop);
    let warn_target = Arc::clone(&inner);
    let handle = std::thread::Builder::new()
        .name("vs-core-refresh".to_string())
        .spawn(move || {
            let period = Duration::from_millis(period);
            while !stop.load(Ordering::SeqCst) {
                // Спим короткими шагами, чтобы `shutdown` не ждал целый период.
                let mut slept = Duration::ZERO;
                while slept < period {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    let step = std::cmp::min(period - slept, Duration::from_millis(50));
                    std::thread::sleep(step);
                    slept += step;
                }
                if let Err(problem) = inner.refresh() {
                    inner.push_warning(format!("обновление доски: {}", problem.message));
                }
                inner.refresh_daemon_health();
            }
        });
    match handle {
        Ok(handle) => Some(handle),
        Err(source) => {
            warn_target.push_warning(format!("фоновое обновление доски не запущено: {source}"));
            None
        }
    }
}

/// Наложить живой статус панели на файловый (инвариант 3).
fn overlay_panel_status(
    board: &mut BoardParts,
    panel_status: &BTreeMap<SessionId, ObservedStatus>,
) {
    for session in &mut board.sessions {
        if let Some(status) = panel_status.get(&session.id) {
            session.status = status.clone();
        }
    }
}

/// Пересчитать счётчики проектов после изменения статусов.
fn recount_projects(board: &mut BoardParts) {
    let mut running: BTreeMap<&str, u32> = BTreeMap::new();
    let mut blocked: BTreeMap<&str, u32> = BTreeMap::new();
    for session in &board.sessions {
        let project = session.project_id.as_str();
        match &session.status.status {
            SessionStatus::Running { .. } => *running.entry(project).or_default() += 1,
            SessionStatus::Blocked { .. } => *blocked.entry(project).or_default() += 1,
            _ => {}
        }
    }
    for project in &mut board.projects {
        project.running_count = running.get(project.id.as_str()).copied().unwrap_or(0);
        project.blocked_count = blocked.get(project.id.as_str()).copied().unwrap_or(0);
    }
}

/// Наложить UI-мету (`state.json`) на карточки: пины, алиасы, архив (T28, И6).
///
/// Пины/архив в v0.1 — **локальные** флаги оболочки (план §2.2): файлы Vibe не трогаются,
/// а `vs-store` отдаёт `pinned: false` всегда, поэтому единственный источник — `state.json`.
fn apply_ui_overlay(ui: &state::UiState, sessions: &mut [Session]) {
    for session in sessions.iter_mut() {
        session.pinned = ui.is_pinned(&session.id);
        session.archived = ui.is_archived(&session.id);
        if let Some(alias) = ui.alias(&session.id) {
            session.display_name = alias.to_string();
        }
    }
}

/// Есть ли у сессии вложения (по кэшу доски): от этого зависит вкладка «Вложения» (T29).
fn session_has_children(core: &CoreState, session_id: &SessionId) -> bool {
    core.board
        .sessions
        .iter()
        .find(|session| &session.id == session_id)
        .map(|session| !session.subagent_ids.is_empty())
        .unwrap_or_else(|| {
            core.board
                .subagents
                .iter()
                .any(|subagent| &subagent.parent_session_id == session_id)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{
        block_on, core_config, fixture_home, home_with_session, start_core, start_core_no_daemon,
        TempDir,
    };

    #[test]
    fn snapshot_has_four_projects_and_ten_sessions() {
        // Приёмка T21: снимок на `tests/fixtures/vibe/harvested/` содержит
        // 4 папки и 10 корневых сессий.
        let home = fixture_home();
        let tmp = TempDir::new("snapshot");
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, _calls, _sink) = start_core(cfg);

        let snapshot = block_on(core.snapshot());
        assert_eq!(snapshot.contract_version, CONTRACT_VERSION);
        assert_eq!(snapshot.projects.len(), 4, "папки: {:?}", names(&snapshot));
        assert_eq!(snapshot.sessions.len(), 10, "сессии: {:?}", ids(&snapshot));
        assert_eq!(
            snapshot
                .projects
                .iter()
                .map(|project| project.session_ids.len())
                .sum::<usize>(),
            10,
            "все корни разложены по папкам (И2)"
        );
        for project in &snapshot.projects {
            assert!(!project.path.is_empty());
            assert_eq!(project.blocked_count, 0, "файлы не дают blocked (R-3)");
        }
        assert!(matches!(snapshot.health.rpc, RpcHealth::Disabled));
        assert_eq!(snapshot.generated_at_ms, 1_700_000_000_000);
        block_on(core.shutdown());
    }

    #[test]
    fn health_is_down_without_daemon_and_board_still_works() {
        // Инвариант 4: без демона доска жива, `DaemonHealth::Down`.
        let home = fixture_home();
        let tmp = TempDir::new("health-down");
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let core = start_core_no_daemon(cfg);
        let snapshot = block_on(core.snapshot());
        assert!(matches!(snapshot.health.daemon, DaemonHealth::Down));
        assert_eq!(snapshot.sessions.len(), 10);
        assert!(
            snapshot
                .health
                .warnings
                .iter()
                .any(|warning| warning.contains("демон")),
            "предупреждение о демоне ожидается: {:?}",
            snapshot.health.warnings
        );
        let capabilities = core.capabilities();
        assert!(!capabilities.can_open_session);
        assert!(!capabilities.can_use_rpc);
        assert_eq!(
            capabilities.reason.map(|problem| problem.code),
            Some(ProblemCode::DaemonDown)
        );
        block_on(core.shutdown());
    }

    #[test]
    fn race_of_events_after_status_is_forwarded() {
        // Инвариант 3: `PaneStatus` демона перекрывает файловый статус и виден в снимке.
        let home = fixture_home();
        let tmp = TempDir::new("status");
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, _calls, sink) = start_core(cfg);
        let session_id = block_on(core.snapshot()).sessions[0].id.clone();
        let pane = PaneId {
            tab: TabId(1),
            leaf: 0,
        };
        sink.send(vs_ipc::Event::PaneStatus {
            pane,
            session_id: session_id.clone(),
            status: ObservedStatus {
                status: SessionStatus::Blocked {
                    kind: vs_model::BlockKind::Permission,
                },
                source: vs_model::StatusSource::Osc7501,
                at_ms: 42,
            },
        })
        .expect("event sent");

        // Мост событий асинхронный: ждём событие, а не sleep (§8.4).
        let snapshot = wait_for_board(&core, |snapshot| {
            snapshot
                .sessions
                .iter()
                .any(|session| session.status.is_blocked())
        });
        let session = snapshot
            .sessions
            .iter()
            .find(|session| session.id == session_id)
            .expect("session in snapshot");
        assert!(session.status.is_blocked());
        assert_eq!(session.status.source, vs_model::StatusSource::Osc7501);
        assert!(!session.status.heuristic());
        let project = snapshot
            .projects
            .iter()
            .find(|project| project.session_ids.contains(&session_id))
            .expect("project of session");
        assert_eq!(project.blocked_count, 1, "счётчик папки обновился");
        block_on(core.shutdown());
    }

    #[test]
    fn capabilities_without_daemon_and_rpc() {
        let home = fixture_home();
        let tmp = TempDir::new("caps");
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let core = start_core_no_daemon(cfg);
        let capabilities = core.capabilities();
        assert!(!capabilities.can_open_session);
        assert!(!capabilities.can_split);
        assert!(!capabilities.can_interrupt_subagent);
        assert!(!capabilities.can_use_rpc);
        block_on(core.shutdown());
    }

    #[test]
    fn capabilities_report_environment_facts() {
        // Шаг 6 плана MVP §6: баннеры «Нет ~/.vibe» и «vibe не найден»
        // строятся из фактов окружения в `capabilities`. Бинарь не
        // запускается — проверяется только существование пути.
        let tmp = TempDir::new("caps-env");
        // Полноценный vibe home через хелпер (старту ядра нужны
        // `logs/session/{unified,active}` и хотя бы одна сессия).
        let home = home_with_session(tmp.path(), "caps-env", "/home/u/proj", 0, None);
        let bin = tmp.path().join("vibe");
        std::fs::write(&bin, b"#!/bin/sh\n").expect("создать бинарь");
        let mut cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        cfg.vibe_bin = bin.clone();
        let core = start_core_no_daemon(cfg);
        let capabilities = core.capabilities();
        assert!(capabilities.vibe_home_exists, "home существует");
        assert_eq!(
            capabilities.vibe_bin,
            Some(bin.to_string_lossy().into_owned()),
            "путь к существующему бинарю отдаётся как есть"
        );
        block_on(core.shutdown());

        // Нет ни каталога, ни бинаря → UI показывает баннеры установки.
        let (home_exists, vibe_bin) = Capabilities::environment_facts(
            &tmp.path().join("missing-home"),
            &tmp.path().join("missing-vibe"),
        );
        assert!(!home_exists);
        assert_eq!(vibe_bin, None);
    }

    #[test]
    fn app_core_is_send_sync_and_serializable() {
        // APP держит ядро в состоянии Tauri: `AppCore` обязан быть `Send + Sync`,
        // а DTO — сериализоваться в JSON без потерь (§4.9).
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<AppCore>();
        assert_send_sync::<Capabilities>();
        assert_send_sync::<AppEvent>();
        let open = OpenResult {
            pane: PaneId {
                tab: TabId(1),
                leaf: 0,
            },
            session_id: "s-1".to_string(),
        };
        let json = serde_json::to_string(&open).expect("OpenResult → JSON");
        assert_eq!(json, r#"{"pane":{"tab":1,"leaf":0},"session_id":"s-1"}"#);
        let back: OpenResult = serde_json::from_str(&json).expect("JSON → OpenResult");
        assert_eq!(back.session_id, open.session_id);
        assert_eq!(back.pane, open.pane);
    }

    #[test]
    fn rpc_mode_override_from_env() {
        let managed = RpcMode::Managed {
            bin: PathBuf::from("/home/u/.local/bin/vibe-app-server"),
        };
        assert_eq!(
            rpc_mode_with_override(managed.clone(), Some("off")),
            RpcMode::Disabled
        );
        assert_eq!(
            rpc_mode_with_override(managed.clone(), Some(" OFF ")),
            RpcMode::Disabled,
            "регистр и пробелы не важны"
        );
        assert_eq!(rpc_mode_with_override(managed.clone(), None), managed);
        assert_eq!(rpc_mode_with_override(managed.clone(), Some("on")), managed);
        assert_eq!(
            rpc_mode_with_override(RpcMode::Disabled, Some("on")),
            RpcMode::Disabled,
            "включить RPC окружением нельзя: только выключить"
        );
    }

    #[test]
    fn background_refresh_picks_up_new_session() {
        // Фоновый поток доски: новая сессия в каталоге доезжает событием `Board`, без sleep.
        let tmp = TempDir::new("refresh-thread");
        let home =
            crate::testkit::home_with_session(tmp.path(), "sess-first", "/home/u/p", 0, None);
        let cfg = core_config(&home, &tmp.path().join("state.json"), 20);
        let (core, _calls, _sink) = start_core(cfg);
        assert_eq!(block_on(core.snapshot()).sessions.len(), 1);

        crate::testkit::write_child(&home, "child-late", Some("sess-first"));
        let mut events = core.events();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            match events.try_recv() {
                Ok(AppEvent::Board(snapshot)) if snapshot.subagents.len() == 1 => break,
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::TryRecvError::Empty) => {}
                Err(other) => panic!("канал событий: {other}"),
            }
            assert!(
                std::time::Instant::now() < deadline,
                "фоновое обновление не дождалось нового вложения за 5 с"
            );
            std::thread::yield_now();
        }
        assert!(home.join("logs/session/unified/child-late").is_dir());
        block_on(core.shutdown());
    }

    #[test]
    fn refresh_board_is_idempotent_and_emits_event() {
        let home = fixture_home();
        let tmp = TempDir::new("refresh");
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, _calls, _sink) = start_core(cfg);
        let mut events = core.events();
        block_on(core.refresh_board()).expect("refresh");
        match events.try_recv().expect("board event") {
            AppEvent::Board(snapshot) => assert_eq!(snapshot.sessions.len(), 10),
            other => panic!("ожидалось Board, получено {other:?}"),
        }
        block_on(core.shutdown());
    }

    fn names(snapshot: &WorkspaceSnapshot) -> Vec<String> {
        snapshot
            .projects
            .iter()
            .map(|project| project.name.clone())
            .collect()
    }

    fn ids(snapshot: &WorkspaceSnapshot) -> Vec<String> {
        snapshot
            .sessions
            .iter()
            .map(|session| session.id.clone())
            .collect()
    }

    /// Ждёт доску, удовлетворяющую предикату: события идут из другого потока.
    pub(crate) fn wait_for_board(
        core: &AppCore,
        predicate: impl Fn(&WorkspaceSnapshot) -> bool,
    ) -> WorkspaceSnapshot {
        let mut events = core.events();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let snapshot = block_on(core.snapshot());
            if predicate(&snapshot) {
                return snapshot;
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!left.is_zero(), "доска не дождалась условия за 5 с");
            let _ = events.try_recv();
            std::thread::yield_now();
        }
    }
}
