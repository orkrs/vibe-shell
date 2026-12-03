//! Реестр панелей: PTY, поток-читатель на панель, `Write`/`Resize`/`Close` (T17).
//!
//! [`Pane`] — это один процесс в PTY и ровно один поток-читатель (инвариант §4.6 (2)).
//! Запись в PTY идёт под мьютексом писателя, чтение — никогда не блокирует запись: у читателя
//! свой дубль master-fd (`vs_pty::PtyProcess::take_reader`).
//!
//! Порядок в потоке-читателе жёсткий и важен для T18:
//!
//! 1. `TerminalState::feed(bytes)` — экран и статус обновляются **до** fanout;
//! 2. `PaneSignal::Status` — статус уходит клиентам сразу после `feed`;
//! 3. `PaneSignal::Data` — те же самые байты, без фильтрации (OSC режет TERM, не демон).
//!
//! Панель без клиента продолжает наполнять экран и снапшот (§4.6 (3)): sink — это fanout
//! реестра, а не конкретное соединение.
//!
//! Закрытие идемпотентно и не паникует: [`Pane::close`] гасит процесс, забирает код возврата,
//! один раз эмитит [`PaneSignal::Exit`] и после этого отвечает тем же `ExitInfo`.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use vs_model::{ObservedStatus, PaneId, Problem, ProblemCode, PtySpec, SessionId};
use vs_pty::{ExitInfo, PtyConfig, PtyError, PtyProcess, TermSize};
use vs_termstate::{Snapshot, TerminalState};

use crate::status::{pane_status, StatusGate};
use crate::Logger;

/// Размер порции чтения из PTY: 48 KiB, как у референса (факт §4, docs/03 §4).
pub const READ_CHUNK: usize = 48 * 1024;

/// Сколько по умолчанию ждём завершения потока-читателя в [`Pane::join_reader`].
pub const READER_JOIN_TIMEOUT: Duration = Duration::from_secs(2);

/// Сколько ждём код возврата после EOF на master: ядро может отдать EOF на master чуть раньше,
/// чем процесс станет зомби и `try_wait` его увидит. Без этого ожидания `PaneExited` иногда
/// приходил с `code: None` — это гонка, а не отсутствие кода.
const EXIT_WAIT: Duration = Duration::from_secs(2);

/// Сигнал панели, который получает fanout реестра (в тестах — канал).
#[derive(Clone, Debug)]
pub enum PaneSignal {
    /// Сырые байты PTY без фильтрации: их получают клиенты как `PaneData`.
    Data(Vec<u8>),
    /// Разрешённый статус с источником: клиенты получают его как `PaneStatus`.
    Status(ObservedStatus),
    /// Процесс завершился: клиенты получают `PaneExited`, запись уходит в реестр.
    Exit(ExitInfo),
}

/// Получатель сигналов панели. Вызывается из потока-читателя, поэтому `Fn + Send + Sync`.
pub type PaneSink = Arc<dyn Fn(PaneSignal) + Send + Sync + 'static>;

/// Общее состояние панели: его делят [`Pane`] и поток-читатель.
///
/// `Debug` вручную: `PtyProcess`, `Write`-объект и `TerminalState` его не реализуют, а отладочная
/// печать панели всё равно нужна (pid, размер, живость) — её отдаёт [`Pane`].
struct PaneShared {
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    process: Mutex<Option<PtyProcess>>,
    screen: Mutex<TerminalState>,
    gate: Mutex<StatusGate>,
    size: Mutex<TermSize>,
    exit: Mutex<Option<ExitInfo>>,
    alive: AtomicBool,
    finished: AtomicBool,
    /// `close()` уже начал гасить процесс: читатель на EOF не эмитит свой `Exit`,
    /// а берёт код возврата, сохранённый `close()` (S5, docs/13 §2.3).
    closing: AtomicBool,
    /// Сериализует цепочку «closing → kill → wait → save exit → finish» между
    /// `close()` и потоком-читателем, чтобы `Exit` эмитился ровно один раз с реальным кодом.
    exit_lock: Mutex<()>,
}

/// Одна панель: процесс в PTY, его экран и поток-читатель.
pub struct Pane {
    pane: PaneId,
    session_id: SessionId,
    /// Спек процесса — нужен для crash-recovery (respawn с тем же argv, T52/S4).
    spec: PtySpec,
    pid: u32,
    shared: Arc<PaneShared>,
    sink: PaneSink,
    log: Arc<Logger>,
    reader: Mutex<Option<JoinHandle<()>>>,
}

