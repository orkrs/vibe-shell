//! `meta.json` (только корни) и `subagents-closed.jsonl` (только закрытые дети) — факт §1.
//!
//! `meta.json::child_sessions` **не** источник детей: в реальных данных он всегда `[]`
//! даже при 45 детях (факт §1). Поле разобрано только для того, чтобы это можно было
//! проверить тестом; дерево строится по каталогам `unified/child-*` + `identity.parent_session_id`.

use std::path::Path;

use serde::{Deserialize, Serialize};

use vs_model::SessionId;

use crate::StoreError;

/// Имя файла метаданных корневой сессии.
pub(crate) const META_FILE: &str = "meta.json";

/// Имя файла закрытых детей.
pub(crate) const SUBAGENTS_CLOSED_FILE: &str = "subagents-closed.jsonl";

/// Подмножество `meta.json`, нужное доске. Неизвестные ключи игнорируются,
/// отсутствующие — `Default`: файл большой (40+ ключей) и меняется между версиями.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MetaFile {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub title_source: Option<String>,
    #[serde(default)]
    pub start_time: Option<String>,
    #[serde(default)]
    pub end_time: Option<String>,
    #[serde(default)]
    pub pinned_at: Option<String>,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub origin_directory: Option<String>,
    /// В реальных данных всегда `[]` → не источник детей (факт §1).
    #[serde(default)]
    pub child_sessions: Vec<SessionId>,
    #[serde(default)]
    pub awaiting_answer_from: Option<String>,
    #[serde(default)]
    pub spawned_by_session_id: Option<String>,
}

/// Строка `subagents-closed.jsonl` — закрытый (tombstone) ребёнок (факт §1).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SubagentClosed {
    #[serde(default)]
    pub admission_sequence: u64,
    #[serde(default)]
    pub agent_name: Option<String>,
    #[serde(default)]
    pub agent_type: Option<String>,
    #[serde(default)]
    pub child_session_id: SessionId,
    #[serde(default)]
    pub depth: u8,
    #[serde(default)]
    pub instructions: Option<String>,
    #[serde(default)]
    pub state: Option<ClosedState>,
}

/// `state: {"type": "tombstone"}` закрытого ребёнка.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClosedState {
    #[serde(default, rename = "type")]
    pub kind: String,
}

/// Разбирает JSONL закрытых детей. Пустые строки пропускаются, битая строка — `StoreError::Json`.
pub(crate) fn parse_closed_jsonl(
    path: &Path,
    bytes: &[u8],
) -> Result<Vec<SubagentClosed>, StoreError> {
    let mut out = Vec::new();
    for line in bytes.split(|b| *b == b'\n') {
        if line.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        let parsed: SubagentClosed =
            serde_json::from_slice(line).map_err(|e| StoreError::json(path, e))?;
        out.push(parsed);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{fixture, fixture_bytes, install_fixture, make_home};

    #[test]
    fn meta_root_is_parsed() {
        let tmp = make_home("meta-root");
        install_fixture(
            tmp.path(),
            "ad589cf8-5f42-e4a0-93d6-dea38083092a",
            "meta.root.json",
        );
        let store = crate::VibeStore::open(tmp.path()).expect("open");
        let meta = store
            .read_meta(&"ad589cf8-5f42-e4a0-93d6-dea38083092a".to_string())
            .expect("read")
            .expect("present");
        assert_eq!(meta.session_id, "ad589cf8-5f42-e4a0-93d6-dea38083092a");
        assert!(meta.parent_session_id.is_none());
        assert_eq!(meta.title.as_deref(), Some("Sample monorepo"));
        // факт §1: child_sessions пуст даже при детях
        assert!(meta.child_sessions.is_empty());
        assert!(meta.pinned_at.is_none());
        assert!(meta.archived_at.is_none());
        assert_eq!(meta.origin_directory.as_deref(), Some("/home/u"));
    }

    #[test]
    fn meta_missing_is_none() {
        let tmp = make_home("meta-missing");
        let store = crate::VibeStore::open(tmp.path()).expect("open");
        assert!(store
            .read_meta(&"child-00c654ff0e522ba616e328ba".to_string())
            .expect("read")
            .is_none());
        assert!(store
            .read_meta(&"../escape".to_string())
            .expect("read")
            .is_none());
    }

    #[test]
    fn meta_broken_is_typed_error() {
        let tmp = make_home("meta-broken");
        std::fs::create_dir_all(tmp.path().join("logs/session/unified/s1")).expect("dir");
        crate::testutil::write_file(
            &tmp.path().join("logs/session/unified/s1/meta.json"),
            "{\"session_id\":",
        );
        let store = crate::VibeStore::open(tmp.path()).expect("open");
        let err = store.read_meta(&"s1".to_string()).expect_err("must fail");
        assert!(matches!(err, StoreError::Json { .. }), "{err:?}");
    }

    #[test]
    fn subagents_closed_jsonl_is_parsed() {
        let tmp = make_home("closed");
        install_fixture(
            tmp.path(),
            "ad589cf8-5f42-e4a0-93d6-dea38083092a",
            "subagents-closed.jsonl",
        );
        let store = crate::VibeStore::open(tmp.path()).expect("open");
        let closed = store
            .read_subagents_closed(&"ad589cf8-5f42-e4a0-93d6-dea38083092a".to_string())
            .expect("read");
        assert_eq!(closed.len(), 16, "строк в фикстуре");
        let first = &closed[0];
        assert_eq!(first.admission_sequence, 0);
        assert_eq!(first.agent_name.as_deref(), Some("test-generic"));
        assert!(first.agent_type.is_none());
        assert_eq!(first.depth, 1);
        assert!(!first.child_session_id.is_empty());
        assert_eq!(
            first.state.as_ref().map(|s| s.kind.as_str()),
            Some("tombstone")
        );
        assert!(closed[1].agent_type.is_some());
    }

    #[test]
    fn subagents_closed_skips_blank_lines() {
        let path = Path::new("<memory>");
        let bytes = b"{\"child_session_id\":\"a\"}\n\n  \n{\"child_session_id\":\"b\"}\n";
        let parsed = parse_closed_jsonl(path, bytes).expect("parsed");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1].child_session_id, "b");
    }

    #[test]
    fn subagents_closed_missing_file_is_empty() {
        let tmp = make_home("closed-missing");
        let store = crate::VibeStore::open(tmp.path()).expect("open");
        assert!(store
            .read_subagents_closed(&"nope".to_string())
            .expect("read")
            .is_empty());
    }

    #[test]
    fn subagents_closed_broken_line_is_typed_error() {
        let tmp = make_home("closed-broken");
        std::fs::create_dir_all(tmp.path().join("logs/session/unified/s1")).expect("dir");
        crate::testutil::write_file(
            &tmp.path()
                .join("logs/session/unified/s1/subagents-closed.jsonl"),
            "{\"child_session_id\":\"ok\"}\n{oops\n",
        );
        let store = crate::VibeStore::open(tmp.path()).expect("open");
        let err = store
            .read_subagents_closed(&"s1".to_string())
            .expect_err("must fail");
        assert!(matches!(err, StoreError::Json { .. }), "{err:?}");
    }

    #[test]
    fn fixture_meta_with_ghost_children_parses() {
        // child_sessions заполнен руками: проверяем разбор поля, которое доска не использует.
        let path = fixture("meta.with-ghost-children.json");
        let bytes = fixture_bytes("meta.with-ghost-children.json");
        let meta: MetaFile = serde_json::from_slice(&bytes).expect("parsed");
        assert_eq!(meta.child_sessions.len(), 2, "{}", path.display());
    }
}
