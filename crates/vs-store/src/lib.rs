//! vs-store — чтение каталога сессий Vibe (`~/.vibe/logs/session/**`).
//!
//! Контракт: `docs/09-engineering-plan.md` §4.2. Инварианты STORE:
//!
//! 1. `build_board` никогда не порождает `Blocked` — только `Idle | Running | Failed`
//!    (факт §1: в файлах нет `blocked`).
//! 2. Проект = `metadata.cwd`; дети (`depth == 1`) не попадают в `Project::session_ids`,
//!    только в `Session::subagent_ids` родителя (И2).
//! 3. `meta.json::child_sessions` — **не** источник детей (в факте §1 он всегда `[]`);
//!    дети = каталоги `unified/<id>` с `identity.depth == 1` + `identity.parent_session_id`.
//! 4. `title == null` → `display_name` из `preview` (факт §1: `title` null у 95 из 99).
//! 5. `summary_version != 1` — типизированная ошибка `UnsupportedSummaryVersion`,
//!    не паника и не «пустая доска».
//!
//! Крейт ничего не пишет: все файлы открываются только на чтение, каталоги не создаются.
//! `journal/*.jsonl`, `chunks/`, `meta.json` чтением не изменяются и не переписываются.

#![forbid(unsafe_code)]

mod board;
mod lease;
mod meta;
mod summary;

#[cfg(test)]
mod testutil;

use std::path::{Path, PathBuf};

use vs_model::SessionId;

pub use board::{build_board, BoardParts};
pub use lease::{Lease, LeaseState};
pub use meta::{ClosedState, MetaFile, SubagentClosed};
pub use summary::{
    FileEntry, FileIdentity, FileIdentityKind, FileMetadata, FileSession, FileStatus, FileTokens,
    SummaryEntry, SUPPORTED_SUMMARY_VERSION,
};

/// Ошибки STORE. Типизированные, `Send + Sync + 'static` (правило §10.11).
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("vibe home not found: {0}")]
    HomeNotFound(PathBuf),
    #[error("io {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("json {path}: {source}")]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("unsupported summary_version {found}")]
    UnsupportedSummaryVersion { found: u32 },
}

