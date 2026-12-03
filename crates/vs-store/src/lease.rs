//! Лизы сессий: `active/<id>.lock.json` (факт §1).
//!
//! Файл лиза: `{acquired_at, lease_version, process_id, session_id}`; рядом лежит
//! `active/<id>.lock` (0 байт, `flock`) — он нам не нужен и не трогается.
//!
//! Живость определяется по `/proc/<pid>`:
//! * каталога нет или процесс зомби → [`LeaseState::Dead`];
//! * `cmdline` читается и содержит `vibe` → [`LeaseState::Alive`];
//! * `cmdline` читается, но это не vibe-процесс (pid переиспользован) → `Dead`;
//! * `cmdline` прочитать нельзя (права, пустой) → [`LeaseState::Unknown`].
//!
//! Правило задачи T05: неизвестность — это `Unknown`, а не `Dead`.

use std::path::{Path, PathBuf};

use vs_model::SessionId;

/// Состояние лиза. `Alive` = pid есть в `/proc` и это тот же процесс.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseState {
    Alive,
    Dead,
    Unknown,
}

/// Лиза сессии из `active/<id>.lock.json`.
#[derive(Clone, Debug)]
pub struct Lease {
    pub session_id: SessionId,
    pub process_id: u32,
    pub acquired_at: String,
    pub state: LeaseState,
}

/// Суффикс файла лиза; `<id>.lock` (flock) игнорируется.
const LOCK_JSON_SUFFIX: &str = ".lock.json";

/// Сырая форма `lock.json`.
#[derive(Clone, Debug, Default, serde::Deserialize)]
struct LeaseFile {
    #[serde(default)]
    acquired_at: String,
    #[serde(default)]
    process_id: u32,
    #[serde(default)]
    session_id: String,
}

/// Все лизы из `active/`. Возвращает `(leases, warnings)`; отсутствие каталога — не ошибка.
pub(crate) fn scan_leases(active_dir: &Path) -> std::io::Result<(Vec<Lease>, Vec<String>)> {
    let mut leases = Vec::new();
    let mut warnings = Vec::new();
    let read_dir = match std::fs::read_dir(active_dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((leases, warnings)),
        Err(e) => return Err(e),
    };
    for dirent in read_dir {
        let dirent = dirent?;
        let name = dirent.file_name().to_string_lossy().into_owned();
        let Some(session_id) = name.strip_suffix(LOCK_JSON_SUFFIX) else {
            continue;
        };
        let path = dirent.path();
        match std::fs::read(&path) {
            Ok(bytes) => match parse_lease(&bytes, session_id) {
                Ok(lease) => leases.push(lease),
                Err(reason) => {
                    warnings.push(format!("{session_id}: lock.json {reason}"));
                    leases.push(unknown_lease(session_id));
                }
            },
            Err(e) => {
                warnings.push(format!("{session_id}: lock.json {e}"));
                leases.push(unknown_lease(session_id));
            }
        }
    }
    leases.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    Ok((leases, warnings))
}

/// Лиза одной сессии из того же каталога. Нечитаемый/битый файл — `Unknown`.
pub(crate) fn read_lease(active_dir: &Path, id: &SessionId) -> Option<Lease> {
    if !super::is_safe_session_id(id) {
        return None;
    }
    let path = active_dir.join(format!("{id}{LOCK_JSON_SUFFIX}"));
    let bytes = std::fs::read(&path).ok()?;
    Some(parse_lease(&bytes, id).unwrap_or_else(|_| unknown_lease(id)))
}

fn parse_lease(bytes: &[u8], session_id: &str) -> Result<Lease, String> {
    let raw: LeaseFile = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let id = if raw.session_id.is_empty() {
        session_id.to_string()
    } else {
        raw.session_id
    };
    Ok(Lease {
        session_id: id,
        process_id: raw.process_id,
        acquired_at: raw.acquired_at,
        state: probe_lease_state(raw.process_id),
    })
}

fn unknown_lease(session_id: &str) -> Lease {
    Lease {
        session_id: session_id.to_string(),
        process_id: 0,
        acquired_at: String::new(),
        state: LeaseState::Unknown,
    }
}

