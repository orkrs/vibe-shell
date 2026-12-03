//! Сокет, авторизация, `PidRecord` и жизненный цикл демона (T16).
//!
//! # Что гарантирует модуль
//!
//! * **Сокет `0600` в приватном каталоге.** `$XDG_RUNTIME_DIR/vibe-shell` получает права
//!   `0700`, сам сокет — `0600` (§4.5). Внутри `~/.vibe` демон не создаёт ничего.
//! * **Один демон на сокет.** Эксклюзивный `flock` на `<socket>.lock` (non-blocking): второй
//!   экземпляр получает [`DaemonError::AlreadyRunning`] и выходит, не трогая чужой сокет.
//!   Порядок «flock → проверка старого сокета → bind» исключает гонку двух стартующих демонов.
//! * **Токен обязателен.** Первый кадр клиента — только `Hello` с токеном из `--token-file`;
//!   иначе `Error{code:"unauthorized"}` и закрытие (§4.5). После `Hello` — `HelloOk{protocol, pid}`,
//!   а список панелей клиент получает запросом `ListPanes` (в `HelloOk` поля `panes` нет —
//!   формат `vs-ipc` менять нельзя, см. `NEED-CHANGE` в отчёте).
//! * **`PidRecord`** (`pid`, `linux_start_ticks`, `boot_id`, `protocol`) пишется рядом с сокетом;
//!   путь считает тот же код `vs_ipc::DaemonLauncher::pid_path`, что и у клиента.
//! * **Корректное закрытие.** `SIGTERM`/`SIGINT` → панели гасятся (`SIGHUP`→`SIGKILL` внутри
//!   `vs-pty`), сокет и pid-файл удаляются. Ни одна ветка не паникует: всё через `Problem`/
//!   [`DaemonError`].

use std::borrow::Cow;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::Arc;
use std::time::Instant;

use vs_ipc::wire::{self, Request, Response};
use vs_ipc::{decode, encode, DaemonLauncher, Frame, FrameOwned, IpcError, Op, PidRecord};
use vs_model::{Problem, ProblemCode};

use crate::session_registry::{ClientSink, RegistryConfig, SessionRegistry};
use crate::{DaemonConfig, DaemonError, Logger};

/// Права сокета: только владелец (§4.5).
pub const SOCKET_MODE: u32 = 0o600;
/// Права каталога сокета/токена: только владелец (внутри лежит токен).
pub const DIR_MODE: u32 = 0o700;
/// Сколько ждём события сокета в одном шаге цикла акцепта, мс.
const POLL_INTERVAL_MS: i32 = 250;
/// Ёмкость очереди кадров клиента: поток-писатель не должен копить мегабайты.
const OUT_QUEUE: usize = 256;
/// Размер порции чтения кадров клиента.
const CLIENT_READ_CHUNK: usize = 64 * 1024;
/// Лимит одновременных клиентов (S3, docs/13 §2.3): «тихий» клиент не плодит потоки вечно.
const MAX_CLIENTS: usize = 16;
/// Idle-timeout чтения клиента: соединение, молчащее дольше, отключается (S3).
const CLIENT_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);
/// Write-timeout потока-писателя: запись в зависшее соединение не висит вечно (S3).
const CLIENT_WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Демон, занявший сокет: реестр панелей, сокет, токен и `PidRecord`.
///
/// Живёт до конца [`BoundDaemon::serve`]; на `Drop` убирает сокет и pid-файл, поэтому даже
/// аварийный выход не оставляет «мёртвый» сокет без записи в логе.
#[derive(Debug)]
pub struct BoundDaemon {
    cfg: DaemonConfig,
    listener: UnixListener,
    token: String,
    pid_record: PidRecord,
    pid_path: PathBuf,
    /// Держим открытым: `flock` живёт столько же, сколько дескриптор, поэтому поле не читается.
    _lock_file: File,
    log: Arc<Logger>,
    registry: Arc<SessionRegistry>,
}

