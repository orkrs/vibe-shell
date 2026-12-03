//! Тестовые утилиты CORE (только `#[cfg(test)]`): `block_on`, фейковый транспорт демона,
//! временные каталоги и синтетические сессии.
//!
//! Фикстура `tests/fixtures/vibe/harvested/` (ARCH) только читается; синтетические
//! `vibe home` создаются в `/tmp` и удаляются вместе с тестом. В `~/.vibe` не пишется
//! ничего (правило §10.4): настоящий каталог открывается только в live-тесте и только на чтение.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use tokio::sync::broadcast;

use vs_ipc::{Event, PaneInfo};
use vs_model::{DaemonHealth, PaneId, Problem, ProblemCode, PtySpec, SessionId, TabId};
use vs_termstate::{Snapshot, SnapshotGap};

use crate::terminal::PaneTransport;
use crate::{AppCore, CoreConfig, RpcMode};

/// Время, которое видят тесты (`CoreConfig::now_ms`).
pub(crate) const TEST_NOW_MS: i64 = 1_700_000_000_000;

/// Простейший исполнитель будущего: только для тестов и только для фьючерсов,
/// которые не ждут I/O (весь CORE-код синхронный по сути). `sleep` не используется (§8.4).
pub(crate) fn block_on<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    let mut future = Box::pin(future);
    let mut spins = 0_u32;
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => {
                spins += 1;
                assert!(spins < 1_000_000, "фьючерс не завершился и не ждёт I/O");
                std::thread::yield_now();
            }
        }
    }
}

/// Временный каталог, удаляемый вместе с тестом (каждый тест — свой, §8.4).
pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(crate) fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("vs-core-test-{}-{}-{n}", std::process::id(), tag));
        if path.exists() {
            let _ = std::fs::remove_dir_all(&path);
        }
        std::fs::create_dir_all(&path).expect("создать временный каталог");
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

/// Каталог фикстуры `tests/fixtures/vibe/harvested` (ARCH, только чтение).
pub(crate) fn fixture_home() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/vibe/harvested")
}

/// Конфигурация ядра для тестов: детерминированное время, без фонового обновления.
pub(crate) fn core_config(home: &Path, state_path: &Path, board_refresh_ms: u64) -> CoreConfig {
    CoreConfig {
        vibe_home: home.to_path_buf(),
        state_path: state_path.to_path_buf(),
        vibe_bin: PathBuf::from("/home/u/.local/bin/vibe"),
        daemon_socket: state_path.with_file_name("vsd.sock"),
        daemon_token: state_path.with_file_name("vsd.token"),
        daemon_bin: None,
        rpc: RpcMode::Disabled,
        snapshot_budget_bytes: 2 * 1024 * 1024,
        board_refresh_ms,
        now_ms: || TEST_NOW_MS,
    }
}

/// Синтетический `vibe home` с одной сессией: `logs/session/{unified,active}`.
///
/// Каталоги создаются в переданном `root` (временный), не в `~/.vibe`.
pub(crate) fn home_with_session(
    root: &Path,
    id: &str,
    cwd: &str,
    depth: u8,
    parent: Option<&str>,
) -> PathBuf {
    let home = root.join("vibe-home");
    std::fs::create_dir_all(home.join("logs/session/unified")).expect("unified");
    std::fs::create_dir_all(home.join("logs/session/active")).expect("active");
    write_summary(&home, id, cwd, depth, parent);
    home
}

/// Дописать ребёнка (`depth == 1`) в существующий home.
pub(crate) fn write_child(home: &Path, id: &str, parent: Option<&str>) {
    write_summary(home, id, "/home/u/proj", 1, parent);
}

/// Минимальный `listing-summary.json` (форма — факт §1, ключи camelCase).
fn write_summary(home: &Path, id: &str, cwd: &str, depth: u8, parent: Option<&str>) {
    let dir = home.join("logs/session/unified").join(id);
    std::fs::create_dir_all(&dir).expect("session dir");
    let kind = if depth == 0 { "root" } else { "subagent" };
    let parent_json = parent
        .map(|parent| format!("\"{parent}\""))
        .unwrap_or_else(|| "null".to_string());
    let root_id = parent.unwrap_or(id);
    let json = format!(
        concat!(
            r#"{{"summary_version":1,"entry":{{"session_id":"{id}","#,
            r#""identity":{{"kind":"{kind}","session_id":"{id}","root_session_id":"{root_id}","#,
            r#""parent_session_id":{parent_json},"depth":{depth}}},"#,
            r#""metadata":{{"cwd":"{cwd}","origin_cwd":null,"active_model":null,"#,
            r#""agent_name":null,"approval_policy":"","reasoning_effort":null}},"#,
            r#""session":{{"id":"{id}","rootSessionId":"{root_id}","parentSessionId":{parent_json},"#,
            r#""title":null,"titleSource":"auto","preview":"тестовая сессия","#,
            r#""status":{{"type":"idle"}},"createdAt":1,"updatedAt":2,"#,
            r#""tokenUsage":null,"contextUsage":null}}}}}}"#
        ),
        id = id,
        kind = kind,
        root_id = root_id,
        parent_json = parent_json,
        depth = depth,
        cwd = cwd
    );
    std::fs::write(dir.join("listing-summary.json"), json).expect("listing-summary");
}

