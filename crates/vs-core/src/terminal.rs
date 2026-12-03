//! Терминальная плоскость CORE: панели, гейт лиза и маппинг ошибок в [`Problem`] (T22, T42).
//!
//! # Что здесь решается
//!
//! 1. **argv — только из [`vs_model::PtySpec::for_mode`]** (SP-3: `["--resume", id]`, `["-c"]`, `[]`).
//!    CORE не собирает флаги сам, иначе форма резюма расползётся по крейту.
//! 2. **cwd** — из `metadata.cwd` записи `listing-summary.json` (SP-3: «cwd = metadata.cwd
//!    из listing-summary»); модель этого знать не может, потому что в §4.1 `Resume` не несёт cwd.
//! 3. **Гейт лиза** (`LeaseConflict`, SP-1 Ф5/Ф6): если сессию держит **чужой** живой процесс,
//!    панель не открывается. Иначе TUI поднимется «вхолостую» и покажет баннер
//!    «This session is open in another Vibe process», а человек будет думать, что можно печатать.
//!    Своя живая панель — переиспользуется (R-2).
//! 4. **Ответ `session/resume`** разбирается по `data.harnessCode == "session_busy"` и
//!    `data.details.process_id`, а не по тексту сообщения ([`map_rpc_error`], SP-1 Ф5).
//! 5. **Демон — единственный владелец процессов**: CORE не спавнит PTY сам, он просит
//!    `Request::CreatePane`/`Write`/`Resize`/`Close`/`Snapshot`/`Ack` (§4.5, ADR-0001).

use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::broadcast;

use vs_ipc::{DaemonClient, DaemonLauncher, Event, IpcError, PaneInfo, Request, Response};
use vs_model::{
    DaemonHealth, OpenMode, PaneId, Problem, ProblemCode, PtyExtra, PtySpec, SessionId,
};
use vs_termstate::Snapshot;

use crate::{
    lock, session_has_children, CoreError, Inner, OpenResult, DAEMON_CALL_TIMEOUT,
    DAEMON_CREATE_TIMEOUT, DAEMON_START_TIMEOUT, DEFAULT_PTY_SIZE, EVENT_CHANNEL_CAPACITY,
};

/// Транспорт панелей. Публичного статуса не имеет: контракт §4.8 говорит только про
/// `AppCore`, поэтому трейт закрыт (`pub(crate)`) и подставляется в тестах.
///
/// Реализация в v0.1 одна — [`DaemonTransport`] (сокет `vsd`). Тесты и APP в M0
/// могут подставить свою через `AppCore::start_with`.
pub(crate) trait PaneTransport: Send {
    /// Поднять/подключить демон и вернуть его здоровье.
    fn ensure(&mut self) -> Result<DaemonHealth, Problem>;
    /// События демона (`PaneData`, `PaneStatus`, `PaneExited`, `Paused`, `Problem`).
    fn events(&self) -> broadcast::Receiver<Event>;
    /// Создать панель с готовой спецификацией PTY.
    fn create_pane(&mut self, session_id: &SessionId, spec: &PtySpec) -> Result<PaneId, Problem>;
    /// Записать байты в PTY панели.
    fn write_pane(&mut self, pane: PaneId, bytes: &[u8]) -> Result<(), Problem>;
    /// Изменить размер PTY (TIOCSWINSZ ⇒ SIGWINCH).
    fn resize_pane(&mut self, pane: PaneId, rows: u16, cols: u16) -> Result<(), Problem>;
    /// Закрыть панель (процесс добивает демон).
    fn close_pane(&mut self, pane: PaneId) -> Result<(), Problem>;
    /// Снапшот экрана панели.
    fn snapshot_pane(&mut self, pane: PaneId) -> Result<Snapshot, Problem>;
    /// Кредитное подтверждение принятых байтов.
    fn ack_pane(&mut self, pane: PaneId, bytes: u32) -> Result<(), Problem>;
    /// Реестр живых панелей демона.
    fn list_panes(&mut self) -> Result<Vec<PaneInfo>, Problem>;
}

/// Транспорт, который ничего не делает: остаётся после [`crate::AppCore::shutdown`].
pub(crate) struct NullTransport {
    sink: broadcast::Sender<Event>,
}

impl Default for NullTransport {
    fn default() -> Self {
        let (sink, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Self { sink }
    }
}

impl std::fmt::Debug for NullTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NullTransport")
    }
}

impl PaneTransport for NullTransport {
    fn ensure(&mut self) -> Result<DaemonHealth, Problem> {
        Err(daemon_down())
    }

    fn events(&self) -> broadcast::Receiver<Event> {
        self.sink.subscribe()
    }

    fn create_pane(&mut self, _session_id: &SessionId, _spec: &PtySpec) -> Result<PaneId, Problem> {
        Err(daemon_down())
    }

    fn write_pane(&mut self, _pane: PaneId, _bytes: &[u8]) -> Result<(), Problem> {
        Err(daemon_down())
    }

    fn resize_pane(&mut self, _pane: PaneId, _rows: u16, _cols: u16) -> Result<(), Problem> {
        Err(daemon_down())
    }

    fn close_pane(&mut self, _pane: PaneId) -> Result<(), Problem> {
        Err(daemon_down())
    }

    fn snapshot_pane(&mut self, _pane: PaneId) -> Result<Snapshot, Problem> {
        Err(daemon_down())
    }

    fn ack_pane(&mut self, _pane: PaneId, _bytes: u32) -> Result<(), Problem> {
        Err(daemon_down())
    }

    fn list_panes(&mut self) -> Result<Vec<PaneInfo>, Problem> {
        Err(daemon_down())
    }
}

/// Боевой транспорт: клиент демона `vsd` + подписка на его события.
pub(crate) struct DaemonTransport {
    launcher: DaemonLauncher,
    daemon_bin: Option<PathBuf>,
    client: Option<DaemonClient>,
    /// Стабильный канал событий CORE: переживает реконнект клиента.
    sink: broadcast::Sender<Event>,
    forwarder: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for DaemonTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DaemonTransport")
            .field("socket", &self.launcher.socket_path)
            .field("daemon_bin", &self.daemon_bin)
            .field("connected", &self.client.is_some())
            .finish_non_exhaustive()
    }
}