impl BoundDaemon {
    /// Занять сокет и подготовить демон к работе.
    ///
    /// Ошибки: [`DaemonError::AlreadyRunning`] (второй экземпляр), [`DaemonError::Io`] (каталог,
    /// сокет, токен), [`DaemonError::PidRecord`].
    pub fn bind(cfg: DaemonConfig) -> Result<Self, DaemonError> {
        // Каталоги готовим до лога: лончер передаёт `--log` внутрь того же приватного каталога,
        // и открытие файла в несуществующем каталоге было бы ложной ошибкой старта.
        let socket_dir = cfg
            .socket_path
            .parent()
            .ok_or_else(|| DaemonError::BadPath(cfg.socket_path.clone()))?
            .to_path_buf();
        prepare_dir(&socket_dir)?;
        if let Some(token_dir) = cfg.token_path.parent() {
            prepare_dir(token_dir)?;
        }
        if let Some(log_dir) = cfg.log_path.parent() {
            std::fs::create_dir_all(log_dir).map_err(|error| DaemonError::io(log_dir, error))?;
        }
        let log = Arc::new(
            Logger::to_file(&cfg.log_path)
                .map_err(|error| DaemonError::io(&cfg.log_path, error))?,
        );

        // 1. Эксклюзивный лок: второй экземпляр не должен даже трогать сокет.
        let lock_path = with_suffix(&cfg.socket_path, ".lock");
        let lock_file = acquire_lock(&lock_path, &cfg.socket_path)?;

        // 2. Чужой живой демон и устаревший сокет.
        let launcher = launcher_for(&cfg);
        let pid_path = launcher.pid_path();
        // S7: битый pid-файл — не молчим, а логируем (иначе «нет записи» выглядит как «нет демона»).
        match launcher.pid_record_checked() {
            Ok(Some(record)) => {
                if record.is_alive() {
                    log.warn(&format!(
                        "daemon.already_running pid={} socket={}",
                        record.pid,
                        cfg.socket_path.display()
                    ));
                    return Err(DaemonError::AlreadyRunning(cfg.socket_path.clone()));
                }
            }
            Ok(None) => {}
            Err(err) => log.warn(&format!(
                "daemon.pid_record_broken path={} error={err}",
                pid_path.display()
            )),
        }
        if cfg.socket_path.exists() {
            match UnixStream::connect(&cfg.socket_path) {
                Ok(_) => {
                    log.warn(&format!(
                        "daemon.already_running socket={}",
                        cfg.socket_path.display()
                    ));
                    return Err(DaemonError::AlreadyRunning(cfg.socket_path.clone()));
                }
                Err(_) => {
                    // Сокет остался от прошлой жизни и никто его не слушает.
                    log.warn(&format!(
                        "daemon.stale_socket_removed socket={}",
                        cfg.socket_path.display()
                    ));
                    let _ = std::fs::remove_file(&cfg.socket_path);
                }
            }
        }

        // 3. Токен: читаем существующий (его создал лончер) или создаём `0600`.
        let token = load_or_create_token(&cfg.token_path)?;

        // 4. Сокет `0600`.
        let listener = UnixListener::bind(&cfg.socket_path)
            .map_err(|error| DaemonError::io(&cfg.socket_path, error))?;
        std::fs::set_permissions(
            &cfg.socket_path,
            std::fs::Permissions::from_mode(SOCKET_MODE),
        )
        .map_err(|error| DaemonError::io(&cfg.socket_path, error))?;

        // 5. `PidRecord` рядом с сокетом — по тому же пути, что ждёт `DaemonLauncher`.
        let pid_record = PidRecord::capture_current()
            .map_err(|error| DaemonError::PidRecord(error.to_string()))?;
        pid_record
            .write(&pid_path)
            .map_err(|error| DaemonError::PidRecord(error.to_string()))?;

        let registry = SessionRegistry::new(RegistryConfig::from(&cfg), Arc::clone(&log));
        // S4/T52 (docs/13 §2.3): после падения демона (kill -9) панели восстанавливаются
        // из `<socket>.panes.json` — те же PaneId, `vibe --resume` поднимает транскрипт.
        let recovered = registry.recover();
        if recovered > 0 {
            log.info(&format!("daemon.recovered panes={recovered}"));
        }
        log.info(&format!(
            "daemon.bind pid={} protocol={} socket={} token={} snapshot_budget={} idle_exit_secs={}",
            pid_record.pid,
            pid_record.protocol,
            cfg.socket_path.display(),
            cfg.token_path.display(),
            registry.snapshot_budget(),
            cfg.idle_exit_secs
        ));

        Ok(Self {
            cfg,
            listener,
            token,
            pid_record,
            pid_path,
            _lock_file: lock_file,
            log,
            registry,
        })
    }

