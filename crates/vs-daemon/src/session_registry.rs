//! Реестр панелей и клиентов: `ListPanes`, fanout, реконнект, `close_all` (T31).
//!
//! # Роль
//!
//! Реестр — единственное место, где демон знает «какие панели существуют» и «кому их отдавать».
//! Панель живёт в реестре, а не в соединении: клиент отключается — панель остаётся (DoD-5,
//! инвариант §4.6 (1)), новый клиент видит её в `PanesList` и продолжает с того же экрана.
//!
//! # Fanout без копирования «в сокет»
//!
//! Каждому клиенту соответствует [`ClientSink`] с собственной таблицей [`PanePump`] (клиент ×
//! панель): кредиты и батчи считаются на получателя, поэтому медленный клиент не тормозит
//! панель и не растягивает память демона (T19).
//!
//! # Реконнект
//!
//! `HelloOk` не содержит списка панелей (формат `vs-ipc` неизменен), поэтому протокол
//! восстановления такой: `Hello` → `HelloOk{protocol, pid}` → `ListPanes`. Панель, у которой
//! процесс уже завершился, остаётся в списке с `alive = false` (клиент понимает, что сессию
//! надо поднимать через `--resume`), а по явному `Close` уходит из реестра.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use vs_ipc::wire::{encode_event, Event, PaneInfo};
use vs_model::{PaneId, Problem, ProblemCode, PtySpec, SessionId, TabId};
use vs_pty::ExitInfo;
use vs_termstate::Snapshot;

use crate::panes::{Pane, PaneSignal, PaneSink};
use crate::pump::PanePump;
use crate::snapshot::budget_bytes;
use crate::{DaemonConfig, Logger};

/// Настройки реестра — то подмножество [`DaemonConfig`], которое нужно панелям и fanout.
#[derive(Clone, Debug)]
pub struct RegistryConfig {
    /// Бюджет снапшота панели (`0` — дефолт 2 MiB, больше 2 MiB — потолок).
    pub snapshot_budget_bytes: usize,
    /// Пытаться транзиентный systemd-скоуп на панель (SP-2).
    pub systemd_scope: bool,
    /// Через сколько секунд без клиентов и живых панелей демон выходит (`0` — никогда).
    pub idle_exit_secs: u64,
    /// Куда писать состояние панелей для crash-recovery (T52/S4, docs/13 §2.3);
    /// `None` — без персистентности (юнит-тесты реестра).
    pub panes_state_path: Option<std::path::PathBuf>,
}

impl Default for RegistryConfig {
    fn default() -> Self {
        Self {
            snapshot_budget_bytes: crate::SNAPSHOT_BUDGET,
            systemd_scope: false,
            idle_exit_secs: 1800,
            panes_state_path: None,
        }
    }
}

impl From<&DaemonConfig> for RegistryConfig {
    fn from(cfg: &DaemonConfig) -> Self {
        Self {
            snapshot_budget_bytes: cfg.snapshot_budget_bytes,
            systemd_scope: cfg.systemd_scope,
            idle_exit_secs: cfg.idle_exit_secs,
            panes_state_path: Some(crate::recovery::panes_path(&cfg.socket_path)),
        }
    }
}

/// Получатель кадров одного клиента: очередь на запись + кредитные окна по панелям.
///
/// `SyncSender` с ограниченной очередью: если поток-писатель не успевает, кадр не копится
/// в памяти, а считается потерянным (`dropped_frames`) — и клиент это увидит по `Paused`
/// от [`PanePump`].
#[derive(Debug)]
pub(crate) struct ClientSink {
    id: u64,
    tx: SyncSender<Vec<u8>>,
    pumps: Mutex<HashMap<PaneId, PanePump>>,
    closed: AtomicBool,
    dropped_frames: AtomicU64,
}

impl ClientSink {
    fn new(id: u64, tx: SyncSender<Vec<u8>>) -> Self {
        Self {
            id,
            tx,
            pumps: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
            dropped_frames: AtomicU64::new(0),
        }
    }

    /// Номер клиента (для логов и `detach`).
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Сколько кадров не поместилось в очередь записи.
    pub(crate) fn dropped_frames(&self) -> u64 {
        self.dropped_frames.load(Ordering::Relaxed)
    }

