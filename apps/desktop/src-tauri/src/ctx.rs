//! Состояние приложения, которым владеет Tauri (`State<'_, AppCtx>`).
//!
//! Здесь нет логики: только шов на `vs-core` и конфигурация. `CoreLink`
//! лежит в `Arc`, потому что его делят команды и фоновый мост событий.

use std::sync::Arc;

use crate::config::AppConfig;
use crate::core_link::CoreLink;

/// Контекст команд: `AppCore` (через [`CoreLink`]) + конфигурация.
#[derive(Debug)]
pub struct AppCtx {
    core: Arc<CoreLink>,
}

impl AppCtx {
    /// Создаёт контекст из конфигурации окружения.
    #[must_use]
    pub fn new(config: AppConfig) -> Self {
        Self {
            core: Arc::new(CoreLink::new(config)),
        }
    }

    /// Шов на `AppCore`.
    #[must_use]
    pub fn core(&self) -> &CoreLink {
        &self.core
    }

    /// Та же ссылка для фоновых задач (`Arc`, не заимствование).
    #[must_use]
    pub fn shared_core(&self) -> Arc<CoreLink> {
        Arc::clone(&self.core)
    }

    /// Конфигурация, с которой стартует приложение.
    #[must_use]
    pub fn config(&self) -> &AppConfig {
        self.core.config()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn ctx_wires_config_into_core_link() {
        let config = AppConfig::from_lookup(|_| None, Path::new("/home/u")).expect("config");
        let ctx = AppCtx::new(config.clone());
        assert_eq!(ctx.config(), &config);
        assert_eq!(ctx.core().config(), &config);
        assert!(!ctx.core().is_connected());
        assert!(Arc::ptr_eq(&ctx.shared_core(), &ctx.shared_core()));
    }

    #[test]
    fn ctx_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync + 'static>() {}
        assert_send_sync::<AppCtx>();
    }
}