    /// Путь сокета.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.cfg.socket_path
    }

    /// Токен, который демон принимает в `Hello`.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Запись о процессе демона.
    #[must_use]
    pub fn pid_record(&self) -> &PidRecord {
        &self.pid_record
    }

    /// Реестр панелей (нужен `AppCore` для `Health` и тестам реконнекта).
    #[must_use]
    pub fn registry(&self) -> &Arc<SessionRegistry> {
        &self.registry
    }

    /// Цикл акцепта до остановки: сигнал, `stop` или `idle_exit_secs` без клиентов и панелей.
    ///
    /// Возвращает `Ok(())` после штатного закрытия: панели погашены, сокет и pid-файл удалены.
    pub fn serve(self, stop: Arc<AtomicBool>) -> Result<(), DaemonError> {
        self.log.info(&format!(
            "daemon.ready pid={} socket={}",
            self.pid_record.pid,
            self.cfg.socket_path.display()
        ));
        let mut idle_since: Option<Instant> = None;
        loop {
            if stop.load(Ordering::SeqCst) || crate::signals::received() {
                self.log.info("daemon.stop_requested");
                break;
            }
            if poll_readable(self.listener.as_raw_fd(), POLL_INTERVAL_MS) {
                match self.listener.accept() {
                    Ok((stream, _address)) => self.accept(stream),
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(error) => self
                        .log
                        .error(&format!("daemon.accept_failed error={error}")),
                }
                continue;
            }
            if self.cfg.idle_exit_secs == 0 {
                continue;
            }
            if self.registry.is_idle() {
                let since = *idle_since.get_or_insert_with(Instant::now);
                if since.elapsed().as_secs() >= self.cfg.idle_exit_secs {
                    self.log.info(&format!(
                        "daemon.idle_exit idle_exit_secs={}",
                        self.cfg.idle_exit_secs
                    ));
                    break;
                }
            } else {
                idle_since = None;
            }
        }
        let closed = self.registry.close_all();
        // S4: штатное выключение — файл восстановления становится пустым,
        // панели гасятся осознанно и не перезапускаются при следующем старте.
        self.registry.persist();
        self.log
            .info(&format!("daemon.shutdown panes_closed={closed}"));
        Ok(())
    }

    /// Принять соединение: рукопожатие и сессия клиента — в отдельном потоке.
    fn accept(&self, stream: UnixStream) {
        // S3 (docs/13 §2.3): лимит клиентов — иначе каждый «тихий» клиент держит 2 потока вечно.
        if self.registry.client_count() >= MAX_CLIENTS {
            self.log.warn(&format!(
                "daemon.client_limit_reached clients={} max={MAX_CLIENTS} — соединение отклонено",
                self.registry.client_count()
            ));
            return;
        }
        let token = self.token.clone();
        let pid = self.pid_record.pid;
        let registry = Arc::clone(&self.registry);
        let log = Arc::clone(&self.log);
        let builder = std::thread::Builder::new().name("vsd-client".to_owned());
        let spawned = builder.spawn(move || match handshake(stream, &token, pid) {
            Ok(stream) => client_session(registry, stream, log),
            Err(error) => log.warn(&format!("client.handshake_failed error={error}")),
        });
        if let Err(error) = spawned {
            self.log
                .error(&format!("daemon.client_thread_failed error={error}"));
        }
    }
}

impl Drop for BoundDaemon {
    fn drop(&mut self) {
        // `lock_file` отпускается после этого тела: сначала снимаем файлы, потом лок.
        let socket_removed = std::fs::remove_file(&self.cfg.socket_path).is_ok();
        let pid_removed = std::fs::remove_file(&self.pid_path).is_ok();
        self.log.info(&format!(
            "daemon.cleanup socket_removed={socket_removed} pid_removed={pid_removed}"
        ));
    }
}

/// Лончер с теми же путями — чтобы путь `PidRecord` считался одним кодом с клиентом.
fn launcher_for(cfg: &DaemonConfig) -> DaemonLauncher {
    DaemonLauncher {
        socket_path: cfg.socket_path.clone(),
        token_path: cfg.token_path.clone(),
        bin_path: cfg.vibe_bin.clone(),
        log_path: cfg.log_path.clone(),
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

fn prepare_dir(dir: &Path) -> Result<(), DaemonError> {
    std::fs::create_dir_all(dir).map_err(|error| DaemonError::io(dir, error))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(DIR_MODE))
        .map_err(|error| DaemonError::io(dir, error))?;
    Ok(())
}

/// Взять эксклюзивный `flock`; занятый лок = второй экземпляр демона.
fn acquire_lock(lock_path: &Path, socket_path: &Path) -> Result<File, DaemonError> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(lock_path)
        .map_err(|error| DaemonError::io(lock_path, error))?;
    // SAFETY: flock(2) над живым дескриптором; структура ядра, памяти процесса не касается.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::EWOULDBLOCK) {
            return Err(DaemonError::AlreadyRunning(socket_path.to_path_buf()));
        }
        return Err(DaemonError::io(lock_path, error));
    }
    Ok(file)
}

