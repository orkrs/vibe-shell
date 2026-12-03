//! Совместимость с боевым путём лончера (`vs_ipc::DaemonLauncher`) — T16/T31, путь DoD-5.
//!
//! Здесь запускается **настоящий** бинарь `vsd` (а не поток в процессе теста): так проверяется
//! CLI (`--socket --token-file --log`), запись `PidRecord` по пути лончера, авторизация токеном
//! и штатное закрытие по `SIGTERM` (лончер ждёт не дольше `SHUTDOWN_TIMEOUT` = 2 с).
//!
//! Всё живёт во временном каталоге; `~/.vibe` не трогается.

use std::path::{Path, PathBuf};
use std::time::Duration;

use vs_ipc::wire::{Request, Response};
use vs_ipc::{DaemonClient, DaemonLauncher};
use vs_model::{PaneId, PtySpec};

const START: Duration = Duration::from_secs(15);
const CALL: Duration = Duration::from_secs(10);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("vsd-it-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("временный каталог создаётся");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn launcher(dir: &TempDir) -> DaemonLauncher {
    DaemonLauncher {
        socket_path: dir.path().join("vsd.sock"),
        token_path: dir.path().join("token"),
        bin_path: PathBuf::from(env!("CARGO_BIN_EXE_vsd")),
        log_path: dir.path().join("vsd.log"),
    }
}

fn bash_spec() -> PtySpec {
    PtySpec {
        program: "/bin/sh".to_owned(),
        args: vec!["-c".to_owned(), "echo hi; sleep 30".to_owned()],
        cwd: std::env::temp_dir().to_string_lossy().into_owned(),
        env: vec![("TERM".to_owned(), "xterm-256color".to_owned())],
        rows: 24,
        cols: 80,
        detach: true,
    }
}

fn create_pane(client: &mut DaemonClient) -> PaneId {
    match client
        .call(
            Request::CreatePane {
                session_id: "integration-session".to_owned(),
                spec: bash_spec(),
            },
            CALL,
        )
        .expect("панель создаётся")
    {
        Response::PaneCreated { pane } => pane,
        other => panic!("ожидали PaneCreated, получили {other:?}"),
    }
}