/// Живость процесса лиза по `/proc/<pid>`.
pub(crate) fn probe_lease_state(process_id: u32) -> LeaseState {
    if process_id == 0 {
        return LeaseState::Unknown;
    }
    let proc_dir = PathBuf::from("/proc").join(process_id.to_string());
    match std::fs::metadata(&proc_dir) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return LeaseState::Dead,
        Err(_) => return LeaseState::Unknown,
    }
    // Зомби держит pid, но уже не является процессом лиза.
    match std::fs::read_to_string(proc_dir.join("stat")) {
        Ok(stat) => {
            if let Some(rest) = stat.rfind(')').map(|idx| &stat[idx + 1..]) {
                match rest.split_whitespace().next() {
                    Some("Z") | Some("X") | Some("x") => return LeaseState::Dead,
                    Some(_) => {}
                    None => return LeaseState::Unknown,
                }
            } else {
                return LeaseState::Unknown;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return LeaseState::Dead,
        Err(_) => return LeaseState::Unknown,
    }
    match std::fs::read(proc_dir.join("cmdline")) {
        Ok(bytes) if bytes.is_empty() => LeaseState::Unknown,
        Ok(bytes) => {
            let cmdline = String::from_utf8_lossy(&bytes);
            if cmdline.contains("vibe") {
                LeaseState::Alive
            } else {
                // pid переиспользован другим процессом — держателя лиза больше нет.
                LeaseState::Dead
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => LeaseState::Dead,
        Err(_) => LeaseState::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{make_home, write_file};
    use std::process::{Child, Command};

    fn write_lease(home: &Path, id: &str, json: &str) {
        std::fs::create_dir_all(home.join("logs/session/active")).expect("active dir");
        write_file(
            &home
                .join("logs/session/active")
                .join(format!("{id}.lock.json")),
            json,
        );
        // 0-байтовый flock-файл рядом: он не должен попадать в лизы
        write_file(
            &home.join("logs/session/active").join(format!("{id}.lock")),
            "",
        );
    }

    /// Процесс, чей `/proc/<pid>/cmdline` содержит `vibe`.
    fn spawn_vibe_like() -> Child {
        use std::os::unix::process::CommandExt;
        let mut cmd = Command::new("sleep");
        cmd.arg0("vibe-app-server").arg("30");
        cmd.spawn().expect("spawn sleep")
    }

    fn store(home: &Path) -> crate::VibeStore {
        std::fs::create_dir_all(home.join("logs/session")).expect("session root");
        crate::VibeStore::open(home).expect("open store")
    }

    #[test]
    fn alive_pid_is_alive_then_dead_after_exit() {
        let tmp = make_home("lease-alive");
        let mut child = spawn_vibe_like();
        write_lease(
            tmp.path(),
            "sess-alive",
            &format!(
                r#"{{"acquired_at":"2026-12-02T12:00:00.000Z","lease_version":1,"process_id":{},"session_id":"sess-alive"}}"#,
                child.id()
            ),
        );
        let store = store(tmp.path());
        let leases = store.leases().expect("leases");
        assert_eq!(
            leases.len(),
            1,
            "0-байтовый .lock не должен считаться лизом"
        );
        assert_eq!(leases[0].state, LeaseState::Alive);
        assert_eq!(leases[0].process_id, child.id());
        assert_eq!(leases[0].session_id, "sess-alive");
        assert_eq!(leases[0].acquired_at, "2026-12-02T12:00:00.000Z");
        assert_eq!(
            store.lease_for(&"sess-alive".to_string()).map(|l| l.state),
            Some(LeaseState::Alive)
        );

        child.kill().expect("kill");
        child.wait().expect("wait");
        let leases = store.leases().expect("leases after exit");
        assert_eq!(leases[0].state, LeaseState::Dead);
        assert_eq!(
            store.lease_for(&"sess-alive".to_string()).map(|l| l.state),
            Some(LeaseState::Dead)
        );
    }

    #[test]
    fn dead_pid_is_dead() {
        let tmp = make_home("lease-dead");
        write_lease(
            tmp.path(),
            "sess-dead",
            r#"{"acquired_at":"2026-12-02T12:00:00.000Z","lease_version":1,"process_id":4294967294,"session_id":"sess-dead"}"#,
        );
        let leases = store(tmp.path()).leases().expect("leases");
        assert_eq!(leases.len(), 1);
        assert_eq!(leases[0].state, LeaseState::Dead);
    }

    #[test]
    fn foreign_process_pid_is_dead() {
        // cmdline без "vibe": pid переиспользован, держателя лиза нет.
        let tmp = make_home("lease-foreign");
        let mut child = Command::new("sleep").arg("30").spawn().expect("spawn");
        write_lease(
            tmp.path(),
            "sess-foreign",
            &format!(
                r#"{{"acquired_at":"t","lease_version":1,"process_id":{},"session_id":"sess-foreign"}}"#,
                child.id()
            ),
        );
        let leases = store(tmp.path()).leases().expect("leases");
        assert_eq!(leases[0].state, LeaseState::Dead);
        child.kill().expect("kill");
        child.wait().expect("wait");
    }

    #[test]
    fn empty_lock_json_is_unknown() {
        let tmp = make_home("lease-empty");
        write_lease(tmp.path(), "sess-empty", "");
        let store = store(tmp.path());
        let leases = store.leases().expect("leases");
        assert_eq!(leases.len(), 1, "битый лиз виден, а не исчезает");
        assert_eq!(leases[0].state, LeaseState::Unknown);
        assert_eq!(leases[0].process_id, 0);
        assert_eq!(leases[0].session_id, "sess-empty");

        let board = store.scan().expect("scan");
        assert!(
            board.warnings.iter().any(|w| w.contains("sess-empty")),
            "warning expected, got {:?}",
            board.warnings
        );
    }

    #[test]
    fn invalid_json_lock_is_unknown() {
        let tmp = make_home("lease-invalid");
        write_lease(tmp.path(), "sess-bad", "{not json");
        let leases = store(tmp.path()).leases().expect("leases");
        assert_eq!(leases[0].state, LeaseState::Unknown);
    }

    #[test]
    fn missing_active_dir_gives_empty_list() {
        let tmp = make_home("lease-noactive");
        let store = store(tmp.path());
        assert!(store.leases().expect("leases").is_empty());
        assert!(store.lease_for(&"nope".to_string()).is_none());
    }

    #[test]
    fn lease_for_ignores_unsafe_ids() {
        let tmp = make_home("lease-unsafe");
        write_lease(
            tmp.path(),
            "sess-x",
            r#"{"process_id":1,"session_id":"sess-x"}"#,
        );
        let store = store(tmp.path());
        assert!(store.lease_for(&"../sess-x".to_string()).is_none());
        assert!(store.lease_for(&String::new()).is_none());
    }

    #[test]
    fn probe_zero_pid_is_unknown() {
        assert_eq!(probe_lease_state(0), LeaseState::Unknown);
    }
}