    /// Отправить готовый кадр; `false` — клиент уже отключён или очередь переполнена.
    pub(crate) fn send_frame(&self, bytes: Vec<u8>) -> bool {
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        match self.tx.try_send(bytes) {
            Ok(()) => true,
            Err(_) => {
                self.dropped_frames.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    /// Кадр события (кодирование — только через `vs-ipc`, §4.5).
    pub(crate) fn send_event(&self, event: &Event) -> bool {
        let mut out = Vec::new();
        match encode_event(event, &mut out) {
            Ok(()) => self.send_frame(out),
            Err(_) => false,
        }
    }

    /// Порция вывода панели: батчи ≤ 48 KiB по кредитам, при урезании — `Paused`.
    pub(crate) fn push_data(&self, pane: PaneId, bytes: &[u8]) {
        let out = {
            let mut pumps = lock(&self.pumps);
            let pump = pumps.entry(pane).or_default();
            pump.push(bytes)
        };
        for batch in out.batches {
            self.send_event(&Event::PaneData {
                pane,
                seq: batch.seq,
                bytes: batch.bytes,
            });
        }
        if let Some(dropped_bytes) = out.paused {
            self.send_event(&Event::Paused {
                pane,
                dropped_bytes,
            });
        }
    }

    /// Кредитное подтверждение клиента: досылаем удержанное.
    pub(crate) fn ack(&self, pane: PaneId, bytes: usize) {
        let out = {
            let mut pumps = lock(&self.pumps);
            let pump = pumps.entry(pane).or_default();
            pump.ack(bytes)
        };
        for batch in out.batches {
            self.send_event(&Event::PaneData {
                pane,
                seq: batch.seq,
                bytes: batch.bytes,
            });
        }
        if let Some(dropped_bytes) = out.paused {
            self.send_event(&Event::Paused {
                pane,
                dropped_bytes,
            });
        }
    }

    /// Сколько байтов панелей потеряно для этого клиента суммарно (для лога и `Paused`).
    pub(crate) fn dropped_bytes(&self) -> u64 {
        lock(&self.pumps)
            .values()
            .map(PanePump::dropped_bytes)
            .sum()
    }

    /// Пометить клиента закрытым: новые кадры не отправляются.
    pub(crate) fn mark_closed(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

/// Реестр панелей и подключённых клиентов демона.
#[derive(Debug)]
pub struct SessionRegistry {
    cfg: RegistryConfig,
    log: Arc<Logger>,
    panes: Mutex<HashMap<PaneId, Arc<Pane>>>,
    clients: Mutex<Vec<Arc<ClientSink>>>,
    next_tab: AtomicU32,
    next_client: AtomicU64,
    warnings: Mutex<Vec<String>>,
}

impl SessionRegistry {
    /// Пустой реестр с настройками `cfg`.
    ///
    /// Возвращает `Arc`: панели держат слабую ссылку на реестр для fanout (иначе цикл).
    #[must_use]
    pub fn new(cfg: RegistryConfig, log: Arc<Logger>) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            log,
            panes: Mutex::new(HashMap::new()),
            clients: Mutex::new(Vec::new()),
            next_tab: AtomicU32::new(1),
            next_client: AtomicU64::new(1),
            warnings: Mutex::new(Vec::new()),
        })
    }

    /// Настройки реестра.
    #[must_use]
    pub fn config(&self) -> &RegistryConfig {
        &self.cfg
    }

    /// Бюджет снапшота, приведённый к допустимому (≤ 2 MiB).
    #[must_use]
    pub fn snapshot_budget(&self) -> usize {
        budget_bytes(self.cfg.snapshot_budget_bytes)
    }

    /// Предупреждения деградации (например, недоступный systemd-скоуп).
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        lock(&self.warnings).clone()
    }

    /// Выделить следующий `tab` для панели.
    ///
    /// Ключ кадра — 32 бита: `(tab << 16) | leaf` (`vs_ipc::key_for_pane`), поэтому
    /// `tab > 0xFFFF` коллидировал бы с другой панелью или с `CONTROL_KEY`. По исчерпании
    /// пространства возвращаем явную ошибку, а не усечённый ключ.
    fn alloc_tab(&self) -> Result<u32, Problem> {
        let tab = self.next_tab.fetch_add(1, Ordering::SeqCst);
        if tab > 0xFFFF {
            return Err(Problem {
                code: ProblemCode::TooManyPanes,
                message: format!(
                    "достигнут лимит панелей: ключ кадра 32-битный, tab={tab} вне адресного пространства (макс. 0xFFFF)"
                ),
                retryable: false,
                detail: None,
            });
        }
        Ok(tab)
    }

    /// Создать панель: выделить `PaneId`, запустить PTY и поток-читатель.
    ///
    /// `PaneId` выделяет демон: в `CreatePane` его нет, а `CreatePaneOk` возвращает готовый
    /// идентификатор (ключ кадра = `(tab << 16) | leaf`).
    pub fn create_pane(
        self: &Arc<Self>,
        session_id: &SessionId,
        spec: &PtySpec,
    ) -> Result<PaneId, Problem> {
        let pane = PaneId {
            tab: TabId(self.alloc_tab()?),
            leaf: 0,
        };
        self.spawn_pane(pane, session_id, spec)?;
        Ok(pane)
    }

    /// Запустить панель с выданным `pane` (create_pane выделяет id сам; recovery — нет, T52).
    fn spawn_pane(
        self: &Arc<Self>,
        pane: PaneId,
        session_id: &SessionId,
        spec: &PtySpec,
    ) -> Result<(), Problem> {
        let weak: Weak<Self> = Arc::downgrade(self);
        let session = session_id.clone();
        let sink: PaneSink = Arc::new(move |signal| {
            if let Some(registry) = weak.upgrade() {
                registry.route(pane, &session, signal);
            }
        });

        let (handle, warnings) = Pane::spawn(
            pane,
            session_id.clone(),
            spec,
            self.cfg.systemd_scope,
            sink,
            Arc::clone(&self.log),
        )?;
        for warning in &warnings {
            self.log.warn(warning);
            lock(&self.warnings).push(warning.clone());
        }
        lock(&self.panes).insert(pane, Arc::new(handle));
        self.persist();
        self.log.info(&format!(
            "registry.create_pane pane={pane} session={session_id} panes={}",
            self.panes_count()
        ));
        Ok(())
    }

    /// S4 (docs/13 §2.3): записать живые панели в `panes_state_path` (атомарно).
    /// Вызывается при create/close/exit; ошибка — только warn, демон не падает.
    pub(crate) fn persist(&self) {
        let Some(path) = self.cfg.panes_state_path.clone() else {
            return;
        };
        let records: Vec<crate::recovery::PaneRecord> = lock(&self.panes)
            .values()
            .filter(|pane| pane.is_alive())
            .map(|pane| crate::recovery::PaneRecord {
                pane: pane.id(),
                session_id: pane.session_id().clone(),
                spec: pane.spec().clone(),
            })
            .collect();
        if let Err(error) = crate::recovery::save(&path, &records) {
            self.log.warn(&format!(
                "recovery.persist_failed path={} error={error}",
                path.display()
            ));
        }
    }

    /// S4/T52: восстановить панели из `panes_state_path` после падения демона.
    /// Панели перезапускаются с теми же `PaneId` (клиентская привязка не ломается),
    /// `next_tab` поднимается выше восстановленных, чтобы новые панели не пересекались.
    /// Возвращает число восстановленных панелей.
    pub fn recover(self: &Arc<Self>) -> usize {
        let Some(path) = self.cfg.panes_state_path.clone() else {
            return 0;
        };
        let records = match crate::recovery::load(&path) {
            Ok(records) => records,
            Err(error) => {
                self.log.warn(&format!(
                    "recovery.load_failed path={} error={error}",
                    path.display()
                ));
                return 0;
            }
        };
        let mut max_tab = 0u32;
        let mut recovered = 0usize;
        for record in &records {
            max_tab = max_tab.max(record.pane.tab.0);
            match self.spawn_pane(record.pane, &record.session_id, &record.spec) {
                Ok(()) => {
                    recovered += 1;
                    self.log.info(&format!(
                        "recovery.respawn pane={} session={}",
                        record.pane, record.session_id
                    ));
                }
                Err(problem) => {
                    self.log.warn(&format!(
                        "recovery.respawn_failed pane={} error={problem}",
                        record.pane
                    ));
                }
            }
        }
        if max_tab > 0 {
            self.next_tab.fetch_max(max_tab + 1, Ordering::SeqCst);
        }
        if recovered > 0 {
            self.log.info(&format!("recovery.done panes={recovered}"));
        }
        recovered
    }

    /// Записать байты в PTY панели.
    pub fn write(&self, pane: PaneId, bytes: &[u8]) -> Result<usize, Problem> {
        self.find(pane)?.write(bytes)
    }

    /// Сменить размер панели (`TIOCSWINSZ` ⇒ `SIGWINCH`).
    pub fn resize(&self, pane: PaneId, rows: u16, cols: u16) -> Result<(), Problem> {
        self.find(pane)?.resize(rows, cols)
    }

    /// Снапшот панели с бюджетом из конфигурации.
    pub fn snapshot(&self, pane: PaneId) -> Result<Snapshot, Problem> {
        Ok(self.find(pane)?.snapshot(self.snapshot_budget()))
    }

    /// Закрыть панель: процесс гасится, панель уходит из реестра.
    pub fn close_pane(&self, pane: PaneId) -> Result<ExitInfo, Problem> {
        let handle = lock(&self.panes).remove(&pane).ok_or_else(|| Problem {
            code: ProblemCode::PaneNotFound,
            message: format!("pane {pane} не найдена"),
            retryable: false,
            detail: None,
        })?;
        let exit = handle.close().unwrap_or(ExitInfo {
            code: None,
            signal: None,
        });
        self.persist();
        self.log.info(&format!(
            "registry.close_pane pane={pane} code={:?} signal={:?} panes={}",
            exit.code,
            exit.signal,
            self.panes_count()
        ));
        Ok(exit)
    }

    /// Все панели реестра (живые и завершившиеся) — ответ на `ListPanes`.
    #[must_use]
    pub fn list(&self) -> Vec<PaneInfo> {
        let mut panes: Vec<PaneInfo> = lock(&self.panes).values().map(|pane| pane.info()).collect();
        // Порядок реестра стабилен: `PaneId` = (tab, leaf), а не порядок `HashMap`.
        panes.sort_by_key(|info| (info.pane.tab.0, info.pane.leaf));
        panes
    }

    /// Сколько панелей в реестре.
    #[must_use]
    pub fn panes_count(&self) -> usize {
        lock(&self.panes).len()
    }

    /// Сколько панелей с живым процессом.
    #[must_use]
    pub fn live_panes(&self) -> usize {
        lock(&self.panes)
            .values()
            .filter(|pane| pane.is_alive())
            .count()
    }

    /// Закрыть все панели (`idle_exit_secs`, остановка демона). Возвращает число закрытых.
    pub fn close_all(&self) -> usize {
        let mut handles: Vec<Arc<Pane>> = std::mem::take(&mut *lock(&self.panes))
            .into_values()
            .collect();
        handles.sort_by_key(|pane| (pane.pane().tab.0, pane.pane().leaf));
        let closed = handles.len();
        for handle in handles {
            if let Some(exit) = handle.close() {
                self.log.info(&format!(
                    "registry.close_all pane={} code={:?} signal={:?}",
                    handle.pane(),
                    exit.code,
                    exit.signal
                ));
            }
        }
        closed
    }

    /// Нет клиентов и нет живых панелей — демон может уходить (`idle_exit_secs`).
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.client_count() == 0 && self.live_panes() == 0
    }