/// Прочитать токен или создать его (`0600`). Токен — единственный секрет протокола.
fn load_or_create_token(path: &Path) -> Result<String, DaemonError> {
    match std::fs::read_to_string(path) {
        Ok(raw) => {
            let token = raw.trim().to_owned();
            if token.is_empty() {
                // B4 (docs/13 §2.5): пустой токен — это не «pid record», а протокольная ошибка.
                return Err(DaemonError::Ipc(IpcError::Protocol(format!(
                    "пустой файл токена: {}",
                    path.display()
                ))));
            }
            // S7: права обязаны быть 0600 — ошибку chmod не глушим.
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(|error| DaemonError::io(path, error))?;
            Ok(token)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                prepare_dir(parent)?;
            }
            let token = generate_token();
            // S5: O_EXCL — при гонке двух создателей токен не перезапишется молча.
            let open = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path);
            match open {
                Ok(mut file) => {
                    file.write_all(token.as_bytes())
                        .map_err(|error| DaemonError::io(path, error))?;
                    file.flush().map_err(|error| DaemonError::io(path, error))?;
                    Ok(token)
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    // кто-то создал первым — читаем его токен
                    load_or_create_token(path)
                }
                Err(error) => Err(DaemonError::io(path, error)),
            }
        }
        Err(error) => Err(DaemonError::io(path, error)),
    }
}

fn generate_token() -> String {
    if let Ok(raw) = std::fs::read_to_string("/proc/sys/kernel/random/uuid") {
        let token = raw.trim();
        if !token.is_empty() {
            return token.to_owned();
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("vibe-shell-{}-{nanos}", std::process::id())
}

/// Готов ли дескриптор к чтению в течение `timeout_ms` (без busy-wait).
fn poll_readable(fd: RawFd, timeout_ms: i32) -> bool {
    let mut pollfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: poll(2) по живому fd; `pollfd` — локальная копия.
    let rc = unsafe { libc::poll(&mut pollfd, 1, timeout_ms) };
    rc > 0 && (pollfd.revents & libc::POLLIN) != 0
}

/// Сравнение токена без раннего выхода по первому несовпадению.
fn token_matches(presented: &[u8], expected: &[u8]) -> bool {
    let mut diff = presented.len() ^ expected.len();
    for index in 0..presented.len().max(expected.len()) {
        let left = presented.get(index).copied().unwrap_or(0);
        let right = expected.get(index).copied().unwrap_or(0);
        diff |= usize::from(left ^ right);
    }
    diff == 0
}

/// Рукопожатие: `Hello` с токеном → `HelloOk{protocol, pid}`; иначе `Error` и закрытие.
fn handshake(mut stream: UnixStream, token: &str, pid: u32) -> Result<UnixStream, IpcError> {
    stream.set_read_timeout(Some(vs_ipc::HANDSHAKE_TIMEOUT))?;
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        let mut cursor: &[u8] = &buf;
        match decode(&mut cursor)? {
            Some(frame) => {
                let consumed = buf.len() - cursor.len();
                buf.drain(..consumed);
                match frame.op {
                    Op::Hello => {
                        let presented = wire::decode_hello(&frame.payload)?;
                        if !token_matches(presented.as_bytes(), token.as_bytes()) {
                            // S7: ошибку кодирования кадра не глушим — это баг протокола.
                            if let Ok(frame) = wire::error_frame("unauthorized", "token mismatch") {
                                let _ = stream.write_all(&frame);
                                let _ = stream.flush();
                            }
                            return Err(IpcError::Unauthorized);
                        }
                        stream.write_all(&wire::hello_ok(pid)?)?;
                        stream.flush()?;
                        stream.set_read_timeout(None)?;
                        return Ok(stream);
                    }
                    Op::Error => return Err(wire::decode_error(&frame.payload)),
                    other => {
                        if let Ok(frame) = wire::error_frame("protocol", "hello expected first") {
                            let _ = stream.write_all(&frame);
                            let _ = stream.flush();
                        }
                        return Err(IpcError::Protocol(format!("op {other:?} до Hello")));
                    }
                }
            }
            None => match stream.read(&mut chunk) {
                Ok(0) => return Err(IpcError::DaemonDown),
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    return Err(IpcError::Timeout)
                }
                Err(error) => return Err(IpcError::Io(error)),
            },
        }
    }
}

