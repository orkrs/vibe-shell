//! Тестовые помощники демона: временные каталоги, сборщик сигналов панели, запуск `vsd`.
//!
//! Правила §8.4 соблюдаются здесь же: каждый тест — свой `tmpdir` (и свой сокет), никаких
//! записей в `~/.vibe`, ожидание — только с таймаутом и явной ошибкой.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use vs_ipc::{DaemonClient, Event, IpcError};
use vs_model::PtySpec;

use crate::panes::{PaneSignal, PaneSink};
use crate::{DaemonConfig, DaemonError};

/// Таймаут ожидания события панели: щедрый, но конечный (никаких «спим и надеемся»).
pub(crate) const WAIT: Duration = Duration::from_secs(20);

/// Временный каталог; удаляется на `Drop`, даже если тест упал.
#[derive(Debug)]
pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(crate) fn new(tag: &str) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("vs-daemon-{tag}-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&path).expect("временный каталог создаётся");
        Self { path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Сборщик сигналов панели: то же, что делает демон, только вместо fanout — канал.
///
/// Канал неограниченный и не мешает потоку-читателю панели, поэтому тест никогда не
/// притормаживает проверяемый код.
pub(crate) struct Collector {
    rx: Receiver<PaneSignal>,
    log: Vec<PaneSignal>,
}

/// Создать пару «sink для панели» + «сборщик сигналов».
pub(crate) fn collector() -> (PaneSink, Collector) {
    let (tx, rx): (Sender<PaneSignal>, Receiver<PaneSignal>) = mpsc::channel();
    let sink: PaneSink = Arc::new(move |signal| {
        let _ = tx.send(signal);
    });
    (
        sink,
        Collector {
            rx,
            log: Vec::new(),
        },
    )
}

impl Collector {
    /// Ждать порцию вывода, в которой встречается `needle`; всё пропущенное копится в логе.
    pub(crate) fn wait_data_containing(&mut self, needle: &str, timeout: Duration) -> Vec<u8> {
        let found = self.wait_for(
            &format!("PaneData с {needle:?}"),
            timeout,
            |signal| match signal {
                PaneSignal::Data(bytes) => String::from_utf8_lossy(bytes).contains(needle),
                _ => false,
            },
        );
        match found {
            PaneSignal::Data(bytes) => bytes,
            other => panic!("ожидали PaneData, получили {other:?}"),
        }
    }

    /// Ждать первый сигнал, удовлетворяющий предикату.
    pub(crate) fn wait_for<F>(&mut self, what: &str, timeout: Duration, predicate: F) -> PaneSignal
    where
        F: Fn(&PaneSignal) -> bool,
    {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            for (index, signal) in self.log.iter().enumerate() {
                if predicate(signal) {
                    return self.log.remove(index);
                }
            }
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                panic!(
                    "не дождались {what} за {timeout:?}; получено: {:?}",
                    self.log
                );
            }
            match self.rx.recv_timeout(left) {
                Ok(signal) => self.log.push(signal),
                Err(RecvTimeoutError::Timeout) => {
                    panic!(
                        "не дождались {what} за {timeout:?}; получено: {:?}",
                        self.log
                    )
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("канал панели закрылся, не дождавшись {what}")
                }
            }
        }
    }

    /// Все уже полученные сигналы (без ожидания).
    pub(crate) fn drain(&mut self) -> Vec<PaneSignal> {
        while let Ok(signal) = self.rx.try_recv() {
            self.log.push(signal);
        }
        std::mem::take(&mut self.log)
    }
}

/// Спецификация `bash` в PTY нужного размера.
pub(crate) fn bash_spec(rows: u16, cols: u16) -> PtySpec {
    PtySpec {
        program: "/bin/bash".to_owned(),
        args: vec![
            "--noprofile".to_owned(),
            "--norc".to_owned(),
            "-i".to_owned(),
        ],
        cwd: std::env::temp_dir().to_string_lossy().into_owned(),
        env: vec![
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("PS1".to_owned(), "$ ".to_owned()),
        ],
        rows,
        cols,
        detach: true,
    }
}

