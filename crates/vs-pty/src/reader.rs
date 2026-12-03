//! Читатель master-стороны PTY и поток-читатель.
//!
//! Читатель не фильтрует байты: OSC-последовательности (7501, OSC 0) разбирает
//! `vs-termstate` (§4.4, факт §3). Здесь только перевод `EIO` в EOF — на Linux
//! именно `EIO` возвращает `read(2)` по master, когда закрыт последний slave,
//! то есть когда ребёнок (и его потомки) отпустили терминал. Без этого поток-читатель
//! панели крутился бы на ошибке вечно.

use std::fs::File;
use std::io::{self, Read};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

/// Размер порции чтения по умолчанию — как `CHUNK` в `vs-ipc` (48 KiB).
pub const DEFAULT_CHUNK: usize = 48 * 1024;

/// `Read` над master-fd PTY: `EIO` → `Ok(0)` (EOF), остальное без изменений.
pub struct PtyReader {
    file: File,
}

impl PtyReader {
    pub fn new(file: File) -> Self {
        Self { file }
    }
}

impl Read for PtyReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.file.read(buf) {
            Err(err) if err.raw_os_error() == Some(libc::EIO) => Ok(0),
            other => other,
        }
    }
}

impl std::fmt::Debug for PtyReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtyReader").finish_non_exhaustive()
    }
}

