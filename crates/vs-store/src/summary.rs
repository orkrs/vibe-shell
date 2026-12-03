//! Разбор `unified/<id>/listing-summary.json` — главного источника доски (факт §1).
//!
//! Форма файла (факт §1):
//! `{"summary_version": 1, "entry": {session_id, key, identity, metadata, session, import_provenance}}`.
//! Неизвестные поля игнорируются (Vibe добавляет их между версиями), отсутствующие
//! заполняются `Default`: одна новая ветка файла не должна ронять всю доску.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use vs_model::SessionId;

use crate::meta::SubagentClosed;
use crate::StoreError;

/// Имя файла сводки внутри каталога сессии.
pub(crate) const SUMMARY_FILE: &str = "listing-summary.json";

/// Единственная поддерживаемая версия формы файла (факт §1: `summary_version = 1`).
pub const SUPPORTED_SUMMARY_VERSION: u32 = 1;

/// Разобранный `listing-summary.json` одной сессии.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileEntry {
    pub summary_version: u32,
    pub entry: SummaryEntry,
    /// Каталог `unified/<id>/`; заполняется `VibeStore`, в файле его нет.
    #[serde(skip)]
    pub session_dir: Option<PathBuf>,
    /// Закрытые дети этого родителя из `subagents-closed.jsonl` (факт §1).
    /// Читаются тем же проходом, что и сводка, чтобы `build_board` остался чистым.
    #[serde(skip)]
    pub closed_subagents: Vec<SubagentClosed>,
}

impl FileEntry {
    /// id сессии: `entry.session_id`, иначе `identity.session_id`, иначе `session.id`.
    pub fn session_id(&self) -> &str {
        let candidates = [
            self.entry.session_id.as_str(),
            self.entry.identity.session_id.as_str(),
            self.entry.session.id.as_str(),
        ];
        candidates
            .into_iter()
            .find(|id| !id.is_empty())
            .unwrap_or_default()
    }

    /// Корневая ли это сессия. Источник истины — `identity.depth` (инвариант 3).
    pub fn is_root(&self) -> bool {
        self.entry.identity.depth == 0
    }
}

/// `entry` файла сводки.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SummaryEntry {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub identity: FileIdentity,
    #[serde(default)]
    pub metadata: FileMetadata,
    #[serde(default)]
    pub session: FileSession,
}

/// `entry.identity` (факт §1). `depth` — единственный источник правды о корне/ребёнке.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FileIdentity {
    #[serde(default)]
    pub kind: FileIdentityKind,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub root_session_id: String,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    #[serde(default)]
    pub depth: u8,
}

/// `identity.kind` из файла: `"root"` | `"subagent"`. Неизвестное значение tolerated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileIdentityKind {
    Root,
    #[default]
    Subagent,
    Unknown,
}

impl<'de> Deserialize<'de> for FileIdentityKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(match raw.to_ascii_lowercase().as_str() {
            "root" => Self::Root,
            "subagent" => Self::Subagent,
            _ => Self::Unknown,
        })
    }
}

/// `entry.metadata` (факт §1). `active_model`/`agent_name` заполнены только у корней.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FileMetadata {
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub origin_cwd: Option<String>,
    #[serde(default)]
    pub active_model: Option<String>,
    #[serde(default)]
    pub agent_name: Option<String>,
    #[serde(default)]
    pub approval_policy: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub root_session_id: Option<String>,
    #[serde(default)]
    pub parent_session_id: Option<String>,
}

/// `entry.session` (факт §1), ключи в файле — camelCase.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSession {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub root_session_id: String,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    /// `null` у 95 из 99 сессий (факт §1) → имя берётся из `preview`.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub title_source: Option<String>,
    #[serde(default)]
    pub preview: String,
    #[serde(default)]
    pub status: FileStatus,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    /// Часто `null` (факт §1).
    #[serde(default)]
    pub token_usage: Option<FileTokens>,
    #[serde(default)]
    pub context_usage: Option<FileTokens>,
}