/// Ожидание условия с таймаутом и явной ошибкой (без «сна вместо ожидания»).
pub(crate) fn wait_until<F: FnMut() -> bool>(what: &str, timeout: Duration, mut condition: F) {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if condition() {
            return;
        }
        if std::time::Instant::now() >= deadline {
            panic!("не дождались {what} за {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Дождаться события демона с таймаутом: `next` — обычно `|| events.try_recv().ok()`.
///
/// Тип получателя `Events` не называется: тестам демона не нужна зависимость на `tokio`,
/// достаточно `FnMut() -> Option<Event>` поверх `try_recv` клиента.
pub(crate) fn wait_event<P>(
    what: &str,
    timeout: Duration,
    mut next: impl FnMut() -> Option<Event>,
    mut predicate: P,
) -> Event
where
    P: FnMut(&Event) -> bool,
{
    let deadline = std::time::Instant::now() + timeout;
    let mut seen: Vec<String> = Vec::new();
    loop {
        while let Some(event) = next() {
            if predicate(&event) {
                return event;
            }
            seen.push(format!("{event:?}"));
        }
        if std::time::Instant::now() >= deadline {
            panic!("не дождались {what} за {timeout:?}; события: {seen:?}");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Запущенный демон для тестов сокета: свой каталог, свой сокет, свой токен.
pub(crate) struct TestDaemon {
    cfg: DaemonConfig,
    token: String,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<(), DaemonError>>>,
}

impl TestDaemon {
    /// Поднять демон на `cfg` в отдельном потоке и дождаться, что сокет отвечает.
    pub(crate) fn start(cfg: DaemonConfig) -> Self {
        let bound = match crate::BoundDaemon::bind(cfg.clone()) {
            Ok(bound) => bound,
            Err(error) => panic!("демон не поднялся на {:?}: {error}", cfg.socket_path),
        };
        let token = bound.token().to_owned();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let handle = std::thread::Builder::new()
            .name("vsd-test".to_owned())
            .spawn(move || bound.serve(flag))
            .expect("поток демона создаётся");
        let daemon = Self {
            cfg,
            token,
            stop,
            handle: Some(handle),
        };
        // Готовность проверяем сырым `connect`, а не `DaemonClient`: клиент держит поток-читатель
        // и остался бы подключённым до конца теста, ломая `is_idle`/`idle_exit_secs`.
        wait_until(
            "демон принимает соединения",
            WAIT,
            || std::os::unix::net::UnixStream::connect(&daemon.cfg.socket_path).is_ok(),
        );
        daemon
    }

    pub(crate) fn socket_path(&self) -> &Path {
        &self.cfg.socket_path
    }

    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    /// Клиент демона; паника, если демон не отвечает.
    pub(crate) fn client(&self) -> DaemonClient {
        self.try_client().expect("клиент подключается")
    }

    pub(crate) fn try_client(&self) -> Result<DaemonClient, IpcError> {
        DaemonClient::connect(&self.cfg.socket_path, &self.token)
    }

    /// Остановить демон и дождаться его выхода.
    pub(crate) fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) => panic!("демон завершился с ошибкой: {error}"),
                Err(_) => panic!("поток демона паниковал"),
            }
        }
    }
}

impl Drop for TestDaemon {
    fn drop(&mut self) {
        // Тест мог упасть раньше: гасим демон, чтобы не оставлять потоки и сокеты.
        if self.handle.is_some() {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }
}

impl std::fmt::Debug for TestDaemon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TestDaemon")
            .field("socket", &self.cfg.socket_path)
            .finish_non_exhaustive()
    }
}

/// Конфиг демона внутри `dir`: сокет, токен и лог рядом, остальное — по умолчанию.
pub(crate) fn config_in(dir: &TempDir) -> DaemonConfig {
    DaemonConfig::with_paths(
        dir.path().join("vsd.sock"),
        dir.path().join("token"),
        dir.path().join("vsd.log"),
    )
}
