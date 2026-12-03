//! `vs-ipc` — единственная точка формата кадров демон↔UI, кредитных окон и клиента демона
//! (docs/09-engineering-plan.md §4.5, задачи T13–T15).
//!
//! # Формат кадра (наш собственный, буквально по §4.5)
//!
//! ```text
//! offset  size  field
//! 0       1     magic    = 0x76 ('v')
//! 1       1     version  = PROTOCOL_VERSION (1)
//! 2       1     op       = Op (u8)
//! 3       1     flags    = 0x01 (FLAG_JSON) для JSON-полезной нагрузки, 0x00 для сырых байтов
//! 4       4     key      = u32 little-endian (ключ панели либо 0 у control-кадров)
//! 8       4     len      = u32 little-endian, длина payload в байтах
//! 12      len   payload  = JSON UTF-8 (control) либо сырые байты (Write / PaneData)
//! ```
//!
//! Совместимости с Orca **нет**: оттуда взята только идея «magic + opcode + key + длина»
//! (факт §4), числа свои. `key` панели = `(tab << 16) | leaf` (§4.5), см. [`key_for_pane`].
//! Control-кадры несут JSON UTF-8, `Write`/`PaneData` — сырые байты без переупаковки.
//!
//! # Состав
//!
//! * [`frame`] — [`Op`], [`Frame`], [`FrameOwned`], [`encode`], [`decode`], [`IpcError`] (T13).
//! * [`credit`] — [`CreditWindow`], [`SendDecision`]: 512 KiB старт, 2 MiB максимум, ACK каждые
//!   192 KiB (T14, docs/03 §4).
//! * [`wire`] — [`Request`]/[`Response`]/[`Event`] и их проводное представление; единственное
//!   место, где DAEMON/CORE собирают и разбирают кадры.
//! * [`client`] — [`DaemonClient`], [`DaemonLauncher`], [`PidRecord`], `Hello` с токеном,
//!   реконнект 3×500 мс (T15).
//!
//! # Замечания по решениям (контракт §4.5 неполон)
//!
//! * [`Response::Snapshot`] несёт `vs_termstate::Snapshot` (как в §4.5), поэтому в зависимостях
//!   крейта есть `vs-termstate`. Граф §3.4 этого ребра не перечисляет, но и §4.8 (`AppCore::
//!   pane_snapshot -> vs_termstate::Snapshot`) без него не собирается — граф неполон, а не запрет.
//! * `vs_termstate::Snapshot` не `Serialize`, а `vs_pty::ExitInfo` не `Serialize` по §4.3/§4.4,
//!   поэтому на проводе используются DTO модуля [`wire`] с явными конверсиями.
//! * `seq` у [`Event::PaneData`] присваивает получатель кадра (монотонно на панель): в заголовке
//!   §4.5 поля `seq` нет, а менять формат нельзя.

#![deny(missing_docs)]
#![deny(missing_debug_implementations)]

pub mod credit;
pub mod frame;
pub mod wire;

mod client;

pub use client::{
    DaemonClient, DaemonLauncher, PidRecord, HANDSHAKE_TIMEOUT, RECONNECT_ATTEMPTS,
    RECONNECT_DELAY, SHUTDOWN_TIMEOUT,
};
pub use credit::{CreditWindow, SendDecision, ACK_EVERY, WINDOW_MAX, WINDOW_START};
pub use frame::{
    decode, encode, key_for_pane, pane_from_key, Frame, FrameOwned, IpcError, Op, CHUNK, FLAG_JSON,
    HEADER_LEN, MAGIC, MAX_FRAME, PROTOCOL_VERSION,
};
pub use wire::{Event, PaneInfo, Request, Response};
