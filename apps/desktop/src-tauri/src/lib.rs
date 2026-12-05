//! # vs-app — Tauri-крейт оболочки vibe-shell (роль APP, задача T23)
//!
//! Контракт: `docs/09-engineering-plan.md` §4.9 + §3.4. Задача крейта — быть
//! **тонкой оболочкой**: распаковать аргументы команды, позвать `vs-core`,
//! вернуть `Problem` как есть. Никакой логики здесь нет и быть не должно.
//!
//! ## Что где
//!
//! | Файл | Ответственность |
//! |---|---|
//! | [`config`] | пути из окружения (`VIBE_HOME` только чтение, §10.4) |
//! | [`commands`] | 21 `#[tauri::command]`: §4.9 + профили (§4) + рабочая область (§5e) |
//! | [`core_link`] | **единственное** место вызовов `AppCore` (§4.8) |
//! | [`stream`] | канал терминала: `InvokeResponseBody::Raw` для байт |
//! | [`events`] | мост `vs://board`, `vs://status`, `vs://health`, `vs://exit`, `vs://subagents` |
//! | [`dto`] | формы JSON границы APP → WEB |
//! | [`profiles`] | шаг 4 MVP §4: паки, превью, install с бэкапом, uninstall |
//! | [`ctx`] | `tauri::State<AppCtx>` |
//!
//! ## Границы (ADR-0003)
//!
//! Плагинов `shell`, `fs`, `process`, `http` нет; `shell:allow-execute` не
//! выдаётся. `vibe` запускается только демоном через PTY (`vs-pty`), поэтому
//! даже вредоносный JS в webview не может выполнить команду ОС.
//!
//! ## Запреты (§10)
//!
//! `todo!()`, `unimplemented!()`, `dbg!()` отсутствуют; ошибки типизированы;
//! записи в `~/.vibe` нет; сети нет.

#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]

pub mod commands;
pub mod config;
pub mod core_link;
pub mod ctx;
pub mod dto;
pub mod error;
pub mod events;
pub mod profiles;
pub mod stream;
pub mod workspace_files;

pub use config::{AppConfig, ConfigError};
pub use core_link::CoreLink;
pub use ctx::AppCtx;
pub use dto::{ExitDto, SnapshotDto};
pub use error::AppError;
pub use events::{
    EventName, ExitEvent, Outgoing, StatusEvent, SubagentsEvent, EVENT_BOARD, EVENT_EXIT,
    EVENT_HEALTH, EVENT_PROBLEM, EVENT_STATUS, EVENT_SUBAGENTS,
};
pub use stream::{StreamFrame, CONTROL_KIND_KEY, KIND_EXIT, KIND_PAUSED, KIND_PROBLEM};
use tauri::Manager as _;

/// Собирает и запускает окно Tauri.
///
/// Конфигурация читается из окружения **до** создания окна: если пути не
/// собираются, приложение не стартует молча в неверном состоянии, а печатает
/// причину и выходит с кодом 1 (см. `src/main.rs`).
pub fn run() -> Result<(), AppError> {
    let config = AppConfig::from_env()?;
    tauri::Builder::default()
        .manage(AppCtx::new(config))
        .setup(|app| {
            // `AppCore` стартует до окна: доска должна быть готова к первому
            // `core_snapshot`, а причины неудачи — в `Health::warnings` (R-4).
            let ctx = app.state::<AppCtx>();
            match tauri::async_runtime::block_on(ctx.core().start()) {
                Ok(()) => {
                    let snapshot = tauri::async_runtime::block_on(ctx.core().snapshot())?;
                    // Сначала здоровье, затем доска: статусбар не должен мигать «нет данных».
                    events::emit(
                        app.handle(),
                        events::EventName::Health,
                        snapshot.health.clone(),
                    )?;
                    events::emit(app.handle(), events::EventName::Board, snapshot)?;
                }
                Err(problem) => {
                    events::emit(
                        app.handle(),
                        events::EventName::Health,
                        events::boot_health(&problem.to_string()),
                    )?;
                }
            }
            // Мост событий демона → события фронта; данные терминала идут каналом.
            if ctx.core().is_connected() {
                events::spawn_bridge(app.handle().clone(), ctx.shared_core())?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::core_snapshot,
            commands::capabilities,
            commands::open_session,
            commands::close_pane,
            commands::pane_write,
            commands::pane_resize,
            commands::pane_ack,
            commands::pane_snapshot,
            commands::terminal_stream,
            commands::split_pane,
            commands::set_ratio,
            commands::tab_add,
            commands::tab_close,
            commands::set_pin,
            commands::set_alias,
            commands::subagent_interrupt,
            commands::profiles_pack,
            commands::profiles_preview,
            commands::profiles_install,
            commands::profiles_uninstall,
            commands::workspace_files,
        ])
        .run(tauri::generate_context!())
        .map_err(AppError::from)
}