impl DaemonTransport {
    /// Транспорт из конфигурации ядра. Демон не запускается до первого `ensure`.
    pub(crate) fn from_config(cfg: &crate::CoreConfig) -> Self {
        let launcher = DaemonLauncher {
            socket_path: cfg.daemon_socket.clone(),
            token_path: cfg.daemon_token.clone(),
            bin_path: cfg.daemon_bin.clone().unwrap_or_default(),
            log_path: cfg.state_path.with_file_name("vsd.log"),
        };
        let (sink, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Self {
            launcher,
            daemon_bin: cfg.daemon_bin.clone(),
            client: None,
            sink,
            forwarder: None,
        }
    }

    /// Запрос к демону с отключением мёртвого клиента (следующий `ensure` переподключится).
    fn call(&mut self, req: Request, timeout: Duration) -> Result<Response, Problem> {
        let Some(client) = self.client.as_mut() else {
            return Err(daemon_down());
        };
        match client.call(req, timeout) {
            Ok(response) => Ok(response),
            Err(err) => {
                let fatal = matches!(
                    &err,
                    IpcError::DaemonDown | IpcError::Timeout | IpcError::Io(_)
                );
                let problem = ipc_problem(err);
                if fatal {
                    self.client = None;
                }
                Err(problem)
            }
        }
    }

    fn pane_count(&mut self) -> u32 {
        self.list_panes()
            .map(|panes| u32::try_from(panes.len()).unwrap_or(u32::MAX))
            .unwrap_or(0)
    }
}

impl PaneTransport for DaemonTransport {
    fn ensure(&mut self) -> Result<DaemonHealth, Problem> {
        if let Some(pid) = self.client.as_ref().map(DaemonClient::daemon_pid) {
            let panes = self.pane_count();
            // S5 (docs/13 §2.3): pane_count() мог fatally отключить клиента
            // (call внутри list_panes выставляет self.client = None) — тогда не врём
            // «Ready со старым pid», а падаем ниже в переподключение.
            if let Some(client) = self.client.as_ref() {
                return Ok(DaemonHealth::Ready {
                    pid: client.daemon_pid(),
                    panes,
                });
            }
            let _ = pid;
        }
        if self.daemon_bin.is_none() {
            return Err(Problem {
                code: ProblemCode::DaemonDown,
                message: "демон vsd не сконфигурирован (CoreConfig::daemon_bin = None)".to_string(),
                retryable: true,
                detail: Some("daemon_bin".to_string()),
            });
        }
        let client = self
            .launcher
            .ensure_running(DAEMON_START_TIMEOUT)
            .map_err(ipc_problem)?;
        // Мост событий: клиент один раз подписывается, CORE получает стабильный канал.
        let mut rx = client.events();
        let sink = self.sink.clone();
        let handle = std::thread::Builder::new()
            .name("vs-core-daemon-events".to_string())
            .spawn(move || loop {
                match rx.blocking_recv() {
                    Ok(event) => {
                        let _ = sink.send(event);
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            })
            .map_err(|source| Problem::from(CoreError::from(source)))?;
        self.forwarder = Some(handle);
        let pid = client.daemon_pid();
        self.client = Some(client);
        let panes = self.pane_count();
        Ok(DaemonHealth::Ready { pid, panes })
    }

    fn events(&self) -> broadcast::Receiver<Event> {
        self.sink.subscribe()
    }

    fn create_pane(&mut self, session_id: &SessionId, spec: &PtySpec) -> Result<PaneId, Problem> {
        match self.call(
            Request::CreatePane {
                session_id: session_id.clone(),
                spec: spec.clone(),
            },
            DAEMON_CREATE_TIMEOUT,
        )? {
            Response::PaneCreated { pane } => Ok(pane),
            other => Err(unexpected_response(&other)),
        }
    }

    fn write_pane(&mut self, pane: PaneId, bytes: &[u8]) -> Result<(), Problem> {
        match self.call(
            Request::Write {
                pane,
                bytes: bytes.to_vec(),
            },
            DAEMON_CALL_TIMEOUT,
        )? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response(&other)),
        }
    }

    fn resize_pane(&mut self, pane: PaneId, rows: u16, cols: u16) -> Result<(), Problem> {
        match self.call(Request::Resize { pane, rows, cols }, DAEMON_CALL_TIMEOUT)? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response(&other)),
        }
    }

    fn close_pane(&mut self, pane: PaneId) -> Result<(), Problem> {
        match self.call(Request::Close { pane }, DAEMON_CALL_TIMEOUT)? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response(&other)),
        }
    }

    fn snapshot_pane(&mut self, pane: PaneId) -> Result<Snapshot, Problem> {
        match self.call(Request::Snapshot { pane }, DAEMON_CALL_TIMEOUT)? {
            Response::Snapshot { snapshot } => Ok(snapshot),
            other => Err(unexpected_response(&other)),
        }
    }

    fn ack_pane(&mut self, pane: PaneId, bytes: u32) -> Result<(), Problem> {
        match self.call(Request::Ack { pane, bytes }, DAEMON_CALL_TIMEOUT)? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response(&other)),
        }
    }

    fn list_panes(&mut self) -> Result<Vec<PaneInfo>, Problem> {
        match self.call(Request::ListPanes, DAEMON_CALL_TIMEOUT)? {
            Response::Panes(panes) => Ok(panes),
            other => Err(unexpected_response(&other)),
        }
    }
}

/// Демон недоступен: `DaemonDown { retryable: true }` (инвариант 4).
fn daemon_down() -> Problem {
    Problem {
        code: ProblemCode::DaemonDown,
        message: "демон панелей не запущен".to_string(),
        retryable: true,
        detail: Some("daemon_down".to_string()),
    }
}

/// Ответ демона, которого не должно быть на этот запрос.
fn unexpected_response(response: &Response) -> Problem {
    Problem {
        code: ProblemCode::DaemonProtocol,
        message: format!("неожиданный ответ демона: {response:?}"),
        retryable: false,
        detail: Some("unexpected_response".to_string()),
    }
}