/// `entry.session.status` — в файлах только `idle | running | failed` (факт §1).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FileStatus {
    #[default]
    Idle,
    Running {
        #[serde(default, rename = "activeTurnId")]
        active_turn_id: Option<String>,
    },
    Failed {
        #[serde(default)]
        message: String,
    },
    /// Значение, которого нет в факте §1; не роняет разбор и не превращается в `Blocked`.
    #[serde(other)]
    Unknown,
}

/// `tokenUsage` / `contextUsage` (факт §1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTokens {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
    #[serde(default)]
    pub cached_input_tokens: Option<u64>,
}

/// Разбирает байты сводки. Неподдерживаемая версия — `UnsupportedSummaryVersion`.
pub(crate) fn parse_file_entry(path: &Path, bytes: &[u8]) -> Result<FileEntry, StoreError> {
    let parsed: FileEntry = serde_json::from_slice(bytes).map_err(|e| StoreError::json(path, e))?;
    if parsed.summary_version != SUPPORTED_SUMMARY_VERSION {
        return Err(StoreError::UnsupportedSummaryVersion {
            found: parsed.summary_version,
        });
    }
    Ok(parsed)
}

impl FileEntry {
    /// id в виде `SessionId`.
    pub fn session_id_owned(&self) -> SessionId {
        self.session_id().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{fixture, fixture_bytes};

    fn parse(name: &str) -> Result<FileEntry, StoreError> {
        let path = fixture(name);
        parse_file_entry(&path, &fixture_bytes(name))
    }

    #[test]
    fn parses_root_summary() {
        let fe = parse("listing-summary.root.json").expect("parsed");
        assert_eq!(fe.summary_version, SUPPORTED_SUMMARY_VERSION);
        assert_eq!(fe.session_id(), "ad589cf8-5f42-e4a0-93d6-dea38083092a");
        assert!(fe.is_root());
        assert_eq!(fe.entry.identity.kind, FileIdentityKind::Root);
        assert_eq!(fe.entry.identity.depth, 0);
        assert!(fe.entry.identity.parent_session_id.is_none());
        // title заполнен только у части корней (факт §1)
        assert_eq!(fe.entry.session.title.as_deref(), Some("Sample monorepo"));
        assert_eq!(fe.entry.session.preview, "Привет");
        assert!(matches!(
            fe.entry.session.status,
            FileStatus::Running {
                active_turn_id: Some(_)
            }
        ));
        // токены и контекст есть
        let tokens = fe.entry.session.token_usage.expect("tokenUsage");
        assert!(tokens.input_tokens > 0);
        assert!(tokens.cached_input_tokens.unwrap_or(0) <= tokens.input_tokens);
        assert!(fe.entry.session.context_usage.is_some());
        assert_eq!(fe.entry.metadata.cwd, "/home/u");
        assert_eq!(
            fe.entry.metadata.active_model.as_deref(),
            Some("deepseek-v4-1-flash-1017")
        );
        assert_eq!(fe.entry.session.created_at, 1796158911157);
    }

    #[test]
    fn parses_child_summary_with_null_fields() {
        let fe = parse("listing-summary.child.json").expect("parsed");
        assert_eq!(fe.session_id(), "child-00c654ff0e522ba616e328ba");
        assert!(!fe.is_root());
        assert_eq!(fe.entry.identity.kind, FileIdentityKind::Subagent);
        assert_eq!(fe.entry.identity.depth, 1);
        assert_eq!(
            fe.entry.identity.parent_session_id.as_deref(),
            Some("ad589cf8-5f42-e4a0-93d6-dea38083092a")
        );
        // у детей title/active_model/agent_name — null (факт §1)
        assert!(fe.entry.session.title.is_none());
        assert!(fe.entry.metadata.active_model.is_none());
        assert!(fe.entry.metadata.agent_name.is_none());
        assert!(fe.entry.metadata.approval_policy.is_none());
        assert_eq!(fe.entry.session.status, FileStatus::Idle);
    }

    #[test]
    fn parses_failed_status() {
        let fe = parse("listing-summary.failed.json").expect("parsed");
        match fe.entry.session.status {
            FileStatus::Failed { ref message } => assert!(!message.is_empty()),
            ref other => panic!("expected failed, got {other:?}"),
        }
    }

    #[test]
    fn unsupported_version_is_typed_error() {
        let err = parse("listing-summary.v2.json").expect_err("must fail");
        match err {
            StoreError::UnsupportedSummaryVersion { found } => assert_eq!(found, 2),
            other => panic!("unexpected {other:?}"),
        }
        // сообщение не пустое и содержит версию
        assert!(err.to_string().contains('2'));
    }

    #[test]
    fn broken_json_is_typed_error() {
        let err = parse("listing-summary.broken.json").expect_err("must fail");
        assert!(matches!(err, StoreError::Json { .. }), "{err:?}");
        assert!(err.to_string().contains("listing-summary.broken.json"));
    }

    #[test]
    fn unknown_status_type_does_not_fail_the_parse() {
        let path = PathBuf::from("<memory>");
        let raw = br#"{"summary_version":1,"entry":{"session_id":"s1","identity":{"depth":0},
            "metadata":{"cwd":"/home/u"},"session":{"status":{"type":"blocked","kind":"permission"}}}}"#;
        let fe = parse_file_entry(&path, raw).expect("parsed");
        // blocked из файлов не выводится (инвариант 1) — только Unknown
        assert_eq!(fe.entry.session.status, FileStatus::Unknown);
    }

    #[test]
    fn unknown_identity_kind_does_not_fail_the_parse() {
        let path = PathBuf::from("<memory>");
        let raw = br#"{"summary_version":1,"entry":{"session_id":"s1",
            "identity":{"kind":"sidekick","depth":0}}}"#;
        let fe = parse_file_entry(&path, raw).expect("parsed");
        assert_eq!(fe.entry.identity.kind, FileIdentityKind::Unknown);
    }

    #[test]
    fn missing_optional_fields_fall_back_to_defaults() {
        let path = PathBuf::from("<memory>");
        let raw = br#"{"summary_version":1,"entry":{"session_id":"s1"}}"#;
        let fe = parse_file_entry(&path, raw).expect("parsed");
        assert_eq!(fe.session_id(), "s1");
        assert_eq!(fe.entry.identity.depth, 0);
        assert!(fe.is_root());
        assert!(fe.entry.session.token_usage.is_none());
        assert_eq!(fe.entry.session.status, FileStatus::Idle);
    }

    #[test]
    fn live_scan_reads_real_vibe_when_asked() {
        if std::env::var("VIBE_SHELL_LIVE").as_deref() != Ok("1") {
            eprintln!("SKIP: VIBE_SHELL_LIVE != 1");
            return;
        }
        let Some(home) = std::env::var_os("HOME") else {
            eprintln!("SKIP: no HOME");
            return;
        };
        let vibe_home = std::path::PathBuf::from(home).join(".vibe");
        let Ok(store) = crate::VibeStore::open(&vibe_home) else {
            eprintln!("SKIP: {} not found", vibe_home.display());
            return;
        };
        let board = store.scan().expect("scan real ~/.vibe");
        assert!(!board.entries.is_empty(), "в ~/.vibe есть сессии");
        assert!(board.scanned_at_ms > 0);
        let roots = board.entries.iter().filter(|e| e.is_root()).count();
        assert!(roots > 0, "есть хотя бы один корень");
        for entry in &board.entries {
            assert!(!entry.session_id().is_empty());
            assert!(entry.session_dir.is_some(), "каталог сессии заполнен");
        }
        eprintln!(
            "live: {} записей ({} корней), {} лизов, {} warnings",
            board.entries.len(),
            roots,
            board.leases.len(),
            board.warnings.len()
        );
    }

    #[test]
    fn safe_id_rejects_traversal() {
        assert!(crate::is_safe_session_id("child-00c654ff0e522ba616e328ba"));
        assert!(!crate::is_safe_session_id(""));
        assert!(!crate::is_safe_session_id(".."));
        assert!(!crate::is_safe_session_id("../x"));
        assert!(!crate::is_safe_session_id("a/b"));
    }
}
