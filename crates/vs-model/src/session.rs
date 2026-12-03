//! Состояние сессии, её карточка и метаданные (контракт §4.1).
//!
//! Инвариант модели (факт §1, §5.1): [`SessionStatus::Blocked`] **не может**
//! прийти из файлов — только из живого PTY (OSC 7501), заголовка OSC 0 или
//! эвристики по экрану. `vs-store` обязан выдавать только `Idle|Running|Failed`.
//! Проверить это на уровне типа нельзя (форма одна), поэтому инвариант
//! продублирован в документации `SessionStatus::Blocked` и в [`StatusSource`].

use crate::ids::SessionId;
use serde::{Deserialize, Serialize};

/// Состояние сессии, как его видит оболочка.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionStatus {
    /// Данных нет.
    Unknown,
    /// Ждёт ввода.
    Idle,
    /// Идёт ход агента.
    Running {
        /// Идентификатор активного хода, если известен.
        active_turn: Option<String>,
    },
    /// Ждёт ответа человека. Только из живого PTY/заголовка/эвристики.
    Blocked {
        /// Что именно нужно от человека.
        kind: BlockKind,
    },
    /// Сессия завершилась ошибкой (из файла `{"type":"failed"}`).
    Failed {
        /// Текст ошибки из файла.
        message: String,
    },
    /// PTY-процесс панели завершился.
    Exited {
        /// Код выхода, если процесс вышел сам.
        code: Option<i32>,
        /// Сигнал, если процесс убит.
        signal: Option<i32>,
    },
}

/// Вид блокировки из OSC 7501 (`blocked:kind=permission|question`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlockKind {
    /// Запрос разрешения на действие.
    Permission,
    /// Вопрос агенту от человека.
    Question,
}

/// Откуда взят статус. UI показывает маркер «эвристика» при
/// [`ObservedStatus::heuristic`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatusSource {
    /// OSC 7501 — основной источник (факт §3).
    Osc7501,
    /// Заголовок OSC 0 (`Vibe` / `>> Vibe` / `? Vibe`).
    WindowTitle,
    /// Эвристика по тексту экрана.
    ScreenHeuristic,
    /// `listing-summary.json` (факт §1): только `idle|running|failed`.
    FileSummary,
    /// JSON-RPC `session/states/*`.
    Rpc,
    /// Завершение PTY-процесса панели.
    PaneExit,
}

/// Статус вместе с источником и временем наблюдения.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ObservedStatus {
    /// Наблюдаемый статус.
    pub status: SessionStatus,
    /// Источник наблюдения.
    pub source: StatusSource,
    /// Момент наблюдения (unix ms).
    pub at_ms: i64,
}

impl ObservedStatus {
    /// `true`, если статус получен догадкой (заголовок окна или экран).
    pub fn heuristic(&self) -> bool {
        matches!(
            self.source,
            StatusSource::WindowTitle | StatusSource::ScreenHeuristic
        )
    }

    /// `true`, если сессия ждёт ответа человека.
    pub fn is_blocked(&self) -> bool {
        matches!(self.status, SessionStatus::Blocked { .. })
    }
}

/// Расход токенов. В файлах Vibe часто `null` (факт §1).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tokens {
    /// Входные токены.
    pub input: u64,
    /// Выходные токены.
    pub output: u64,
    /// Всего токенов.
    pub total: u64,
    /// Закешированные входные токены, если Vibe их отдал.
    pub cached_input: Option<u64>,
}

/// Роль сессии в дереве (факт §1: `identity.kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum IdentityKind {
    /// Корневая сессия.
    Root,
    /// Субагент.
    Subagent,
}

/// Идентичность сессии из `entry.identity`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Identity {
    /// Корень или субагент.
    pub kind: IdentityKind,
    /// Идентификатор этой сессии.
    pub session_id: SessionId,
    /// Корень дерева (у корня совпадает с `session_id`).
    pub root_session_id: SessionId,
    /// Родитель (у корня `None`).
    pub parent_session_id: Option<SessionId>,
    /// Глубина в дереве; в данных Vibe только 0 и 1 (факт §1).
    pub depth: u8,
}

/// Поля `entry.metadata` из `listing-summary.json` (факт §1).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SessionMeta {
    /// Рабочий каталог сессии.
    pub cwd: String,
    /// Исходный каталог до переезда/worktree.
    pub origin_cwd: Option<String>,
    /// Активная модель (заполнена только у корней).
    pub active_model: Option<String>,
    /// Имя агента.
    pub agent_name: Option<String>,
    /// Политика одобрений (на практике `""`).
    pub approval_policy: Option<String>,
    /// Усилие рассуждений.
    pub reasoning_effort: Option<String>,
}

