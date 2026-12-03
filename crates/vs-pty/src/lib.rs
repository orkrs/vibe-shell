//! `vs-pty` — процесс в псевдотерминале. Синхронный API, без `tokio`, без сети.
//!
//! Контракт: `docs/09-engineering-plan.md` §4.4. Владелец каталога — роль PTY (T11–T12).
//!
//! Зафиксированные решения:
//!
//! * Читатель отдаёт **сырые байты** и ничего не фильтрует — OSC режет `vs-termstate`
//!   (§4.4). Единственное преобразование: `EIO` на master-стороне трактуется как EOF,
//!   иначе поток-читатель не смог бы завершиться после выхода ребёнка (`reader.rs`).
//! * `PtyConfig::env` — полный набор окружения: `spawn` вызывает `env_clear()` и
//!   добавляет `TERM=xterm-256color` / `COLORTERM=truecolor`, только если их нет.
//!   Вызывающий передаёт набор явно ([`PtyConfig::for_program`] фильтрует его по
//!   белому списку `HOME`, `PATH`, `XDG_*`, `VIBE_*`), а [`PtyConfig::from_spec`]
//!   берёт белый список из окружения UI-процесса — так `vibe` находит `~/.vibe`.
//! * `Detach::Setsid` — `setsid()` в ребёнке перед `exec`: процесс переживает закрытие
//!   окна UI (SIGHUP от терминала UI до него не доходит) и получает `SIGWINCH` после
//!   [`PtyProcess::resize`], потому что slave становится его управляющим терминалом
//!   (`TIOCSCTTY`). Это решение по живучести (SP-2, ADR-0001), поэтому `Setsid` —
//!   значение по умолчанию в [`PtyConfig::for_program`].
//! * `Detach::None` — ребёнок остаётся в сессии вызывающего: `SIGWINCH` по `resize`
//!   ему не гарантирован (у процесса нет управляющего терминала).
//! * `Detach::SystemdScope` не реализован: SP-2 не закрыт, форма юнита не подтверждена
//!   → `PtyError::NotSupported`, а не догадка (§10.3, R-1).
//! * `Drop` НЕ убивает процесс: смысл `Detach` — живучесть, поэтому убийство только
//!   явным [`PtyProcess::kill`].
//!
//! Почему спавн не через `portable-pty`: `portable-pty 0.9` в `pre_exec` **всегда**
//! вызывает `setsid()` (`portable_pty::unix`, `spawn_command`), поэтому `Detach::None`
//! через него выразить нельзя. Здесь `openpty` берётся из `nix`, а `exec` — обычный
//! `std::process::Command` с `pre_exec`: ни `tokio`, ни `fork` руками.

mod reader;

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub use reader::{spawn_reader, PtyReader, DEFAULT_CHUNK};

/// `TERM`, который получает ребёнок, если вызывающий его не задал.
pub const DEFAULT_TERM: &str = "xterm-256color";
/// `COLORTERM`, который получает ребёнок, если вызывающий его не задал.
pub const DEFAULT_COLORTERM: &str = "truecolor";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermSize {
    pub rows: u16,
    pub cols: u16,
}

impl TermSize {
    pub const DEFAULT: TermSize = TermSize { rows: 24, cols: 80 };
}

/// Отвязка ребёнка от сессии вызывающего.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Detach {
    /// Ребёнок остаётся в сессии и группе вызывающего (SIGHUP при закрытии терминала
    /// UI доходит; `SIGWINCH` после `resize` не гарантирован).
    None,
    /// `setsid()` + управляющий терминал: SIGHUP от терминала UI не доходит,
    /// `resize` даёт `SIGWINCH`. Значение по умолчанию для панелей.
    Setsid,
    /// Транзиентный systemd-скоуп на панель (R-1). NEEDS-SPIKE SP-2 — сейчас
    /// `PtyError::NotSupported`.
    SystemdScope { unit: String },
}

#[derive(Clone, Debug)]
pub struct PtyConfig {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Полный набор переменных окружения ребёнка (`env_clear()` + этот список).
    pub env: Vec<(String, String)>,
    pub size: TermSize,
    pub detach: Detach,
}