    /// Подключить клиента: кадры пойдут в его очередь `tx`.
    pub(crate) fn attach_client(self: &Arc<Self>, tx: SyncSender<Vec<u8>>) -> Arc<ClientSink> {
        let id = self.next_client.fetch_add(1, Ordering::SeqCst);
        let sink = Arc::new(ClientSink::new(id, tx));
        lock(&self.clients).push(Arc::clone(&sink));
        sink
    }

    /// Отключить клиента: его кредитные окна забываются.
    pub(crate) fn detach_client(&self, id: u64) {
        let mut clients = lock(&self.clients);
        clients.retain(|client| client.id() != id);
    }

    /// Сколько клиентов подключено.
    #[must_use]
    pub fn client_count(&self) -> usize {
        lock(&self.clients).len()
    }

    fn find(&self, pane: PaneId) -> Result<Arc<Pane>, Problem> {
        lock(&self.panes).get(&pane).cloned().ok_or(Problem {
            code: ProblemCode::PaneNotFound,
            message: format!("pane {pane} не найдена"),
            retryable: false,
            detail: None,
        })
    }

    fn client_list(&self) -> Vec<Arc<ClientSink>> {
        lock(&self.clients).clone()
    }

    /// Fanout сигнала панели всем клиентам.
    fn route(&self, pane: PaneId, session_id: &SessionId, signal: PaneSignal) {
        // S4: панель умерла — сразу убираем её из файла восстановления,
        // даже если клиентов сейчас нет (crash-recovery не должен перезапускать мёртвую).
        if matches!(signal, PaneSignal::Exit(_)) {
            self.persist();
        }
        let clients = self.client_list();
        if clients.is_empty() {
            return;
        }
        match signal {
            PaneSignal::Data(bytes) => {
                for client in clients {
                    client.push_data(pane, &bytes);
                }
            }
            PaneSignal::Status(status) => {
                for client in clients {
                    client.send_event(&Event::PaneStatus {
                        pane,
                        session_id: session_id.clone(),
                        status: status.clone(),
                    });
                }
            }
            PaneSignal::Exit(exit) => {
                for client in clients {
                    client.send_event(&Event::PaneExited { pane, exit });
                }
            }
        }
    }
}