/// Карточка сессии для дерева и для снимка.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    /// Идентификатор сессии.
    pub id: SessionId,
    /// Проект (нормализованный `metadata.cwd`).
    pub project_id: crate::ids::ProjectId,
    /// Идентичность в дереве.
    pub identity: Identity,
    /// `title` из файла; `null` у 95 из 99 сессий (факт §1).
    pub title: Option<String>,
    /// `title || alias || первая строка preview || "сессия <8 hex>"`.
    pub display_name: String,
    /// Превью последнего сообщения (первая строка — в UI).
    pub preview: String,
    /// Наблюдаемый статус с источником.
    pub status: ObservedStatus,
    /// Токены, если Vibe их отдал.
    pub tokens: Option<Tokens>,
    /// Контекст, если Vibe его отдал.
    pub context: Option<Tokens>,
    /// Метаданные из файла.
    pub meta: SessionMeta,
    /// Локальный пин оболочки (не `meta.json::pinned_at`).
    pub pinned: bool,
    /// Локальный архив оболочки.
    pub archived: bool,
    /// Дети этой сессии (только у корней).
    pub subagent_ids: Vec<SessionId>,
    /// `createdAt` из файла (unix ms).
    pub created_at_ms: i64,
    /// `updatedAt` из файла (unix ms).
    pub updated_at_ms: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observed(status: SessionStatus, source: StatusSource) -> ObservedStatus {
        ObservedStatus {
            status,
            source,
            at_ms: 1_767_225_600_000,
        }
    }

    #[test]
    fn observed_status_heuristic_only_for_guesses() {
        assert!(observed(SessionStatus::Idle, StatusSource::WindowTitle).heuristic());
        assert!(observed(SessionStatus::Idle, StatusSource::ScreenHeuristic).heuristic());
        for source in [
            StatusSource::Osc7501,
            StatusSource::FileSummary,
            StatusSource::Rpc,
            StatusSource::PaneExit,
        ] {
            assert!(
                !observed(SessionStatus::Idle, source).heuristic(),
                "{source:?} is not a heuristic"
            );
        }
    }

    #[test]
    fn observed_status_is_blocked() {
        let blocked = observed(
            SessionStatus::Blocked {
                kind: BlockKind::Permission,
            },
            StatusSource::Osc7501,
        );
        assert!(blocked.is_blocked());
        assert!(!blocked.heuristic());

        for status in [
            SessionStatus::Unknown,
            SessionStatus::Idle,
            SessionStatus::Running { active_turn: None },
            SessionStatus::Failed {
                message: "boom".to_string(),
            },
            SessionStatus::Exited {
                code: Some(0),
                signal: None,
            },
        ] {
            assert!(!observed(status, StatusSource::PaneExit).is_blocked());
        }
    }

    #[test]
    fn session_status_serde_shape() {
        // Форма enum'ов зафиксирована golden-файлом T03; здесь — точечные проверки.
        assert_eq!(
            serde_json::to_string(&SessionStatus::Idle).unwrap(),
            r#""Idle""#
        );
        assert_eq!(
            serde_json::to_string(&SessionStatus::Running {
                active_turn: Some("turn-1".to_string())
            })
            .unwrap(),
            r#"{"Running":{"active_turn":"turn-1"}}"#
        );
        assert_eq!(
            serde_json::to_string(&SessionStatus::Exited {
                code: None,
                signal: Some(9)
            })
            .unwrap(),
            r#"{"Exited":{"code":null,"signal":9}}"#
        );
        assert_eq!(
            serde_json::to_string(&BlockKind::Question).unwrap(),
            r#""Question""#
        );
        assert_eq!(
            serde_json::to_string(&StatusSource::Osc7501).unwrap(),
            r#""Osc7501""#
        );
    }

    #[test]
    fn observed_status_roundtrip() {
        let value = observed(
            SessionStatus::Blocked {
                kind: BlockKind::Question,
            },
            StatusSource::Osc7501,
        );
        let json = serde_json::to_string(&value).unwrap();
        let back: ObservedStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(back.status, value.status);
        assert_eq!(back.source, value.source);
        assert_eq!(back.at_ms, value.at_ms);
        assert!(back.is_blocked());
    }
}