impl Pane {
    /// Запустить `spec.program` в PTY и поток-читатель, который кормит экран и `sink`.
    ///
    /// `systemd_scope = true` пытается поставить транзиентный юнит на панель (R-1, SP-2); пока
    /// `vs-pty` его не умеет, панель стартует в `Setsid`, а причина возвращается в
    /// `warnings` — §4.6 инвариант (5) требует именно деградацию с предупреждением, не отказ.
    pub fn spawn(
        pane: PaneId,
        session_id: SessionId,
        spec: &PtySpec,
        systemd_scope: bool,
        sink: PaneSink,
        log: Arc<Logger>,
    ) -> Result<(Self, Vec<String>), Problem> {
        let mut warnings = Vec::new();
        let mut cfg = PtyConfig::from_spec(spec);
        if systemd_scope {
            cfg.detach = vs_pty::Detach::SystemdScope {
                unit: format!("vibe-shell-pane-{}.scope", pane),
            };
        }
        let mut process = match PtyProcess::spawn(cfg.clone()) {
            Ok(process) => process,
            Err(PtyError::NotSupported(reason)) => {
                warnings.push(format!(
                    "systemd_scope недоступен ({reason}) — панель {pane} в Setsid"
                ));
                cfg.detach = vs_pty::Detach::Setsid;
                PtyProcess::spawn(cfg).map_err(|error| spawn_problem(pane, spec, error))?
            }
            Err(error) => return Err(spawn_problem(pane, spec, error)),
        };

        let pid = process.pid();
        let reader = process
            .take_reader()
            .map_err(|error| spawn_problem(pane, spec, error))?;
        let writer = process
            .writer()
            .map_err(|error| spawn_problem(pane, spec, error))?;

        let shared = Arc::new(PaneShared {
            writer: Mutex::new(Some(writer)),
            process: Mutex::new(Some(process)),
            screen: Mutex::new(TerminalState::new(spec.rows, spec.cols)),
            gate: Mutex::new(StatusGate::new()),
            size: Mutex::new(TermSize {
                rows: spec.rows,
                cols: spec.cols,
            }),
            exit: Mutex::new(None),
            alive: AtomicBool::new(true),
            finished: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            exit_lock: Mutex::new(()),
        });

        let thread_shared = Arc::clone(&shared);
        let thread_sink = Arc::clone(&sink);
        let thread_log = Arc::clone(&log);
        let thread_session = session_id.clone();
        let handle = std::thread::Builder::new()
            .name(format!("vsd-pane-{pane}"))
            .spawn(move || {
                reader_loop(
                    reader,
                    thread_shared,
                    thread_sink,
                    thread_log,
                    pane,
                    thread_session,
                );
            })
            .map_err(|error| Problem {
                code: ProblemCode::SpawnFailed,
                message: format!("pane {pane}: поток-читатель: {error}"),
                retryable: true,
                detail: Some(error.to_string()),
            })?;

        log.info(&format!(
            "pane.spawn pane={pane} session={session_id} pid={pid} rows={} cols={} detach_setsid={}",
            spec.rows, spec.cols, spec.detach
        ));
        Ok((
            Self {
                pane,
                session_id,
                spec: spec.clone(),
                pid,
                shared,
                sink,
                log,
                reader: Mutex::new(Some(handle)),
            },
            warnings,
        ))
    }

    /// Идентификатор панели (`(tab << 16) | leaf`).
    #[must_use]
    pub fn pane(&self) -> PaneId {
        self.pane
    }

    /// Сессия Vibe, к которой относится панель.
    #[must_use]
    pub fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    /// pid непосредственного ребёнка PTY.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Запись реестра для `PanesList`.
    #[must_use]
    pub fn info(&self) -> vs_ipc::PaneInfo {
        let size = *lock(&self.shared.size);
        vs_ipc::PaneInfo {
            pane: self.pane,
            session_id: self.session_id.clone(),
            pid: self.pid,
            rows: size.rows,
            cols: size.cols,
            alive: self.is_alive(),
        }
    }

    /// Идентификатор панели (для recovery-записей, T52).
    #[must_use]
    pub fn id(&self) -> PaneId {
        self.pane
    }