/// Мьютекс без паники на отравлении.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[cfg(test)]
mod reconnect {
    use super::*;
    use crate::testkit::{bash_spec, config_in, wait_event, TempDir, TestDaemon, WAIT};
    use std::time::Duration;
    use vs_ipc::{DaemonClient, IpcError, Request, Response};

    const CALL: Duration = Duration::from_secs(5);

    fn create_bash(client: &mut DaemonClient, session: &str) -> PaneId {
        match client
            .call(
                Request::CreatePane {
                    session_id: session.to_owned(),
                    spec: bash_spec(24, 80),
                },
                CALL,
            )
            .expect("панель создаётся")
        {
            Response::PaneCreated { pane } => pane,
            other => panic!("ожидали PaneCreated, получили {other:?}"),
        }
    }

    fn list(client: &mut DaemonClient) -> Vec<PaneInfo> {
        match client.call(Request::ListPanes, CALL).expect("list panes") {
            Response::Panes(panes) => panes,
            other => panic!("ожидали Panes, получили {other:?}"),
        }
    }

    #[test]
    fn pane_survives_client_and_is_listed_after_reconnect() {
        let dir = TempDir::new("reconnect");
        let mut daemon = TestDaemon::start(config_in(&dir));

        // Первый клиент создаёт панель и получает вывод.
        let mut first = daemon.client();
        let mut events = first.events();
        let pane = create_bash(&mut first, "session-reconnect");
        let pid = list(&mut first)[0].pid;
        first
            .call(
                Request::Write {
                    pane,
                    bytes: b"echo first\n".to_vec(),
                },
                CALL,
            )
            .expect("запись");
        wait_event(
            "PaneData first",
            WAIT,
            || events.try_recv().ok(),
            |event| matches!(event, vs_ipc::Event::PaneData { bytes, .. } if String::from_utf8_lossy(bytes).contains("first")),
        );

        // Клиент уходит: DoD-5 — панель не должна умереть.
        first.close();
        let panes = list(&mut daemon.client());
        assert_eq!(panes.len(), 1, "панель осталась в реестре: {panes:?}");
        assert_eq!(panes[0].pane, pane);
        assert_eq!(panes[0].pid, pid, "тот же процесс, не перезапуск");
        assert!(panes[0].alive, "процесс жив после отключения клиента");

        // Второй клиент видит панель и продолжает с того же экрана.
        let mut second = daemon.client();
        let mut events = second.events();
        second
            .call(
                Request::Write {
                    pane,
                    bytes: b"echo second\n".to_vec(),
                },
                CALL,
            )
            .expect("ввод уходит в ту же панель");
        wait_event(
            "PaneData second",
            WAIT,
            || events.try_recv().ok(),
            |event| matches!(event, vs_ipc::Event::PaneData { bytes, .. } if String::from_utf8_lossy(bytes).contains("second")),
        );
        match second
            .call(Request::Snapshot { pane }, CALL)
            .expect("снапшот после реконнекта")
        {
            Response::Snapshot { snapshot } => {
                let mut replay = vs_termstate::TerminalState::new(snapshot.rows, snapshot.cols);
                replay.feed(&snapshot.ansi);
                let text = replay.screen_text();
                assert!(text.contains("first"), "экран пережил реконнект: {text:?}");
            }
            other => panic!("ожидали Snapshot, получили {other:?}"),
        }

        second
            .call(Request::Close { pane }, CALL)
            .expect("панель закрывается");
        assert!(
            list(&mut second).is_empty(),
            "закрытая панель ушла из реестра"
        );
        daemon.shutdown();
    }

