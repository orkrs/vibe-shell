//! Ядро урезания: скан (оценка) и сам протокол prune/restore.
//!
//! Протокол (docs/14-mvp-plan.md, «Разведка шага 5»):
//! предусловия → бэкап всей папки → новые чанки (content tool-записей старше
//! последних N ходов → заглушка) → manifest с новым списком chunks →
//! CURRENT с новым manifest_sha256. Атомарность: сначала готовятся ВСЕ
//! временные файлы, затем переименования; при сбое — откат и удаление мусора.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::canon::canonical_json;
use crate::fsio::{commit_file, copy_tree, stage_file, unix_millis as now_millis};
use crate::store::{chunk_path, load_and_check, load_chunk, SessionStore};
use crate::{PruneError, PruneOpts, PrunePlan, PruneReport, STUB_PREFIX};

/// Правка одной записи чанка: `content` заменяется заглушкой.
struct EntryEdit {
    /// Индекс записи внутри массива чанка.
    index: usize,
    /// Новый `message.content`.
    new_content: Value,
}

/// Чанк + собранные правки.
struct ChunkScan {
    digest: String,
    value: Value,
    edits: Vec<EntryEdit>,
}

/// Результат скана: чанки в порядке manifest.checkpoint.chunks + план.
struct Scan {
    chunks: Vec<ChunkScan>,
    plan: PrunePlan,
}

/// Файл = тело + `\n` (digest всегда от тела без `\n`).
fn with_newline(body: &[u8]) -> Vec<u8> {
    let mut file = body.to_vec();
    file.push(b'\n');
    file
}

/// Read-only оценка: загрузить стор, просканировать чанки, посчитать план.
pub(crate) fn plan(dir: &Path, opts: &PruneOpts) -> Result<PrunePlan, PruneError> {
    let store = load_and_check(dir, opts)?;
    let scan = scan(&store, opts.keep_turns)?;
    Ok(scan.plan)
}

/// Сканирует чанки checkpoint и решает, какие tool-записи урезать.
fn scan(store: &SessionStore, keep_turns: usize) -> Result<Scan, PruneError> {
    let mut chunks: Vec<ChunkScan> = Vec::with_capacity(store.checkpoint_digests.len());
    let mut total_tool = 0u64;

    // Ход = turn_id. Собираем порядок первого появления, чтобы взять
    // последние keep_turns ходов транскрипта.
    let mut turn_order: Vec<String> = Vec::new();
    for digest in &store.checkpoint_digests {
        let (value, _) = load_chunk(store, digest)?;
        let entries = value
            .as_array()
            .ok_or_else(|| PruneError::invalid(format!("chunk {digest} — не массив")))?;
        for entry in entries {
            if let Some(turn) = entry.get("turn_id").and_then(Value::as_str) {
                if !turn_order.iter().any(|t| t == turn) {
                    turn_order.push(turn.to_string());
                }
            }
        }
        chunks.push(ChunkScan {
            digest: digest.clone(),
            value,
            edits: Vec::new(),
        });
    }

    let keep: HashSet<String> = if keep_turns >= turn_order.len() {
        turn_order.iter().cloned().collect()
    } else {
        turn_order[turn_order.len() - keep_turns..]
            .iter()
            .cloned()
            .collect()
    };

    let mut prunable_entries = 0u64;
    let mut prunable_bytes = 0u64;
    for chunk in &mut chunks {
        let Some(entries) = chunk.value.as_array() else {
            continue; // проверено выше, здесь просто не паникуем
        };
        for (index, entry) in entries.iter().enumerate() {
            let Some(message) = entry.get("message") else {
                continue;
            };
            if message.get("role").and_then(Value::as_str) != Some("tool") {
                continue;
            }
            total_tool += 1;
            let Some(turn) = entry.get("turn_id").and_then(Value::as_str) else {
                continue; // без хода не урезаем — консервативно
            };
            if keep.contains(turn) {
                continue;
            }
            let Some(content) = message.get("content") else {
                continue;
            };
            if content.is_null() || is_already_stub(content) {
                continue;
            }
            let original_bytes = canonical_json(content)?.len() as u64;
            let name = message
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("tool");
            let stub_text = format!("[output pruned: {name} {original_bytes}B]");
            // Заглушка не длиннее оригинала: микровыводы не раздуваем.
            if original_bytes <= stub_text.len() as u64 {
                continue;
            }
            let new_content = if content.is_string() {
                Value::String(stub_text)
            } else {
                Value::Array(vec![serde_json::json!({"text": stub_text, "type": "text"})])
            };
            prunable_entries += 1;
            prunable_bytes += original_bytes;
            chunk.edits.push(EntryEdit { index, new_content });
        }
    }
    let chunks_to_rewrite = chunks.iter().filter(|c| !c.edits.is_empty()).count() as u64;

    let plan = PrunePlan {
        session_id: store.session_id.clone(),
        generation: store.generation.clone(),
        keep_turns,
        total_tool_entries: total_tool,
        prunable_entries,
        prunable_bytes,
        // Допущение из докстринга крейта: средняя длина токена ~4 байта.
        estimated_tokens_saved: prunable_bytes / 4,
        total_chunks: store.checkpoint_digests.len() as u64,
        chunks_to_rewrite,
    };
    Ok(Scan { chunks, plan })
}

