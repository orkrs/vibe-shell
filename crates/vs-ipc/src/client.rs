//! Клиент демона, лончер и `PidRecord` (T15).
//!
//! Транспорт — Unix-сокет, синхронный API (как у `vs-pty`): демон оборачивает его в потоки,
//! ядро вызывает из `async`-контекста через свои мосты. `Hello` обязателен и несёт токен из
//! `$XDG_RUNTIME_DIR/vibe-shell/token` (0600); без него демон отвечает
//! `Error{code:"unauthorized"}` и закрывает соединение (§4.5).
//!
//! Потокобезопасность: один фоновый поток-читатель раздаёт кадры — ответы уходят в ожидающий
//! `call` по ключу кадра, события (`PaneData`/`PaneStatus`/`PaneExited`/`Paused`) — в
//! `tokio::sync::broadcast`. `call` берёт `&mut self`, поэтому одновременно в полёте не больше
//! одного запроса на ключ, и ключ 0 (control) не может столкнуться с ключом панели.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender as MpscSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use vs_model::ProblemCode;

use crate::wire::{self, Event, Request, Response};
use crate::{decode, FrameOwned, IpcError, Op, PROTOCOL_VERSION};

/// Таймаут рукопожатия: столько ждём `HelloOk` после `Hello`.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
/// Сколько раз пробуем переподключиться после старта демона (T15: 3×500 мс).
pub const RECONNECT_ATTEMPTS: usize = 3;
/// Пауза между попытками переподключения.
pub const RECONNECT_DELAY: Duration = Duration::from_millis(500);
/// Сколько ждём завершения демона после `SIGTERM`.
pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
/// Ёмкость широковещательного канала событий.
pub const EVENT_CHANNEL_CAPACITY: usize = 1024;

/// Клиент демона: сокет, поток-читатель, широковещательный канал событий.
#[derive(Debug)]
pub struct DaemonClient {
    writer: UnixStream,
    pending: Arc<Mutex<HashMap<u32, MpscSender<FrameOwned>>>>,
    events: broadcast::Sender<Event>,
    reader: Option<JoinHandle<()>>,
    daemon_pid: u32,
}

impl DaemonClient {
    /// Подключиться к демону и пройти рукопожатие с токеном.
    ///
    /// Ошибки: [`IpcError::DaemonDown`] — сокета нет/соединение отклонено;
    /// [`IpcError::Unauthorized`] — токен не принят; [`IpcError::Timeout`] — демон молчит.
    pub fn connect(socket: &Path, token: &str) -> Result<Self, IpcError> {
        let mut reader_stream = UnixStream::connect(socket).map_err(map_connect_error)?;
        reader_stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
        let mut writer = reader_stream.try_clone()?;
        writer.write_all(&wire::hello_request(token)?)?;
        writer.flush()?;

        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0_u8; 4096];
        let daemon_pid = loop {
            let mut cursor: &[u8] = &buf;
            match decode(&mut cursor)? {
                Some(frame) => {
                    let consumed = buf.len() - cursor.len();
                    buf.drain(..consumed);
                    match frame.op {
                        Op::HelloOk => {
                            let (protocol, pid) = wire::decode_hello_ok(&frame.payload)?;
                            if protocol != PROTOCOL_VERSION {
                                return Err(IpcError::Protocol(format!(
                                    "daemon protocol {protocol} != {PROTOCOL_VERSION}"
                                )));
                            }
                            break pid;
                        }
                        Op::Error => return Err(wire::decode_error(&frame.payload)),
                        other => {
                            return Err(IpcError::Protocol(format!("op {other:?} до HelloOk")))
                        }
                    }
                }
                None => match reader_stream.read(&mut chunk) {
                    Ok(0) => return Err(IpcError::DaemonDown),
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                        return Err(IpcError::Timeout)
                    }
                    Err(e) => return Err(IpcError::Io(e)),
                },
            }
        };
        reader_stream.set_read_timeout(None)?;

        let pending: Arc<Mutex<HashMap<u32, MpscSender<FrameOwned>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let reader = {
            let pending = Arc::clone(&pending);
            let events = events.clone();
            std::thread::Builder::new()
                .name("vs-ipc-reader".to_owned())
                .spawn(move || reader_loop(reader_stream, buf, pending, events))?
        };

        Ok(Self {
            writer,
            pending,
            events,
            reader: Some(reader),
            daemon_pid,
        })
    }

    /// pid демона из `HelloOk` (для лога и сверки с `PidRecord`).
    #[must_use]
    pub fn daemon_pid(&self) -> u32 {
        self.daemon_pid
    }

    /// Выполнить запрос и дождаться ответа не дольше `timeout`.
    ///
    /// `Write` режется на чанки [`crate::CHUNK`]; демон подтверждает запись кадром `Ack`
    /// (в §4.5 отдельного `WriteOk` нет — это минимальное решение, см. отчёт).
    pub fn call(&mut self, req: Request, timeout: Duration) -> Result<Response, IpcError> {
        let key = wire::request_key(&req);
        let (tx, rx) = mpsc::channel();
        {
            let mut pending = lock(&self.pending);
            pending.insert(key, tx);
        }

        let mut encoded = Vec::new();
        wire::encode_request(&req, &mut encoded)?;
        // S3 (docs/13 §2.3): write-timeout — запись в зависший сокет не должна
        // блокировать вызов навсегда (таймаут есть только у чтения ответа).
        self.writer.set_write_timeout(Some(timeout))?;
        let written = self
            .writer
            .write_all(&encoded)
            .and_then(|()| self.writer.flush());
        let _ = self.writer.set_write_timeout(None);
        if let Err(err) = written {
            drop_pending(&self.pending, key);
            let _ = self.writer.shutdown(std::net::Shutdown::Both);
            return Err(IpcError::Io(err));
        }

        match rx.recv_timeout(timeout) {
            Ok(frame) => wire::decode_response(frame.op, frame.key, &frame.payload),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                drop_pending(&self.pending, key);
                Err(IpcError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                drop_pending(&self.pending, key);
                Err(IpcError::DaemonDown)
            }
        }
    }

    /// Подписка на события демона (`PaneData`, `PaneStatus`, `PaneExited`, `Paused`, `Problem`).
    #[must_use]
    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Закрыть соединение: сокет гасится, поток-читатель завершается.
    pub fn close(mut self) {
        let _ = self.writer.shutdown(std::net::Shutdown::Both);
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
        lock(&self.pending).clear();
    }
}