    /// Спек процесса (для recovery-записей, T52).
    #[must_use]
    pub fn spec(&self) -> &PtySpec {
        &self.spec
    }

    /// Записать байты клавиатуры/вставки в PTY. Возвращает число записанных байтов.
    ///
    /// Панель после закрытия отвечает типизированной ошибкой, а не паникой.
    pub fn write(&self, bytes: &[u8]) -> Result<usize, Problem> {
        let mut writer = lock(&self.shared.writer);
        let Some(writer) = writer.as_mut() else {
            return Err(Problem {
                code: ProblemCode::PaneNotFound,
                message: format!("pane {} закрыта", self.pane),
                retryable: false,
                detail: None,
            });
        };
        writer.write_all(bytes).map_err(|error| Problem {
            code: ProblemCode::Io,
            message: format!("pane {}: запись в PTY: {error}", self.pane),
            retryable: true,
            detail: Some(error.to_string()),
        })?;
        writer.flush().map_err(|error| Problem {
            code: ProblemCode::Io,
            message: format!("pane {}: flush PTY: {error}", self.pane),
            retryable: true,
            detail: Some(error.to_string()),
        })?;
        Ok(bytes.len())
    }

    /// Сменить размер PTY (`TIOCSWINSZ`) и экрана. `SIGWINCH` отправляет ядро (`vs-pty`).
    pub fn resize(&self, rows: u16, cols: u16) -> Result<(), Problem> {
        let size = TermSize { rows, cols };
        {
            let mut process = lock(&self.shared.process);
            match process.as_mut() {
                Some(process) => process.resize(size).map_err(|error| Problem {
                    code: ProblemCode::Io,
                    message: format!("pane {}: resize: {error}", self.pane),
                    retryable: true,
                    detail: Some(error.to_string()),
                })?,
                None => {
                    return Err(Problem {
                        code: ProblemCode::PaneNotFound,
                        message: format!("pane {} закрыта", self.pane),
                        retryable: false,
                        detail: None,
                    })
                }
            }
        }
        *lock(&self.shared.size) = size;
        lock(&self.shared.screen).resize(rows, cols);
        // Размер экрана изменился — старый дедуп статуса больше не актуален.
        lock(&self.shared.gate).reset();
        Ok(())
    }

    /// Видимый текст экрана (для тестов и диагностики; клиенту уходит снапшот).
    #[must_use]
    pub fn screen_text(&self) -> String {
        lock(&self.shared.screen).screen_text()
    }

    /// Снапшот экрана с бюджетом `budget_bytes` (§4.3, [`Snapshot`]).
    #[must_use]
    pub fn snapshot(&self, budget_bytes: usize) -> Snapshot {
        crate::snapshot::pane_snapshot(&self.shared.screen, budget_bytes)
    }

    /// Жив ли процесс панели.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.shared.alive.load(Ordering::SeqCst)
    }

    /// Код возврата, если процесс уже завершился.
    #[must_use]
    pub fn exit(&self) -> Option<ExitInfo> {
        *lock(&self.shared.exit)
    }

    /// Закрыть панель: погасить процесс, дождаться кода возврата, один раз эмитить `Exit`.
    ///
    /// Идемпотентно: повторный вызов возвращает тот же `ExitInfo` и ничего не эмитит.
    pub fn close(&self) -> Option<ExitInfo> {
        if let Some(mut writer) = lock(&self.shared.writer).take() {
            let _ = writer.flush();
        }
        // S5 (docs/13 §2.3): closing выставляем под exit_lock ДО kill — поток-читатель,
        // увидевший EOF, возьмёт сохранённый здесь код возврата вместо `ExitInfo{None,None}`.
        let exit = {
            let _guard = lock(&self.shared.exit_lock);
            self.shared.closing.store(true, Ordering::SeqCst);
            let mut process = lock(&self.shared.process);
            match process.take() {
                Some(mut process) => {
                    if let Err(error) = process.kill() {
                        self.log.warn(&format!(
                            "pane.kill_failed pane={} error={error}",
                            self.pane
                        ));
                    }
                    // S3: wait с дедлайном — D-state процесс не должен вешать close() навсегда.
                    let info = process.wait_blocking_timeout(EXIT_WAIT);
                    *lock(&self.shared.exit) = Some(info);
                    Some(info)
                }
                None => *lock(&self.shared.exit),
            }
        };
        finish(&self.shared, &self.sink, &self.log, exit);
        // Поток-читатель завершится сам: slave закрыт, `read` даёт EIO/0. Ждать его здесь
        // нельзя — закрытие панели не должно зависеть от чужого планировщика; для диагностики
        // есть [`Pane::join_reader`].
        self.exit()
    }

    /// Дождаться конца потока-читателя (диагностика и `close_all` в тестах).
    pub fn join_reader(&self, timeout: Duration) -> bool {
        let handle = lock(&self.reader).take();
        let Some(handle) = handle else {
            return true;
        };
        let deadline = std::time::Instant::now() + timeout;
        while !handle.is_finished() {
            if std::time::Instant::now() >= deadline {
                lock(&self.reader).replace(handle);
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = handle.join();
        true
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        // Демон закрывает панели явно, но панель не должна переживать свой `Pane`-объект:
        // иначе тест (или падение реестра) оставил бы живой процесс. Закрытие идемпотентно.
        let _ = self.close();
    }
}

impl std::fmt::Debug for Pane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pane")
            .field("pane", &self.pane)
            .field("session_id", &self.session_id)
            .field("pid", &self.pid)
            .field("alive", &self.is_alive())
            .finish_non_exhaustive()
    }
}