    #[test]
    fn exited_pane_stays_listed_as_not_alive() {
        let dir = TempDir::new("reconnect-exit");
        let mut daemon = TestDaemon::start(config_in(&dir));
        let mut client = daemon.client();
        let mut spec = bash_spec(24, 80);
        spec.program = "/bin/sh".to_owned();
        spec.args = vec!["-c".to_owned(), "exit 3".to_owned()];
        let pane = match client
            .call(
                Request::CreatePane {
                    session_id: "session-exit".to_owned(),
                    spec,
                },
                CALL,
            )
            .expect("панель создаётся")
        {
            Response::PaneCreated { pane } => pane,
            other => panic!("ожидали PaneCreated, получили {other:?}"),
        };
        // Один клиент на весь тест: каждый новый `client()` держал бы поток-читатель.
        crate::testkit::wait_until(
            "процесс панели завершился",
            WAIT,
            || {
                let panes = list(&mut client);
                panes.first().is_some_and(|info| !info.alive)
            },
        );
        let panes = list(&mut client);
        assert_eq!(
            panes.len(),
            1,
            "панель остаётся видимой (для --resume): {panes:?}"
        );
        assert_eq!(panes[0].pane, pane);
        assert!(!panes[0].alive, "процесс уже завершился");
        daemon.shutdown();
    }

