//! Чтение стора закрытой сессии и проверка предусловий урезания.
//!
//! Порядок проверок — как в протоколе разведки (docs/14-mvp-plan.md):
//! CURRENT есть и layout не `log` → `store_format_minor <= 10` → manifest
//! валиден и согласован с CURRENT → `execution_state == quiescent` →
//! recovery-сегмент пуст → identity не child → лиз свободен.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{canon, sha256::sha256_hex, PruneError, PruneOpts, SUPPORTED_STORE_FORMAT_MINOR};

/// Загруженный и проверенный стор сессии (read-only снимок).
pub(crate) struct SessionStore {
    /// Каталог сессии (`unified/<id>`).
    pub dir: PathBuf,
    pub session_id: String,
    pub generation: String,
    /// Разобранный CURRENT (каноничность проверена).
    pub current: Value,
    /// Разобранный manifest текущего поколения (digest сверён с CURRENT).
    pub manifest: Value,
    /// Упорядоченный список digest'ов чанков checkpoint'а.
    pub checkpoint_digests: Vec<String>,
}

/// Ссылка на чанк: manifest.checkpoint = {path, sha256, chunks}.
struct FileDescriptor<'a> {
    path: &'a str,
    sha256: &'a str,
}

fn descriptor<'a>(manifest: &'a Value, key: &str) -> Result<FileDescriptor<'a>, PruneError> {
    let node = manifest
        .get(key)
        .ok_or_else(|| PruneError::invalid(format!("manifest без {key}")))?;
    let path = node
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| PruneError::invalid(format!("manifest.{key} без path")))?;
    let sha256 = node
        .get("sha256")
        .and_then(Value::as_str)
        .ok_or_else(|| PruneError::invalid(format!("manifest.{key} без sha256")))?;
    Ok(FileDescriptor { path, sha256 })
}

/// Прочитать документ поколения и сверить digest с дескриптором manifest.
fn read_described(
    gen_dir: &Path,
    desc: &FileDescriptor<'_>,
) -> Result<(Value, Vec<u8>), PruneError> {
    let path = gen_dir.join(desc.path);
    let (value, body) = canon::load_document(&path)?;
    if sha256_hex(&body) != desc.sha256 {
        return Err(PruneError::invalid(format!(
            "published document does not match its digest: {}",
            desc.path
        )));
    }
    Ok((value, body))
}

/// Корень сессий: передан в opts или вычислен как `dir.parent().parent()`
/// (стандартная раскладка `<root>/unified/<id>`).
fn sessions_root(dir: &Path, opts: &PruneOpts) -> Result<PathBuf, PruneError> {
    if let Some(root) = &opts.sessions_root {
        return Ok(root.clone());
    }
    dir.parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            PruneError::invalid(format!(
                "не вычислить корень сессий от {} (нужен opts.sessions_root)",
                dir.display()
            ))
        })
}