/// Лончер демона: пути сокета/токена/бинаря/лога и управление жизненным циклом.
#[derive(Clone, Debug)]
pub struct DaemonLauncher {
    /// Путь Unix-сокета демона.
    pub socket_path: PathBuf,
    /// Файл токена (0600).
    pub token_path: PathBuf,
    /// Бинарь демона `vsd`.
    pub bin_path: PathBuf,
    /// Лог демона (stdout/stderr потомка).
    pub log_path: PathBuf,
}

impl DaemonLauncher {
    /// Гарантировать живой демон: подключиться или стартовать бинарь и переподключиться
    /// (3 попытки × [`RECONNECT_DELAY`], не дальше `timeout`).
    pub fn ensure_running(&self, timeout: Duration) -> Result<DaemonClient, IpcError> {
        let token = self.ensure_token()?;
        match DaemonClient::connect(&self.socket_path, &token) {
            Ok(client) => return Ok(client),
            Err(IpcError::DaemonDown) => {}
            Err(other) => return Err(other),
        }

        self.spawn_daemon()?;
        let deadline = Instant::now() + timeout;
        let mut last = IpcError::DaemonDown;
        for _ in 0..RECONNECT_ATTEMPTS {
            std::thread::sleep(RECONNECT_DELAY);
            match DaemonClient::connect(&self.socket_path, &token) {
                Ok(client) => return Ok(client),
                Err(err) => last = err,
            }
            if Instant::now() >= deadline {
                break;
            }
        }
        Err(match last {
            IpcError::Timeout | IpcError::DaemonDown => IpcError::DaemonDown,
            other => other,
        })
    }

    /// `PidRecord` демона; `None` — файла нет, он битый или pid не наш.
    #[must_use]
    pub fn pid_record(&self) -> Option<PidRecord> {
        PidRecord::read(&self.pid_path()).unwrap_or_default()
    }

    /// Как [`DaemonLauncher::pid_record`], но с ошибкой чтения (битый файл — не молчим, S7).
    pub fn pid_record_checked(&self) -> Result<Option<PidRecord>, IpcError> {
        PidRecord::read(&self.pid_path())
    }

