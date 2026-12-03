//! `vs-daemon` — bin `vsd`: сокет, токен, реестр панелей, потоки-читатели, fanout, снапшоты,
//! жизненный цикл (docs/09-engineering-plan.md §3.1, §4.6, задачи T16–T20, T31).
//!
//! # Роль
//!
//! Демон — единственный владелец PTY: панель живёт вне процесса UI, отключение клиента её не
//! убивает (DoD-5, инвариант §4.6 (1)). Всё, что демон делает снаружи, — Unix-сокет `0600`,
//! который понимает только [`vs_ipc`]: формат кадров не дублируется, `vsd` ходит через
//! [`vs_ipc::wire`].
//!
//! # Что запрещено и почему
//!
//! * **RPC.** Демон не знает про `vibe-app-server` (§3.1 «Нельзя»); `blocked` приходит только
//!   из OSC 7501 живого PTY (факт §3).
//! * **Файлы `~/.vibe`.** Демон их не читает и не пишет — это STORE. У демона нет ни одного
//!   пути внутрь `~/.vibe`, поэтому `check-vibe-untouched.sh` по построению зелёный.
//! * **Ответ на `ESC]7501;?`.** `vs-termstate` байты наружу не отдаёт; демон пересылает клиенту
//!   только то, что прочитал из PTY, и никогда не пишет в PTY по своей инициативе (§10.5).
//!
//! # Состав
//!
//! | Модуль | Задача | Что внутри |
//! |---|---|---|
//! | [`socket`] | T16 | CLI-конфиг → Unix-сокет `0600`, flock (один демон на сокет), токен, `PidRecord`, авторизация `Hello`, акцепт и жизненный цикл |
//! | [`panes`] | T17 | [`panes::Pane`]: процесс в PTY, поток-читатель на панель, `Write`/`Resize`/`Close`, `PaneData`/`PaneExited` |
//! | [`status`] | T18 | [`status::StatusGate`]: `PaneStatus` из reducer'а `vs-termstate`, дедуп по `(status, source)` |
//! | [`pump`] | T19 | [`pump::PanePump`]: батчи ≤[`pump::MAX_BATCH`] (48 KiB), кредитное окно, `Paused`/`DropOldest` с `dropped_bytes` |
//! | [`snapshot`] | T20 | [`snapshot::pane_snapshot`]: снапшот панели в любой момент, бюджет 2 MiB, `truncated` |
//! | [`session_registry`] | T31 | [`session_registry::SessionRegistry`]: реестр панелей, `ListPanes`, fanout, реконнект, `close_all` по `idle_exit_secs` |
//!
//! # Потоки данных
//!
//! ```text
//! PTY master ──► поток-читатель панели ──► TerminalState::feed ──► StatusGate ──► PaneStatus
//!                     │                                                            (fanout)
//!                     ├──► Pump на каждого клиента (≤48 KiB, кредиты) ──► PaneData
//!                     └──► EOF/ошибка ──► PaneExited
//! ```
//!
//! `feed` вызывается **до** fanout: клиент, получивший порцию байтов, уже может спросить статус
//! (инвариант T18 «байты не теряются»).

#![deny(missing_docs)]
#![deny(missing_debug_implementations)]

pub mod log;
pub mod panes;
pub mod pump;
pub mod recovery;
pub mod session_registry;
pub mod snapshot;
pub mod socket;
pub mod status;

#[cfg(test)]
pub(crate) mod testkit;

mod signals;

use std::path::{Path, PathBuf};

pub use log::{Level, Logger};
pub use panes::{Pane, PaneSignal, PaneSink};
pub use pump::{Batch, PanePump, PumpOut, MAX_BATCH, MAX_BUFFERED};
pub use session_registry::{RegistryConfig, SessionRegistry};
pub use snapshot::{pane_snapshot, SNAPSHOT_BUDGET};
pub use socket::{BoundDaemon, DIR_MODE, SOCKET_MODE};
pub use status::{pane_status, StatusGate};