impl PtyConfig {
    /// Конфиг с `Detach::Setsid` и `TERM`/`COLORTERM` по умолчанию.
    ///
    /// `env` копируется из `env`, но только для белого списка ключей (факт §3, §4.4):
    /// `HOME`, `PATH`, `XDG_*`, `VIBE_*`. Остальное не наследуется.
    pub fn for_program(
        program: impl Into<String>,
        args: Vec<String>,
        cwd: impl Into<PathBuf>,
        env: &[(String, String)],
        size: TermSize,
    ) -> Self {
        Self {
            program: program.into(),
            args,
            cwd: cwd.into(),
            env: inherited_env(env),
            size,
            detach: Detach::Setsid,
        }
    }

    /// Собирает конфиг из [`vs_model::PtySpec`] (MODEL): поля 1:1, `detach: bool`
    /// → [`Detach::Setsid`]/[`Detach::None`], `rows`/`cols` → [`TermSize`].
    ///
    /// Окружение: `spec.env` (по §4.1 это «полный набор», на практике `TERM` и
    /// `COLORTERM`) плюс унаследованные из окружения UI `HOME`, `PATH`, `XDG_*`,
    /// `VIBE_*` — инвариант §4.4. Значения из `spec.env` приоритетнее. Без
    /// `HOME`/`PATH` процесс `vibe` не нашёл бы `~/.vibe` и свои зависимости.
    pub fn from_spec(spec: &vs_model::PtySpec) -> Self {
        let mut env = inherited_ui_env();
        for (key, value) in &spec.env {
            match env.iter_mut().find(|(k, _)| k == key) {
                Some(slot) => slot.1 = value.clone(),
                None => env.push((key.clone(), value.clone())),
            }
        }
        Self {
            program: spec.program.clone(),
            args: spec.args.clone(),
            cwd: PathBuf::from(&spec.cwd),
            env,
            size: TermSize {
                rows: spec.rows,
                cols: spec.cols,
            },
            detach: if spec.detach {
                Detach::Setsid
            } else {
                Detach::None
            },
        }
    }
}

/// Часть окружения UI-процесса, которую разрешено наследовать (§4.4).
///
/// Читается `std::env::vars_os()`; не-UTF-8 ключи и значения отбрасываются, потому
/// что контракт `PtyConfig::env` — `Vec<(String, String)>`.
pub fn inherited_ui_env() -> Vec<(String, String)> {
    let vars: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(key, value)| Some((key.to_str()?.to_string(), value.to_str()?.to_string())))
        .collect();
    inherited_env(&vars)
}

