//! T52 / S4 (docs/13 §2.3): crash-recovery демона.
//!
//! Падение `vsd` (crash/`kill -9`) уносит все PTY-процессы (SIGHUP), но не сессии:
//! демон при каждом изменении реестра пишет живые панели в `<socket>.panes.json`
//! (атомарно, tmp+rename). При новом старте демон читает файл и перезапускает панели
//! с теми же `PaneId`/`session_id`/`PtySpec` — `vibe --resume <id>` восстанавливает
//! транскрипт, а UI, переподключившись, видит панели в `ListPanes` и подхватывает
//! экран через снапшот. При штатном выключении реестр гасится и файл становится
//! пустым, так что recovery срабатывает только после аварии.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use vs_model::{PaneId, PtySpec, SessionId};

/// Одна запись о панели для восстановления после падения демона.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaneRecord {
    /// Идентификатор панели (сохраняется, чтобы клиенты не потеряли привязку).
    pub pane: PaneId,
    /// Сессия, которую панель ведёт (`vibe --resume <id>`).
    pub session_id: SessionId,
    /// Полный `PtySpec` — argv/cwd/env процесса на момент создания.
    pub spec: PtySpec,
}

/// Путь файла состояния панелей: `<socket>.panes.json`.
#[must_use]
pub fn panes_path(socket_path: &Path) -> PathBuf {
    let mut name = socket_path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".panes.json");
    socket_path.with_file_name(name)
}

/// Атомарно сохранить записи (tmp + fsync + rename): падение посреди записи не портит файл.
pub fn save(path: &Path, records: &[PaneRecord]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec(records)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Прочитать записи; нет файла — пустой список (демон стартует впервые или штатно выключен).
pub fn load(path: &Path) -> std::io::Result<Vec<PaneRecord>> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vs_model::TabId;

    fn record(tab: u32) -> PaneRecord {
        PaneRecord {
            pane: PaneId {
                tab: TabId(tab),
                leaf: 0,
            },
            session_id: format!("sess-{tab}"),
            spec: PtySpec {
                program: "vibe".to_owned(),
                args: vec!["--resume".to_owned(), format!("sess-{tab}")],
                cwd: "/tmp".to_owned(),
                env: vec![("TERM".to_owned(), "xterm-256color".to_owned())],
                rows: 24,
                cols: 80,
                detach: true,
            },
        }
    }

    #[test]
    fn save_load_roundtrip_and_missing_file() {
        let dir = std::env::temp_dir().join(format!("vs-recovery-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("vsd.sock.panes.json");

        assert!(load(&path).unwrap().is_empty(), "нет файла — пусто");

        let records = vec![record(1), record(2)];
        save(&path, &records).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[1].pane.tab.0, 2);
        assert_eq!(loaded[1].spec.args, vec!["--resume", "sess-2"]);

        save(&path, &[]).unwrap();
        assert!(
            load(&path).unwrap().is_empty(),
            "штатное выключение — пустой список"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn panes_path_derives_from_socket() {
        assert_eq!(
            panes_path(Path::new("/run/user/1000/vibe-shell/vsd.sock")),
            PathBuf::from("/run/user/1000/vibe-shell/vsd.sock.panes.json")
        );
    }
}