/// Конфигурация демона — контракт §4.6 без изменений.
#[derive(Clone, Debug)]
pub struct DaemonConfig {
    /// Путь Unix-сокета (родительский каталог создаётся, сокет — `0600`).
    pub socket_path: PathBuf,
    /// Файл токена `0600`; токен обязателен в `Hello` (§4.5).
    pub token_path: PathBuf,
    /// Бинарь `vibe` (демон его не запускает: argv собирает CORE по `PtySpec`).
    pub vibe_bin: PathBuf,
    /// Лог демона (дописывается; тот же файл получает лончер для stdout/stderr).
    pub log_path: PathBuf,
    /// Бюджет снапшота панели в байтах, по умолчанию 2 MiB.
    pub snapshot_budget_bytes: usize,
    /// Пытаться транзиентный systemd-скоуп на панель (SP-2); при недоступности — `Setsid`.
    pub systemd_scope: bool,
    /// Выход демона, если нет клиентов и живых панелей; по умолчанию 1800 с.
    pub idle_exit_secs: u64,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        let dir = default_runtime_dir();
        Self {
            socket_path: dir.join("vsd.sock"),
            token_path: dir.join("token"),
            vibe_bin: PathBuf::from("vibe"),
            log_path: dir.join("vsd.log"),
            snapshot_budget_bytes: SNAPSHOT_BUDGET,
            systemd_scope: false,
            idle_exit_secs: 1800,
        }
    }
}

impl DaemonConfig {
    /// Конфиг с явными путями и остальными значениями по умолчанию.
    #[must_use]
    pub fn with_paths(
        socket_path: impl Into<PathBuf>,
        token_path: impl Into<PathBuf>,
        log_path: impl Into<PathBuf>,
    ) -> Self {
        Self {
            socket_path: socket_path.into(),
            token_path: token_path.into(),
            log_path: log_path.into(),
            ..Self::default()
        }
    }
}

/// Каталог сокета/токена/лога: `$XDG_RUNTIME_DIR/vibe-shell`, иначе `/tmp/vibe-shell-<uid>`.
///
/// Каталог берётся из окружения, а не из `~/.vibe`: у демона нет путей внутрь хранилища Vibe.
#[must_use]
pub fn default_runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let dir = PathBuf::from(dir);
        if !dir.as_os_str().is_empty() {
            return dir.join("vibe-shell");
        }
    }
    // SAFETY: geteuid — чистый syscall без побочных эффектов в нашей памяти.
    let uid = unsafe { libc::geteuid() };
    std::env::temp_dir().join(format!("vibe-shell-{uid}"))
}

/// Типизированные ошибки демона (`thiserror`, `Send + Sync + 'static`, §10.11).
#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    /// Ошибка ввода-вывода с указанием пути.
    #[error("io {path}: {source}")]
    Io {
        /// Путь, на котором произошла ошибка.
        path: PathBuf,
        /// Причина.
        #[source]
        source: std::io::Error,
    },
    /// Второй экземпляр на тот же сокет не стартует (T16).
    #[error("already running: {0}")]
    AlreadyRunning(PathBuf),
    /// Ошибка протокола: кадры, рукопожатие, токен.
    #[error("ipc: {0}")]
    Ipc(#[from] vs_ipc::IpcError),
    /// `PidRecord` не снят или не записан.
    #[error("pid record: {0}")]
    PidRecord(String),
    /// У пути нет родительского каталога — конфиг непригоден.
    #[error("bad path: {0}")]
    BadPath(PathBuf),
    /// Не удалось установить обработчик сигнала.
    #[error("signal {name}: {message}")]
    Signal {
        /// Имя сигнала.
        name: &'static str,
        /// Причина.
        message: String,
    },
}

impl DaemonError {
    pub(crate) fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.as_ref().to_path_buf(),
            source,
        }
    }
}

/// Запустить демон до остановки (SIGTERM/SIGINT или `idle_exit_secs`) — контракт §4.6.
///
/// Возвращает `Ok(())` только после штатного закрытия: панели погашены, сокет и `PidRecord`
/// удалены. Любая ошибка приходит как [`DaemonError`], паники в пути нет.
pub fn run(cfg: DaemonConfig) -> Result<(), DaemonError> {
    signals::install()?;
    let bound = BoundDaemon::bind(cfg)?;
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    bound.serve(stop)
}

/// Текущее время в миллисекундах эпохи для логов и `ObservedStatus` (время инъектируется только
/// в тестах `vs-termstate`; у демона источник один — системные часы).
#[must_use]
pub fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(now) => i64::try_from(now.as_millis()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}
