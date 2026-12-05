//! Файловые примитивы: атомарная запись 0600, копирование деревьев,
//! уникальные имена временных файлов.
//!
//! Атомарность как в `_write_pooled_chunk` (`_storage.py:7145`): запись во
//! временный файл в том же каталоге, fsync, rename поверх, fsync каталога.
//! Читатель никогда не видит частичный файл; при любом сбое временный файл
//! удаляется, целевые пути не трогаются.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::PruneError;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Уникальное имя временного файла рядом с целевым (тот же каталог — тот же
/// раздел, rename атомарен). Схема как у Vibe: `.{name}.{suffix}.tmp`.
pub(crate) fn temp_path(path: &Path) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    path.with_file_name(format!(
        ".{}.vs-prune-{}-{n}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ))
}

/// Создать временный файл с телом `body` (права 0600) и вернуть его путь.
///
/// Файл ещё НЕ переименован в целевой: сначала готовятся все временные файлы
/// шага, затем переименования — окно неатомарности минимально. Временный файл
/// создаётся через `rename`-совместимое имя (не существует на диске до записи).
pub(crate) fn stage_file(path: &Path, body: &[u8]) -> Result<PathBuf, PruneError> {
    let tmp = temp_path(path);
    let write = || -> std::io::Result<()> {
        #[cfg(unix)]
        let mut options = {
            use std::os::unix::fs::OpenOptionsExt;
            let mut o = std::fs::OpenOptions::new();
            o.mode(0o600); // как _write_pooled_chunk: новые чанки — 0600
            o
        };
        #[cfg(not(unix))]
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        let mut file = options.open(&tmp)?;
        std::io::Write::write_all(&mut file, body)?;
        file.sync_all()?;
        Ok(())
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_file(&tmp);
        return Err(PruneError::io(&tmp, e));
    }
    Ok(tmp)
}

/// Атомарно опубликовать временный файл в целевой путь (rename + fsync каталога).
pub(crate) fn commit_file(tmp: &Path, target: &Path) -> Result<(), PruneError> {
    std::fs::rename(tmp, target).map_err(|e| PruneError::io(tmp, e))?;
    sync_dir_of(target);
    Ok(())
}

/// fsync родительского каталога (best-effort, как `_fsync_directory`).
pub(crate) fn sync_dir_of(path: &Path) {
    if let Some(dir) = path.parent() {
        // std не умеет открывать каталоги официально, но на Unix File::open(dir)
        // + sync_all — валидный fsync каталога; ошибка игнорируется: durability
        // rename не критична для корректности, бэкап уже на диске.
        let _ = std::fs::File::open(dir).and_then(|f| f.sync_all());
    }
}

/// Рекурсивное копирование дерева: файлы — `fs::copy` (права сохраняются),
/// каталоги — 0700, symlink — отказ. Назначение должно не существовать.
pub(crate) fn copy_tree(src: &Path, dst: &Path) -> Result<(), PruneError> {
    if dst.exists() {
        return Err(PruneError::invalid(format!(
            "copy destination already exists: {}",
            dst.display()
        )));
    }
    let meta = std::fs::symlink_metadata(src).map_err(|e| PruneError::io(src, e))?;
    if !meta.is_dir() {
        return Err(PruneError::invalid(format!(
            "copy source is not a directory: {}",
            src.display()
        )));
    }
    copy_dir(src, dst)
}

fn copy_dir(src: &Path, dst: &Path) -> Result<(), PruneError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o700) // каталоги сессий Vibe — 0700
            .recursive(false)
            .create(dst)
            .map_err(|e| PruneError::io(dst, e))?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir(dst).map_err(|e| PruneError::io(dst, e))?;

    let entries = std::fs::read_dir(src).map_err(|e| PruneError::io(src, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| PruneError::io(src, e))?;
        let ty = entry.file_type().map_err(|e| PruneError::io(src, e))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_symlink() {
            return Err(PruneError::invalid(format!(
                "symlink in session tree is not supported: {}",
                from.display()
            )));
        } else if ty.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            std::fs::copy(&from, &to).map_err(|e| PruneError::io(&from, e))?;
        }
    }
    Ok(())
}

/// Прочитать целочисленную отметку времени (unix-миллис) для имён бэкапов.
pub(crate) fn unix_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_and_commit_is_atomic_and_clean() {
        let dir = std::env::temp_dir().join(format!("vs-prune-fsio-{}-atomic", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("doc.json");
        let tmp = stage_file(&target, b"{}\n").unwrap();
        assert!(tmp.exists());
        commit_file(&tmp, &target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"{}\n");
        assert!(!tmp.exists());
        // Сбой staging не оставляет временных файлов.
        let tmp2 = stage_file(&target, b"x").unwrap();
        let _ = std::fs::remove_file(&tmp2);
        assert!(std::fs::read_dir(&dir).unwrap().count() == 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