/// `content` уже является заглушкой урезания (идемпотентность повторного prune).
fn is_already_stub(content: &Value) -> bool {
    match content {
        Value::String(text) => text.starts_with(STUB_PREFIX),
        Value::Array(parts) => parts.first().is_some_and(|part| {
            part.get("text")
                .and_then(Value::as_str)
                .is_some_and(|text| text.starts_with(STUB_PREFIX))
        }),
        _ => false,
    }
}

/// Урезание по протоколу. См. докстринги [`crate::prune`] и модуля.
pub(crate) fn prune(
    dir: &Path,
    opts: &PruneOpts,
    backup_root: &Path,
) -> Result<PruneReport, PruneError> {
    let store = load_and_check(dir, opts)?;
    let scan = scan(&store, opts.keep_turns)?;
    if scan.chunks.iter().all(|c| c.edits.is_empty()) {
        // Резать нечего: no-op без бэкапа и без перезаписи manifest/CURRENT.
        return Ok(PruneReport {
            plan: scan.plan,
            backup_dir: None,
            new_chunks: 0,
            manifest_sha256: None,
        });
    }

    // (а) Бэкап всей папки сессии: <backup_root>/<session_id>-<ts>/.
    std::fs::create_dir_all(backup_root).map_err(|e| PruneError::io(backup_root, e))?;
    let backup_dir = backup_root.join(format!("{}-{}", store.session_id, now_millis()));
    copy_tree(dir, &backup_dir)?;

    // (б–г) Протокол. Любой сбой откатывает созданное и не оставляет мусора.
    let mut created_chunks: Vec<PathBuf> = Vec::new();
    let mut staged: Vec<PathBuf> = Vec::new();
    match write_protocol(&store, &scan, opts, &mut created_chunks, &mut staged) {
        Ok(manifest_sha256) => Ok(PruneReport {
            plan: scan.plan,
            backup_dir: Some(backup_dir),
            new_chunks: created_chunks.len() as u64,
            manifest_sha256: Some(manifest_sha256),
        }),
        Err(error) => {
            for path in &staged {
                let _ = std::fs::remove_file(path);
            }
            for path in &created_chunks {
                let _ = std::fs::remove_file(path);
            }
            Err(error)
        }
    }
}

