//! Ошибки запуска APP (§10.11: типизированные, без `anyhow`).
//!
//! До фронта доходит только [`vs_model::Problem`] (граница UI); [`AppError`] —
//! для `main`: печатается один раз и завершает процесс с кодом 1.

use crate::config::ConfigError;
use vs_model::Problem;

/// Ошибка запуска приложения.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// Конфигурация окружения не собралась.
    #[error("конфигурация: {0}")]
    Config(#[from] ConfigError),
    /// Tauri: окно, события, запуск цикла.
    #[error("tauri: {0}")]
    Tauri(#[from] tauri::Error),
    /// Проблема с границы UI (уже упакованная в `Problem`).
    #[error("{0}")]
    Problem(#[from] Problem),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_error_is_displayed_with_context() {
        let err = AppError::from(ConfigError::HomeMissing);
        assert!(err.to_string().contains("конфигурация"));
        let as_error: &dyn std::error::Error = &err;
        assert!(as_error.source().is_some(), "источник должен сохраняться");
    }
}