/// Запускает поток, который читает `reader` порциями по `chunk` байт и отправляет
/// каждую порцию в `tx`.
///
/// Семантика: блокирующее чтение (без busy-wait), выход по EOF, по ошибке чтения
/// или когда приёмник закрыт (демон снял панель). Байты не теряются: каждая порция
/// уходит отдельным сообщением.
pub fn spawn_reader<R>(reader: R, chunk: usize, tx: Sender<Vec<u8>>) -> JoinHandle<()>
where
    R: Read + Send + 'static,
{
    let chunk = chunk.max(1);
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut buf = vec![0u8; chunk];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{bash, Captured, TIMEOUT};
    use crate::{Detach, ExitInfo, PtyProcess, TermSize};
    use nix::sys::wait::{waitpid, WaitPidFlag, WaitStatus};
    use nix::unistd::Pid;
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    fn bash_with(script: &str, detach: Detach) -> crate::PtyConfig {
        let mut cfg = bash(script);
        cfg.detach = detach;
        cfg
    }

    /// Приёмка T12: `resize` меняет winsize и ядро шлёт `SIGWINCH`.
    #[test]
    fn resize_delivers_sigwinch() {
        let mut proc = PtyProcess::spawn(bash_with(
            "trap 'echo W' WINCH; echo ready; sleep 0.4",
            Detach::Setsid,
        ))
        .expect("spawn");
        let mut out = Captured::start(proc.take_reader().expect("reader"));
        out.wait_for("ready", TIMEOUT);
        proc.resize(TermSize {
            rows: 40,
            cols: 100,
        })
        .expect("resize");
        out.wait_for("W", TIMEOUT);
        assert_eq!(
            proc.wait_blocking(),
            ExitInfo {
                code: Some(0),
                signal: None
            }
        );
    }

    #[test]
    fn resize_does_not_block_reader() {
        // Читатель держит master-дубль, `resize` пишет TIOCSWINSZ и не ждёт его.
        let mut proc =
            PtyProcess::spawn(bash_with("echo ready; sleep 5", Detach::Setsid)).expect("spawn");
        let mut out = Captured::start(proc.take_reader().expect("reader"));
        out.wait_for("ready", TIMEOUT);
        for cols in [40u16, 80, 120] {
            proc.resize(TermSize { rows: 24, cols }).expect("resize");
        }
        assert!(proc.kill().is_ok());
    }

    /// EOF при закрытии slave: ребёнок вышел — читатель обязан увидеть конец потока.
    #[test]
    fn eof_when_child_exits() {
        let mut proc = PtyProcess::spawn(bash("echo bye; exit 0")).expect("spawn");
        let mut out = Captured::start(proc.take_reader().expect("reader"));
        out.drain_until_eof(TIMEOUT);
        out.join();
        assert!(out.text().contains("bye"), "вывод: {:?}", out.text());
        assert_eq!(proc.wait_blocking().code, Some(0));
    }

    /// Поток-читатель форвардит порции заданного размера и завершается на EOF.
    #[test]
    fn thread_forwards_chunks() {
        let mut proc = PtyProcess::spawn(bash("printf 'hello'; sleep 0.2")).expect("spawn");
        let (tx, rx) = channel();
        let handle = spawn_reader(proc.take_reader().expect("reader"), 4, tx);
        let mut collected = Vec::new();
        while let Ok(chunk) = rx.recv_timeout(TIMEOUT) {
            assert!(chunk.len() <= 4, "порция больше chunk: {}", chunk.len());
            collected.extend_from_slice(&chunk);
        }
        handle.join().expect("поток-читатель упал");
        let text = String::from_utf8_lossy(&collected).into_owned();
        assert!(text.contains("hello"), "вывод: {text:?}");
        assert_eq!(proc.wait_blocking().code, Some(0));
    }

    /// Готовый `PtyReader` (не через `take_reader`) тоже даёт EOF на `EIO`.
    #[test]
    fn reader_maps_eio_to_eof() {
        let mut proc = PtyProcess::spawn(bash("echo x")).expect("spawn");
        let reader = proc.take_reader().expect("reader");
        drop(proc);
        let mut reader = reader;
        let mut buf = [0u8; 64];
        let mut total = 0usize;
        loop {
            match reader.read(&mut buf) {
                // EOF: `Ok(0)` после выхода ребёнка, без EBADF/бесконечной ошибки.
                Ok(0) => break,
                Ok(n) => total += n,
                Err(err) => panic!("ошибка чтения вместо EOF: {err}"),
            }
        }
        assert!(total >= 1, "ожидали хоть один байт вывода");
    }

    /// Закрытие master (drop `PtyProcess` + всех дублей) = SIGHUP в foreground-группу.
    /// Это то, на что опирается демон: панель умирает вместе с pty, зомби не остаётся.
    #[test]
    fn master_close_hushes_child() {
        let mut proc =
            PtyProcess::spawn(bash_with("exec sleep 30", Detach::Setsid)).expect("spawn");
        let pid = proc.pid() as libc::pid_t;
        let reader = proc.take_reader().expect("reader");
        // SAFETY: kill(pid, 0) — только проверка существования.
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
        drop(reader);
        drop(proc);

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match waitpid(Pid::from_raw(pid), Some(WaitPidFlag::WNOHANG)) {
                Ok(WaitStatus::StillAlive) => {}
                Ok(WaitStatus::Signaled(_, signal, _)) => {
                    assert_eq!(signal, nix::sys::signal::Signal::SIGHUP);
                    return;
                }
                Ok(other) => panic!("ожидали SIGHUP, получили {other:?}"),
                Err(err) => panic!("waitpid: {err}"),
            }
            assert!(
                Instant::now() < deadline,
                "ребёнок пережил закрытие master (SIGHUP не доставлен)"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Пустой `chunk` не должен превращаться в вечный цикл: размер зажимается к 1.
    #[test]
    fn zero_chunk_is_clamped() {
        let mut proc = PtyProcess::spawn(bash("echo z")).expect("spawn");
        let (tx, rx) = channel();
        let handle = spawn_reader(proc.take_reader().expect("reader"), 0, tx);
        let mut text = String::new();
        while let Ok(chunk) = rx.recv_timeout(TIMEOUT) {
            assert_eq!(chunk.len(), 1);
            text.push_str(&String::from_utf8_lossy(&chunk));
        }
        handle.join().expect("поток-читатель упал");
        assert!(text.contains('z'), "вывод: {text:?}");
        assert_eq!(proc.wait_blocking().code, Some(0));
    }

    /// `spawn_reader` завершается, когда приёмник закрыт (демон снял панель).
    #[test]
    fn reader_stops_when_receiver_dropped() {
        let mut proc = PtyProcess::spawn(bash("echo ready; sleep 5")).expect("spawn");
        let (tx, rx) = channel();
        let handle = spawn_reader(proc.take_reader().expect("reader"), 64, tx);
        drop(rx);
        let started = Instant::now();
        handle.join().expect("поток-читатель упал");
        assert!(
            started.elapsed() < TIMEOUT,
            "поток не завершился после закрытия приёмника"
        );
        assert!(proc.kill().is_ok());
    }
}