/// Ошибка IPC → [`Problem`] (правило §10.11: на границе UI только `Problem`).
pub(crate) fn ipc_problem(err: IpcError) -> Problem {
    let (code, retryable, detail) = match &err {
        IpcError::DaemonDown => (ProblemCode::DaemonDown, true, "daemon_down"),
        // Молчащий демон — это не «нет демона», но лечится тем же повтором.
        IpcError::Timeout => (ProblemCode::DaemonDown, true, "timeout"),
        IpcError::Unauthorized => (ProblemCode::DaemonProtocol, false, "unauthorized"),
        IpcError::Protocol(_) => (ProblemCode::DaemonProtocol, false, "protocol"),
        IpcError::Oversize(_) => (ProblemCode::DaemonProtocol, false, "oversize"),
        IpcError::Remote { .. } => (ProblemCode::DaemonProtocol, false, "remote"),
        IpcError::Io(_) => (ProblemCode::Io, true, "io"),
    };
    Problem {
        code,
        message: err.to_string(),
        retryable,
        detail: Some(detail.to_string()),
    }
}

/// Разбор ошибки JSON-RPC `vibe-app-server` в [`Problem`] (SP-1 Ф5).
///
/// `LeaseConflict` определяется **не по тексту**, а по машинным полям:
/// `data.harnessCode == "session_busy"` и `data.details.process_id`
/// (`docs/contracts-changelog.md`, раздел «Семантика, зафиксированная по фактам»).
/// Коды приходят строкой (факт §2), поэтому `code` разбирается как строка.
///
/// Функция чистая и не делает вызовов: её используют `rpc_supervisor` (T47) и
/// `subagents_interrupt` (T38), когда плоскость RPC включена.
pub fn map_rpc_error(method: &str, error: &serde_json::Value) -> Problem {
    let code = error.get("code").map(json_scalar).unwrap_or_default();
    let message = error
        .get("message")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    let data = error.get("data");
    let harness = data
        .and_then(|data| data.get("harnessCode"))
        .and_then(|value| value.as_str());
    let details = data.and_then(|data| data.get("details"));
    let process_id = details
        .and_then(|details| details.get("process_id"))
        .and_then(|value| value.as_u64());
    let session_id = details
        .and_then(|details| details.get("session_id"))
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();

    if code == "conflict" && harness == Some("session_busy") {
        let pid = process_id
            .map(|pid| pid.to_string())
            .unwrap_or_else(|| "?".to_string());
        // Текст сообщения сервера не используем как признак: он меняется между версиями.
        return Problem {
            code: ProblemCode::LeaseConflict,
            message: format!("сессия {session_id} открыта в другом процессе: pid {pid}"),
            retryable: false,
            detail: Some(format!(
                "method={method} harnessCode=session_busy session_id={session_id} process_id={pid}"
            )),
        };
    }

    match code.as_str() {
        "conflict" => Problem {
            code: ProblemCode::RpcConflict,
            message: format!("{method}: conflict: {message}"),
            retryable: false,
            detail: Some("conflict".to_string()),
        },
        "not_initialized" => Problem {
            code: ProblemCode::RpcUnavailable,
            message: format!("{method}: канал не инициализирован ({message})"),
            retryable: true,
            detail: Some("not_initialized".to_string()),
        },
        "not_found" => Problem {
            code: ProblemCode::NotFound,
            message: format!("{method}: {message}"),
            retryable: false,
            detail: Some("not_found".to_string()),
        },
        "method_not_found" => Problem {
            code: ProblemCode::RpcExperimentalUnavailable,
            message: format!("{method}: метод недоступен в этой версии сервера ({message})"),
            retryable: false,
            detail: Some("method_not_found".to_string()),
        },
        "invalid_params" => Problem {
            code: ProblemCode::Internal,
            message: format!(
                "{method}: параметры отвергнуты (camelCase? extra=forbid?): {message}"
            ),
            retryable: false,
            detail: data.map(|data| data.to_string()),
        },
        other => Problem {
            code: ProblemCode::RpcUnavailable,
            message: format!("{method}: {other}: {message}"),
            retryable: false,
            detail: Some(if other.is_empty() {
                "rpc".to_string()
            } else {
                other.to_string()
            }),
        },
    }
}