/// Поток-читатель панели: `feed` → статус → байты → (на EOF) `Exit`.
fn reader_loop(
    mut reader: Box<dyn Read + Send>,
    shared: Arc<PaneShared>,
    sink: PaneSink,
    log: Arc<Logger>,
    pane: PaneId,
    session_id: SessionId,
) {
    let mut buf = vec![0_u8; READ_CHUNK];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let bytes = &buf[..n];
                // (1) Экран и статус — строго до fanout, иначе клиент увидит байты без статуса.
                let status = {
                    let mut screen = lock(&shared.screen);
                    let signals = screen.feed(bytes);
                    if !signals.is_empty() {
                        log.info(&format!(
                            "pane.signal pane={pane} session={session_id} count={}",
                            signals.len()
                        ));
                    }
                    let mut gate = lock(&shared.gate);
                    pane_status(&screen, &mut gate)
                };
                // (2) Статус, (3) байты.
                if let Some(status) = status {
                    sink(PaneSignal::Status(status));
                }
                sink(PaneSignal::Data(bytes.to_vec()));
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => {
                log.warn(&format!("pane.read_failed pane={pane} error={error}"));
                break;
            }
        }
    }
    let exit = {
        // S5: вся цепочка под exit_lock, чтобы с `close()` не было гонки за `finished`.
        let _guard = lock(&shared.exit_lock);
        if shared.closing.load(Ordering::SeqCst) {
            // close() уже гасит процесс — берём его код возврата (или None, если он ещё в wait).
            *lock(&shared.exit)
        } else {
            poll_exit(&shared, EXIT_WAIT)
        }
    };
    finish(&shared, &sink, &log, exit);
}

