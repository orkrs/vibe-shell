//! Обработчики сигналов остановки демона (T16).
//!
//! Лончер (`vs_ipc::DaemonLauncher::shutdown`) гасит демон `SIGTERM` и ждёт до
//! `SHUTDOWN_TIMEOUT` (2 с), поэтому обработчик обязан быть дешёвым: он только выставляет
//! атомарный флаг, а гасит панели и убирает сокет основной цикл. В обработчике нет ни
//! аллокаций, ни мьютексов — иначе сигнал мог бы прийти в момент их удержания.
//!
//! `SIGPIPE` игнорируется: клиент может закрыть соединение посреди записи кадра, и демон
//! обязан получить `EPIPE`, а не умереть.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::DaemonError;

static RECEIVED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_stop_signal(_signo: libc::c_int) {
    RECEIVED.store(true, Ordering::SeqCst);
}

/// Повесить обработчики `SIGTERM`/`SIGINT` и игнор `SIGPIPE`.
pub(crate) fn install() -> Result<(), DaemonError> {
    let handler = on_stop_signal as *const () as libc::sighandler_t;
    for (name, signo) in [("SIGTERM", libc::SIGTERM), ("SIGINT", libc::SIGINT)] {
        // SAFETY: `handler` — extern "C" fn без захватов; signal(2) только регистрирует его.
        let previous = unsafe { libc::signal(signo, handler) };
        if previous == libc::SIG_ERR {
            return Err(DaemonError::Signal {
                name,
                message: std::io::Error::last_os_error().to_string(),
            });
        }
    }
    // SAFETY: SIG_IGN — константа, побочных эффектов в памяти процесса нет.
    let previous = unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    if previous == libc::SIG_ERR {
        return Err(DaemonError::Signal {
            name: "SIGPIPE",
            message: std::io::Error::last_os_error().to_string(),
        });
    }
    Ok(())
}

/// Пришёл ли сигнал остановки.
pub(crate) fn received() -> bool {
    RECEIVED.load(Ordering::SeqCst)
}

/// Сбросить флаг (тесты живут в одном процессе и не должны влиять друг на друга).
#[cfg(test)]
pub(crate) fn reset() {
    RECEIVED.store(false, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_is_idempotent_and_sets_nothing() {
        install().expect("SIGTERM/SIGINT/SIGPIPE ставятся");
        install().expect("повторная установка безопасна");
        reset();
        assert!(!received());
    }
}