    #[test]
    fn close_all_closes_every_pane() {
        let registry = SessionRegistry::new(RegistryConfig::default(), Arc::new(Logger::silent()));
        let first = registry
            .create_pane(&"session-a".to_owned(), &bash_spec(24, 80))
            .expect("первая панель");
        let second = registry
            .create_pane(&"session-b".to_owned(), &bash_spec(24, 80))
            .expect("вторая панель");
        assert_ne!(first, second, "каждой панели свой ключ");
        assert_eq!(registry.panes_count(), 2);
        assert_eq!(registry.live_panes(), 2);
        assert!(!registry.is_idle(), "живые панели не дают демону уйти");
        assert!(registry.warnings().is_empty());

        assert_eq!(registry.close_all(), 2);
        assert_eq!(registry.panes_count(), 0);
        assert_eq!(registry.live_panes(), 0);
        assert!(registry.is_idle());
        assert!(matches!(
            registry.write(first, b"x"),
            Err(Problem {
                code: ProblemCode::PaneNotFound,
                ..
            })
        ));
    }

    #[test]
    fn unknown_pane_is_typed_error() {
        let registry = SessionRegistry::new(RegistryConfig::default(), Arc::new(Logger::silent()));
        let ghost = PaneId {
            tab: TabId(42),
            leaf: 0,
        };
        match registry.snapshot(ghost) {
            Err(problem) => assert_eq!(problem.code, ProblemCode::PaneNotFound),
            Ok(_) => panic!("снапшот несуществующей панели невозможен"),
        }
        match registry.close_pane(ghost) {
            Err(problem) => assert_eq!(problem.code, ProblemCode::PaneNotFound),
            Ok(_) => panic!("закрытие несуществующей панели — ошибка"),
        }
    }

    #[test]
    fn wrong_pane_never_breaks_connection() {
        let dir = TempDir::new("reconnect-ghost");
        let mut daemon = TestDaemon::start(config_in(&dir));
        let mut client = daemon.client();
        let ghost = PaneId {
            tab: TabId(99),
            leaf: 0,
        };
        match client.call(
            Request::Write {
                pane: ghost,
                bytes: b"x".to_vec(),
            },
            CALL,
        ) {
            Err(IpcError::Remote { code, .. }) => assert_eq!(code, "pane_not_found"),
            other => panic!("ожидали Remote, получили {other:?}"),
        }
        // Соединение живо: следующий запрос обслуживается.
        assert!(list(&mut client).is_empty());
        daemon.shutdown();
    }
}

#[cfg(test)]
mod tab_limit {
    //! S1 (docs/13 §2.3): ключ кадра 32-битный, `tab > 0xFFFF` обязан отказывать,
    //! а не коллидировать. Здесь — чистый тест `alloc_tab` без PTY.

    use super::*;
    use std::collections::HashSet;
    use vs_ipc::key_for_pane;