    /// Погасить демон: `SIGTERM` по pid из `PidRecord` и ожидание до [`SHUTDOWN_TIMEOUT`].
    ///
    /// Отдельного opcode `Shutdown` в §4.5 нет, а менять opcodes нельзя — поэтому сигнал.
    pub fn shutdown(&self) -> Result<(), IpcError> {
        let record = self.pid_record().ok_or(IpcError::DaemonDown)?;
        if !record.is_alive() {
            let _ = std::fs::remove_file(self.pid_path());
            return Ok(());
        }
        // SAFETY: kill(2) с проверенным pid; ESRCH обрабатывается как «уже мёртв».
        let rc = unsafe { libc::kill(record.pid as libc::pid_t, libc::SIGTERM) };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == ErrorKind::NotFound {
                let _ = std::fs::remove_file(self.pid_path());
                return Ok(());
            }
            return Err(IpcError::Io(err));
        }
        let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
        while Instant::now() < deadline {
            if !record.is_alive() {
                let _ = std::fs::remove_file(self.pid_path());
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // S3 (docs/13 §2.3): эскалация до SIGKILL — демон с зависшей панелью
        // не должен переживать «shutdown».
        // SAFETY: тот же проверенный pid, что и для SIGTERM выше.
        let rc = unsafe { libc::kill(record.pid as libc::pid_t, libc::SIGKILL) };
        if rc != 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == ErrorKind::NotFound {
                let _ = std::fs::remove_file(self.pid_path());
                return Ok(());
            }
            return Err(IpcError::Io(err));
        }
        let kill_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < kill_deadline {
            if !record.is_alive() {
                let _ = std::fs::remove_file(self.pid_path());
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(IpcError::Timeout)
    }

    /// Путь файла `PidRecord`: `<сокет>.pid`.
    #[must_use]
    pub fn pid_path(&self) -> PathBuf {
        let mut name = self
            .socket_path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        name.push(".pid");
        self.socket_path.with_file_name(name)
    }

    /// Прочитать токен (без создания). Ошибка [`IpcError::Io`], если файла нет.
    pub fn read_token(&self) -> Result<String, IpcError> {
        let raw = std::fs::read_to_string(&self.token_path)?;
        let token = raw.trim().to_owned();
        if token.is_empty() {
            return Err(IpcError::Protocol("empty token file".to_owned()));
        }
        Ok(token)
    }

    /// Прочитать токен или создать его (`0600`, значение — uuid ядра).
    ///
    /// Создание — строго с `O_EXCL` (S5, docs/13 §2.3): два одновременных создателя
    /// не перезапишут токен друг друга; при гонке берём токен победителя. Каталог
    /// токена создаём с `0700` (а не umask-зависимым).
    pub fn ensure_token(&self) -> Result<String, IpcError> {
        match self.read_token() {
            Ok(token) => {
                // S7: права обязаны быть 0600 — ошибку chmod не глушим.
                std::fs::set_permissions(&self.token_path, std::fs::Permissions::from_mode(0o600))?;
                Ok(token)
            }
            Err(IpcError::Io(err)) if err.kind() == ErrorKind::NotFound => {
                if let Some(parent) = self.token_path.parent() {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::DirBuilderExt;
                        std::fs::DirBuilder::new()
                            .mode(0o700)
                            .create(parent)
                            .or_else(|e| {
                                // каталог уже есть — ок, лишь бы права были выставлены
                                if e.kind() == ErrorKind::AlreadyExists {
                                    std::fs::set_permissions(
                                        parent,
                                        std::fs::Permissions::from_mode(0o700),
                                    )?;
                                    Ok(())
                                } else {
                                    Err(e)
                                }
                            })?;
                    }
                    #[cfg(not(unix))]
                    {
                        std::fs::create_dir_all(parent)?;
                    }
                }
                let token = generate_token();
                let open = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&self.token_path);
                match open {
                    Ok(mut file) => {
                        file.write_all(token.as_bytes())?;
                        file.flush()?;
                        Ok(token)
                    }
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => self.read_token(),
                    Err(e) => Err(IpcError::Io(e)),
                }
            }
            Err(other) => Err(other),
        }
    }

    fn spawn_daemon(&self) -> Result<(), IpcError> {
        if let Some(parent) = self.socket_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if let Some(parent) = self.log_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)?;
        let log_err = log.try_clone()?;
        std::process::Command::new(&self.bin_path)
            .arg("--socket")
            .arg(&self.socket_path)
            .arg("--token-file")
            .arg(&self.token_path)
            .arg("--log")
            .arg(&self.log_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::from(log))
            .stderr(std::process::Stdio::from(log_err))
            .spawn()?;
        Ok(())
    }
}

/// Идентичность процесса демона, переживающая перезагрузку pid'ов.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PidRecord {
    /// pid процесса.
    pub pid: u32,
    /// 22-е поле `/proc/<pid>/stat` — тики старта процесса.
    pub linux_start_ticks: u64,
    /// `boot_id` ядра: pid и тики сравнимы только в пределах одной загрузки.
    pub boot_id: String,
    /// Версия протокола, с которой стартовал демон.
    pub protocol: u8,
}

impl PidRecord {
    /// Снять запись для произвольного pid.
    pub fn capture(pid: u32) -> Result<Self, IpcError> {
        Ok(Self {
            pid,
            linux_start_ticks: read_start_ticks(pid)?,
            boot_id: read_boot_id()?,
            protocol: PROTOCOL_VERSION,
        })
    }

    /// Снять запись для текущего процесса (использует демон при старте).
    pub fn capture_current() -> Result<Self, IpcError> {
        Self::capture(std::process::id())
    }

    /// Записать запись в файл (JSON) атомарно: tmp + fsync + rename (S5, docs/13 §2.3).
    ///
    /// Иначе crash ровно посередине записи оставляет битый файл, а чтение молча
    /// превращается в `None` — и лончер рискует поднять второго демона.
    pub fn write(&self, path: &Path) -> Result<(), IpcError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec(self)
            .map_err(|e| IpcError::Protocol(format!("pid record encode: {e}")))?;
        let mut tmp_name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        tmp_name.push(".tmp");
        let tmp = path.with_file_name(tmp_name);
        {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Прочитать запись: `Ok(None)` — файла нет, `Err` — файл битый.
    pub fn read(path: &Path) -> Result<Option<Self>, IpcError> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| IpcError::Protocol(format!("pid record decode: {e}"))),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(IpcError::Io(err)),
        }
    }

    /// Жив ли именно тот процесс: совпали `boot_id` и тики старта (pf-инвариант против reuse pid).
    ///
    /// Зомби (`state == 'Z'`) считаются мёртвыми: процесс уже не работает, /proc остаётся
    /// только до `wait()` родителя.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        if self.pid == 0 {
            return false;
        }
        let Ok(boot_id) = read_boot_id() else {
            return false;
        };
        if boot_id != self.boot_id {
            return false;
        }
        match read_proc_stat(self.pid) {
            Ok((state, ticks)) => state != 'Z' && ticks == self.linux_start_ticks,
            Err(_) => false,
        }
    }
}

