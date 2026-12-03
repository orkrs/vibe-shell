//! bin `vsd` — демон панелей (T16).
//!
//! CLI:
//!
//! ```text
//! vsd [--socket PATH] [--token-file PATH] [--vibe-bin PATH] [--log PATH]
//!     [--snapshot-budget BYTES] [--idle-exit-secs N] [--systemd-scope]
//!     [--foreground] [--self-check] [--help]
//! ```
//!
//! `--foreground` принимается, потому что процесс всегда работает на переднем плане: лончер
//! (`vs_ipc::DaemonLauncher`) запускает `vsd` и перенаправляет его stdout/stderr в `--log`;
//! режима-демона с двойным форком нет намеренно (иначе теряется контроль над сокетом).
//!
//! `--self-check` поднимает демон на временном сокете в `$TMPDIR`, подключается к нему клиентом
//! `vs-ipc`, печатает `pid`/`protocol`/число панелей и выходит с кодом 0 (приёмка T16).
//! Внутрь `~/.vibe` не пишет ни одна ветка.

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vs_daemon::{BoundDaemon, DaemonConfig};
use vs_ipc::wire::{Request, Response};
use vs_ipc::{DaemonClient, IpcError};

const USAGE: &str = "\
vsd — демон панелей vibe-shell (docs/09 §4.6)

Использование:
  vsd [ОПЦИИ]

Опции:
  --socket PATH            Unix-сокет демона (по умолчанию $XDG_RUNTIME_DIR/vibe-shell/vsd.sock)
  --token-file PATH        файл токена 0600 (по умолчанию рядом с сокетом)
  --vibe-bin PATH          путь к vibe (демон его не запускает; argv собирает CORE)
  --log PATH               файл лога (по умолчанию рядом с сокетом)
  --snapshot-budget BYTES  бюджет снапшота, потолок 2 MiB (по умолчанию 2097152)
  --idle-exit-secs N       выход без клиентов и живых панелей, 0 — не выходить (1800)
  --systemd-scope          пытаться транзиентный systemd-скоуп на панель (SP-2, деградация)
  --foreground             работать на переднем плане (поведение по умолчанию)
  --self-check             поднять демон на временном сокете, напечатать pid/protocol и выйти
  -h, --help               эта справка

Коды выхода: 0 — штатное завершение (или успешный --self-check), 1 — ошибка, 2 — плохие аргументы.
";

/// Что делать после разбора аргументов.
enum Command {
    Run(Box<DaemonConfig>),
    SelfCheck,
    Help,
}

fn main() -> ExitCode {
    match parse_args(std::env::args().skip(1)) {
        Ok(Command::Run(cfg)) => match vs_daemon::run(*cfg) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("vsd: {error}");
                ExitCode::FAILURE
            }
        },
        Ok(Command::SelfCheck) => self_check(),
        Ok(Command::Help) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("vsd: {message}");
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Command, String> {
    let mut cfg = DaemonConfig::default();
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => cfg.socket_path = path_arg(&mut args, "--socket")?,
            "--token-file" => cfg.token_path = path_arg(&mut args, "--token-file")?,
            "--vibe-bin" => cfg.vibe_bin = path_arg(&mut args, "--vibe-bin")?,
            "--log" => cfg.log_path = path_arg(&mut args, "--log")?,
            "--snapshot-budget" => {
                let raw = args.next().ok_or("--snapshot-budget требует число байт")?;
                cfg.snapshot_budget_bytes = raw
                    .parse::<usize>()
                    .map_err(|error| format!("--snapshot-budget: {error}"))?;
            }
            "--idle-exit-secs" => {
                let raw = args.next().ok_or("--idle-exit-secs требует число секунд")?;
                cfg.idle_exit_secs = raw
                    .parse::<u64>()
                    .map_err(|error| format!("--idle-exit-secs: {error}"))?;
            }
            "--systemd-scope" => cfg.systemd_scope = true,
            "--foreground" => {}
            "--self-check" => return Ok(Command::SelfCheck),
            "-h" | "--help" => return Ok(Command::Help),
            other => return Err(format!("неизвестный аргумент: {other}")),
        }
    }
    Ok(Command::Run(Box::new(cfg)))
}

fn path_arg(
    args: &mut impl Iterator<Item = String>,
    flag: &str,
) -> Result<std::path::PathBuf, String> {
    args.next()
        .map(std::path::PathBuf::from)
        .ok_or_else(|| format!("{flag} требует путь"))
}

/// Самопроверка: демон на временном сокете, клиент `vs-ipc`, `ListPanes`, штатное закрытие.
fn self_check() -> ExitCode {
    let dir = std::env::temp_dir().join(format!("vsd-self-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cfg =
        DaemonConfig::with_paths(dir.join("vsd.sock"), dir.join("token"), dir.join("vsd.log"));

    let bound = match BoundDaemon::bind(cfg.clone()) {
        Ok(bound) => bound,
        Err(error) => {
            eprintln!("self-check FAILED: демон не поднялся: {error}");
            return ExitCode::FAILURE;
        }
    };
    let pid = bound.pid_record().pid;
    let protocol = bound.pid_record().protocol;
    let token = bound.token().to_owned();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let server = std::thread::Builder::new()
        .name("vsd-self-check".to_owned())
        .spawn(move || bound.serve(flag));

    let probe = match server {
        Ok(server) => {
            let result = self_check_probe(&cfg.socket_path, &token);
            stop.store(true, Ordering::SeqCst);
            let _ = server.join();
            result
        }
        Err(error) => Err(format!("поток демона не создался: {error}")),
    };
    let _ = std::fs::remove_dir_all(&dir);

    match probe {
        Ok(panes) => {
            println!(
                "self-check: pid={pid} protocol={protocol} socket={} panes={panes}",
                cfg.socket_path.display()
            );
            println!("OK");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("self-check FAILED: {message}");
            ExitCode::FAILURE
        }
    }
}

fn self_check_probe(socket: &std::path::Path, token: &str) -> Result<usize, String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut client = loop {
        match DaemonClient::connect(socket, token) {
            Ok(client) => break client,
            Err(IpcError::DaemonDown | IpcError::Timeout) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(format!("клиент не подключился: {error}")),
        }
    };
    match client.call(Request::ListPanes, Duration::from_secs(5)) {
        Ok(Response::Panes(panes)) => {
            client.close();
            Ok(panes.len())
        }
        Ok(other) => Err(format!("неожиданный ответ на ListPanes: {other:?}")),
        Err(error) => Err(format!("ListPanes: {error}")),
    }
}