/// Строковое значение JSON-скаляра (`code` у app-server — строка, факт §2).
fn json_scalar(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

impl Inner {
    /// Открыть сессию в панели (T22).
    pub(crate) fn open_session(&self, mode: OpenMode) -> Result<OpenResult, Problem> {
        let resume_id = match &mode {
            OpenMode::Resume { session_id } => Some(session_id.clone()),
            OpenMode::Continue { .. } | OpenMode::New { .. } => None,
        };

        let mut cwd_from_metadata = None;
        if let Some(id) = &resume_id {
            // 1. Сессия обязана быть в каталоге: SP-3 разрешает резюм только по известному id
            //    (иначе `vibe --resume` покажет пикер — это не открытие сессии).
            let entry = self
                .store
                .read_summary(id)
                .map_err(CoreError::from)?
                .ok_or_else(|| Problem {
                    code: ProblemCode::NotFound,
                    message: format!("сессия {id} не найдена в каталоге ~/.vibe"),
                    retryable: false,
                    detail: Some("session_not_in_catalog".to_string()),
                })?;

            // 2. Субагента резюмировать нельзя (SP-3: «A subagent Session cannot be resumed
            //    independently») — вложение открывается только на чтение.
            if !entry.is_root() {
                return Err(Problem {
                    code: ProblemCode::SpawnFailed,
                    message: format!(
                        "сессия {id} — субагент: Vibe не позволяет резюмировать его независимо"
                    ),
                    retryable: false,
                    detail: Some("subagent_resume_forbidden".to_string()),
                });
            }

            // 3. Своя живая панель — переиспользуем (R-2, инвариант 2).
            if let Some(pane) = lock(&self.core).panes.get(id).copied() {
                return Ok(OpenResult {
                    pane,
                    session_id: id.clone(),
                });
            }

            // 4. Гейт лиза: чужой живой процесс держит сессию (SP-1 Ф5/Ф6).
            if let Some(problem) = lease_conflict(self, id) {
                return Err(problem);
            }

            let cwd = entry.entry.metadata.cwd.trim().to_string();
            if !cwd.is_empty() {
                cwd_from_metadata = Some(cwd);
            }
        }

        // 5. argv — только из `PtySpec::for_mode` (SP-3).
        let extra = PtyExtra {
            vibe_bin: self.cfg.vibe_bin.clone(),
            ..PtyExtra::default()
        };
        let mut spec = PtySpec::for_mode(&mode, DEFAULT_PTY_SIZE, &extra)?;
        if let Some(cwd) = cwd_from_metadata {
            // SP-3: cwd процесса = `metadata.cwd` сессии, а не каталог UI.
            spec.cwd = cwd;
        }

        // 6. Демон: без него панели нет (инвариант 4).
        let health = {
            let mut transport = lock(&self.transport);
            transport.ensure()
        };
        lock(&self.core).daemon = health?;

        // 7. Панель создаёт демон — CORE только просит (§4.5).
        let session_key = resume_id.clone().unwrap_or_default();
        let pane = {
            let mut transport = lock(&self.transport);
            transport.create_pane(&session_key, &spec)?
        };

        // 8. Привязка панели, вкладки по умолчанию (T29) и раскладка (T30).
        {
            let mut core = lock(&self.core);
            if resume_id.is_some() {
                core.panes.insert(session_key.clone(), pane);
            }
            if let Some(id) = &resume_id {
                let has_children = session_has_children(&core, id);
                crate::tabs::defaults(&mut core.ui, id, has_children);
                if core.ui.layout_of(id).is_none() {
                    core.ui
                        .layouts
                        .push(vs_model::SessionLayout::single(id.clone(), pane));
                }
            }
        }
        if let Err(problem) = self.save_ui() {
            self.push_warning(format!("state.json: {}", problem.message));
        }
        self.refresh_daemon_health();
        self.emit(crate::AppEvent::Board(self.snapshot()));
        Ok(OpenResult {
            pane,
            session_id: session_key,
        })
    }

    /// Закрыть панель. Статусы сессии возвращаются к файловым (инвариант 3).
    pub(crate) fn close_pane(&self, pane: PaneId) -> Result<(), Problem> {
        {
            let mut transport = lock(&self.transport);
            transport.close_pane(pane)?;
        }
        {
            let mut core = lock(&self.core);
            let session_id = core
                .panes
                .iter()
                .find(|(_, mapped)| **mapped == pane)
                .map(|(session_id, _)| session_id.clone());
            core.panes.retain(|_, mapped| *mapped != pane);
            if let Some(session_id) = session_id {
                core.panel_status.remove(&session_id);
            }
        }
        if let Err(problem) = self.refresh() {
            self.push_warning(format!("обновление доски: {}", problem.message));
        }
        self.refresh_daemon_health();
        Ok(())
    }

    /// Записать байты в PTY панели.
    pub(crate) fn pane_write(&self, pane: PaneId, bytes: &[u8]) -> Result<(), Problem> {
        let mut transport = lock(&self.transport);
        transport.write_pane(pane, bytes)
    }

    /// Изменить размер PTY панели (SIGWINCH даёт демон, `TIOCSWINSZ`).
    pub(crate) fn pane_resize(&self, pane: PaneId, rows: u16, cols: u16) -> Result<(), Problem> {
        let mut transport = lock(&self.transport);
        transport.resize_pane(pane, rows, cols)
    }

    /// Снапшот экрана панели (восстановление после перезапуска, T32).
    pub(crate) fn pane_snapshot(&self, pane: PaneId) -> Result<Snapshot, Problem> {
        let mut transport = lock(&self.transport);
        transport.snapshot_pane(pane)
    }

    /// Кредитное подтверждение (R-8).
    pub(crate) fn pane_ack(&self, pane: PaneId, bytes: u32) -> Result<(), Problem> {
        let mut transport = lock(&self.transport);
        transport.ack_pane(pane, bytes)
    }
}

/// Гейт лиза (SP-1 Ф5/Ф6, R-2).
///
/// `Alive` — чужой живой процесс держит сессию → [`ProblemCode::LeaseConflict`].
/// `Dead`/`Unknown` — не повод отказывать (правило T05: неизвестность ≠ «занято»).
fn lease_conflict(inner: &Inner, session_id: &SessionId) -> Option<Problem> {
    let lease = inner.store.lease_for(session_id)?;
    if lease.state != vs_store::LeaseState::Alive {
        return None;
    }
    Some(Problem {
        code: ProblemCode::LeaseConflict,
        message: format!(
            "сессия {session_id} уже открыта в другом процессе Vibe: pid {}",
            lease.process_id
        ),
        retryable: false,
        detail: Some(format!(
            "session={session_id} lease_pid={} acquired_at={}",
            lease.process_id, lease.acquired_at
        )),
    })
}

impl crate::AppCore {
    /// Открыть сессию в панели (T22).
    ///
    /// Ошибки: [`ProblemCode::LeaseConflict`] — сессию держит чужой живой процесс (SP-1);
    /// [`ProblemCode::DaemonDown`] — демона нет (`retryable: true`, инвариант 4);
    /// [`ProblemCode::NotFound`] — сессии нет в каталоге; [`ProblemCode::SpawnFailed`] —
    /// субагент (его резюмировать нельзя, SP-3).
    pub async fn open_session(&self, mode: OpenMode) -> Result<OpenResult, Problem> {
        self.offload(move |inner| inner.open_session(mode)).await
    }

    /// Закрыть панель (процесс добивает демон; PTY не наш).
    pub async fn close_pane(&self, pane: PaneId) -> Result<(), Problem> {
        self.offload(move |inner| inner.close_pane(pane)).await
    }

    /// Записать байты клавиатуры/вставки в PTY панели.
    pub async fn pane_write(&self, pane: PaneId, bytes: &[u8]) -> Result<(), Problem> {
        let bytes = bytes.to_vec();
        self.offload(move |inner| inner.pane_write(pane, &bytes))
            .await
    }

    /// Изменить размер PTY панели (`TIOCSWINSZ` ⇒ `SIGWINCH`, DoD-4).
    pub async fn pane_resize(&self, pane: PaneId, rows: u16, cols: u16) -> Result<(), Problem> {
        self.offload(move |inner| inner.pane_resize(pane, rows, cols))
            .await
    }

    /// Снапшот экрана панели для восстановления (DoD-5).
    pub async fn pane_snapshot(&self, pane: PaneId) -> Result<Snapshot, Problem> {
        self.offload(move |inner| inner.pane_snapshot(pane)).await
    }

    /// Кредитное подтверждение полученных байтов (R-8).
    pub async fn pane_ack(&self, pane: PaneId, bytes: u32) -> Result<(), Problem> {
        self.offload(move |inner| inner.pane_ack(pane, bytes)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{
        block_on, core_config, fixture_home, home_with_session, spawn_vibe_like, start_core,
        start_core_no_daemon, Call, TempDir,
    };
    use crate::AppEvent;
    use vs_model::{ObservedStatus, SessionStatus, StatusSource};

    fn open_calls(calls: &[Call]) -> Vec<(SessionId, PtySpec)> {
        calls
            .iter()
            .filter_map(|call| match call {
                Call::Create { session_id, spec } => Some((session_id.clone(), spec.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn open_resume_argv_and_cwd_from_metadata() {
        // Приёмка T22 (часть 1): argv строго из `PtySpec::for_mode` (SP-3),
        // cwd — `metadata.cwd` записи `listing-summary.json`.
        let home = fixture_home();
        let tmp = TempDir::new("open-resume");
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, calls, _sink) = start_core(cfg);

        let snapshot = block_on(core.snapshot());
        // В фикстуре есть лизы с живыми pid (сняты с реальной машины): такие сессии
        // правильно отвергаются гейтом `LeaseConflict`, поэтому для открытия берём
        // сессию без файла лиза.
        let active = home.join("logs/session/active");
        let leased = |id: &str| active.join(format!("{id}.lock.json")).exists();
        let session = snapshot
            .sessions
            .iter()
            .find(|session| session.meta.cwd == "/home/user/project" && !leased(&session.id))
            .expect("сессия проекта /home/user/project без лиза");
        let result = block_on(core.open_session(OpenMode::Resume {
            session_id: session.id.clone(),
        }))
        .expect("панель открыта");

        assert_eq!(result.session_id, session.id);
        assert_eq!(result.pane, crate::testkit::fake_pane(1));

        let calls = calls.lock().unwrap_or_else(|e| e.into_inner());
        let creates = open_calls(&calls);
        assert_eq!(creates.len(), 1);
        let (session_id, spec) = &creates[0];
        assert_eq!(session_id, &session.id);
        assert_eq!(spec.args, vec!["--resume".to_string(), session.id.clone()]);
        assert_eq!(spec.cwd, "/home/user/project", "SP-3: cwd из metadata.cwd");
        assert_eq!((spec.rows, spec.cols), DEFAULT_PTY_SIZE);
        assert!(spec.detach, "панель живёт вне UI (ADR-0001)");
        assert!(spec.env.iter().any(|(key, _)| key == "TERM"));
        drop(calls);
        block_on(core.shutdown());
    }

    #[test]
    fn lease_conflict_foreign_pid_blocks_panel() {
        // Приёмка T22 (часть 2): чужой живой pid держит лиз → панель не открывается,
        // ответ — `LeaseConflict`, и процесс не убивается (SP-1, R-2).
        let tmp = TempDir::new("lease-conflict");
        let mut child = spawn_vibe_like();
        let home = home_with_session(tmp.path(), "sess-busy", "/home/u/proj", 0, None);
        crate::testkit::write_lease(&home, "sess-busy", child.id());
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, calls, _sink) = start_core(cfg);

        let err = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-busy".to_string(),
        }))
        .expect_err("чужой лиз → отказ");

        assert_eq!(err.code, ProblemCode::LeaseConflict);
        assert!(!err.retryable, "повтор не поможет, пока чужой процесс жив");
        assert!(
            err.message.contains(&child.id().to_string()),
            "{}",
            err.message
        );
        let detail = err.detail.clone().unwrap_or_default();
        assert!(detail.contains("lease_pid="), "{detail}");
        {
            let calls = calls.lock().unwrap_or_else(|e| e.into_inner());
            assert!(
                open_calls(&calls).is_empty(),
                "демон не должен получать CreatePane"
            );
        }
        child.kill().expect("чужой процесс жив");
        child.wait().expect("wait");
        block_on(core.shutdown());
    }

    #[test]
    fn own_live_lease_is_reused_not_reopened() {
        // Инвариант 2 / R-2: своя живая панель переиспользуется, второго процесса нет.
        let tmp = TempDir::new("lease-own");
        let home = home_with_session(tmp.path(), "sess-own", "/home/u/proj", 0, None);
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, calls, _sink) = start_core(cfg);

        let first = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-own".to_string(),
        }))
        .expect("первая панель");
        let second = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-own".to_string(),
        }))
        .expect("вторая попытка — переиспользование");
        assert_eq!(first.pane, second.pane);
        {
            let calls = calls.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(open_calls(&calls).len(), 1, "панель создана один раз");
        }
        // После появления чужого лиза на ТУ ЖЕ сессию панель уже своя — отказ не нужен.
        block_on(core.shutdown());
    }

    #[test]
    fn dead_lease_does_not_block() {
        // Правило T05: мёртвый лиз — не конфликт.
        let tmp = TempDir::new("lease-dead");
        let home = home_with_session(tmp.path(), "sess-dead", "/home/u/proj", 0, None);
        crate::testkit::write_lease(&home, "sess-dead", 4_294_967_294);
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, _calls, _sink) = start_core(cfg);
        let result = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-dead".to_string(),
        }))
        .expect("мёртвый лиз не мешает");
        assert_eq!(result.session_id, "sess-dead");
        block_on(core.shutdown());
    }

    #[test]
    fn panes_are_recovered_from_daemon_registry() {
        // R-9/R-2: после перезапуска UI панель, живущая у демона, находится через
        // `ListPanes` и переиспользуется — второго процесса на сессию не появляется.
        let tmp = TempDir::new("pane-recovery");
        let home = home_with_session(tmp.path(), "sess-alive", "/home/u/proj", 0, None);
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let existing = crate::testkit::fake_pane(7);
        let (core, calls, _sink) =
            crate::testkit::start_core_with_panes(cfg, vec![("sess-alive".to_string(), existing)]);
        let result = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-alive".to_string(),
        }))
        .expect("панель найдена");
        assert_eq!(result.pane, existing, "панель восстановлена из реестра");
        assert!(
            open_calls(&calls.lock().unwrap_or_else(|e| e.into_inner())).is_empty(),
            "второй PTY не создаётся"
        );
        block_on(core.shutdown());
    }

    #[test]
    fn subagent_session_cannot_be_resumed() {
        // SP-3: субагента резюмировать нельзя — отказ типизирован, до демона не доходит.
        let tmp = TempDir::new("subagent-resume");
        let home = home_with_session(
            tmp.path(),
            "child-abc",
            "/home/u/proj",
            1,
            Some("sess-parent"),
        );
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, calls, _sink) = start_core(cfg);
        let err = block_on(core.open_session(OpenMode::Resume {
            session_id: "child-abc".to_string(),
        }))
        .expect_err("субагент не резюмируется");
        assert_eq!(err.code, ProblemCode::SpawnFailed);
        assert_eq!(err.detail.as_deref(), Some("subagent_resume_forbidden"));
        assert!(open_calls(&calls.lock().unwrap_or_else(|e| e.into_inner())).is_empty());
        block_on(core.shutdown());
    }

    #[test]
    fn unknown_session_is_not_found() {
        let tmp = TempDir::new("unknown-session");
        let home = home_with_session(tmp.path(), "sess-known", "/home/u/proj", 0, None);
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, _calls, _sink) = start_core(cfg);
        let err = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-ghost".to_string(),
        }))
        .expect_err("нет такой сессии");
        assert_eq!(err.code, ProblemCode::NotFound);
        block_on(core.shutdown());
    }

    #[test]
    fn daemon_down_gives_retryable_problem() {
        // Инвариант 4: `open_session` без демона → `DaemonDown { retryable: true }`.
        let tmp = TempDir::new("daemon-down");
        let home = home_with_session(tmp.path(), "sess-1", "/home/u/proj", 0, None);
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let core = start_core_no_daemon(cfg);
        let err = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-1".to_string(),
        }))
        .expect_err("демона нет");
        assert_eq!(err.code, ProblemCode::DaemonDown);
        assert!(err.retryable);
        assert!(!core.capabilities().can_open_session);
        block_on(core.shutdown());
    }

    #[test]
    fn pane_operations_go_through_transport() {
        // Приёмка T22 (часть 3): write/resize/ack/snapshot/close доходят до демона.
        let tmp = TempDir::new("pane-ops");
        let home = home_with_session(tmp.path(), "sess-ops", "/home/u/proj", 0, None);
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, calls, sink) = start_core(cfg);
        let open = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-ops".to_string(),
        }))
        .expect("панель");

        block_on(core.pane_write(open.pane, b"ls\n")).expect("write");
        block_on(core.pane_resize(open.pane, 40, 120)).expect("resize");
        block_on(core.pane_ack(open.pane, 4096)).expect("ack");
        let snapshot = block_on(core.pane_snapshot(open.pane)).expect("snapshot");
        assert_eq!((snapshot.rows, snapshot.cols), (24, 80));
        assert!(snapshot.ansi.starts_with(b"\x1b["));

        // Статус из демона перекрывает файловый (инвариант 3).
        sink.send(vs_ipc::Event::PaneStatus {
            pane: open.pane,
            session_id: "sess-ops".to_string(),
            status: ObservedStatus {
                status: SessionStatus::Blocked {
                    kind: vs_model::BlockKind::Question,
                },
                source: StatusSource::Osc7501,
                at_ms: 7,
            },
        })
        .expect("status");
        let mut events = core.events();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let snapshot = block_on(core.snapshot());
            if snapshot
                .sessions
                .iter()
                .any(|session| session.status.is_blocked())
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "статус панели не дошёл за 5 с"
            );
            let _ = events.try_recv();
            std::thread::yield_now();
        }

        block_on(core.close_pane(open.pane)).expect("close");
        let calls = calls.lock().unwrap_or_else(|e| e.into_inner());
        let has = |needle: &str| {
            calls.iter().any(|call| match (needle, call) {
                ("write", Call::Write { bytes, .. }) => bytes == b"ls\n",
                ("resize", Call::Resize { rows, cols, .. }) => (*rows, *cols) == (40, 120),
                ("ack", Call::Ack { bytes, .. }) => *bytes == 4096,
                ("snapshot", Call::Snapshot { .. }) => true,
                ("close", Call::Close { .. }) => true,
                _ => false,
            })
        };
        assert!(has("write"), "{calls:?}");
        assert!(has("resize"), "{calls:?}");
        assert!(has("ack"), "{calls:?}");
        assert!(has("snapshot"), "{calls:?}");
        assert!(has("close"), "{calls:?}");
        drop(calls);
        block_on(core.shutdown());
    }

    #[test]
    fn close_pane_reverts_status_to_file_summary() {
        let tmp = TempDir::new("close-revert");
        let home = home_with_session(tmp.path(), "sess-rev", "/home/u/proj", 0, None);
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, _calls, sink) = start_core(cfg);
        let open = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-rev".to_string(),
        }))
        .expect("панель");
        sink.send(vs_ipc::Event::PaneStatus {
            pane: open.pane,
            session_id: "sess-rev".to_string(),
            status: ObservedStatus {
                status: SessionStatus::Running { active_turn: None },
                source: StatusSource::Osc7501,
                at_ms: 1,
            },
        })
        .expect("status");
        let mut events = core.events();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !block_on(core.snapshot())
            .sessions
            .iter()
            .any(|session| matches!(session.status.status, SessionStatus::Running { .. }))
        {
            assert!(std::time::Instant::now() < deadline, "статус не дошёл");
            let _ = events.try_recv();
            std::thread::yield_now();
        }

        block_on(core.close_pane(open.pane)).expect("close");
        let snapshot = block_on(core.snapshot());
        let session = snapshot
            .sessions
            .iter()
            .find(|session| session.id == "sess-rev")
            .expect("сессия");
        assert_eq!(session.status.source, StatusSource::FileSummary);
        assert!(matches!(session.status.status, SessionStatus::Idle));
        block_on(core.shutdown());
    }

    #[test]
    fn pane_exit_is_forwarded_and_status_becomes_exited() {
        // T21/T22: завершение процесса панели доходит до UI событием, а сессия
        // получает `Exited` с источником `PaneExit` (инвариант 3).
        let tmp = TempDir::new("pane-exit");
        let home = home_with_session(tmp.path(), "sess-exit", "/home/u/proj", 0, None);
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, _calls, sink) = start_core(cfg);
        let open = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-exit".to_string(),
        }))
        .expect("панель");

        let mut events = core.events();
        sink.send(vs_ipc::Event::PaneExited {
            pane: open.pane,
            exit: vs_pty::ExitInfo {
                code: Some(7),
                signal: None,
            },
        })
        .expect("exit event");

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(AppEvent::PaneExit { pane, exit }) = events.try_recv() {
                assert_eq!(pane, open.pane);
                assert_eq!(exit.code, Some(7));
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "PaneExit не дошёл до UI за 5 с"
            );
            std::thread::yield_now();
        }

        let snapshot = block_on(core.snapshot());
        let session = snapshot
            .sessions
            .iter()
            .find(|session| session.id == "sess-exit")
            .expect("сессия");
        assert_eq!(session.status.source, StatusSource::PaneExit);
        match &session.status.status {
            SessionStatus::Exited { code, .. } => assert_eq!(*code, Some(7)),
            other => panic!("ожидался Exited, получено {other:?}"),
        }
        // Панель больше не считается своей: повторное открытие создаёт новую.
        let reopened = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-exit".to_string(),
        }))
        .expect("переоткрытие");
        assert_ne!(reopened.pane, open.pane);
        block_on(core.shutdown());
    }

    #[test]
    fn pane_data_is_forwarded_with_seq() {
        // Данные терминала идут событием без переупаковки (APP отдаёт их в xterm как есть).
        let tmp = TempDir::new("pane-data");
        let home = home_with_session(tmp.path(), "sess-data", "/home/u/proj", 0, None);
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, _calls, sink) = start_core(cfg);
        let mut events = core.events();
        sink.send(vs_ipc::Event::PaneData {
            pane: crate::testkit::fake_pane(3),
            seq: 9,
            bytes: b"\x1b[31mhi\x1b[0m".to_vec(),
        })
        .expect("data event");

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(AppEvent::PaneData { pane, seq, bytes }) = events.try_recv() {
                assert_eq!(pane, crate::testkit::fake_pane(3));
                assert_eq!(seq, 9);
                assert_eq!(bytes, b"\x1b[31mhi\x1b[0m".to_vec());
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "PaneData не дошёл до UI за 5 с"
            );
            std::thread::yield_now();
        }
        block_on(core.shutdown());
    }

    #[test]
    fn open_session_creates_default_tabs() {
        // T29: сессия с детьми получает две вкладки, раскладка — одна панель (И1).
        let tmp = TempDir::new("tabs-on-open");
        let home = home_with_session(tmp.path(), "sess-parent", "/home/u/proj", 0, None);
        crate::testkit::write_child(&home, "child-1", Some("sess-parent"));
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, _calls, _sink) = start_core(cfg);
        let snapshot = block_on(core.snapshot());
        assert!(
            snapshot.sessions[0].subagent_ids.len() == 1,
            "ребёнок обнаружен: {:?}",
            snapshot.sessions[0].subagent_ids
        );
        let open = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-parent".to_string(),
        }))
        .expect("панель");
        let snapshot = block_on(core.snapshot());
        let kinds: Vec<vs_model::TabKind> =
            snapshot.tabs.iter().map(|tab| tab.kind).collect::<Vec<_>>();
        assert_eq!(kinds.len(), 2, "{kinds:?}");
        assert!(kinds.contains(&vs_model::TabKind::Terminal));
        assert!(kinds.contains(&vs_model::TabKind::Subagents));
        let layout = snapshot
            .layouts
            .iter()
            .find(|layout| layout.session_id == "sess-parent")
            .expect("раскладка сессии");
        assert_eq!(layout.panes(), vec![open.pane]);

        // Повторное открытие не создаёт вторую вкладку и второй процесс.
        let again = block_on(core.open_session(OpenMode::Resume {
            session_id: "sess-parent".to_string(),
        }))
        .expect("переиспользование");
        assert_eq!(again.pane, open.pane);
        assert_eq!(block_on(core.snapshot()).tabs.len(), 2);
        block_on(core.shutdown());
    }

    #[test]
    fn state_survives_restart() {
        // T28 + T22: вкладки/раскладка/пин переживают перезапуск ядра.
        let tmp = TempDir::new("state-restart");
        let home = home_with_session(tmp.path(), "sess-keep", "/home/u/proj", 0, None);
        let state_path = tmp.path().join("state.json");
        let pane;
        {
            let cfg = core_config(&home, &state_path, 0);
            let (core, _calls, _sink) = start_core(cfg);
            let open = block_on(core.open_session(OpenMode::Resume {
                session_id: "sess-keep".to_string(),
            }))
            .expect("панель");
            pane = open.pane;
            block_on(core.set_pin(&"sess-keep".to_string(), true)).expect("pin");
            block_on(core.shutdown());
        }
        assert!(state_path.is_file(), "state.json записан");

        let cfg = core_config(&home, &state_path, 0);
        let (core, _calls, _sink) = start_core(cfg);
        let snapshot = block_on(core.snapshot());
        assert!(snapshot.sessions[0].pinned, "пин восстановлен");
        assert_eq!(snapshot.tabs.len(), 1);
        assert_eq!(snapshot.layouts[0].panes(), vec![pane]);
        block_on(core.shutdown());
    }

    #[test]
    fn map_rpc_error_reads_session_busy_machine_fields() {
        // SP-1 Ф5: признак — `harnessCode`, а не текст сообщения.
        let error = serde_json::json!({
            "code": "conflict",
            "message": "Session is already open: 1b99688f-1ece-1680-c2fe-86255d989096",
            "data": {
                "harnessCode": "session_busy",
                "details": {
                    "session_id": "1b99688f-1ece-1680-c2fe-86255d989096",
                    "process_id": 307470
                }
            }
        });
        let problem = map_rpc_error("session/resume", &error);
        assert_eq!(problem.code, ProblemCode::LeaseConflict);
        assert!(!problem.retryable);
        assert!(problem.message.contains("307470"), "{}", problem.message);
        let detail = problem.detail.unwrap_or_default();
        assert!(detail.contains("harnessCode=session_busy"), "{detail}");
        assert!(detail.contains("process_id=307470"), "{detail}");
    }

    #[test]
    fn map_rpc_error_other_codes() {
        let conflict = serde_json::json!({
            "code": "conflict",
            "message": "Start, resume, or continue a session before using this method"
        });
        assert_eq!(
            map_rpc_error("session/turn/enqueue", &conflict).code,
            ProblemCode::RpcConflict
        );

        let not_initialized = serde_json::json!({"code": "not_initialized"});
        let problem = map_rpc_error("session/list", &not_initialized);
        assert_eq!(problem.code, ProblemCode::RpcUnavailable);
        assert!(problem.retryable);

        let not_found = serde_json::json!({"code": "not_found", "message": "no session"});
        assert_eq!(
            map_rpc_error("session/resume", &not_found).code,
            ProblemCode::NotFound
        );

        let invalid = serde_json::json!({
            "code": "invalid_params",
            "data": {"issues": [{"path": ["sessionId"], "message": "Field required"}]}
        });
        let problem = map_rpc_error("session/resume", &invalid);
        assert_eq!(problem.code, ProblemCode::Internal);
        assert!(problem.detail.unwrap_or_default().contains("sessionId"));

        let method = serde_json::json!({"code": "method_not_found"});
        assert_eq!(
            map_rpc_error("session/subagents/read", &method).code,
            ProblemCode::RpcExperimentalUnavailable
        );

        // Числовой `code` не роняет разбор (на всякий случай: факт §2 обещает строку).
        let numeric = serde_json::json!({"code": -32601, "message": "Method not found"});
        let problem = map_rpc_error("session/x", &numeric);
        assert_eq!(problem.code, ProblemCode::RpcUnavailable);
        assert!(problem.detail.unwrap_or_default().contains("-32601"));
    }

    #[test]
    fn ipc_errors_map_to_problems() {
        let cases = [
            (IpcError::DaemonDown, ProblemCode::DaemonDown, true),
            (IpcError::Timeout, ProblemCode::DaemonDown, true),
            (IpcError::Unauthorized, ProblemCode::DaemonProtocol, false),
            (
                IpcError::Protocol("x".to_string()),
                ProblemCode::DaemonProtocol,
                false,
            ),
            (IpcError::Oversize(9), ProblemCode::DaemonProtocol, false),
            (
                IpcError::Remote {
                    code: "spawn_failed".to_string(),
                    message: "boom".to_string(),
                },
                ProblemCode::DaemonProtocol,
                false,
            ),
        ];
        for (err, code, retryable) in cases {
            let problem = ipc_problem(err);
            assert_eq!(problem.code, code);
            assert_eq!(problem.retryable, retryable, "{code:?}");
            assert!(problem.detail.is_some());
        }
    }

    #[test]
    fn open_session_live() {
        // Живой режим — только при `VIBE_SHELL_LIVE=1` (§8.3). Настоящие сессии **не**
        // резюмируются: резюм пишет checkpoint в `~/.vibe`, а это запрещено (правило §10.4).
        // Проверяем склейку на реальном каталоге с подставным демоном: argv (SP-3),
        // cwd = `metadata.cwd` (SP-3) и гейт лиза по настоящим `active/*.lock.json` (SP-1).
        if std::env::var("VIBE_SHELL_LIVE").as_deref() != Ok("1") {
            eprintln!("SKIP open_session_live: VIBE_SHELL_LIVE != 1");
            return;
        }
        let home = match std::env::var_os("HOME") {
            Some(home) => PathBuf::from(home).join(".vibe"),
            None => {
                eprintln!("SKIP open_session_live: нет HOME");
                return;
            }
        };
        if !home.join("logs/session").is_dir() {
            eprintln!("SKIP open_session_live: нет {}", home.display());
            return;
        }
        let tmp = TempDir::new("live");
        let cfg = core_config(&home, &tmp.path().join("state.json"), 0);
        let (core, calls, _sink) = start_core(cfg);
        let snapshot = block_on(core.snapshot());
        let candidates: Vec<_> = snapshot
            .sessions
            .iter()
            .filter(|session| {
                !session.meta.cwd.trim().is_empty() && !session.id.starts_with("child-")
            })
            .take(5)
            .cloned()
            .collect();
        if candidates.is_empty() {
            eprintln!("SKIP open_session_live: нет корневых сессий с cwd");
            block_on(core.shutdown());
            return;
        }

        let (mut opened, mut conflicts) = (0_u32, 0_u32);
        for session in &candidates {
            let before = {
                let calls = calls.lock().unwrap_or_else(|e| e.into_inner());
                calls.len()
            };
            let outcome = block_on(core.open_session(OpenMode::Resume {
                session_id: session.id.clone(),
            }));
            let creates = {
                let calls = calls.lock().unwrap_or_else(|e| e.into_inner());
                calls[before..]
                    .iter()
                    .filter_map(|call| match call {
                        Call::Create { session_id, spec } => {
                            Some((session_id.clone(), spec.clone()))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            match outcome {
                Ok(result) => {
                    assert_eq!(result.session_id, session.id);
                    assert_eq!(creates.len(), 1, "панель создаётся один раз");
                    assert_eq!(
                        creates[0].1.args,
                        vec!["--resume".to_string(), session.id.clone()],
                        "argv строго из PtySpec::for_mode (SP-3)"
                    );
                    assert_eq!(
                        creates[0].1.cwd,
                        session.meta.cwd.trim(),
                        "cwd = metadata.cwd (SP-3)"
                    );
                    opened += 1;
                    eprintln!(
                        "live: {} открыта как {} в {}",
                        session.id, creates[0].1.program, creates[0].1.cwd
                    );
                }
                Err(problem) => {
                    assert_eq!(
                        problem.code,
                        ProblemCode::LeaseConflict,
                        "сессия {}: {problem:?}",
                        session.id
                    );
                    assert!(creates.is_empty(), "при чужом лизе панель не создаётся");
                    assert!(problem.message.contains("pid"), "{}", problem.message);
                    conflicts += 1;
                    eprintln!("live: {} занята: {}", session.id, problem.message);
                }
            }
        }
        eprintln!(
            "live: проверено {} сессий (открыто {opened}, конфликтов лиза {conflicts})",
            candidates.len()
        );
        block_on(core.shutdown());
    }
}