/// Лиз сессии: `<id>.lock.json` с нужным pid (+ 0-байтовый `.lock`, как в реальном каталоге).
pub(crate) fn write_lease(home: &Path, id: &str, process_id: u32) {
    let dir = home.join("logs/session/active");
    std::fs::create_dir_all(&dir).expect("active dir");
    std::fs::write(
        dir.join(format!("{id}.lock.json")),
        format!(
            r#"{{"acquired_at":"2026-12-02T12:00:00.000Z","lease_version":1,"process_id":{process_id},"session_id":"{id}"}}"#
        ),
    )
    .expect("lock.json");
    std::fs::write(dir.join(format!("{id}.lock")), "").expect("lock");
}

/// Процесс, чей `/proc/<pid>/cmdline` содержит `vibe` (STORE считает такой лиз живым).
pub(crate) fn spawn_vibe_like() -> std::process::Child {
    use std::os::unix::process::CommandExt;
    let mut command = std::process::Command::new("sleep");
    command.arg0("vibe-app-server").arg("30");
    command.spawn().expect("spawn sleep")
}

/// Панель, которую выдаёт фейковый демон: `t<n>:0`.
pub(crate) fn fake_pane(n: u32) -> PaneId {
    PaneId {
        tab: TabId(n),
        leaf: 0,
    }
}

/// Запрос, дошедший до фейкового демона.
///
/// Поля читают только те тесты, которым они нужны (`pane`, `rows`, …), поэтому
/// «мёртвые» с точки зрения одного теста поля — норма для тестовой утилиты.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub(crate) enum Call {
    Create {
        session_id: SessionId,
        spec: PtySpec,
    },
    Write {
        pane: PaneId,
        bytes: Vec<u8>,
    },
    Resize {
        pane: PaneId,
        rows: u16,
        cols: u16,
    },
    Close {
        pane: PaneId,
    },
    Snapshot {
        pane: PaneId,
    },
    Ack {
        pane: PaneId,
        bytes: u32,
    },
    ListPanes,
}

/// Подставной демон: записывает запросы и раздаёт события из теста.
pub(crate) struct FakeTransport {
    calls: Arc<Mutex<Vec<Call>>>,
    sink: broadcast::Sender<Event>,
    up: bool,
    next_pane: u32,
    /// Реестр панелей «демона»: `ListPanes` отдаёт его же (R-9).
    panes: Vec<PaneInfo>,
}

impl FakeTransport {
    pub(crate) fn up() -> (Self, Arc<Mutex<Vec<Call>>>, broadcast::Sender<Event>) {
        Self::build(true)
    }

    pub(crate) fn down() -> (Self, Arc<Mutex<Vec<Call>>>, broadcast::Sender<Event>) {
        Self::build(false)
    }

    /// Демон, у которого уже есть панели (после перезапуска UI, R-9).
    pub(crate) fn up_with_panes(
        panes: Vec<(SessionId, PaneId)>,
    ) -> (Self, Arc<Mutex<Vec<Call>>>, broadcast::Sender<Event>) {
        let (mut transport, calls, sink) = Self::build(true);
        for (session_id, pane) in panes {
            transport.panes.push(PaneInfo {
                pane,
                session_id,
                pid: 6000,
                rows: 24,
                cols: 80,
                alive: true,
            });
            transport.next_pane = transport.next_pane.max(pane.tab.0);
        }
        (transport, calls, sink)
    }

    fn build(up: bool) -> (Self, Arc<Mutex<Vec<Call>>>, broadcast::Sender<Event>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (sink, _) = broadcast::channel(crate::EVENT_CHANNEL_CAPACITY);
        (
            Self {
                calls: Arc::clone(&calls),
                sink: sink.clone(),
                up,
                next_pane: 0,
                panes: Vec::new(),
            },
            calls,
            sink,
        )
    }

