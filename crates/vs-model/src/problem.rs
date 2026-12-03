//! Ошибка на границе UI: [`Problem`] + [`ProblemCode`] (контракт §4.1).
//!
//! Внутри крейтов свои `XxxError` (`thiserror`); до фронта долетает только
//! `Problem`, сериализуемый в JSON.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Машиночитаемый код проблемы. Строки в JSON — `"DaemonDown"`, `"RpcConflict"`…
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProblemCode {
    /// Демон `vsd` не запущен и не поднимается.
    DaemonDown,
    /// Нарушен протокол кадров с демоном.
    DaemonProtocol,
    /// Панели с таким ключом нет.
    PaneNotFound,
    /// Не удалось запустить PTY-процесс.
    SpawnFailed,
    /// Сессию держит чужой живой процесс (риск R-2).
    LeaseConflict,
    /// RPC недоступен (выключен или сервер не поднялся).
    RpcUnavailable,
    /// RPC ответил `conflict` (канал не привязан к сессии, факт §2).
    RpcConflict,
    /// Экспериментальный RPC-метод недоступен (SP-5).
    RpcExperimentalUnavailable,
    /// Каталог/файлы `~/.vibe` не читаются.
    StoreUnavailable,
    /// Запрошенного объекта нет.
    NotFound,
    /// Ошибка ввода-вывода.
    Io,
    /// Внутренняя ошибка оболочки.
    Internal,
    /// Исчерпано адресное пространство панелей (ключ кадра — 32 бита, §4.5).
    TooManyPanes,
}

impl ProblemCode {
    /// Стабильное строковое представление кода для `Display` и логов.
    fn as_str(self) -> &'static str {
        match self {
            ProblemCode::DaemonDown => "daemon_down",
            ProblemCode::DaemonProtocol => "daemon_protocol",
            ProblemCode::PaneNotFound => "pane_not_found",
            ProblemCode::SpawnFailed => "spawn_failed",
            ProblemCode::LeaseConflict => "lease_conflict",
            ProblemCode::RpcUnavailable => "rpc_unavailable",
            ProblemCode::RpcConflict => "rpc_conflict",
            ProblemCode::RpcExperimentalUnavailable => "rpc_experimental_unavailable",
            ProblemCode::StoreUnavailable => "store_unavailable",
            ProblemCode::NotFound => "not_found",
            ProblemCode::Io => "io",
            ProblemCode::Internal => "internal",
            ProblemCode::TooManyPanes => "too_many_panes",
        }
    }
}

/// Проблема, которую UI показывает человеку и по которой принимает решение
/// (кнопка «повторить» — только при `retryable`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Problem {
    /// Машиночитаемый код.
    pub code: ProblemCode,
    /// Текст для человека.
    pub message: String,
    /// Имеет ли смысл повторять операцию.
    pub retryable: bool,
    /// Подробности (например, сырой ответ RPC).
    pub detail: Option<String>,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for Problem {}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Problem {
        Problem {
            code: ProblemCode::LeaseConflict,
            message: "сессия занята pid 4242".to_string(),
            retryable: false,
            detail: Some("session=ad589cf8".to_string()),
        }
    }

    #[test]
    fn problem_display_and_error() {
        let problem = sample();
        assert_eq!(
            problem.to_string(),
            "lease_conflict: сессия занята pid 4242"
        );
        let as_error: &dyn std::error::Error = &problem;
        assert!(as_error.source().is_none());
    }

    #[test]
    fn problem_serde_roundtrip() {
        let problem = sample();
        let json = serde_json::to_string(&problem).unwrap();
        assert_eq!(
            json,
            r#"{"code":"LeaseConflict","message":"сессия занята pid 4242","retryable":false,"detail":"session=ad589cf8"}"#
        );
        let back: Problem = serde_json::from_str(&json).unwrap();
        assert_eq!(back.code, problem.code);
        assert_eq!(back.message, problem.message);
        assert_eq!(back.retryable, problem.retryable);
        assert_eq!(back.detail, problem.detail);
    }

    #[test]
    fn problem_code_display_is_stable() {
        let cases = [
            (ProblemCode::DaemonDown, "daemon_down"),
            (ProblemCode::DaemonProtocol, "daemon_protocol"),
            (ProblemCode::PaneNotFound, "pane_not_found"),
            (ProblemCode::SpawnFailed, "spawn_failed"),
            (ProblemCode::LeaseConflict, "lease_conflict"),
            (ProblemCode::RpcUnavailable, "rpc_unavailable"),
            (ProblemCode::RpcConflict, "rpc_conflict"),
            (
                ProblemCode::RpcExperimentalUnavailable,
                "rpc_experimental_unavailable",
            ),
            (ProblemCode::StoreUnavailable, "store_unavailable"),
            (ProblemCode::NotFound, "not_found"),
            (ProblemCode::Io, "io"),
            (ProblemCode::Internal, "internal"),
            (ProblemCode::TooManyPanes, "too_many_panes"),
        ];
        for (code, text) in cases {
            let problem = Problem {
                code,
                message: "m".to_string(),
                retryable: true,
                detail: None,
            };
            assert!(problem.to_string().starts_with(text), "{code:?}");
        }
    }
}
