//! Вкладки: вид вкладки и её карточка (контракт §4.1).
//!
//! [`TabKind::is_implemented_v01`] — единственный источник правды для UI о том,
//! что вкладка реальна в v0.1. «История» и «Пакеты» объявлены в модели, но
//! рисуются заглушкой «не в v0.1» (план §2.2).

use crate::ids::{SessionId, TabId};
use serde::{Deserialize, Serialize};

/// Вид вкладки.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabKind {
    /// Живой терминал сессии (`vibe --resume <id>`).
    Terminal,
    /// Вложения-субагенты сессии.
    Subagents,
    /// Экран одобрений (в v0.1 только бейдж и переход в терминал).
    Approvals,
    /// История сессии (не в v0.1).
    History,
    /// Менеджер пакетов (не в v0.1).
    Packages,
}

impl TabKind {
    /// Реализована ли вкладка в v0.1. `true` только для `Terminal|Subagents`.
    pub fn is_implemented_v01(self) -> bool {
        matches!(self, TabKind::Terminal | TabKind::Subagents)
    }

    /// Заголовок по умолчанию для таб-стрипа.
    pub fn default_title(self) -> &'static str {
        match self {
            TabKind::Terminal => "Терминал",
            TabKind::Subagents => "Вложения",
            TabKind::Approvals => "Одобрения",
            TabKind::History => "История",
            TabKind::Packages => "Пакеты",
        }
    }
}

/// Вкладка сессии.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tab {
    /// Идентификатор вкладки.
    pub id: TabId,
    /// Сессия, к которой привязана вкладка (вкладки разных сессий сосуществуют).
    pub session_id: SessionId,
    /// Вид вкладки.
    pub kind: TabKind,
    /// Отображаемый заголовок.
    pub title: String,
    /// Можно ли закрыть (вкладка-терминал единственной сессии — можно, но UI
    /// показывает подтверждение; флаг носит информационный характер).
    pub closeable: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_implemented_v01_only_terminal_and_subagents() {
        assert!(TabKind::Terminal.is_implemented_v01());
        assert!(TabKind::Subagents.is_implemented_v01());
        assert!(!TabKind::Approvals.is_implemented_v01());
        assert!(!TabKind::History.is_implemented_v01());
        assert!(!TabKind::Packages.is_implemented_v01());
    }

    #[test]
    fn default_titles_are_non_empty_and_unique() {
        let kinds = [
            TabKind::Terminal,
            TabKind::Subagents,
            TabKind::Approvals,
            TabKind::History,
            TabKind::Packages,
        ];
        let mut titles: Vec<&str> = kinds.iter().map(|k| k.default_title()).collect();
        for title in &titles {
            assert!(!title.is_empty());
        }
        titles.sort_unstable();
        titles.dedup();
        assert_eq!(titles.len(), kinds.len(), "titles must be unique");
    }

    #[test]
    fn tab_kind_serde_shape() {
        assert_eq!(
            serde_json::to_string(&TabKind::Terminal).unwrap(),
            r#""Terminal""#
        );
        assert_eq!(
            serde_json::to_string(&TabKind::Packages).unwrap(),
            r#""Packages""#
        );
    }

    #[test]
    fn tab_serde_roundtrip() {
        let tab = Tab {
            id: TabId(3),
            session_id: "child-1a2b3c4d".to_string(),
            kind: TabKind::Subagents,
            title: TabKind::Subagents.default_title().to_string(),
            closeable: true,
        };
        let json = serde_json::to_string(&tab).unwrap();
        assert!(json.contains(r#""id":3"#), "{json}");
        let back: Tab = serde_json::from_str(&json).unwrap();
        assert_eq!(back.id, tab.id);
        assert_eq!(back.kind, TabKind::Subagents);
        assert_eq!(back.title, "Вложения");
        assert!(back.closeable);
    }
}