/// Дождаться кода возврата: `try_wait` в цикле с дедлайном.
///
/// S5 (docs/13 §2.3): мьютекс `process` захватывается только на один `try_wait`,
/// а не на весь цикл — иначе `resize`/`close` блокировались бы до 2 с. На каждой
/// итерации проверяем `closing`: если `close()` начал гасить процесс, выходим сразу.
fn poll_exit(shared: &PaneShared, timeout: Duration) -> Option<ExitInfo> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if shared.closing.load(Ordering::SeqCst) {
            return *lock(&shared.exit);
        }
        let result = {
            let mut process = lock(&shared.process);
            match process.as_mut() {
                Some(process) => process.try_wait(),
                // close() забрал процесс — его код возврата уже в shared.exit
                None => return *lock(&shared.exit),
            }
        };
        match result {
            Ok(Some(info)) => return Some(info),
            Ok(None) => {}
            Err(_) => return *lock(&shared.exit),
        }
        if std::time::Instant::now() >= deadline {
            return *lock(&shared.exit);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Единственная точка эмита `Exit`: гарантирует ровно одно событие на панель.
fn finish(shared: &PaneShared, sink: &PaneSink, log: &Logger, exit: Option<ExitInfo>) {
    if shared.finished.swap(true, Ordering::SeqCst) {
        return;
    }
    // S5: предпочитаем реальный код возврата, сохранённый close(), «пустому» из читателя.
    let exit = exit.or(*lock(&shared.exit)).unwrap_or(ExitInfo {
        code: None,
        signal: None,
    });
    shared.alive.store(false, Ordering::SeqCst);
    *lock(&shared.exit) = Some(exit);
    log.info(&format!(
        "pane.finish code={:?} signal={:?}",
        exit.code, exit.signal
    ));
    sink(PaneSignal::Exit(exit));
}

fn spawn_problem(pane: PaneId, spec: &PtySpec, error: PtyError) -> Problem {
    let code = if matches!(&error, PtyError::Spawn { .. }) {
        ProblemCode::SpawnFailed
    } else {
        ProblemCode::Io
    };
    Problem {
        code,
        message: format!("pane {pane}: {}: {error}", spec.program),
        retryable: true,
        detail: Some(error.to_string()),
    }
}

/// Мьютекс без паники на отравлении: демон не должен умирать из-за чужой паники.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{bash_spec, collector, TempDir, WAIT};
    use vs_model::TabId;

    fn pane_id(tab: u32) -> PaneId {
        PaneId {
            tab: TabId(tab),
            leaf: 0,
        }
    }

    fn session() -> SessionId {
        "11111111-2222-3333-4444-555555555555".to_owned()
    }

    fn spawn_bash(rows: u16, cols: u16) -> (Pane, crate::testkit::Collector, TempDir) {
        let dir = TempDir::new("pane-bash");
        let (sink, collector) = collector();
        let (pane, warnings) = Pane::spawn(
            pane_id(1),
            session(),
            &bash_spec(rows, cols),
            false,
            sink,
            Arc::new(Logger::silent()),
        )
        .expect("bash стартует в PTY");
        assert!(
            warnings.is_empty(),
            "systemd_scope не запрашивали: {warnings:?}"
        );
        (pane, collector, dir)
    }

    #[test]
    fn bash_echo_roundtrip() {
        let (pane, mut collector, _dir) = spawn_bash(24, 80);
        assert!(pane.info().alive, "панель жива сразу после старта");
        assert!(pane.pid() > 0);

        pane.write(b"echo hi\n").expect("ввод уходит в PTY");
        let data = collector.wait_data_containing("hi", WAIT);
        assert!(
            String::from_utf8_lossy(&data).contains("hi"),
            "PaneData обязан содержать вывод echo: {:?}",
            String::from_utf8_lossy(&data)
        );
        assert!(pane.is_alive());
        assert!(pane.close().is_some(), "закрытие даёт код возврата");
    }

    #[test]
    fn close_emits_exit_event_once() {
        let (pane, mut collector, _dir) = spawn_bash(24, 80);
        let first = pane.close().expect("код возврата есть");
        let event = collector.wait_for("PaneExited", WAIT, |signal| {
            matches!(signal, PaneSignal::Exit(_))
        });
        match event {
            PaneSignal::Exit(exit) => assert_eq!(exit, first, "событие и close() согласованы"),
            other => panic!("ожидали Exit, получили {other:?}"),
        }
        assert!(!pane.is_alive());

        // Второй close идемпотентен: ни паники, ни второго события.
        assert_eq!(pane.close(), Some(first));
        assert!(
            !collector
                .drain()
                .iter()
                .any(|signal| matches!(signal, PaneSignal::Exit(_))),
            "ровно одно PaneExited"
        );
        assert!(
            pane.write(b"x").is_err(),
            "запись в закрытую панель — ошибка, не паника"
        );
    }

    #[test]
    fn resize_sends_sigwinch_and_updates_state() {
        let (pane, mut collector, _dir) = spawn_bash(24, 80);
        pane.resize(40, 120).expect("resize проходит");
        assert_eq!((pane.info().rows, pane.info().cols), (40, 120));

        pane.write(b"stty size\n").expect("ввод уходит");
        let text = collector.wait_data_containing("40 120", WAIT);
        assert!(
            String::from_utf8_lossy(&text).contains("40 120"),
            "stty size подтверждает SIGWINCH: {:?}",
            String::from_utf8_lossy(&text)
        );
        assert_eq!(pane.snapshot(1024 * 1024).rows, 40);
    }

    #[test]
    fn osc7501_from_pane_becomes_status_before_data() {
        let dir = TempDir::new("pane-status");
        // Записывающий sink: нужен порядок сигналов, а не только их наличие.
        let seen: Arc<Mutex<Vec<PaneSignal>>> = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        let sink: PaneSink = Arc::new(move |signal| {
            let mut log = match recorded.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            log.push(signal);
        });
        // Программа печатает маркер блокировки одним write, чтобы чанк был целым.
        let spec = PtySpec {
            program: "/bin/sh".to_owned(),
            args: vec![
                "-c".to_owned(),
                "printf 'A\\033]7501;state=blocked:kind=permission\\033\\\\B'; sleep 5".to_owned(),
            ],
            cwd: dir.path().to_string_lossy().into_owned(),
            env: vec![("TERM".to_owned(), "xterm-256color".to_owned())],
            rows: 24,
            cols: 80,
            detach: true,
        };
        let (pane, _warnings) = Pane::spawn(
            pane_id(2),
            session(),
            &spec,
            false,
            sink,
            Arc::new(Logger::silent()),
        )
        .expect("sh стартует");

        // Ждём и статус, и байты с маркером «B» — порядок проверяем по журналу сигналов.
        crate::testkit::wait_until("статус и байты панели", WAIT, || {
            let log = match seen.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            let has_status = log.iter().any(|s| matches!(s, PaneSignal::Status(_)));
            let has_bytes = log.iter().any(|s| {
                matches!(s, PaneSignal::Data(bytes) if String::from_utf8_lossy(bytes).contains('B'))
            });
            has_status && has_bytes
        });

        let log = match seen.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let status_index = log
            .iter()
            .position(|signal| matches!(signal, PaneSignal::Status(_)))
            .expect("статус есть");
        let data_index = log
            .iter()
            .position(|signal| {
                matches!(signal, PaneSignal::Data(bytes) if String::from_utf8_lossy(bytes).contains('B'))
            })
            .expect("байты есть");
        assert!(
            status_index < data_index,
            "инвариант T18: feed (и статус) строго до fanout байтов: {log:?}"
        );
        match &log[status_index] {
            PaneSignal::Status(observed) => {
                assert!(
                    observed.is_blocked(),
                    "state=blocked даёт Blocked: {observed:?}"
                );
                assert_eq!(
                    observed.status,
                    vs_model::SessionStatus::Blocked {
                        kind: vs_model::BlockKind::Permission,
                    }
                );
            }
            other => panic!("ожидали Status, получили {other:?}"),
        }
        drop(log);
        pane.close();
    }

    #[test]
    fn program_exit_reports_code() {
        let dir = TempDir::new("pane-exit");
        let (sink, mut collector) = collector();
        let mut spec = bash_spec(24, 80);
        spec.program = "/bin/sh".to_owned();
        spec.args = vec!["-c".to_owned(), "exit 7".to_owned()];
        spec.cwd = dir.path().to_string_lossy().into_owned();
        let (pane, _warnings) = Pane::spawn(
            pane_id(3),
            session(),
            &spec,
            false,
            sink,
            Arc::new(Logger::silent()),
        )
        .expect("sh стартует");

        let event = collector.wait_for("PaneExited", WAIT, |signal| {
            matches!(signal, PaneSignal::Exit(_))
        });
        match event {
            PaneSignal::Exit(exit) => assert_eq!(exit.code, Some(7), "код возврата 7: {exit:?}"),
            other => panic!("ожидали Exit, получили {other:?}"),
        }
        assert!(!pane.is_alive());
        assert!(
            pane.join_reader(READER_JOIN_TIMEOUT),
            "поток-читатель завершился"
        );
    }

    #[test]
    fn systemd_scope_degrades_to_setsid_with_warning() {
        let dir = TempDir::new("pane-scope");
        let (sink, _collector) = collector();
        let mut spec = bash_spec(24, 80);
        spec.cwd = dir.path().to_string_lossy().into_owned();
        let (pane, warnings) = Pane::spawn(
            pane_id(4),
            session(),
            &spec,
            true,
            sink,
            Arc::new(Logger::silent()),
        )
        .expect("панель стартует даже без systemd-скоупа");
        assert_eq!(
            warnings.len(),
            1,
            "деградация обязана быть в warnings: {warnings:?}"
        );
        assert!(warnings[0].contains("systemd_scope"));
        assert!(pane.is_alive());
        let _ = pane.close();
    }
}