fn read_boot_id() -> Result<String, IpcError> {
    let raw = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    Ok(raw.trim().to_owned())
}

fn read_start_ticks(pid: u32) -> Result<u64, IpcError> {
    read_proc_stat(pid).map(|(_, ticks)| ticks)
}

/// Поле 3 (`state`) и поле 22 (`starttime`) из `/proc/<pid>/stat`.
fn read_proc_stat(pid: u32) -> Result<(char, u64), IpcError> {
    let raw = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    let close = raw
        .rfind(')')
        .ok_or_else(|| IpcError::Protocol("malformed /proc stat".to_owned()))?;
    let rest = &raw[close + 1..];
    let mut fields = rest.split_whitespace();
    let state = fields
        .next()
        .and_then(|raw_state| raw_state.chars().next())
        .ok_or_else(|| IpcError::Protocol("short /proc stat".to_owned()))?;
    let ticks = fields
        .nth(18)
        .ok_or_else(|| IpcError::Protocol("short /proc stat".to_owned()))?
        .parse::<u64>()
        .map_err(|e| IpcError::Protocol(format!("bad starttime: {e}")))?;
    Ok((state, ticks))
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

fn map_connect_error(err: std::io::Error) -> IpcError {
    match err.kind() {
        ErrorKind::NotFound
        | ErrorKind::ConnectionRefused
        | ErrorKind::ConnectionReset
        | ErrorKind::ConnectionAborted => IpcError::DaemonDown,
        _ => IpcError::Io(err),
    }
}

fn lock(
    pending: &Mutex<HashMap<u32, MpscSender<FrameOwned>>>,
) -> std::sync::MutexGuard<'_, HashMap<u32, MpscSender<FrameOwned>>> {
    match pending.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn drop_pending(pending: &Mutex<HashMap<u32, MpscSender<FrameOwned>>>, key: u32) {
    lock(pending).remove(&key);
}

fn reader_loop(
    mut stream: UnixStream,
    mut buf: Vec<u8>,
    pending: Arc<Mutex<HashMap<u32, MpscSender<FrameOwned>>>>,
    events: broadcast::Sender<Event>,
) {
    let mut seqs: HashMap<u32, u32> = HashMap::new();
    let mut chunk = [0_u8; 16 * 1024];
    loop {
        loop {
            let mut cursor: &[u8] = &buf;
            match decode(&mut cursor) {
                Ok(Some(frame)) => {
                    let consumed = buf.len() - cursor.len();
                    buf.drain(..consumed);
                    dispatch(frame, &pending, &events, &mut seqs);
                }
                Ok(None) => break,
                Err(err) => {
                    let _ = events.send(Event::Problem(vs_model::Problem {
                        code: ProblemCode::DaemonProtocol,
                        message: err.to_string(),
                        retryable: false,
                        detail: None,
                    }));
                    return;
                }
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) => {
                let _ = events.send(Event::Problem(vs_model::Problem {
                    code: ProblemCode::DaemonDown,
                    message: "daemon closed connection".to_owned(),
                    retryable: true,
                    detail: None,
                }));
                return;
            }
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                // S3: не busy-spin — при активном read-timeout WouldBlock прилетает
                // каждый цикл; park'аемся на 5 мс.
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            Err(err) => {
                let _ = events.send(Event::Problem(vs_model::Problem {
                    code: ProblemCode::Io,
                    message: format!("daemon read: {err}"),
                    retryable: true,
                    detail: None,
                }));
                return;
            }
        }
    }
}

fn dispatch(
    frame: FrameOwned,
    pending: &Mutex<HashMap<u32, MpscSender<FrameOwned>>>,
    events: &broadcast::Sender<Event>,
    seqs: &mut HashMap<u32, u32>,
) {
    if frame.op == Op::Error {
        // Ошибка может быть и ответом на конкретный запрос, и асинхронным событием.
        if let Some(sender) = lock(pending).remove(&frame.key) {
            let _ = sender.send(frame);
            return;
        }
    }
    match frame.op {
        Op::PaneData | Op::PaneStatus | Op::PaneExited | Op::Paused | Op::Error => {
            let seq = {
                let counter = seqs.entry(frame.key).or_insert(0);
                *counter = counter.saturating_add(1);
                *counter
            };
            match wire::decode_event(frame.op, frame.key, &frame.payload, seq) {
                Ok(event) => {
                    let _ = events.send(event);
                }
                Err(err) => {
                    let _ = events.send(Event::Problem(vs_model::Problem {
                        code: ProblemCode::DaemonProtocol,
                        message: err.to_string(),
                        retryable: false,
                        detail: None,
                    }));
                }
            }
        }
        _ => {
            let sender = lock(pending).remove(&frame.key);
            if let Some(sender) = sender {
                let _ = sender.send(frame);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame;
    use crate::frame::{key_for_pane, pane_from_key};
    use crate::CreditWindow;
    use std::os::unix::net::UnixListener;
    use std::os::unix::process::ExitStatusExt;
    use std::sync::atomic::{AtomicU32, Ordering};
    use vs_model::{ObservedStatus, StatusSource, TabId};
    use vs_termstate::Snapshot;

    fn pane(tab: u32, leaf: u16) -> vs_model::PaneId {
        vs_model::PaneId {
            tab: TabId(tab),
            leaf,
        }
    }

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("vsipc-{tag}-{}-{unique}", std::process::id()));
            std::fs::create_dir_all(&path).expect("temp dir");
            Self { path }
        }

        fn join(&self, name: &str) -> PathBuf {
            self.path.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    struct StubConn {
        stream: UnixStream,
        buf: Vec<u8>,
    }

    impl StubConn {
        fn new(stream: UnixStream) -> Self {
            Self {
                stream,
                buf: Vec::new(),
            }
        }

        fn next_frame(&mut self) -> FrameOwned {
            let mut chunk = [0_u8; 8192];
            loop {
                let mut cursor: &[u8] = &self.buf;
                if let Some(frame) = frame::decode(&mut cursor).expect("decode") {
                    let consumed = self.buf.len() - cursor.len();
                    self.buf.drain(..consumed);
                    return frame;
                }
                let n = self.stream.read(&mut chunk).expect("stub read");
                assert!(n > 0, "клиент закрыл соединение до кадра");
                self.buf.extend_from_slice(&chunk[..n]);
            }
        }

        fn send(&mut self, bytes: &[u8]) {
            self.stream.write_all(bytes).expect("stub write");
            self.stream.flush().expect("stub flush");
        }

        fn hello(&mut self) -> String {
            let frame = self.next_frame();
            assert_eq!(frame.op, Op::Hello, "первый кадр — Hello");
            assert_eq!(frame.key, 0);
            wire::decode_hello(&frame.payload).expect("hello token")
        }
    }

    struct Stub {
        path: PathBuf,
        handle: Option<JoinHandle<()>>,
    }

    impl Stub {
        fn start<F>(dir: &TempDir, handler: F) -> Self
        where
            F: FnOnce(StubConn) + Send + 'static,
        {
            let path = dir.join("vsd.sock");
            let listener = UnixListener::bind(&path).expect("bind stub");
            let handle = std::thread::spawn(move || {
                let (stream, _) = listener.accept().expect("accept");
                handler(StubConn::new(stream));
            });
            Self {
                path,
                handle: Some(handle),
            }
        }
    }

    impl Drop for Stub {
        fn drop(&mut self) {
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn spec() -> vs_model::PtySpec {
        vs_model::PtySpec {
            program: "vibe".to_owned(),
            args: vec!["--resume".to_owned(), "abc".to_owned()],
            cwd: "/home/u/proj".to_owned(),
            env: vec![("TERM".to_owned(), "xterm-256color".to_owned())],
            rows: 40,
            cols: 120,
            detach: true,
        }
    }

    #[test]
    fn hello_ok_and_list_panes() {
        let dir = TempDir::new("hello");
        let stub = Stub::start(&dir, |mut conn| {
            let token = conn.hello();
            assert_eq!(token, "s3cret");
            conn.send(&wire::hello_ok(4242).unwrap());
            let req = conn.next_frame();
            assert_eq!(req.op, Op::ListPanes);
            let info = wire::PaneInfo {
                pane: pane(7, 0),
                session_id: "sess-1".to_owned(),
                pid: 99,
                rows: 40,
                cols: 120,
                alive: true,
            };
            let mut out = Vec::new();
            wire::encode_response(&Response::Panes(vec![info]), req.key, &mut out).expect("encode");
            conn.send(&out);
        });

        let mut client = DaemonClient::connect(&stub.path, "s3cret").expect("connect");
        assert_eq!(client.daemon_pid(), 4242);
        let resp = client
            .call(Request::ListPanes, Duration::from_secs(2))
            .expect("call");
        match resp {
            Response::Panes(panes) => {
                assert_eq!(panes.len(), 1);
                assert_eq!(panes[0].pane, pane(7, 0));
                assert_eq!(panes[0].pid, 99);
            }
            other => panic!("ожидали Panes, получили {other:?}"),
        }
        client.close();
    }

    #[test]
    fn unauthorized_without_token() {
        let dir = TempDir::new("unauth");
        let stub = Stub::start(&dir, |mut conn| {
            let token = conn.hello();
            if token.is_empty() {
                conn.send(&wire::error_frame("unauthorized", "token required").unwrap());
            } else {
                conn.send(&wire::hello_ok(1).unwrap());
            }
        });

        match DaemonClient::connect(&stub.path, "") {
            Err(IpcError::Unauthorized) => {}
            other => panic!("ожидали Unauthorized, получили {other:?}"),
        }
    }

    #[test]
    fn call_timeout_when_daemon_silent() {
        let dir = TempDir::new("silent");
        let stub = Stub::start(&dir, |mut conn| {
            let _ = conn.hello();
            conn.send(&wire::hello_ok(7).unwrap());
            // Молчим дольше клиентского таймаута, затем закрываем соединение.
            std::thread::sleep(Duration::from_millis(400));
        });

        let mut client = DaemonClient::connect(&stub.path, "t").expect("connect");
        match client.call(Request::ListPanes, Duration::from_millis(50)) {
            Err(IpcError::Timeout) => {}
            other => panic!("ожидали Timeout, получили {other:?}"),
        }
    }

    #[test]
    fn handshake_timeout_when_no_hello_ok() {
        let dir = TempDir::new("nohandshake");
        let stub = Stub::start(&dir, |mut conn| {
            let _ = conn.hello();
            std::thread::sleep(HANDSHAKE_TIMEOUT + Duration::from_millis(300));
        });

        match DaemonClient::connect(&stub.path, "t") {
            Err(IpcError::Timeout) => {}
            other => panic!("ожидали Timeout, получили {other:?}"),
        }
    }

    #[test]
    fn create_pane_roundtrip() {
        let dir = TempDir::new("create");
        let stub = Stub::start(&dir, |mut conn| {
            let _ = conn.hello();
            conn.send(&wire::hello_ok(11).unwrap());
            let req = conn.next_frame();
            let decoded = wire::decode_request(req.op, req.key, &req.payload).expect("request");
            match decoded {
                Request::CreatePane { session_id, spec } => {
                    assert_eq!(session_id, "sess-9");
                    assert_eq!(spec.args, vec!["--resume".to_owned(), "abc".to_owned()]);
                }
                other => panic!("ожидали CreatePane, получили {other:?}"),
            }
            let mut out = Vec::new();
            wire::encode_response(
                &Response::PaneCreated { pane: pane(1, 2) },
                req.key,
                &mut out,
            )
            .expect("encode");
            conn.send(&out);
        });

        let mut client = DaemonClient::connect(&stub.path, "t").expect("connect");
        let resp = client
            .call(
                Request::CreatePane {
                    session_id: "sess-9".to_owned(),
                    spec: spec(),
                },
                Duration::from_secs(2),
            )
            .expect("call");
        match resp {
            Response::PaneCreated { pane: created } => assert_eq!(created, pane(1, 2)),
            other => panic!("ожидали PaneCreated, получили {other:?}"),
        }
    }

    #[test]
    fn write_is_chunked_and_pane_keyed() {
        let dir = TempDir::new("write");
        let payload: Vec<u8> = (0..(crate::CHUNK + 100)).map(|i| (i % 251) as u8).collect();
        let expected = payload.clone();
        let stub = Stub::start(&dir, move |mut conn| {
            let _ = conn.hello();
            conn.send(&wire::hello_ok(12).unwrap());
            let mut collected = Vec::new();
            let mut frames = 0;
            let mut key = 0;
            while collected.len() < expected.len() {
                let frame = conn.next_frame();
                assert_eq!(frame.op, Op::Write);
                assert_eq!(frame.key, key_for_pane(pane(3, 1)));
                assert!(frame.payload.len() <= crate::CHUNK, "чанк не больше CHUNK");
                key = frame.key;
                collected.extend_from_slice(&frame.payload);
                frames += 1;
                assert!(frames <= 4, "слишком много чанков");
            }
            assert_eq!(collected, expected);
            let mut out = Vec::new();
            wire::encode_response(&Response::Ok, key, &mut out).expect("encode");
            conn.send(&out);
        });

        let mut client = DaemonClient::connect(&stub.path, "t").expect("connect");
        let resp = client
            .call(
                Request::Write {
                    pane: pane(3, 1),
                    bytes: payload,
                },
                Duration::from_secs(2),
            )
            .expect("call");
        assert!(matches!(resp, Response::Ok));
    }

    #[test]
    fn snapshot_roundtrip_with_ansi() {
        let dir = TempDir::new("snap");
        let snapshot = Snapshot {
            ansi: b"\x1b[31mhi\x1b[0m\r\n".to_vec(),
            rows: 40,
            cols: 120,
            truncated: true,
            reason: Some(vs_termstate::SnapshotGap::BudgetExceeded),
        };
        let expected = snapshot.clone();
        let stub = Stub::start(&dir, move |mut conn| {
            let _ = conn.hello();
            conn.send(&wire::hello_ok(13).unwrap());
            let req = conn.next_frame();
            assert_eq!(req.op, Op::Snapshot);
            let mut out = Vec::new();
            wire::encode_response(&Response::Snapshot { snapshot }, req.key, &mut out)
                .expect("encode");
            conn.send(&out);
        });

        let mut client = DaemonClient::connect(&stub.path, "t").expect("connect");
        let resp = client
            .call(
                Request::Snapshot { pane: pane(2, 0) },
                Duration::from_secs(2),
            )
            .expect("call");
        match resp {
            Response::Snapshot { snapshot } => {
                assert_eq!(snapshot.ansi, expected.ansi);
                assert!(snapshot.truncated);
                assert_eq!(snapshot.reason, expected.reason);
                assert_eq!(snapshot.rows, 40);
                assert_eq!(snapshot.cols, 120);
            }
            other => panic!("ожидали Snapshot, получили {other:?}"),
        }
    }

    #[test]
    fn pane_data_events_keep_monotone_seq() {
        let dir = TempDir::new("events");
        let target = pane(5, 0);
        let stub = Stub::start(&dir, move |mut conn| {
            let _ = conn.hello();
            conn.send(&wire::hello_ok(14).unwrap());
            let req = conn.next_frame();
            assert_eq!(req.op, Op::ListPanes);
            for chunk in ["a", "b", "c"] {
                let mut out = Vec::new();
                wire::encode_event(
                    &Event::PaneData {
                        pane: target,
                        seq: 0,
                        bytes: chunk.as_bytes().to_vec(),
                    },
                    &mut out,
                )
                .expect("encode");
                conn.send(&out);
            }
            let mut out = Vec::new();
            wire::encode_response(&Response::Panes(Vec::new()), req.key, &mut out).expect("encode");
            conn.send(&out);
        });

        let mut client = DaemonClient::connect(&stub.path, "t").expect("connect");
        let mut events = client.events();
        client
            .call(Request::ListPanes, Duration::from_secs(2))
            .expect("call");
        let mut seqs = Vec::new();
        for expected_seq in 1..=3_u32 {
            let event = events.try_recv().expect("событие PaneData");
            match event {
                Event::PaneData { pane, seq, bytes } => {
                    assert_eq!(pane, target);
                    assert_eq!(seq, expected_seq);
                    assert_eq!(bytes.len(), 1);
                }
                other => panic!("ожидали PaneData, получили {other:?}"),
            }
            seqs.push(expected_seq);
        }
        assert_eq!(seqs, vec![1, 2, 3]);
    }

    #[test]
    fn remote_error_maps_to_remote() {
        let dir = TempDir::new("remote");
        let stub = Stub::start(&dir, |mut conn| {
            let _ = conn.hello();
            conn.send(&wire::hello_ok(15).unwrap());
            let req = conn.next_frame();
            let payload = wire::error_payload("spawn_failed", "no vibe binary").unwrap();
            let mut out = Vec::new();
            let frame = frame::Frame {
                op: Op::Error,
                key: req.key,
                payload: std::borrow::Cow::Owned(payload),
            };
            frame::encode(&frame, &mut out);
            conn.send(&out);
        });

        let mut client = DaemonClient::connect(&stub.path, "t").expect("connect");
        match client.call(Request::ListPanes, Duration::from_secs(2)) {
            Err(IpcError::Remote { code, message }) => {
                assert_eq!(code, "spawn_failed");
                assert!(message.contains("vibe"));
            }
            other => panic!("ожидали Remote, получили {other:?}"),
        }
    }

    #[test]
    fn connect_missing_socket_is_daemon_down() {
        let dir = TempDir::new("nosock");
        match DaemonClient::connect(&dir.join("absent.sock"), "t") {
            Err(IpcError::DaemonDown) => {}
            other => panic!("ожидали DaemonDown, получили {other:?}"),
        }
    }

    #[test]
    fn launcher_reuses_running_daemon_and_creates_token() {
        let dir = TempDir::new("launcher");
        let stub = Stub::start(&dir, |mut conn| {
            let token = conn.hello();
            assert!(!token.is_empty(), "лончер обязан создать непустой токен");
            conn.send(&wire::hello_ok(21).unwrap());
        });
        let token_path = dir.join("token");
        let launcher = DaemonLauncher {
            socket_path: stub.path.clone(),
            token_path: token_path.clone(),
            bin_path: dir.join("vsd-does-not-exist"),
            log_path: dir.join("vsd.log"),
        };

        let client = launcher
            .ensure_running(Duration::from_millis(200))
            .expect("ensure_running");
        assert_eq!(client.daemon_pid(), 21);
        client.close();

        let mode = std::fs::metadata(&token_path)
            .expect("token file")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "токен только для владельца");
        assert!(!launcher.read_token().expect("read token").is_empty());
        assert_eq!(
            launcher.ensure_token().expect("ensure twice").len(),
            launcher.read_token().expect("read").len()
        );
    }

    #[test]
    fn launcher_reports_daemon_down_when_bin_fails() {
        let dir = TempDir::new("failbin");
        let script = dir.join("vsd");
        std::fs::write(&script, "#!/bin/sh\nexit 1\n").expect("write script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let launcher = DaemonLauncher {
            socket_path: dir.join("vsd.sock"),
            token_path: dir.join("token"),
            bin_path: script,
            log_path: dir.join("vsd.log"),
        };
        match launcher.ensure_running(Duration::from_millis(300)) {
            Err(IpcError::DaemonDown) => {}
            other => panic!("ожидали DaemonDown, получили {other:?}"),
        }
        assert!(launcher.pid_record().is_none(), "pid-файла быть не должно");
    }

    #[test]
    fn pid_record_roundtrip_and_liveness() {
        let dir = TempDir::new("pid");
        let path = dir.join("vsd.sock.pid");
        let record = PidRecord::capture_current().expect("capture");
        assert_eq!(record.pid, std::process::id());
        assert!(record.linux_start_ticks > 0);
        assert!(!record.boot_id.is_empty());
        assert_eq!(record.protocol, PROTOCOL_VERSION);
        assert!(record.is_alive());
        record.write(&path).expect("write");
        let read = PidRecord::read(&path).expect("read").expect("some");
        assert_eq!(read, record);

        let mut wrong_ticks = record.clone();
        wrong_ticks.linux_start_ticks += 1;
        assert!(!wrong_ticks.is_alive(), "другие тики — другой процесс");

        let mut wrong_boot = record.clone();
        wrong_boot.boot_id = "not-this-boot".to_owned();
        assert!(!wrong_boot.is_alive(), "другая загрузка — pid несравним");

        let mut dead = record;
        dead.pid = u32::MAX;
        assert!(!dead.is_alive());
        assert!(PidRecord::read(&dir.join("absent.pid"))
            .expect("read absent")
            .is_none());
    }

    #[test]
    fn shutdown_terminates_process_from_pid_record() {
        let dir = TempDir::new("shutdown");
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("spawn sleep");
        let launcher = DaemonLauncher {
            socket_path: dir.join("vsd.sock"),
            token_path: dir.join("token"),
            bin_path: dir.join("vsd"),
            log_path: dir.join("vsd.log"),
        };
        PidRecord::capture(child.id())
            .expect("capture child")
            .write(&launcher.pid_path())
            .expect("write pid record");
        assert!(launcher.pid_record().is_some());

        launcher.shutdown().expect("shutdown");
        let status = child.wait().expect("wait child");
        assert!(status.code().is_some() || status.signal().is_some());
        assert!(!launcher.pid_path().exists(), "pid-файл убирается");
        let _ = child.kill();
    }

    #[test]
    fn shutdown_without_pid_record_is_daemon_down() {
        let dir = TempDir::new("nopid");
        let launcher = DaemonLauncher {
            socket_path: dir.join("vsd.sock"),
            token_path: dir.join("token"),
            bin_path: dir.join("vsd"),
            log_path: dir.join("vsd.log"),
        };
        match launcher.shutdown() {
            Err(IpcError::DaemonDown) => {}
            other => panic!("ожидали DaemonDown, получили {other:?}"),
        }
        assert_eq!(launcher.pid_path(), dir.join("vsd.sock.pid"));
    }

    #[test]
    fn event_pane_status_and_exit_are_decoded() {
        let dir = TempDir::new("status");
        let target = pane(4, 2);
        let stub = Stub::start(&dir, move |mut conn| {
            let _ = conn.hello();
            conn.send(&wire::hello_ok(16).unwrap());
            let req = conn.next_frame();
            let mut out = Vec::new();
            wire::encode_event(
                &Event::PaneStatus {
                    pane: target,
                    session_id: "sess-3".to_owned(),
                    status: ObservedStatus {
                        status: vs_model::SessionStatus::Idle,
                        source: StatusSource::Osc7501,
                        at_ms: 1_700_000_000_000,
                    },
                },
                &mut out,
            )
            .expect("encode status");
            wire::encode_event(
                &Event::PaneExited {
                    pane: target,
                    exit: vs_pty::ExitInfo {
                        code: Some(7),
                        signal: None,
                    },
                },
                &mut out,
            )
            .expect("encode exit");
            conn.send(&out);
            let mut done = Vec::new();
            wire::encode_response(&Response::Ok, req.key, &mut done).expect("encode");
            conn.send(&done);
        });

        let mut client = DaemonClient::connect(&stub.path, "t").expect("connect");
        let mut events = client.events();
        client
            .call(Request::ListPanes, Duration::from_secs(2))
            .expect("call");
        assert!(matches!(
            events.try_recv().expect("status"),
            Event::PaneStatus { .. }
        ));
        match events.try_recv().expect("exit") {
            Event::PaneExited { pane, exit } => {
                assert_eq!(pane, target);
                assert_eq!(exit.code, Some(7));
            }
            other => panic!("ожидали PaneExited, получили {other:?}"),
        }
    }

    #[test]
    fn close_then_no_events_panic() {
        let dir = TempDir::new("close");
        let stub = Stub::start(&dir, |mut conn| {
            let _ = conn.hello();
            conn.send(&wire::hello_ok(17).unwrap());
        });
        let client = DaemonClient::connect(&stub.path, "t").expect("connect");
        let mut events = client.events();
        client.close();
        // Единственное допустимое сообщение после закрытия — Problem(DaemonDown),
        // дальше канал пуст; паники нет.
        while let Ok(event) = events.try_recv() {
            match event {
                Event::Problem(problem) => {
                    assert_eq!(problem.code, ProblemCode::DaemonDown);
                }
                other => panic!("после close ожидали Problem, получили {other:?}"),
            }
        }
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn public_types_are_send_sync_static() {
        fn assert_send_sync<T: Send + Sync + 'static>() {}
        assert_send_sync::<DaemonClient>();
        assert_send_sync::<DaemonLauncher>();
        assert_send_sync::<PidRecord>();
        assert_send_sync::<IpcError>();
        assert_send_sync::<Request>();
        assert_send_sync::<Response>();
        assert_send_sync::<Event>();
        assert_send_sync::<CreditWindow>();
    }

    #[test]
    fn pane_helpers_are_consistent() {
        assert_eq!(pane_from_key(key_for_pane(pane(9, 1))), pane(9, 1));
    }
}
