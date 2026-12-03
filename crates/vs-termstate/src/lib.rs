//! `vs-termstate` — состояние панели: vt100-экран, OSC-сканер и reducer статуса.
//!
//! Контракт: `docs/09-engineering-plan.md` §4.3 (задачи T08–T10).
//! Источник истины по формату OSC — `docs/08-verified-facts.md` §3.
//!
//! # Инварианты крейта
//!
//! 1. **Байты наружу не эмитятся.** У крейта нет writer'а, поэтому ответ на
//!    `ESC]7501;?` невозможен по построению: запрос только считается
//!    ([`TerminalState::status_queries`]). Ответ переключил бы `use_protocol_presentation`
//!    и заголовок `>> Vibe` пропал бы (факт §3, ADR-0004).
//! 2. **Приоритет статуса:** `StatusSource::Osc7501` > `StatusSource::WindowTitle`
//!    (заголовок применяется, только если 7501 не приходил ≥ [`TITLE_GRACE_MS`]) >
//!    `StatusSource::ScreenHeuristic`. Звена `OSC 133` в цепочке нет — vibe его не эмитит.
//! 3. **Источник всегда выставлен:** `ObservedStatus::source` заполняется reducer'ом,
//!    UI по `ObservedStatus::heuristic()` рисует маркер «эвристика».
//! 4. **Битые данные не роняют пайплайн:** нечитаемый `msg`, неизвестное состояние или
//!    переполненный OSC просто не дают события.
//! 5. **Снапшот уважает бюджет** и честно сообщает `truncated`/`SnapshotGap`.
//!
//! Ничего не пишет на диск, не ходит в сеть и не знает про процессы.

mod osc;
mod reducer;
mod screen;

pub use osc::{parse_osc0_title, parse_osc7501, parse_osc7501_report, Osc7501Report, OscScanner};
pub use screen::{Snapshot, SnapshotGap, TerminalState};

use vs_model::{BlockKind, SessionStatus};

/// Сколько 7501 должен молчать, прежде чем статус берётся из заголовка OSC 0 (факт §3).
pub const TITLE_GRACE_MS: i64 = 5_000;

/// Состояние программы как оно пришло по проводу (`idle|working|done|error|blocked:kind=…`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramStatus {
    Idle,
    Working,
    Done,
    Error,
    /// Только `permission`/`question` — других видов в факте §3 нет.
    Blocked(BlockKind),
}

impl ProgramStatus {
    /// Отображение в модель сессии. `done` — это `Idle`: ход завершён, сессия не работает
    /// (в `SessionStatus` отдельного `done` нет, а придумывать его нельзя). Сырой факт
    /// остаётся доступен в [`TermSignal::ProgramStatus`].
    #[must_use]
    pub fn session_status(self) -> SessionStatus {
        match self {
            Self::Idle | Self::Done => SessionStatus::Idle,
            Self::Working => SessionStatus::Running { active_turn: None },
            Self::Error => SessionStatus::Failed {
                message: "state=error".to_owned(),
            },
            Self::Blocked(kind) => SessionStatus::Blocked { kind },
        }
    }
}

/// Сигналы, которые [`TerminalState::feed`] отдаёт демону.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermSignal {
    /// Отчёт 7501 с новым (не повторным) состоянием.
    ProgramStatus(ProgramStatus),
    /// Новый заголовок окна (OSC 0).
    Title(String),
    /// `BEL` вне OSC.
    Bell,
}

/// Текущее время в миллисекундах эпохи. Часы инъектируются только внутри крейта:
/// публичный API §4.3 их не содержит, а правила приоритета проверяются на явном времени.
pub(crate) fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(now) => i64::try_from(now.as_millis()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}
