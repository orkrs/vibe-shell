//! Идентификаторы: сессия, проект, вкладка, панель (контракт §4.1).
//!
//! `TabId` и `PaneId` — ключи *панелей* в смысле И1 (одна сессия может иметь
//! несколько панелей, но один PTY), а не идентификаторы процессов.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Идентификатор сессии в формате `~/.vibe/logs/session/unified/<id>`:
/// `"<uuid>"` у корней, `"child-<hex>"` у субагентов (факт §1).
pub type SessionId = String;

/// Нормализованный абсолютный `cwd` проекта, без хвостового `/`.
///
/// В JSON сериализуется как обычная строка (`#[serde(transparent)]`-эквивалент
/// для newtype-структуры), чтобы фронт видел `project_id: string`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub struct ProjectId(pub String);

impl ProjectId {
    /// Нормализует `cwd`: срезает хвостовые `/`, корень `/` сохраняет как `/`.
    ///
    /// Симлинки и `..` **не** разрешаются: разрешение путей — это I/O, которого
    /// в `vs-model` нет. Пустая строка остаётся пустой (валидирует вызывающий).
    pub fn from_cwd(cwd: &str) -> Self {
        let trimmed = cwd.trim_end_matches('/');
        if trimmed.is_empty() {
            if cwd.is_empty() {
                ProjectId(String::new())
            } else {
                ProjectId("/".to_string())
            }
        } else {
            ProjectId(trimmed.to_string())
        }
    }

    /// Нормализованный путь как `&str`.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Идентификатор вкладки. `Display` => `"t7"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TabId(pub u32);

impl fmt::Display for TabId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "t{}", self.0)
    }
}

/// Ключ панели: вкладка + номер листа. `Display`/`FromStr` => `"t7:0"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PaneId {
    /// Вкладка, которой принадлежит панель.
    pub tab: TabId,
    /// Номер листа внутри вкладки.
    pub leaf: u16,
}

impl fmt::Display for PaneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.tab, self.leaf)
    }
}

impl FromStr for PaneId {
    type Err = PaneIdParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (tab_part, leaf_part) = s
            .split_once(':')
            .ok_or_else(|| PaneIdParseError::Invalid(s.to_string()))?;
        let tab_digits = tab_part
            .strip_prefix('t')
            .ok_or_else(|| PaneIdParseError::Invalid(s.to_string()))?;
        let tab = tab_digits
            .parse::<u32>()
            .map_err(|_| PaneIdParseError::Invalid(s.to_string()))?;
        let leaf = leaf_part
            .parse::<u16>()
            .map_err(|_| PaneIdParseError::Invalid(s.to_string()))?;
        Ok(PaneId {
            tab: TabId(tab),
            leaf,
        })
    }
}

/// Ошибка разбора `PaneId` из строки.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PaneIdParseError {
    /// Строка не вида `"t<tab>:<leaf>"`.
    #[error("invalid pane id {0:?}: expected \"t<tab>:<leaf>\", e.g. \"t7:0\"")]
    Invalid(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_id_display_from_str_roundtrip() {
        for raw in ["t0:0", "t7:3", "t4294967295:65535"] {
            let pane: PaneId = raw.parse().expect("valid pane id");
            assert_eq!(pane.to_string(), raw);
        }
        let pane = PaneId {
            tab: TabId(7),
            leaf: 0,
        };
        assert_eq!(pane.to_string(), "t7:0");
        assert_eq!("t7:0".parse::<PaneId>().unwrap(), pane);
    }

    #[test]
    fn pane_id_rejects_garbage() {
        for raw in [
            "", "t7", "7:0", "t:0", "t7:", "tx:0", "t7:x", "t-1:0", "t7:70000",
        ] {
            let err = raw.parse::<PaneId>().expect_err("garbage must not parse");
            assert_eq!(err, PaneIdParseError::Invalid(raw.to_string()));
            let text = err.to_string();
            assert!(text.contains("t<tab>:<leaf>"), "unhelpful message: {text}");
        }
    }

    #[test]
    fn tab_id_display() {
        assert_eq!(TabId(0).to_string(), "t0");
        assert_eq!(TabId(12).to_string(), "t12");
    }

    #[test]
    fn project_id_normalizes_cwd() {
        assert_eq!(
            ProjectId::from_cwd("/home/u/proj1").as_str(),
            "/home/u/proj1"
        );
        assert_eq!(
            ProjectId::from_cwd("/home/u/proj1/").as_str(),
            "/home/u/proj1"
        );
        assert_eq!(
            ProjectId::from_cwd("/home/u/proj1///").as_str(),
            "/home/u/proj1"
        );
        assert_eq!(ProjectId::from_cwd("/").as_str(), "/");
        assert_eq!(ProjectId::from_cwd("///").as_str(), "/");
        assert_eq!(ProjectId::from_cwd("").as_str(), "");
        // внутренние `//` и `..` не трогаем: разрешение путей — не наша работа
        assert_eq!(
            ProjectId::from_cwd("/home//u/../x/").as_str(),
            "/home//u/../x"
        );
    }

    #[test]
    fn ids_serde_shape() {
        let pane = PaneId {
            tab: TabId(7),
            leaf: 2,
        };
        assert_eq!(
            serde_json::to_string(&pane).unwrap(),
            r#"{"tab":7,"leaf":2}"#
        );
        assert_eq!(serde_json::to_string(&TabId(7)).unwrap(), "7");
        assert_eq!(
            serde_json::to_string(&ProjectId::from_cwd("/home/u/p/")).unwrap(),
            r#""/home/u/p""#
        );
        // SessionId — обычная строка
        let sid: SessionId = "child-1a2b3c4d".to_string();
        assert_eq!(serde_json::to_string(&sid).unwrap(), r#""child-1a2b3c4d""#);
    }
}