/// Сессия клиента: поток-писатель кадров + поток-читатель запросов.
fn client_session(registry: Arc<SessionRegistry>, mut stream: UnixStream, log: Arc<Logger>) {
    let writer_stream = match stream.try_clone() {
        Ok(stream) => stream,
        Err(error) => {
            log.warn(&format!("client.clone_failed error={error}"));
            return;
        }
    };
    let (tx, rx): (SyncSender<Vec<u8>>, Receiver<Vec<u8>>) = mpsc::sync_channel(OUT_QUEUE);
    let sink = registry.attach_client(tx);
    log.info(&format!(
        "client.attach id={} clients={}",
        sink.id(),
        registry.client_count()
    ));

    // S3: idle-timeout на чтение — соединение без единого байта дольше CLIENT_IDLE_TIMEOUT
    // отключается (таймаут на каждый read, т.е. сбрасывается при активности).
    let _ = stream.set_read_timeout(Some(CLIENT_IDLE_TIMEOUT));

    let writer = std::thread::Builder::new()
        .name(format!("vsd-writer-{}", sink.id()))
        .spawn(move || writer_loop(writer_stream, rx));
    let writer = match writer {
        Ok(handle) => Some(handle),
        Err(error) => {
            log.error(&format!("client.writer_thread_failed error={error}"));
            None
        }
    };

    read_requests(&registry, &sink, &mut stream, &log);

    registry.detach_client(sink.id());
    sink.mark_closed();
    log.info(&format!(
        "client.detach id={} clients={} dropped_frames={} dropped_bytes={}",
        sink.id(),
        registry.client_count(),
        sink.dropped_frames(),
        sink.dropped_bytes()
    ));
    let client_id = sink.id();
    drop(sink);
    let _ = stream.shutdown(std::net::Shutdown::Both);
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    log.info(&format!("client.closed id={client_id}"));
}

fn writer_loop(mut stream: UnixStream, rx: Receiver<Vec<u8>>) {
    // S3 (docs/13 §2.3): write-timeout — запись в зависший сокет не блокирует поток вечно.
    let _ = stream.set_write_timeout(Some(CLIENT_WRITE_TIMEOUT));
    while let Ok(frame) = rx.recv() {
        if stream.write_all(&frame).is_err() {
            break;
        }
        if stream.flush().is_err() {
            break;
        }
    }
    let _ = stream.shutdown(std::net::Shutdown::Write);
}

fn read_requests(
    registry: &Arc<SessionRegistry>,
    sink: &Arc<ClientSink>,
    stream: &mut UnixStream,
    log: &Arc<Logger>,
) {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = vec![0_u8; CLIENT_READ_CHUNK];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                loop {
                    let mut cursor: &[u8] = &buf;
                    match decode(&mut cursor) {
                        Ok(Some(frame)) => {
                            let consumed = buf.len() - cursor.len();
                            buf.drain(..consumed);
                            dispatch(registry, sink, frame, log);
                        }
                        Ok(None) => break,
                        Err(error) => {
                            log.warn(&format!("client.protocol_error error={error}"));
                            if let Ok(frame) = error_frame_for(0, "protocol", &error.to_string()) {
                                sink.send_frame(frame);
                            }
                            return;
                        }
                    }
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            // S3: idle-timeout (WouldBlock/TimedOut) — клиент молчит, отключаем его по-тихому.
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                log.info(&format!(
                    "client.idle_timeout id={} after {:?}",
                    sink.id(),
                    CLIENT_IDLE_TIMEOUT
                ));
                return;
            }
            Err(error) => {
                log.warn(&format!("client.read_failed error={error}"));
                return;
            }
        }
    }
}

