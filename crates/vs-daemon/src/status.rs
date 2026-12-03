//! Статус панели: reducer `vs-termstate` → `PaneStatus` с дедупом (T18).
//!
//! Демон не выводит статус сам: единственный источник — [`TerminalState::observed`], то есть
//! цепочка `OSC 7501 → OSC 0 → эвристика` из `vs-termstate` (факт §3, ADR-0004). Здесь только
//! два обязательных для §4.6 инварианта:
//!
//! 1. **Дедуп по `(status, source)`** (инвариант §4.6 (4)): один и тот же факт не должен
//!    порождать поток `PaneStatus` на каждую порцию байтов.
//! 2. **`Blocked` приходит только из живого PTY.** У демона нет других источников, поэтому
//!    файловый `blocked` (запрещён инвариантом §4.2 (1)) здесь невозможен по построению.

use vs_model::{ObservedStatus, SessionStatus, StatusSource};
use vs_termstate::TerminalState;

/// Дедуп статусов одной панели: помнит последнюю пару `(status, source)`.
///
/// Именно пара, а не только `status`: переход `Working` (7501) → `Working` (заголовок) — это
/// смена источника, и UI обязан увидеть новый факт (маркер «эвристика» появляется/исчезает).
#[derive(Clone, Debug, Default)]
pub struct StatusGate {
    last: Option<(SessionStatus, StatusSource)>,
}

impl StatusGate {
    /// Пустой гейт: первый статус всегда проходит.
    #[must_use]
    pub fn new() -> Self {
        Self { last: None }
    }

    /// Пропустить статус, если пара `(status, source)` отличается от предыдущей.
    pub fn accept(&mut self, observed: &ObservedStatus) -> bool {
        let key = (observed.status.clone(), observed.source);
        if self.last.as_ref() == Some(&key) {
            return false;
        }
        self.last = Some(key);
        true
    }

    /// Последняя пропущенная пара.
    #[must_use]
    pub fn last(&self) -> Option<&(SessionStatus, StatusSource)> {
        self.last.as_ref()
    }

    /// Забыть историю: следующее наблюдение пройдёт даже при том же факте
    /// (например, после `resize`, когда reducer пересобрал экран).
    pub fn reset(&mut self) {
        self.last = None;
    }
}

/// Статус панели, который уходит клиенту как `PaneStatus`.
///
/// Вызывается **после** `TerminalState::feed`: иначе событие описывало бы прошлую порцию байтов.
/// `None` — статуса нет совсем либо факт не изменился.
pub fn pane_status(state: &TerminalState, gate: &mut StatusGate) -> Option<ObservedStatus> {
    let observed = state.observed()?;
    if gate.accept(&observed) {
        Some(observed)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vs_model::BlockKind;

    /// Ровно те байты, что присылает vibe (факт §3): `ESC]7501;<поля> ESC\`.
    fn osc7501(fields: &str) -> Vec<u8> {
        format!("\x1b]7501;{fields}\x1b\\").into_bytes()
    }

    #[test]
    fn blocked_report_emits_exactly_one_status() {
        let mut state = TerminalState::new(24, 80);
        let mut gate = StatusGate::new();

        let signals = state.feed(&osc7501("state=blocked:kind=permission"));
        assert_eq!(signals.len(), 1, "7501 даёт сигнал: {signals:?}");
        let first = pane_status(&state, &mut gate).expect("первый статус проходит");
        assert_eq!(
            first.status,
            SessionStatus::Blocked {
                kind: BlockKind::Permission
            }
        );
        assert_eq!(first.source, StatusSource::Osc7501);
        assert!(first.is_blocked());
        assert!(!first.heuristic());

        // Повторный отчёт того же состояния не порождает второго события.
        let signals = state.feed(&osc7501("state=blocked:kind=permission"));
        assert!(
            signals.is_empty(),
            "reducer дедуплицирует повтор: {signals:?}"
        );
        assert!(
            pane_status(&state, &mut gate).is_none(),
            "ровно один PaneStatus"
        );

        // Даже если reducer всё же отдаст сигнал, гейт не пропустит ту же пару.
        let duplicate = state.observed().expect("статус есть");
        assert!(!gate.accept(&duplicate));
    }

    #[test]
    fn status_change_is_forwarded_again() {
        let mut state = TerminalState::new(24, 80);
        let mut gate = StatusGate::new();

        state.feed(&osc7501("state=working:app=vibe"));
        let working = pane_status(&state, &mut gate).expect("working");
        assert_eq!(working.status, SessionStatus::Running { active_turn: None });

        state.feed(&osc7501("state=idle:app=vibe"));
        let idle = pane_status(&state, &mut gate).expect("idle после working");
        assert_eq!(idle.status, SessionStatus::Idle);
        assert_eq!(idle.source, StatusSource::Osc7501);
    }

    #[test]
    fn title_status_has_window_title_source() {
        let mut state = TerminalState::new(24, 80);
        let mut gate = StatusGate::new();

        state.feed(b"\x1b]0;>> Vibe\x07");
        let observed = pane_status(&state, &mut gate).expect("заголовок даёт статус");
        assert_eq!(
            observed.status,
            SessionStatus::Running { active_turn: None }
        );
        assert_eq!(
            observed.source,
            StatusSource::WindowTitle,
            "без 7501 источник — заголовок (факт §3)"
        );
        assert!(observed.heuristic(), "заголовок помечается как эвристика");
    }

    #[test]
    fn reset_forwards_same_fact_again() {
        let mut state = TerminalState::new(24, 80);
        let mut gate = StatusGate::new();
        state.feed(&osc7501("state=idle:app=vibe"));
        assert!(pane_status(&state, &mut gate).is_some());
        assert!(pane_status(&state, &mut gate).is_none());
        gate.reset();
        assert!(
            pane_status(&state, &mut gate).is_some(),
            "после reset факт повторяется"
        );
        assert_eq!(
            gate.last().map(|(status, _)| status.clone()),
            Some(SessionStatus::Idle)
        );
    }

    #[test]
    fn no_report_no_status() {
        let mut state = TerminalState::new(24, 80);
        let mut gate = StatusGate::new();
        state.feed(b"just text\r\n");
        assert!(
            pane_status(&state, &mut gate).is_none(),
            "без 7501/заголовка/маркеров статуса нет — выдумывать нельзя"
        );
    }
}