/// Загрузить стор и проверить все предусловия урезания.
pub(crate) fn load_and_check(dir: &Path, opts: &PruneOpts) -> Result<SessionStore, PruneError> {
    if !dir.is_dir() {
        return Err(PruneError::invalid(format!(
            "каталог сессии не найден: {}",
            dir.display()
        )));
    }

    // 1. CURRENT: существует, каноничен, разбирается.
    let current_path = dir.join("CURRENT");
    if !current_path.exists() {
        return Err(PruneError::invalid(format!(
            "CURRENT не найден: {}",
            dir.display()
        )));
    }
    let (current, _) = canon::load_document(&current_path)?;

    // 2. Layout: log-стор — journal-only, его урезание не определено.
    if current.get("layout").and_then(Value::as_str) == Some("log") {
        return Err(PruneError::LogLayout);
    }

    // 3. store_format / store_format_minor.
    if current.get("store_format").and_then(Value::as_str)
        != Some("mistral.vibe.unified-session-store/v1")
    {
        return Err(PruneError::invalid(format!(
            "чужой store_format: {:?}",
            current.get("store_format")
        )));
    }
    let minor = current
        .get("store_format_minor")
        .and_then(Value::as_u64)
        .ok_or_else(|| PruneError::invalid("CURRENT без store_format_minor"))?;
    if minor > SUPPORTED_STORE_FORMAT_MINOR as u64 {
        // Числовой формат может перерасти u16 — тогда это тоже «новее».
        return Err(PruneError::NewerFormat(minor.min(u16::MAX as u64) as u16));
    }

    let session_id = current
        .get("session_id")
        .and_then(Value::as_str)
        .ok_or_else(|| PruneError::invalid("CURRENT без session_id"))?
        .to_string();
    if dir.file_name().map(|n| n.to_string_lossy()) != Some(session_id.clone().into()) {
        return Err(PruneError::invalid(format!(
            "имя каталога не совпадает с CURRENT.session_id: {session_id}"
        )));
    }
    let generation = current
        .get("generation")
        .and_then(Value::as_str)
        .ok_or_else(|| PruneError::invalid("CURRENT без generation"))?
        .to_string();
    let snapshot_sequence = current
        .get("snapshot_sequence")
        .cloned()
        .unwrap_or(Value::Null);
    let manifest_sha = current
        .get("manifest_sha256")
        .and_then(Value::as_str)
        .ok_or_else(|| PruneError::invalid("CURRENT без manifest_sha256"))?
        .to_string();

    // 4. Manifest поколения: digest и согласованность полей с CURRENT.
    let gen_dir = dir.join("generations").join(&generation);
    let (manifest, manifest_body) = canon::load_document(&gen_dir.join("manifest.json"))?;
    if sha256_hex(&manifest_body) != manifest_sha {
        return Err(PruneError::invalid(
            "CURRENT.manifest_sha256 не совпадает с digest manifest",
        ));
    }
    for (field, expected) in [
        ("session_id", Value::String(session_id.clone())),
        ("generation", Value::String(generation.clone())),
        ("snapshot_sequence", snapshot_sequence.clone()),
    ] {
        if manifest.get(field) != Some(&expected) {
            return Err(PruneError::invalid(format!(
                "CURRENT и manifest расходятся в {field}"
            )));
        }
    }

    // 5. execution_state: урезаем только quiescent (закрытые) сессии.
    let state = manifest
        .get("execution_state")
        .and_then(Value::as_str)
        .unwrap_or("");
    if state != "quiescent" {
        return Err(PruneError::NotQuiescent(state.to_string()));
    }

    // 6. Digests описанных документов поколения (checkpoint/runtime/projection).
    for key in ["checkpoint", "runtime_state", "projection_state"] {
        let desc = descriptor(&manifest, key)?;
        read_described(&gen_dir, &desc)?;
    }

    // 7. Recovery-сегмент журнала: должен отсутствовать или быть пустым —
    //    иначе sha-цепь live-валидна и её нельзя разрывать.
    let journal_rel = manifest
        .get("recovery_journal_segment")
        .and_then(|s| s.get("path"))
        .and_then(Value::as_str)
        .ok_or_else(|| PruneError::invalid("manifest без recovery_journal_segment.path"))?;
    let journal_path = dir.join(journal_rel);
    if journal_path.is_file() {
        let len = std::fs::metadata(&journal_path)
            .map_err(|e| PruneError::io(&journal_path, e))?
            .len();
        if len > 0 {
            return Err(PruneError::NonEmptyJournal(journal_path));
        }
    }

    // 8. Identity: дочернюю сессию отдельно не resume-ят, не урезаем.
    let runtime_desc = descriptor(&manifest, "runtime_state")?;
    let (runtime_state, _) = read_described(&gen_dir, &runtime_desc)?;
    let identity = runtime_state
        .get("identity")
        .ok_or_else(|| PruneError::invalid("runtime-state.json без identity"))?;
    let depth = identity
        .get("depth")
        .and_then(Value::as_u64)
        .ok_or_else(|| PruneError::invalid("identity без depth"))?;
    if depth != 0 {
        return Err(PruneError::ChildSession(depth));
    }

    // 9. Лиз: active/<id>.lock или <id>.lock.json — сессия запущена.
    let root = sessions_root(dir, opts)?;
    let active = root.join("active");
    for name in [
        format!("{session_id}.lock"),
        format!("{session_id}.lock.json"),
    ] {
        let lock = active.join(&name);
        if lock.exists() {
            return Err(PruneError::ActiveLease(lock));
        }
    }

    // 10. Список чанков checkpoint (порядок = порядок транскрипта модели).
    let checkpoint_desc = descriptor(&manifest, "checkpoint")?;
    let chunks = manifest
        .get("checkpoint")
        .and_then(|c| c.get("chunks"))
        .cloned()
        .unwrap_or(Value::Null);
    let checkpoint_digests = match &chunks {
        Value::Null => Vec::new(), // «detached»-сторе без транскрипта
        Value::Array(list) => {
            let mut digests = Vec::with_capacity(list.len());
            for item in list {
                digests.push(
                    item.as_str()
                        .ok_or_else(|| PruneError::invalid("checkpoint.chunks содержит не-строку"))?
                        .to_string(),
                );
            }
            digests
        }
        _ => return Err(PruneError::invalid("checkpoint.chunks — не массив")),
    };
    debug_assert_eq!(checkpoint_desc.path, "checkpoint.json");

    Ok(SessionStore {
        dir: dir.to_path_buf(),
        session_id,
        generation,
        current,
        manifest,
        checkpoint_digests,
    })
}

/// Прочитать чанк по digest: `chunks/<sha256>.json`, digest сверяется с именем,
/// тело обязано быть каноническим (строже Vibe — см. докстринг `load_document`).
pub(crate) fn load_chunk(
    store: &SessionStore,
    digest: &str,
) -> Result<(Value, Vec<u8>), PruneError> {
    let path = store.dir.join("chunks").join(format!("{digest}.json"));
    let (value, body) = canon::load_document(&path)?;
    if sha256_hex(&body) != digest {
        return Err(PruneError::invalid(format!(
            "stored chunk digest mismatch: {digest}"
        )));
    }
    Ok((value, body))
}

/// Каталог чанков сессии.
pub(crate) fn chunk_path(store: &SessionStore, digest: &str) -> PathBuf {
    store.dir.join("chunks").join(format!("{digest}.json"))
}