/// Шаги (б)–(г) протокола; при сбое чистит за собой по спискам аргументов.
fn write_protocol(
    store: &SessionStore,
    scan: &Scan,
    opts: &PruneOpts,
    created_chunks: &mut Vec<PathBuf>,
    staged: &mut Vec<PathBuf>,
) -> Result<String, PruneError> {
    // (б) Новые чанки: применяем правки, digest = sha256 канонического тела.
    let mut final_digests = Vec::with_capacity(scan.chunks.len());
    for chunk in &scan.chunks {
        if chunk.edits.is_empty() {
            final_digests.push(chunk.digest.clone());
            continue;
        }
        let mut new_value = chunk.value.clone();
        let entries = new_value
            .as_array_mut()
            .ok_or_else(|| PruneError::invalid(format!("chunk {} — не массив", chunk.digest)))?;
        for edit in &chunk.edits {
            let entry = entries
                .get_mut(edit.index)
                .ok_or_else(|| PruneError::invalid("правка вне границ чанка"))?;
            let message = entry
                .get_mut("message")
                .and_then(Value::as_object_mut)
                .ok_or_else(|| PruneError::invalid("у tool-записи нет объекта message"))?;
            message.insert("content".to_string(), edit.new_content.clone());
        }
        let body = canonical_json(&new_value)?;
        let digest = crate::sha256::sha256_hex(&body);
        let path = chunk_path(store, &digest);
        if digest != chunk.digest && !path.exists() {
            // Content-addressed: одинаковое тело уже лежит под своим digest.
            let tmp = stage_file(&path, &with_newline(&body))?;
            staged.push(tmp.clone());
            commit_file(&tmp, &path)?;
            created_chunks.push(path);
        }
        final_digests.push(digest);
    }

    // (в) manifest.json: новый список chunks, остальное — как было.
    let mut manifest = store.manifest.clone();
    let chunks_value = Value::Array(
        final_digests
            .iter()
            .map(|d| Value::String(d.clone()))
            .collect(),
    );
    let checkpoint = manifest
        .get_mut("checkpoint")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| PruneError::invalid("manifest.checkpoint — не объект"))?;
    checkpoint.insert("chunks".to_string(), chunks_value);
    let manifest_body = canonical_json(&manifest)?;
    let manifest_digest = crate::sha256::sha256_hex(&manifest_body);

    // (г) CURRENT: только manifest_sha256, остальное — как было.
    let mut current = store.current.clone();
    let current_obj = current
        .as_object_mut()
        .ok_or_else(|| PruneError::invalid("CURRENT — не объект"))?;
    current_obj.insert(
        "manifest_sha256".to_string(),
        Value::String(manifest_digest.clone()),
    );
    let current_body = canonical_json(&current)?;

    // Сначала готовим оба временных файла, затем переименования — окно
    // неатомарности минимально.
    let manifest_path = store
        .dir
        .join("generations")
        .join(&store.generation)
        .join("manifest.json");
    let current_path = store.dir.join("CURRENT");
    let manifest_tmp = stage_file(&manifest_path, &with_newline(&manifest_body))?;
    staged.push(manifest_tmp.clone());
    let current_tmp = match stage_file(&current_path, &with_newline(&current_body)) {
        Ok(tmp) => {
            staged.push(tmp.clone());
            tmp
        }
        Err(error) => {
            let _ = std::fs::remove_file(&manifest_tmp);
            return Err(error);
        }
    };

    // Публикация: manifest, затем CURRENT. Если CURRENT не опубликовался —
    // откатываем manifest телом из стора (оно всё ещё в памяти).
    commit_file(&manifest_tmp, &manifest_path)?;
    if let Err(error) = commit_file(&current_tmp, &current_path) {
        let old_body = with_newline(&canonical_json(&store.manifest)?);
        if let Ok(tmp) = stage_file(&manifest_path, &old_body) {
            let _ = commit_file(&tmp, &manifest_path);
        }
        return Err(error);
    }

    // Пост-проверка: после записи стор обязан снова проходить все
    // предусловия и digest'ы (страховка от собственных багов до отчёта).
    let reloaded = load_and_check(&store.dir, opts)?;
    for digest in &reloaded.checkpoint_digests {
        load_chunk(&reloaded, digest)?;
    }
    Ok(manifest_digest)
}

/// Восстановление из бэкапа: копия → staging-каталог → атомарная замена.
pub(crate) fn restore(backup_dir: &Path, session_dir: &Path) -> Result<(), PruneError> {
    if !backup_dir.is_dir() {
        return Err(PruneError::invalid(format!(
            "каталог бэкапа не найден: {}",
            backup_dir.display()
        )));
    }
    let parent = session_dir
        .parent()
        .ok_or_else(|| PruneError::invalid("у session_dir нет родителя"))?;
    let name = session_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| PruneError::invalid("у session_dir нет имени"))?;
    let ts = now_millis();
    let staging = parent.join(format!(".{name}.vs-prune-restore-{ts}"));
    let replaced = parent.join(format!(".{name}.vs-prune-replaced-{ts}"));
    copy_tree(backup_dir, &staging)?;

    let existed = session_dir.exists();
    if existed {
        std::fs::rename(session_dir, &replaced).map_err(|e| {
            let _ = std::fs::remove_dir_all(&staging);
            PruneError::io(session_dir, e)
        })?;
    }
    if let Err(error) = std::fs::rename(&staging, session_dir) {
        let _ = std::fs::remove_dir_all(&staging);
        if existed {
            // Возвращаем прежний каталог на место, не оставляя дыры.
            let _ = std::fs::rename(&replaced, session_dir);
        }
        return Err(PruneError::io(session_dir, error));
    }
    if existed {
        let _ = std::fs::remove_dir_all(&replaced);
    }
    Ok(())
}