/// Фильтр окружения для [`PtyConfig::for_program`]: `HOME`, `PATH`, `XDG_*`, `VIBE_*`.
pub fn inherited_env(env: &[(String, String)]) -> Vec<(String, String)> {
    env.iter()
        .filter(|(key, _)| {
            key == "HOME" || key == "PATH" || key.starts_with("XDG_") || key.starts_with("VIBE_")
        })
        .cloned()
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

#[derive(Debug, thiserror::Error)]
pub enum PtyError {
    #[error("spawn {program}: {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("not supported: {0}")]
    NotSupported(&'static str),
    #[error("already closed")]
    AlreadyClosed,
}

/// Процесс, запущенный в PTY. Один владелец: reader/`writer` — дубли master-fd.
pub struct PtyProcess {
    child: Child,
    master: File,
    pid: u32,
    detached: bool,
    reader_taken: bool,
    exited: Option<ExitInfo>,
}

impl PtyProcess {
    /// Запускает `cfg.program` в новом PTY размером `cfg.size`.
    pub fn spawn(cfg: PtyConfig) -> Result<Self, PtyError> {
        let detached = match &cfg.detach {
            Detach::None => false,
            Detach::Setsid => true,
            Detach::SystemdScope { .. } => {
                return Err(PtyError::NotSupported(
                    "Detach::SystemdScope: NEEDS-SPIKE SP-2",
                ))
            }
        };

        let winsize = libc::winsize {
            ws_row: cfg.size.rows,
            ws_col: cfg.size.cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let pair = nix::pty::openpty(Some(&winsize), None::<&nix::sys::termios::Termios>).map_err(
            |errno| PtyError::Spawn {
                program: cfg.program.clone(),
                source: io::Error::from(errno),
            },
        )?;
        let nix::pty::OpenptyResult { master, slave } = pair;
        let master = File::from(master);
        let slave = File::from(slave);
        // Ребёнок не должен унаследовать ни master (иначе читатель не увидит EOF),
        // ни лишнюю копию slave: stdio отдаём через Stdio, он делает dup2 сам.
        set_cloexec(master.as_raw_fd())?;
        set_cloexec(slave.as_raw_fd())?;

        let mut cmd = Command::new(&cfg.program);
        cmd.args(&cfg.args)
            .current_dir(&cfg.cwd)
            .env_clear()
            .envs(build_env(&cfg.env))
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));

        // SAFETY: `pre_exec` выполняется в ребёнке после dup2 stdio (так устроен
        // std::process) и до exec. Внутри только async-signal-safe вызовы libc:
        // сброс диспозиций сигналов, `setsid`, `ioctl(TIOCSCTTY)`.
        unsafe {
            cmd.pre_exec(move || {
                reset_child_signals();
                if detached {
                    if libc::setsid() == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    // slave уже на fd 0 — делаем его управляющим терминалом,
                    // без этого `resize` не породит SIGWINCH.
                    if libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }

        let child = cmd.spawn().map_err(|source| PtyError::Spawn {
            program: cfg.program.clone(),
            source,
        })?;
        let pid = child.id();
        Ok(Self {
            child,
            master,
            pid,
            detached,
            reader_taken: false,
            exited: None,
        })
    }

    /// pid непосредственного ребёнка (при `Detach::Setsid` он же лидер сессии).
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Отдаёт поток сырых байт из master. Ровно один раз: второй вызов —
    /// `PtyError::AlreadyClosed` (одна панель — один читатель, DAEMON T17).
    pub fn take_reader(&mut self) -> Result<Box<dyn Read + Send>, PtyError> {
        if self.reader_taken {
            return Err(PtyError::AlreadyClosed);
        }
        let file = self.master.try_clone()?;
        self.reader_taken = true;
        Ok(Box::new(PtyReader::new(file)))
    }

    /// Новый писатель в PTY. Каждый вызов — независимый дубль master-fd, поэтому
    /// вызывающий может держать его под мьютексом (DAEMON T17).
    pub fn writer(&self) -> Result<Box<dyn Write + Send>, PtyError> {
        Ok(Box::new(self.master.try_clone()?))
    }

    /// `TIOCSWINSZ` на master. При `Detach::Setsid` ядро шлёт `SIGWINCH` в
    /// foreground-группу ребёнка; читатель при этом не блокируется.
    pub fn resize(&self, size: TermSize) -> Result<(), PtyError> {
        let winsize = libc::winsize {
            ws_row: size.rows,
            ws_col: size.cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: master-fd жив (`self.master`), `winsize` — локальная копия.
        let rc = unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ as _, &winsize) };
        if rc == -1 {
            return Err(PtyError::Io(io::Error::last_os_error()));
        }
        Ok(())
    }

    /// SIGHUP всей группе (при `Setsid`) с grace-периодом 500 мс, затем SIGKILL.
    /// Ребёнок гарантированно пожат: после возврата `try_wait` даёт `Some`.
    pub fn kill(&mut self) -> Result<(), PtyError> {
        if self.exited.is_some() {
            return Err(PtyError::AlreadyClosed);
        }
        if self.try_wait()?.is_some() {
            return Err(PtyError::AlreadyClosed);
        }

        self.signal_group(libc::SIGHUP)?;
        for _ in 0..KILL_GRACE_STEPS {
            if self.try_wait()?.is_some() {
                return Ok(());
            }
            std::thread::sleep(KILL_GRACE_STEP);
        }

        self.signal_group(libc::SIGKILL)?;
        // SIGKILL уже доставлен — wait вернётся сразу; так мы не оставляем зомби.
        let status = self.child.wait()?;
        self.exited = Some(exit_info(status));
        Ok(())
    }

    /// Неблокирующая проверка выхода. `Some` кэшируется: повторный вызов стабилен.
    pub fn try_wait(&mut self) -> Result<Option<ExitInfo>, PtyError> {
        if let Some(info) = self.exited {
            return Ok(Some(info));
        }
        match self.child.try_wait()? {
            Some(status) => {
                let info = exit_info(status);
                self.exited = Some(info);
                Ok(Some(info))
            }
            None => Ok(None),
        }
    }

    /// Блокирующее ожидание выхода и пожинание ребёнка.
    pub fn wait_blocking(mut self) -> ExitInfo {
        if let Some(info) = self.exited {
            return info;
        }
        match self.child.wait() {
            Ok(status) => exit_info(status),
            Err(_) => ExitInfo {
                code: None,
                signal: None,
            },
        }
    }

    /// Как [`PtyProcess::wait_blocking`], но с дедлайном (S3, docs/13 §2.3).
    ///
    /// Процесс в D-state не умирает даже от SIGKILL — без таймаута `close()` зависал бы
    /// навсегда. По дедлайну возвращаем «код неизвестен», но зомби не оставляем: делаем
    /// финальный `try_wait`, а если ребёнок всё ещё жив — `SIGKILL` и короткий spin.
    pub fn wait_blocking_timeout(mut self, timeout: Duration) -> ExitInfo {
        if let Some(info) = self.exited {
            return info;
        }
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    let info = exit_info(status);
                    self.exited = Some(info);
                    return info;
                }
                Ok(None) => {}
                Err(_) => {
                    return ExitInfo {
                        code: None,
                        signal: None,
                    }
                }
            }
            if std::time::Instant::now() >= deadline {
                // Не зависать вечно: добиваем и возвращаем «неизвестно».
                let _ = self.signal_group(libc::SIGKILL);
                for _ in 0..50 {
                    if let Ok(Some(status)) = self.child.try_wait() {
                        let info = exit_info(status);
                        self.exited = Some(info);
                        return info;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                return ExitInfo {
                    code: None,
                    signal: None,
                };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn signal_group(&self, signo: libc::c_int) -> Result<(), PtyError> {
        let pid = self.pid as libc::pid_t;
        let target = if self.detached { -pid } else { pid };
        // SAFETY: kill — чистый syscall, побочных эффектов в нашей памяти нет.
        let rc = unsafe { libc::kill(target, signo) };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        // Процесс уже умер — цель достигнута.
        if err.raw_os_error() == Some(libc::ESRCH) {
            return Ok(());
        }
        Err(PtyError::Io(err))
    }
}

const KILL_GRACE_STEP: Duration = Duration::from_millis(5);
const KILL_GRACE_STEPS: usize = 100;

fn set_cloexec(fd: libc::c_int) -> Result<(), PtyError> {
    // SAFETY: только fcntl над живым fd.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags == -1 {
        return Err(PtyError::Io(io::Error::last_os_error()));
    }
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
    if rc == -1 {
        return Err(PtyError::Io(io::Error::last_os_error()));
    }
    Ok(())
}

fn build_env(env: &[(String, String)]) -> Vec<(String, String)> {
    let mut out = env.to_vec();
    for (key, value) in [
        (DEFAULT_TERM_KEY, DEFAULT_TERM),
        (DEFAULT_COLORTERM_KEY, DEFAULT_COLORTERM),
    ] {
        if !out.iter().any(|(k, _)| k.as_str() == key) {
            out.push((key.to_string(), value.to_string()));
        }
    }
    out
}

const DEFAULT_TERM_KEY: &str = "TERM";
const DEFAULT_COLORTERM_KEY: &str = "COLORTERM";

/// Async-signal-safe часть `pre_exec` (без аллокаций).
fn reset_child_signals() {
    for signo in [
        libc::SIGCHLD,
        libc::SIGHUP,
        libc::SIGINT,
        libc::SIGQUIT,
        libc::SIGTERM,
        libc::SIGALRM,
        libc::SIGPIPE,
        libc::SIGWINCH,
    ] {
        // SAFETY: signal(2) с SIG_DFL; в ребёнке до exec, аллокаций нет.
        unsafe {
            libc::signal(signo, libc::SIG_DFL);
        }
    }
    // SAFETY: пустая маска — разблокировать все сигналы перед exec.
    unsafe {
        let empty: libc::sigset_t = std::mem::zeroed();
        libc::sigprocmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut());
    }
}

fn exit_info(status: std::process::ExitStatus) -> ExitInfo {
    use std::os::unix::process::ExitStatusExt;
    ExitInfo {
        code: status.code(),
        signal: status.signal(),
    }
}

// Тесты окружения/спавна живут в модуле `spawn`, чтобы работала команда приёмки
// `cargo test -p vs-pty spawn::` (T11, §7).
#[cfg(test)]
mod test_support {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    pub const TIMEOUT: Duration = Duration::from_secs(10);

    pub fn bash(script: &str) -> PtyConfig {
        PtyConfig {
            program: "/bin/bash".to_string(),
            args: vec!["-c".to_string(), script.to_string()],
            cwd: std::env::temp_dir(),
            env: vec![
                ("PATH".to_string(), "/usr/bin:/bin".to_string()),
                ("HOME".to_string(), "/tmp".to_string()),
            ],
            size: TermSize::DEFAULT,
            detach: Detach::Setsid,
        }
    }

    /// Вывод PTY, собранный потоком-читателем (§8.4: ожидание с таймаутом).
    pub struct Captured {
        rx: Receiver<Vec<u8>>,
        handle: Option<JoinHandle<()>>,
        buf: Vec<u8>,
    }

    impl Captured {
        pub fn start(reader: Box<dyn Read + Send>) -> Self {
            let (tx, rx) = channel();
            let handle = spawn_reader(reader, 4096, tx);
            Self {
                rx,
                handle: Some(handle),
                buf: Vec::new(),
            }
        }

        pub fn text(&self) -> String {
            String::from_utf8_lossy(&self.buf).into_owned()
        }

        pub fn wait_for(&mut self, needle: &str, timeout: Duration) {
            let deadline = Instant::now() + timeout;
            loop {
                if self.text().contains(needle) {
                    return;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                assert!(
                    !left.is_zero(),
                    "не дождались {needle:?} за {timeout:?}; получено: {:?}",
                    self.text()
                );
                match self.rx.recv_timeout(left) {
                    Ok(chunk) => self.buf.extend_from_slice(&chunk),
                    Err(err) => panic!(
                        "поток-читатель закрылся, не отдав {needle:?} ({err}); получено: {:?}",
                        self.text()
                    ),
                }
            }
        }

        /// Читает до EOF канала (поток-читатель завершился) или до таймаута.
        pub fn drain_until_eof(&mut self, timeout: Duration) {
            let deadline = Instant::now() + timeout;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                assert!(!left.is_zero(), "нет EOF за {timeout:?}");
                match self.rx.recv_timeout(left) {
                    Ok(chunk) => self.buf.extend_from_slice(&chunk),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        panic!("нет EOF за {timeout:?}; получено: {:?}", self.text())
                    }
                }
            }
        }

        pub fn join(&mut self) {
            if let Some(handle) = self.handle.take() {
                handle.join().expect("поток-читатель паникнул");
            }
            while let Ok(chunk) = self.rx.try_recv() {
                self.buf.extend_from_slice(&chunk);
            }
        }
    }
}

#[cfg(test)]
mod spawn {
    use super::test_support::{bash, Captured, TIMEOUT};
    use super::*;

    #[test]
    fn roundtrip_exit_code() {
        let mut proc = PtyProcess::spawn(bash("echo ok; exit 7")).expect("spawn");
        let mut out = Captured::start(proc.take_reader().expect("reader"));
        assert_eq!(
            proc.wait_blocking(),
            ExitInfo {
                code: Some(7),
                signal: None
            }
        );
        out.join();
        assert!(
            out.text().contains("ok"),
            "ожидали 'ok' в выводе: {:?}",
            out.text()
        );
    }

    #[test]
    fn exit_by_signal() {
        let proc = PtyProcess::spawn(bash("kill -TERM $$; sleep 1")).expect("spawn");
        assert_eq!(
            proc.wait_blocking(),
            ExitInfo {
                code: None,
                signal: Some(libc::SIGTERM)
            }
        );
    }

    #[test]
    fn writer_roundtrip() {
        let mut proc = PtyProcess::spawn(bash("read -r line; echo \"got:$line\"")).expect("spawn");
        let mut out = Captured::start(proc.take_reader().expect("reader"));
        let mut writer = proc.writer().expect("writer");
        writer.write_all(b"hi\n").expect("write");
        writer.flush().expect("flush");
        out.wait_for("got:hi", TIMEOUT);
        assert_eq!(proc.wait_blocking().code, Some(0));
    }

    #[test]
    fn env_defaults_and_clear() {
        let mut cfg = bash("echo \"T=$TERM C=$COLORTERM H=$HOME\"");
        cfg.env = vec![
            ("PATH".to_string(), "/usr/bin:/bin".to_string()),
            ("HOME".to_string(), "/tmp/vs-pty-home".to_string()),
        ];
        let mut proc = PtyProcess::spawn(cfg).expect("spawn");
        let mut out = Captured::start(proc.take_reader().expect("reader"));
        out.wait_for("T=xterm-256color C=truecolor H=/tmp/vs-pty-home", TIMEOUT);
        assert_eq!(proc.wait_blocking().code, Some(0));
    }

    #[test]
    fn env_term_not_duplicated() {
        let mut cfg = bash("echo \"T=$TERM\"");
        cfg.env
            .push(("TERM".to_string(), "screen-256color".to_string()));
        let mut proc = PtyProcess::spawn(cfg).expect("spawn");
        let mut out = Captured::start(proc.take_reader().expect("reader"));
        out.wait_for("T=screen-256color", TIMEOUT);
        assert_eq!(proc.wait_blocking().code, Some(0));
    }

    #[test]
    fn inherited_env_whitelist() {
        let env = vec![
            ("HOME".to_string(), "/home/u".to_string()),
            ("PATH".to_string(), "/bin".to_string()),
            ("XDG_RUNTIME_DIR".to_string(), "/run/u".to_string()),
            ("VIBE_HOME".to_string(), "/home/u/.vibe".to_string()),
            ("SECRET_TOKEN".to_string(), "nope".to_string()),
            ("LANG".to_string(), "C".to_string()),
        ];
        let kept: Vec<String> = inherited_env(&env).into_iter().map(|(k, _)| k).collect();
        assert_eq!(kept, vec!["HOME", "PATH", "XDG_RUNTIME_DIR", "VIBE_HOME"]);
        let cfg = PtyConfig::for_program("/bin/bash", vec![], "/tmp", &env, TermSize::DEFAULT);
        assert_eq!(cfg.detach, Detach::Setsid);
        assert_eq!(cfg.env.len(), 4);
    }

    #[test]
    fn cwd_is_honored() {
        let dir = std::env::temp_dir().join(format!("vs-pty-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmpdir");
        let mut cfg = bash("pwd");
        cfg.cwd = dir.clone();
        let mut proc = PtyProcess::spawn(cfg).expect("spawn");
        let mut out = Captured::start(proc.take_reader().expect("reader"));
        let expected = dir.display().to_string();
        out.wait_for(&expected, TIMEOUT);
        assert_eq!(proc.wait_blocking().code, Some(0));
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn detach_setsid_makes_session_leader() {
        let proc = PtyProcess::spawn(bash("sleep 0.3")).expect("spawn");
        let pid = proc.pid() as libc::pid_t;
        // SAFETY: getsid — чистый syscall.
        assert_eq!(
            unsafe { libc::getsid(pid) },
            pid,
            "ожидали нового лидера сессии"
        );
        assert_eq!(proc.wait_blocking().code, Some(0));
    }

    #[test]
    fn detach_none_keeps_session() {
        let mut cfg = bash("sleep 0.3");
        cfg.detach = Detach::None;
        let mut proc = PtyProcess::spawn(cfg).expect("spawn");
        let pid = proc.pid() as libc::pid_t;
        // SAFETY: getsid — чистый syscall.
        let our_sid = unsafe { libc::getsid(0) };
        assert_eq!(
            unsafe { libc::getsid(pid) },
            our_sid,
            "при Detach::None ребёнок остаётся в сессии вызывающего"
        );
        assert!(proc.kill().is_ok());
        assert!(proc.try_wait().expect("try_wait").is_some());
    }

    #[test]
    fn from_spec_maps_fields_and_env() {
        let spec = vs_model::PtySpec {
            program: "/bin/bash".to_string(),
            args: vec!["-c".to_string(), "echo hi".to_string()],
            cwd: std::env::temp_dir().display().to_string(),
            env: vec![("TERM".to_string(), "screen-256color".to_string())],
            rows: 30,
            cols: 90,
            detach: true,
        };
        let cfg = PtyConfig::from_spec(&spec);
        assert_eq!(cfg.program, "/bin/bash");
        assert_eq!(cfg.cwd, std::env::temp_dir());
        assert_eq!(cfg.size, TermSize { rows: 30, cols: 90 });
        assert_eq!(cfg.detach, Detach::Setsid);
        assert!(
            cfg.env
                .iter()
                .any(|(k, v)| k == "TERM" && v == "screen-256color"),
            "значение из spec.env должно побеждать: {:?}",
            cfg.env
        );
        assert!(cfg.env.iter().all(|(k, _)| {
            k == "TERM"
                || k == "COLORTERM"
                || k == "HOME"
                || k == "PATH"
                || k.starts_with("XDG_")
                || k.starts_with("VIBE_")
        }));
    }

    #[test]
    fn from_spec_spawns_process() {
        let spec = vs_model::PtySpec {
            program: "/bin/bash".to_string(),
            args: vec!["-c".to_string(), "echo spec-ok; exit 3".to_string()],
            cwd: std::env::temp_dir().display().to_string(),
            env: Vec::new(),
            rows: 24,
            cols: 80,
            detach: true,
        };
        let mut proc = PtyProcess::spawn(PtyConfig::from_spec(&spec)).expect("spawn");
        let mut out = Captured::start(proc.take_reader().expect("reader"));
        assert_eq!(proc.wait_blocking().code, Some(3));
        out.join();
        assert!(out.text().contains("spec-ok"), "вывод: {:?}", out.text());
    }

    #[test]
    fn from_spec_detach_false_is_none() {
        let spec = vs_model::PtySpec {
            program: "/bin/true".to_string(),
            args: Vec::new(),
            cwd: std::env::temp_dir().display().to_string(),
            env: Vec::new(),
            rows: 24,
            cols: 80,
            detach: false,
        };
        assert_eq!(PtyConfig::from_spec(&spec).detach, Detach::None);
    }

    /// DAEMON держит процесс в `Mutex`/`Arc`, ошибки ходят через границу крейта
    /// (§10.11: `Send + Sync + 'static`).
    #[test]
    fn types_are_send_sync_static() {
        fn assert_bounds<T: Send + Sync + 'static>() {}
        assert_bounds::<PtyProcess>();
        assert_bounds::<PtyConfig>();
        assert_bounds::<PtyError>();
        assert_bounds::<ExitInfo>();
        assert_bounds::<TermSize>();
        assert_bounds::<Detach>();
    }

    #[test]
    fn systemd_scope_not_supported() {
        let mut cfg = bash("true");
        cfg.detach = Detach::SystemdScope {
            unit: "vs-pane-1.scope".to_string(),
        };
        match PtyProcess::spawn(cfg) {
            Err(PtyError::NotSupported(text)) => assert!(text.contains("SP-2")),
            Err(other) => panic!("ожидали NotSupported, получили {other:?}"),
            Ok(proc) => panic!("ожидали NotSupported, получили pid {}", proc.pid()),
        }
    }

    #[test]
    fn kill_terminates_and_is_idempotent() {
        let mut proc = PtyProcess::spawn(bash("sleep 30")).expect("spawn");
        let pid = proc.pid() as libc::pid_t;
        // SAFETY: kill(pid, 0) — только проверка существования.
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
        proc.kill().expect("kill");
        assert!(proc.try_wait().expect("try_wait").is_some());
        assert!(matches!(proc.kill(), Err(PtyError::AlreadyClosed)));
        assert_eq!(proc.pid(), pid as u32);
    }

    #[test]
    fn take_reader_once_only() {
        let mut proc = PtyProcess::spawn(bash("sleep 0.3")).expect("spawn");
        let _reader = proc.take_reader().expect("reader");
        assert!(matches!(proc.take_reader(), Err(PtyError::AlreadyClosed)));
        assert!(proc.kill().is_ok());
    }

    #[test]
    fn spawn_of_missing_program_is_typed() {
        let mut cfg = bash("true");
        cfg.program = "/nonexistent/vs-pty-program".to_string();
        match PtyProcess::spawn(cfg) {
            Err(PtyError::Spawn { program, .. }) => {
                assert_eq!(program, "/nonexistent/vs-pty-program")
            }
            Err(other) => panic!("ожидали PtyError::Spawn, получили {other:?}"),
            Ok(proc) => panic!("ожидали ошибку, получили pid {}", proc.pid()),
        }
    }
}

#[cfg(test)]
mod env {
    use super::*;

    #[test]
    fn build_env_adds_defaults_once() {
        let env = build_env(&[]);
        assert_eq!(
            env,
            vec![
                ("TERM".to_string(), "xterm-256color".to_string()),
                ("COLORTERM".to_string(), "truecolor".to_string()),
            ]
        );
        let env = build_env(&[("TERM".to_string(), "xterm".to_string())]);
        assert_eq!(
            env,
            vec![
                ("TERM".to_string(), "xterm".to_string()),
                ("COLORTERM".to_string(), "truecolor".to_string()),
            ]
        );
    }
}