impl StoreError {
    fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }

    fn json(path: &Path, source: serde_json::Error) -> Self {
        Self::Json {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// Сырые данные доски: разобранные файлы сессий + лизы. Преобразование в модель — `build_board`.
#[derive(Clone, Debug, Default)]
pub struct RawBoard {
    pub entries: Vec<FileEntry>,
    pub leases: Vec<Lease>,
    pub scanned_at_ms: i64,
    pub warnings: Vec<String>,
}

/// Читатель каталога сессий Vibe. Только чтение, каталогов не создаёт.
#[derive(Clone, Debug)]
pub struct VibeStore {
    /// `…/logs/session`
    root: PathBuf,
    /// `~/.vibe`
    home: PathBuf,
}

impl VibeStore {
    /// Открывает хранилище по `vibe_home` (обычно `~/.vibe`). Каталогов не создаёт.
    ///
    /// Ошибка `HomeNotFound`, если нет `<vibe_home>/logs/session`.
    pub fn open(vibe_home: &Path) -> Result<Self, StoreError> {
        let root = vibe_home.join("logs").join("session");
        if !root.is_dir() {
            return Err(StoreError::HomeNotFound(vibe_home.to_path_buf()));
        }
        Ok(Self {
            root,
            home: vibe_home.to_path_buf(),
        })
    }

    /// `~/.vibe`, с которым открыто хранилище.
    pub fn vibe_home(&self) -> &Path {
        &self.home
    }

    /// `…/logs/session`.
    pub fn session_root(&self) -> &Path {
        &self.root
    }

    /// Читает все `unified/<id>/listing-summary.json`.
    ///
    /// Каталог без `listing-summary.json` и файл с битым JSON попадают в `warnings`
    /// (одна испорченная сессия не убивает доску). `summary_version != 1` — ошибка
    /// `UnsupportedSummaryVersion` (инвариант 5: не «пустая доска»).
    pub fn scan(&self) -> Result<RawBoard, StoreError> {
        let unified = self.root.join("unified");
        let read_dir = std::fs::read_dir(&unified).map_err(|e| StoreError::io(&unified, e))?;

        let mut entries = Vec::new();
        let mut warnings = Vec::new();
        for dirent in read_dir {
            let dirent = dirent.map_err(|e| StoreError::io(&unified, e))?;
            let file_type = match dirent.file_type() {
                Ok(t) => t,
                Err(e) => {
                    warnings.push(format!("{}: {}", dirent.path().display(), e));
                    continue;
                }
            };
            // Файлы вида `.vibe-meta-*.lock` рядом с каталогами сессий — не сессии.
            if !file_type.is_dir() {
                continue;
            }
            let id = dirent.file_name().to_string_lossy().into_owned();
            let dir = dirent.path();
            let summary_path = dir.join(summary::SUMMARY_FILE);
            let bytes = match std::fs::read(&summary_path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    warnings.push(format!("{id}: listing-summary.json missing"));
                    continue;
                }
                Err(e) => {
                    warnings.push(format!("{id}: listing-summary.json: {e}"));
                    continue;
                }
            };
            let mut entry = match summary::parse_file_entry(&summary_path, &bytes) {
                Ok(entry) => entry,
                Err(StoreError::UnsupportedSummaryVersion { found }) => {
                    return Err(StoreError::UnsupportedSummaryVersion { found });
                }
                Err(StoreError::Json { source, .. }) => {
                    warnings.push(format!("{id}: listing-summary.json: {source}"));
                    continue;
                }
                Err(other) => return Err(other),
            };
            entry.session_dir = Some(dir.clone());
            match self.closed_subagents_in(&dir) {
                Ok(closed) => entry.closed_subagents = closed,
                Err(StoreError::Json { source, .. }) => {
                    warnings.push(format!("{id}: subagents-closed.jsonl: {source}"));
                }
                Err(other) => return Err(other),
            }
            entries.push(entry);
        }

        let (leases, lease_warnings) = lease::scan_leases(&self.root.join("active"))
            .map_err(|e| StoreError::io(&self.root.join("active"), e))?;
        warnings.extend(lease_warnings);

        Ok(RawBoard {
            entries,
            leases,
            scanned_at_ms: now_ms(),
            warnings,
        })
    }

    /// `listing-summary.json` одной сессии. `Ok(None)` — нет каталога/файла или id небезопасен.
    pub fn read_summary(&self, id: &SessionId) -> Result<Option<FileEntry>, StoreError> {
        let Some(dir) = self.session_dir(id) else {
            return Ok(None);
        };
        let path = dir.join(summary::SUMMARY_FILE);
        let Some(bytes) = read_optional(&path)? else {
            return Ok(None);
        };
        let mut entry = summary::parse_file_entry(&path, &bytes)?;
        entry.session_dir = Some(dir.clone());
        entry.closed_subagents = self.closed_subagents_in(&dir)?;
        Ok(Some(entry))
    }

    /// `meta.json` корневой сессии. У детей этого файла нет (факт §1) → `Ok(None)`.
    pub fn read_meta(&self, id: &SessionId) -> Result<Option<MetaFile>, StoreError> {
        let Some(dir) = self.session_dir(id) else {
            return Ok(None);
        };
        let path = dir.join(meta::META_FILE);
        let Some(bytes) = read_optional(&path)? else {
            return Ok(None);
        };
        let parsed =
            serde_json::from_slice::<MetaFile>(&bytes).map_err(|e| StoreError::json(&path, e))?;
        Ok(Some(parsed))
    }

    /// Закрытые дети родителя (`subagents-closed.jsonl`). Нет файла → пустой список.
    pub fn read_subagents_closed(&self, id: &SessionId) -> Result<Vec<SubagentClosed>, StoreError> {
        let Some(dir) = self.session_dir(id) else {
            return Ok(Vec::new());
        };
        self.closed_subagents_in(&dir)
    }

    /// Все лизы из `active/*.lock.json`. `active/` отсутствует → пустой список.
    pub fn leases(&self) -> Result<Vec<Lease>, StoreError> {
        let active = self.root.join("active");
        let (leases, _warnings) =
            lease::scan_leases(&active).map_err(|e| StoreError::io(&active, e))?;
        Ok(leases)
    }

    /// Лиза одной сессии. `None` — лиза нет или файл не читается (не ошибка для UI).
    pub fn lease_for(&self, id: &SessionId) -> Option<Lease> {
        lease::read_lease(&self.root.join("active"), id)
    }

    fn closed_subagents_in(&self, dir: &Path) -> Result<Vec<SubagentClosed>, StoreError> {
        let path = dir.join(meta::SUBAGENTS_CLOSED_FILE);
        let Some(bytes) = read_optional(&path)? else {
            return Ok(Vec::new());
        };
        meta::parse_closed_jsonl(&path, &bytes)
    }

    /// `unified/<id>`, если id безопасен как имя каталога.
    fn session_dir(&self, id: &SessionId) -> Option<PathBuf> {
        if !is_safe_session_id(id) {
            return None;
        }
        Some(self.root.join("unified").join(id))
    }
}

/// id сессии приходит из UI, поэтому в путь он попадает только после проверки.
fn is_safe_session_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && !id.contains('/')
        && !id.contains('\\')
        && !id.contains('\0')
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(StoreError::io(path, e)),
    }
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