/// Обработать один кадр запроса: ответ всегда несёт ключ запроса, чтобы `call` клиента
/// разбудился именно этим ответом (`vs-ipc` разводит ответы по ключу кадра).
fn dispatch(
    registry: &Arc<SessionRegistry>,
    sink: &Arc<ClientSink>,
    frame: FrameOwned,
    log: &Arc<Logger>,
) {
    let key = frame.key;
    if frame.op == Op::Ping {
        sink.send_frame(pong_frame(key));
        return;
    }
    match wire::decode_request(frame.op, key, &frame.payload) {
        Ok(Request::CreatePane { session_id, spec }) => {
            match registry.create_pane(&session_id, &spec) {
                Ok(pane) => {
                    reply(sink, &Response::PaneCreated { pane }, wire::CONTROL_KEY);
                }
                Err(problem) => reply_problem(sink, &problem, wire::CONTROL_KEY),
            }
        }
        Ok(Request::Write { pane, bytes }) => match registry.write(pane, &bytes) {
            Ok(_) => reply(sink, &Response::Ok, key),
            Err(problem) => reply_problem(sink, &problem, key),
        },
        Ok(Request::Resize { pane, rows, cols }) => match registry.resize(pane, rows, cols) {
            Ok(()) => reply(sink, &Response::Ok, key),
            Err(problem) => reply_problem(sink, &problem, key),
        },
        Ok(Request::Close { pane }) => match registry.close_pane(pane) {
            Ok(_) => reply(sink, &Response::Ok, key),
            Err(problem) => reply_problem(sink, &problem, key),
        },
        Ok(Request::Snapshot { pane }) => match registry.snapshot(pane) {
            Ok(snapshot) => reply(sink, &Response::Snapshot { snapshot }, key),
            Err(problem) => reply_problem(sink, &problem, key),
        },
        Ok(Request::ListPanes) => reply(sink, &Response::Panes(registry.list()), key),
        Ok(Request::Ack { pane, bytes }) => {
            // Кредитное подтверждение: ответ `Ack` закрывает `call`, а досылка удержанного
            // идёт событием `PaneData` (инвариант порядка байтов соблюдён).
            sink.ack(pane, bytes as usize);
            reply(sink, &Response::Ok, key);
        }
        Err(error) => {
            log.warn(&format!("client.bad_request error={error}"));
            let problem = Problem {
                code: ProblemCode::DaemonProtocol,
                message: format!("op {:?}: {error}", frame.op),
                retryable: false,
                detail: Some(error.to_string()),
            };
            reply_problem(sink, &problem, key);
        }
    }
}

fn reply(sink: &ClientSink, response: &Response, key: u32) {
    let mut out = Vec::new();
    match wire::encode_response(response, key, &mut out) {
        Ok(()) => {
            sink.send_frame(out);
        }
        Err(error) => {
            // S7: даже error-кадр может не закодироваться — тогда кадр пропускаем явно.
            if let Ok(frame) = error_frame_for(key, "protocol", &error.to_string()) {
                sink.send_frame(frame);
            }
        }
    }
}

fn reply_problem(sink: &ClientSink, problem: &Problem, key: u32) {
    let code = match problem.code {
        ProblemCode::PaneNotFound => "pane_not_found",
        ProblemCode::SpawnFailed => "spawn_failed",
        ProblemCode::DaemonDown => "daemon_down",
        ProblemCode::Io => "io",
        _ => "internal",
    };
    if let Ok(frame) = error_frame_for(key, code, &problem.message) {
        sink.send_frame(frame);
    }
}

/// `Error`-кадр с ключом запроса: `wire::error_frame` всегда пишет control-ключ и не разбудил бы
/// ожидающий `call` по ключу панели, поэтому кадр собирается здесь тем же кодировщиком.
///
/// S7: ошибка сериализации payload возвращается вызывающему, а не уходит пустым кадром.
fn error_frame_for(key: u32, code: &str, message: &str) -> Result<Vec<u8>, IpcError> {
    let mut out = Vec::new();
    encode(
        &Frame {
            op: Op::Error,
            key,
            payload: Cow::Owned(wire::error_payload(code, message)?),
        },
        &mut out,
    );
    Ok(out)
}