    fn record(&self, call: Call) {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(call);
    }

    fn offline() -> Problem {
        Problem {
            code: ProblemCode::DaemonDown,
            message: "фейковый демон недоступен".to_string(),
            retryable: true,
            detail: Some("fake_down".to_string()),
        }
    }
}

impl PaneTransport for FakeTransport {
    fn ensure(&mut self) -> Result<DaemonHealth, Problem> {
        self.record(Call::ListPanes);
        if !self.up {
            return Err(Self::offline());
        }
        Ok(DaemonHealth::Ready {
            pid: 4242,
            panes: self.next_pane,
        })
    }

    fn events(&self) -> broadcast::Receiver<Event> {
        self.sink.subscribe()
    }

    fn create_pane(&mut self, session_id: &SessionId, spec: &PtySpec) -> Result<PaneId, Problem> {
        if !self.up {
            return Err(Self::offline());
        }
        self.next_pane += 1;
        let pane = fake_pane(self.next_pane);
        self.panes.push(PaneInfo {
            pane,
            session_id: session_id.clone(),
            pid: 5000 + self.next_pane,
            rows: spec.rows,
            cols: spec.cols,
            alive: true,
        });
        self.record(Call::Create {
            session_id: session_id.clone(),
            spec: spec.clone(),
        });
        Ok(pane)
    }

    fn write_pane(&mut self, pane: PaneId, bytes: &[u8]) -> Result<(), Problem> {
        if !self.up {
            return Err(Self::offline());
        }
        self.record(Call::Write {
            pane,
            bytes: bytes.to_vec(),
        });
        Ok(())
    }

    fn resize_pane(&mut self, pane: PaneId, rows: u16, cols: u16) -> Result<(), Problem> {
        if !self.up {
            return Err(Self::offline());
        }
        self.record(Call::Resize { pane, rows, cols });
        Ok(())
    }

    fn close_pane(&mut self, pane: PaneId) -> Result<(), Problem> {
        if !self.up {
            return Err(Self::offline());
        }
        self.panes.retain(|info| info.pane != pane);
        self.record(Call::Close { pane });
        Ok(())
    }

    fn snapshot_pane(&mut self, pane: PaneId) -> Result<Snapshot, Problem> {
        if !self.up {
            return Err(Self::offline());
        }
        self.record(Call::Snapshot { pane });
        Ok(Snapshot {
            ansi: "\x1b[2Jснимок".as_bytes().to_vec(),
            rows: 24,
            cols: 80,
            truncated: false,
            reason: None::<SnapshotGap>,
        })
    }

    fn ack_pane(&mut self, pane: PaneId, bytes: u32) -> Result<(), Problem> {
        if !self.up {
            return Err(Self::offline());
        }
        self.record(Call::Ack { pane, bytes });
        Ok(())
    }

    fn list_panes(&mut self) -> Result<Vec<PaneInfo>, Problem> {
        self.record(Call::ListPanes);
        if !self.up {
            return Err(Self::offline());
        }
        Ok(self.panes.clone())
    }
}

/// Ядро на подставном демоне с заранее известными панелями (сценарий R-9).
pub(crate) fn start_core_with_panes(
    cfg: CoreConfig,
    panes: Vec<(SessionId, PaneId)>,
) -> (AppCore, Arc<Mutex<Vec<Call>>>, broadcast::Sender<Event>) {
    let (transport, calls, sink) = FakeTransport::up_with_panes(panes);
    let core = block_on(AppCore::start_with(cfg, Box::new(transport))).expect("старт ядра");
    (core, calls, sink)
}

/// Ядро на подставном демоне (демон «жив»).
pub(crate) fn start_core(
    cfg: CoreConfig,
) -> (AppCore, Arc<Mutex<Vec<Call>>>, broadcast::Sender<Event>) {
    let (transport, calls, sink) = FakeTransport::up();
    let core = block_on(AppCore::start_with(cfg, Box::new(transport))).expect("старт ядра");
    (core, calls, sink)
}

/// Ядро на подставном демоне, который недоступен (`DaemonHealth::Down`).
pub(crate) fn start_core_no_daemon(cfg: CoreConfig) -> AppCore {
    let (transport, _calls, _sink) = FakeTransport::down();
    block_on(AppCore::start_with(cfg, Box::new(transport))).expect("старт ядра")
}