fn wait_screen(client: &mut DaemonClient, pane: PaneId, needle: &str) {
    let deadline = std::time::Instant::now() + CALL;
    loop {
        match client
            .call(Request::Snapshot { pane }, CALL)
            .expect("снапшот")
        {
            Response::Snapshot { snapshot } => {
                let mut replay = vs_termstate::TerminalState::new(snapshot.rows, snapshot.cols);
                replay.feed(&snapshot.ansi);
                if replay.screen_text().contains(needle) {
                    return;
                }
            }
            other => panic!("ожидали Snapshot, получили {other:?}"),
        }
        assert!(
            std::time::Instant::now() < deadline,
            "экран не показал {needle:?} за {CALL:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn launcher_spawns_vsd_and_shutdown_is_graceful() {
    let dir = TempDir::new("launcher");
    let launcher = launcher(&dir);

    // 1. Лончер поднимает настоящий бинарь `vsd` по CLI и проходит Hello.
    let mut client = launcher
        .ensure_running(START)
        .expect("лончер поднимает vsd и подключается");
    let daemon_pid = client.daemon_pid();

    // 2. PidRecord лежит там, где его ищет лончер, и описывает тот же процесс.
    let record = launcher.pid_record().expect("PidRecord записан");
    assert_eq!(
        record.pid, daemon_pid,
        "pid из HelloOk и PidRecord совпадают"
    );
    assert_eq!(record.protocol, vs_ipc::PROTOCOL_VERSION);
    assert!(record.is_alive(), "демон жив по /proc");

    // 3. Второй вызов не поднимает второй демон (flock + живой PidRecord).
    let second = launcher.ensure_running(START).expect("повторный коннект");
    assert_eq!(second.daemon_pid(), daemon_pid, "тот же демон, не новый");
    second.close();

    // 4. PTY работает через боевой путь: панель, ввод, снапшот.
    let pane = create_pane(&mut client);
    client
        .call(
            Request::Write {
                pane,
                bytes: b"echo second-line\n".to_vec(),
            },
            CALL,
        )
        .expect("Write подтверждается кадром Ack");
    wait_screen(&mut client, pane, "hi");
    wait_screen(&mut client, pane, "second-line");
    match client.call(Request::ListPanes, CALL).expect("ListPanes") {
        Response::Panes(panes) => {
            assert_eq!(panes.len(), 1);
            assert!(panes[0].alive);
            assert_eq!(panes[0].pane, pane);
        }
        other => panic!("ожидали Panes, получили {other:?}"),
    }
    client.close();

    // 5. Панель переживает отключение клиента, новый клиент её видит (DoD-5).
    let mut third = launcher.ensure_running(START).expect("реконнект");
    match third.call(Request::ListPanes, CALL).expect("ListPanes") {
        Response::Panes(panes) => {
            assert_eq!(
                panes.len(),
                1,
                "панель жива после отключения клиента: {panes:?}"
            );
            assert!(panes[0].alive);
        }
        other => panic!("ожидали Panes, получили {other:?}"),
    }
    third.close();

    // 6. SIGTERM гасит демон штатно: сокет и pid-файл убраны, в логе — штатный путь.
    launcher
        .shutdown()
        .expect("SIGTERM гасит демон за SHUTDOWN_TIMEOUT");
    assert!(!launcher.socket_path.exists(), "сокет удалён");
    assert!(!launcher.pid_path().exists(), "PidRecord удалён");

    let log = std::fs::read_to_string(&launcher.log_path).expect("лог читается");
    assert!(
        log.contains("daemon.ready"),
        "демон отметил готовность: {log}"
    );
    assert!(
        log.contains("daemon.shutdown panes_closed=1"),
        "панель погашена при остановке: {log}"
    );
    assert!(log.contains("daemon.cleanup"), "сокет убран штатно: {log}");
}

#[test]
fn self_check_exits_zero_and_prints_pid_protocol() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_vsd"))
        .arg("--self-check")
        .output()
        .expect("--self-check запускается");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "--self-check обязан выходить 0; stdout={stdout}, stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("pid="), "печатает pid: {stdout}");
    assert!(stdout.contains("protocol=1"), "печатает protocol: {stdout}");
    assert!(stdout.contains("OK"), "печатает OK: {stdout}");
}

#[test]
fn idle_exit_secs_stops_daemon_without_clients() {
    let dir = TempDir::new("idle");
    let launcher = launcher(&dir);
    let spawn = std::process::Command::new(env!("CARGO_BIN_EXE_vsd"))
        .arg("--socket")
        .arg(&launcher.socket_path)
        .arg("--token-file")
        .arg(&launcher.token_path)
        .arg("--log")
        .arg(&launcher.log_path)
        .arg("--idle-exit-secs")
        .arg("1")
        .spawn()
        .expect("vsd запускается");
    let mut child = spawn;
    let pid = child.id();

    let deadline = std::time::Instant::now() + START;
    while std::time::Instant::now() < deadline {
        if launcher.socket_path.exists() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "демон не поднял сокет за {START:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(launcher.socket_path.exists(), "сокет появился");

    // Без клиентов и панелей демон обязан выйти сам и убрать за собой файлы.
    let deadline = std::time::Instant::now() + START;
    loop {
        let exited = child.try_wait().expect("try_wait").is_some();
        if exited && !launcher.socket_path.exists() {
            break;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            panic!("демон не вышел по --idle-exit-secs 1 за {START:?} (pid {pid})");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let log = std::fs::read_to_string(&launcher.log_path).expect("лог читается");
    assert!(
        log.contains("daemon.idle_exit"),
        "причина выхода в логе: {log}"
    );
}