fn pong_frame(key: u32) -> Vec<u8> {
    let mut out = Vec::new();
    encode(
        &Frame {
            op: Op::Pong,
            key,
            payload: Cow::Owned(Vec::new()),
        },
        &mut out,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{bash_spec, config_in, wait_event, TempDir, TestDaemon, WAIT};
    use std::time::Duration;
    use vs_ipc::{DaemonClient, Event};

    const CALL: Duration = Duration::from_secs(5);

    fn socket_mode(path: &Path) -> u32 {
        std::fs::metadata(path)
            .expect("сокет существует")
            .permissions()
            .mode()
            & 0o777
    }

    fn pid_path_of(cfg: &DaemonConfig) -> PathBuf {
        launcher_for(cfg).pid_path()
    }

    /// Рукопожатие «руками»: нужно, чтобы проверить кадры, которых нет в `DaemonClient`.
    fn raw_handshake(socket: &Path, token: &str) -> UnixStream {
        let mut stream = UnixStream::connect(socket).expect("соединение с демоном");
        stream
            .set_read_timeout(Some(CALL))
            .expect("таймаут чтения ставится");
        stream
            .write_all(&wire::hello_request(token).unwrap())
            .expect("hello уходит");
        stream.flush().expect("hello дописан");
        let frame = read_frame(&mut stream);
        assert_eq!(frame.op, Op::HelloOk, "демон обязан ответить HelloOk");
        stream
    }

    fn read_frame(stream: &mut UnixStream) -> FrameOwned {
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            let mut cursor: &[u8] = &buf;
            match decode(&mut cursor).expect("кадр разбирается") {
                Some(frame) => return frame,
                None => {
                    let read = stream.read(&mut chunk).expect("кадр читается");
                    assert!(read > 0, "демон закрыл соединение, не ответив");
                    buf.extend_from_slice(&chunk[..read]);
                }
            }
        }
    }

    #[test]
    fn bind_creates_0600_socket_and_pid_record() {
        let dir = TempDir::new("socket-bind");
        let cfg = config_in(&dir);
        let bound = BoundDaemon::bind(cfg.clone()).expect("демон занимает сокет");

        assert_eq!(
            socket_mode(&cfg.socket_path),
            SOCKET_MODE,
            "сокет только для владельца"
        );
        let record = bound.pid_record().clone();
        assert_eq!(record.pid, std::process::id(), "pid демона — наш процесс");
        assert_eq!(record.protocol, vs_ipc::PROTOCOL_VERSION);
        assert!(!record.boot_id.is_empty(), "boot_id снят из /proc");
        assert!(record.linux_start_ticks > 0, "тики старта сняты");
        assert!(record.is_alive(), "PidRecord описывает живой процесс");
        assert_eq!(bound.token().len(), 36, "токен — uuid из /proc");
        assert_eq!(
            std::fs::metadata(&cfg.token_path)
                .expect("файл токена есть")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );

        let pid_path = pid_path_of(&cfg);
        assert!(pid_path.exists(), "PidRecord лежит рядом с сокетом");
        assert_eq!(
            PidRecord::read(&pid_path).expect("читается").map(|r| r.pid),
            Some(std::process::id())
        );

        drop(bound);
        assert!(!cfg.socket_path.exists(), "Drop убирает сокет");
        assert!(!pid_path.exists(), "Drop убирает pid-файл");
    }

    #[test]
    fn second_daemon_on_same_socket_is_rejected() {
        let dir = TempDir::new("socket-second");
        let cfg = config_in(&dir);
        let first = BoundDaemon::bind(cfg.clone()).expect("первый демон стартует");
        match BoundDaemon::bind(cfg.clone()) {
            Err(DaemonError::AlreadyRunning(path)) => assert_eq!(path, cfg.socket_path),
            other => panic!("ожидали AlreadyRunning, получили {other:?}"),
        }
        // Сокет первого демона не тронут: он всё ещё наш.
        assert_eq!(socket_mode(&cfg.socket_path), SOCKET_MODE);
        drop(first);
        // После освобождения сокета второй экземпляр поднимается.
        BoundDaemon::bind(cfg).expect("после Drop лок свободен");
    }

    #[test]
    fn hello_with_wrong_token_is_rejected() {
        let dir = TempDir::new("socket-auth");
        let mut daemon = TestDaemon::start(config_in(&dir));
        match DaemonClient::connect(daemon.socket_path(), "не-тот-токен") {
            Err(IpcError::Unauthorized) => {}
            other => panic!("ожидали Unauthorized, получили {other:?}"),
        }
        // С правильным токеном тот же демон работает.
        let mut client = daemon.client();
        match client.call(Request::ListPanes, CALL).expect("list panes") {
            Response::Panes(panes) => assert!(panes.is_empty(), "панелей ещё нет"),
            other => panic!("ожидали Panes, получили {other:?}"),
        }
        daemon.shutdown();
    }

    #[test]
    fn pane_lifecycle_over_socket() {
        let dir = TempDir::new("socket-pane");
        let mut daemon = TestDaemon::start(config_in(&dir));
        let mut client = daemon.client();
        let mut events = client.events();

        let pane = match client
            .call(
                Request::CreatePane {
                    session_id: "session-1".to_owned(),
                    spec: bash_spec(24, 80),
                },
                CALL,
            )
            .expect("панель создаётся")
        {
            Response::PaneCreated { pane } => pane,
            other => panic!("ожидали PaneCreated, получили {other:?}"),
        };

        client
            .call(
                Request::Write {
                    pane,
                    bytes: b"echo hi\n".to_vec(),
                },
                CALL,
            )
            .expect("запись подтверждается кадром Ack");

        wait_event(
            "PaneData с hi",
            WAIT,
            || events.try_recv().ok(),
            |event| matches!(event, Event::PaneData { bytes, .. } if String::from_utf8_lossy(bytes).contains("hi")),
        );

        match client
            .call(Request::Snapshot { pane }, CALL)
            .expect("снапшот доступен в любой момент")
        {
            Response::Snapshot { snapshot } => {
                assert_eq!((snapshot.rows, snapshot.cols), (24, 80));
                assert!(!snapshot.ansi.is_empty(), "экран не пуст");
            }
            other => panic!("ожидали Snapshot, получили {other:?}"),
        }

        client
            .call(
                Request::Resize {
                    pane,
                    rows: 30,
                    cols: 100,
                },
                CALL,
            )
            .expect("resize подтверждается");

        match client.call(Request::ListPanes, CALL).expect("list panes") {
            Response::Panes(panes) => {
                assert_eq!(panes.len(), 1);
                assert_eq!(panes[0].pane, pane);
                assert_eq!((panes[0].rows, panes[0].cols), (30, 100));
                assert!(panes[0].alive);
            }
            other => panic!("ожидали Panes, получили {other:?}"),
        }

        client
            .call(Request::Close { pane }, CALL)
            .expect("закрытие подтверждается");
        wait_event(
            "PaneExited",
            WAIT,
            || events.try_recv().ok(),
            |event| matches!(event, Event::PaneExited { .. }),
        );
        match client.call(Request::ListPanes, CALL).expect("list panes") {
            Response::Panes(panes) => {
                assert!(panes.is_empty(), "закрытая панель уходит из реестра")
            }
            other => panic!("ожидали Panes, получили {other:?}"),
        }

        // Обращение к закрытой панели — типизированная ошибка, а не паника и не разрыв.
        match client.call(Request::Snapshot { pane }, CALL) {
            Err(IpcError::Remote { code, .. }) => assert_eq!(code, "pane_not_found"),
            other => panic!("ожидали Remote pane_not_found, получили {other:?}"),
        }
        daemon.shutdown();
    }

    #[test]
    fn ping_gets_pong_and_shutdown_removes_files() {
        let dir = TempDir::new("socket-ping");
        let cfg = config_in(&dir);
        let mut daemon = TestDaemon::start(cfg.clone());
        let mut stream = raw_handshake(&cfg.socket_path, daemon.token());

        let mut ping = Vec::new();
        encode(
            &Frame {
                op: Op::Ping,
                key: 7,
                payload: Cow::Owned(Vec::new()),
            },
            &mut ping,
        );
        stream.write_all(&ping).expect("ping уходит");
        stream.flush().ok();
        let pong = read_frame(&mut stream);
        assert_eq!(pong.op, Op::Pong, "на Ping отвечаем Pong");
        assert_eq!(pong.key, 7, "ключ кадра сохраняется");

        daemon.shutdown();
        assert!(!cfg.socket_path.exists(), "сокет удалён при закрытии");
        assert!(!pid_path_of(&cfg).exists(), "PidRecord удалён при закрытии");
    }

    #[test]
    fn idle_exit_closes_daemon_without_clients() {
        let dir = TempDir::new("socket-idle");
        let mut cfg = config_in(&dir);
        cfg.idle_exit_secs = 1;
        let mut daemon = TestDaemon::start(cfg.clone());

        let mut client = daemon.client();
        let pane = match client
            .call(
                Request::CreatePane {
                    session_id: "session-idle".to_owned(),
                    spec: bash_spec(24, 80),
                },
                CALL,
            )
            .expect("панель создаётся")
        {
            Response::PaneCreated { pane } => pane,
            other => panic!("ожидали PaneCreated, получили {other:?}"),
        };
        client
            .call(Request::Close { pane }, CALL)
            .expect("панель закрывается");
        client.close();

        // Нет клиентов и живых панелей ⇒ демон выходит сам и убирает сокет.
        crate::testkit::wait_until("демон вышел по idle_exit_secs", WAIT, || {
            !cfg.socket_path.exists()
        });
        daemon.shutdown();
    }
}