    #[test]
    fn alloc_tab_refuses_beyond_16bit_and_keys_stay_unique() {
        let registry = SessionRegistry::new(RegistryConfig::default(), Arc::new(Logger::silent()));
        let mut keys = HashSet::new();
        let mut ok = 0usize;
        let mut refused = 0usize;
        for _ in 0..70_000 {
            match registry.alloc_tab() {
                Ok(tab) => {
                    ok += 1;
                    let pane = PaneId {
                        tab: TabId(tab),
                        leaf: 0,
                    };
                    assert!(keys.insert(key_for_pane(pane)), "дубль ключа для tab={tab}");
                }
                Err(problem) => {
                    refused += 1;
                    assert_eq!(problem.code, ProblemCode::TooManyPanes);
                    assert!(!problem.retryable);
                }
            }
        }
        // tab начинаются с 1: доступны 1..=0xFFFF, дальше — отказ.
        assert_eq!(ok, 0xFFFF);
        assert_eq!(refused, 70_000 - 0xFFFF);
        assert_eq!(keys.len(), ok);
    }

    #[test]
    fn key_for_pane_boundary_is_injective() {
        // границы: последний валидный tab и leaf=0xFFFF не пересекаются с CONTROL_KEY
        let edge = [
            PaneId {
                tab: TabId(1),
                leaf: 0,
            },
            PaneId {
                tab: TabId(0xFFFF),
                leaf: 0,
            },
            PaneId {
                tab: TabId(0xFFFF),
                leaf: 0xFFFF,
            },
        ];
        let keys: HashSet<u32> = edge.iter().map(|&p| key_for_pane(p)).collect();
        assert_eq!(keys.len(), edge.len());
        assert!(keys.iter().all(|&k| k != vs_ipc::wire::CONTROL_KEY));
    }
}

#[cfg(test)]
mod crash_recovery {
    //! S4/T52 (docs/13 §2.3): после падения демона панели восстанавливаются
    //! из panes.json с теми же PaneId и новым pid процесса.

    use super::*;
    use crate::testkit::{bash_spec, config_in, TempDir};

    #[test]
    fn crash_recovery_respawns_panels_with_same_ids() {
        let dir = TempDir::new("recovery");
        let cfg = config_in(&dir);
        let state_path = crate::recovery::panes_path(&cfg.socket_path);

        let (pane, first_pid) = {
            // «Демон A»: панель создана, файл состояния записан, затем «авария» —
            // drop без штатного serve/shutdown (panes.json при этом остаётся).
            let bound = crate::BoundDaemon::bind(cfg.clone()).expect("первый демон поднимается");
            let registry = Arc::clone(bound.registry());
            let pane = registry
                .create_pane(&"recover-me".to_string(), &bash_spec(24, 80))
                .expect("панель создаётся");
            let first_pid = bound.registry().list()[0].pid;
            assert!(state_path.exists(), "panes.json записан при create_pane");
            (pane, first_pid)
            // bound дропается здесь — имитация kill -9 (файл состояния не чищается)
        };

        // Демон B на том же сокете: recovery подхватывает запись.
        let bound = crate::BoundDaemon::bind(cfg.clone()).expect("второй демон поднимается");
        let panes = bound.registry().list();
        assert_eq!(panes.len(), 1, "панель восстановлена");
        assert_eq!(
            panes[0].pane, pane,
            "PaneId сохранён — привязка клиента не ломается"
        );
        assert_eq!(panes[0].session_id, "recover-me");
        assert!(panes[0].alive, "процесс перезапущен и жив");
        assert_ne!(panes[0].pid, first_pid, "это новый процесс, не старый pid");
        drop(bound);
    }

    #[test]
    fn clean_shutdown_leaves_empty_recovery_file() {
        let dir = TempDir::new("recovery-clean");
        let cfg = config_in(&dir);
        let state_path = crate::recovery::panes_path(&cfg.socket_path);
        let mut daemon = crate::testkit::TestDaemon::start(cfg);
        let mut client = daemon.client();
        let pane = match client
            .call(
                vs_ipc::Request::CreatePane {
                    session_id: "clean-exit".to_string(),
                    spec: bash_spec(24, 80),
                },
                std::time::Duration::from_secs(5),
            )
            .unwrap()
        {
            vs_ipc::Response::PaneCreated { pane } => pane,
            other => panic!("ожидали PaneCreated, получили {other:?}"),
        };
        assert!(!crate::recovery::load(&state_path).unwrap().is_empty());
        daemon.shutdown(); // штатное завершение: serve() → close_all + persist()
        assert!(
            crate::recovery::load(&state_path).unwrap().is_empty(),
            "после штатного выключения файл пуст — recovery не сработает"
        );
        let _ = pane;
    }
}
