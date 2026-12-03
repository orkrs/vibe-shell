//! Ручная проверка живого сценария T31/DoD-5 (не тест: запускается руками).
//!
//! ```text
//! cargo run -p vs-daemon --example manual_check
//! ```
//!
//! Сценарий ровно как в приёмке T17/T20/T31:
//!
//! 1. панель `bash` в PTY;
//! 2. `echo hi` → в `PaneData` есть `hi`;
//! 3. `printf 'line%s\n' {1..500}` → снапшот отдаёт последние строки, `rows/cols` верные;
//! 4. первый клиент отключается — панель жива (DoD-5);
//! 5. второй клиент видит ту же панель (`ListPanes`, тот же pid) и тот же экран.
//!
//! Всё живёт во временном каталоге `$TMPDIR`; `~/.vibe` не трогается.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vs_daemon::{BoundDaemon, DaemonConfig};
use vs_ipc::wire::{Request, Response};
use vs_ipc::DaemonClient;
use vs_model::PtySpec;
use vs_termstate::TerminalState;

const CALL: Duration = Duration::from_secs(10);
const WAIT: Duration = Duration::from_secs(30);

fn main() -> std::process::ExitCode {
    let dir = std::env::temp_dir().join(format!("vsd-manual-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cfg =
        DaemonConfig::with_paths(dir.join("vsd.sock"), dir.join("token"), dir.join("vsd.log"));

    let bound = match BoundDaemon::bind(cfg.clone()) {
        Ok(bound) => bound,
        Err(error) => {
            eprintln!("manual-check FAILED: демон не поднялся: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    println!(
        "демон: pid={} protocol={} socket={}",
        bound.pid_record().pid,
        bound.pid_record().protocol,
        bound.socket_path().display()
    );
    let token = bound.token().to_owned();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let server = std::thread::spawn(move || bound.serve(flag));

    let scenario = run_scenario(&cfg.socket_path, &token);

    stop.store(true, Ordering::SeqCst);
    let _ = server.join();
    let _ = std::fs::remove_dir_all(&dir);

    match scenario {
        Ok(()) => {
            println!("manual-check: OK");
            std::process::ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("manual-check FAILED: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run_scenario(socket: &Path, token: &str) -> Result<(), String> {
    // --- клиент №1 -----------------------------------------------------------
    let mut first = connect(socket, token)?;
    let pane = match first
        .call(
            Request::CreatePane {
                session_id: "manual-check-session".to_owned(),
                spec: bash_spec(),
            },
            CALL,
        )
        .map_err(|error| format!("CreatePane: {error}"))?
    {
        Response::PaneCreated { pane } => pane,
        other => return Err(format!("CreatePane: неожиданный ответ {other:?}")),
    };
    println!("панель создана: {pane}");

    first
        .call(
            Request::Write {
                pane,
                bytes: b"echo hi\n".to_vec(),
            },
            CALL,
        )
        .map_err(|error| format!("Write: {error}"))?;
    wait_screen(&mut first, pane, "hi")?;
    println!("echo hi → экран панели содержит «hi»");

    first
        .call(
            Request::Write {
                pane,
                bytes: b"printf 'line%s\\n' {1..500}\n".to_vec(),
            },
            CALL,
        )
        .map_err(|error| format!("Write: {error}"))?;
    wait_screen(&mut first, pane, "line500")?;
    let snapshot = snapshot_of(&mut first, pane)?;
    let text = replay(&snapshot);
    let last = text
        .lines()
        .find(|line| line.contains("line500"))
        .unwrap_or_default()
        .to_owned();
    println!(
        "снапшот после 500 строк: экран {}×{}, truncated={}, последняя строка «{last}»",
        snapshot.rows, snapshot.cols, snapshot.truncated
    );
    if !text.contains("line500") {
        return Err("в снапшоте нет последней строки line500".to_owned());
    }
    if (snapshot.rows, snapshot.cols) != (24, 80) {
        return Err(format!(
            "размер экрана в снапшоте {}×{}, ожидали 24×80",
            snapshot.rows, snapshot.cols
        ));
    }

    let pid = list(&mut first)?
        .first()
        .map(|info| info.pid)
        .ok_or_else(|| "панель не попала в ListPanes".to_owned())?;
    first.close();
    println!("клиент №1 отключился, панель осталась (pid={pid})");

    // --- клиент №2 (реконнект) ----------------------------------------------
    let mut second = connect(socket, token)?;
    let panes = list(&mut second)?;
    let info = panes
        .first()
        .ok_or_else(|| "второй клиент не видит панель после реконнекта".to_owned())?;
    if info.pid != pid || !info.alive {
        return Err(format!(
            "панель изменилась после реконнекта: было pid={pid}, стало {info:?}"
        ));
    }
    println!(
        "клиент №2 видит панель {} (pid={}, alive={})",
        info.pane, info.pid, info.alive
    );

    second
        .call(
            Request::Write {
                pane,
                bytes: b"echo again\n".to_vec(),
            },
            CALL,
        )
        .map_err(|error| format!("Write второго клиента: {error}"))?;
    wait_screen(&mut second, pane, "again")?;
    println!("ввод второго клиента дошёл до той же панели: «again»");

    let text = replay(&snapshot_of(&mut second, pane)?);
    if !text.contains("line500") {
        return Err("экран не пережил реконнект: в снапшоте нет line500".to_owned());
    }
    println!("экран пережил реконнект: в снапшоте по-прежнему line500");

    second
        .call(Request::Close { pane }, CALL)
        .map_err(|error| format!("Close: {error}"))?;
    if !list(&mut second)?.is_empty() {
        return Err("закрытая панель осталась в реестре".to_owned());
    }
    println!("панель закрыта, реестр пуст");
    second.close();
    Ok(())
}

fn bash_spec() -> PtySpec {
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
        rows: 24,
        cols: 80,
        detach: true,
    }
}

fn connect(socket: &Path, token: &str) -> Result<DaemonClient, String> {
    let deadline = Instant::now() + CALL;
    loop {
        match DaemonClient::connect(socket, token) {
            Ok(client) => return Ok(client),
            Err(error) if Instant::now() < deadline => {
                eprintln!("жду демон: {error}");
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(format!("клиент не подключился: {error}")),
        }
    }
}

/// Ждать, пока экран панели покажет `needle`.
///
/// Ждём именно экран, а не событие: `TerminalState` панели наполняется независимо от клиентов
/// (§4.6 (3)), поэтому снапшот — честный индикатор «байты дошли».
fn wait_screen(
    client: &mut DaemonClient,
    pane: vs_model::PaneId,
    needle: &str,
) -> Result<(), String> {
    let deadline = Instant::now() + WAIT;
    loop {
        let text = replay(&snapshot_of(client, pane)?);
        if text.contains(needle) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "не дождались {needle:?} на экране за {WAIT:?}; последний экран: {text:?}"
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn snapshot_of(
    client: &mut DaemonClient,
    pane: vs_model::PaneId,
) -> Result<vs_termstate::Snapshot, String> {
    match client
        .call(Request::Snapshot { pane }, CALL)
        .map_err(|error| format!("Snapshot: {error}"))?
    {
        Response::Snapshot { snapshot } => Ok(snapshot),
        other => Err(format!("Snapshot: неожиданный ответ {other:?}")),
    }
}

/// Проиграть ANSI снапшота в чистом терминале — ровно то, что сделает xterm.js при восстановлении.
fn replay(snapshot: &vs_termstate::Snapshot) -> String {
    let mut state = TerminalState::new(snapshot.rows, snapshot.cols);
    state.feed(&snapshot.ansi);
    state.screen_text()
}

fn list(client: &mut DaemonClient) -> Result<Vec<vs_ipc::PaneInfo>, String> {
    match client
        .call(Request::ListPanes, CALL)
        .map_err(|error| format!("ListPanes: {error}"))?
    {
        Response::Panes(panes) => Ok(panes),
        other => Err(format!("ListPanes: неожиданный ответ {other:?}")),
    }
}
