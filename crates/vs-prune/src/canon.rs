//! Канонический JSON Vibe и примитивы чтения/записи документов стора.
//!
//! `canonical_json` из `_storage.py:5518`: `json.dumps(..., sort_keys=True,
//! separators=(",", ":"), ensure_ascii=False)` — ключи отсортированы,
//! разделители без пробелов, UTF-8 без `\u`-эскейпов, файл = тело + `\n`,
//! digest считается от тела БЕЗ `\n`.
//!
//! Сериализацию пишем свою, а не через `serde_json::to_vec` целиком:
//! `serde_json::Map` сортирует ключи только пока не включена фича
//! `preserve_order` (а фичи в графе складываются — сосед может её включить).
//! Сортировка ключей делается явно, листья (строки, числа) отдаём
//! `serde_json`, чтобы эскейпы и запись чисел совпадали с эталоном.

use std::path::Path;

use serde_json::Value;

use crate::PruneError;

/// Канонические байты тела документа (БЕЗ завершающего `\n`).
pub(crate) fn canonical_json(value: &Value) -> Result<Vec<u8>, PruneError> {
    let mut out = Vec::new();
    write_canonical(value, &mut out)?;
    Ok(out)
}

fn write_canonical(value: &Value, out: &mut Vec<u8>) -> Result<(), PruneError> {
    match value {
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_canonical(item, out)?;
            }
            out.push(b']');
        }
        Value::Object(map) => {
            // Сортировка по кодовым точкам: Rust `String` сравнивает байты UTF-8,
            // что совпадает с порядком кодовых точек — как `sort_keys` в Python.
            let mut keys: Vec<&str> = map.keys().map(|k| k.as_str()).collect();
            keys.sort_unstable();
            out.push(b'{');
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                // Лист-строку сериализует serde_json: эскейпы как в эталоне.
                out.extend_from_slice(
                    serde_json::to_string(key)
                        .map_err(|e| PruneError::invalid(format!("serialize: {e}")))?
                        .as_bytes(),
                );
                out.push(b':');
                write_canonical(&map[*key], out)?;
            }
            out.push(b'}');
        }
        // null/bool/числа/строки — листья, эталонная запись serde_json
        // (числа: целые точно, float — кратчайший раунд-трип).
        leaf => out.extend_from_slice(
            serde_json::to_string(leaf)
                .map_err(|e| PruneError::invalid(format!("serialize: {e}")))?
                .as_bytes(),
        ),
    }
    Ok(())
}

/// Прочитать тело документа: файл обязан заканчиваться `\n`, он срезается.
pub(crate) fn read_body(path: &Path) -> Result<Vec<u8>, PruneError> {
    let data = std::fs::read(path).map_err(|e| PruneError::io(path, e))?;
    let Some(body) = data.strip_suffix(b"\n") else {
        return Err(PruneError::invalid(format!(
            "stored JSON document is not newline terminated: {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        )));
    };
    Ok(body.to_vec())
}

/// Прочитать документ и проверить каноничность: `canonical_json(value) == body`.
///
/// Vibe при загрузке CURRENT/manifest требует байт-в-байт каноничную запись
/// (`_read_document_bytes`); для чанков требование не проверяется, но мы
/// требуем его сами: только тогда переписанный чанк и digest предсказуемы.
pub(crate) fn load_document(path: &Path) -> Result<(Value, Vec<u8>), PruneError> {
    let body = read_body(path)?;
    let value: Value = serde_json::from_slice(&body)
        .map_err(|e| PruneError::invalid(format!("parse {}: {e}", path.display())))?;
    let canonical = canonical_json(&value)?;
    if canonical != body {
        return Err(PruneError::invalid(format!(
            "stored JSON document is not canonical: {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        )));
    }
    Ok((value, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_json_sorts_keys_compact_and_keeps_utf8() {
        let value: Value = serde_json::json!({
            "store_format": "mistral.vibe.unified-session-store/v1",
            "snapshot_sequence": 10,
            "фыва": "привет\n\"мир\"",
            "array": [true, false, null, {"z": 1, "a": 2}],
            "nested": {"b": {"a": 0}}
        });
        let body = canonical_json(&value).unwrap();
        assert_eq!(
            String::from_utf8(body.clone()).unwrap(),
            "{\"array\":[true,false,null,{\"a\":2,\"z\":1}],\"nested\":{\"b\":{\"a\":0}},\
             \"snapshot_sequence\":10,\"store_format\":\"mistral.vibe.unified-session-store/v1\",\
             \"фыва\":\"привет\\n\\\"мир\\\"\"}"
        );
        // Раунд-трип: значение не меняется, байты стабильны.
        let reparsed: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(canonical_json(&reparsed).unwrap(), body);
    }

    #[test]
    fn read_body_requires_newline() {
        let dir = std::env::temp_dir().join(format!(
            "vs-prune-canon-{}-canon-newline",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("doc.json");
        std::fs::write(&p, b"{}\n").unwrap();
        assert_eq!(read_body(&p).unwrap(), b"{}");
        std::fs::write(&p, b"{}").unwrap();
        assert!(read_body(&p).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
