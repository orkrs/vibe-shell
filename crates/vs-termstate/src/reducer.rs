//! `StatusReducer`: приоритет источников, дедуп и правило «заголовок только если 7501 молчит».
//!
//! Приоритет строго по факту §3 и инварианту §4.3 (2):
//! `Osc7501` > `WindowTitle` (применяется, только если 7501 не приходил **≥5 с**) > `ScreenHeuristic`.
//! `OSC 133` в цепочке отсутствует — vibe его не эмитит.

use vs_model::{BlockKind, ObservedStatus, StatusSource};

use crate::osc::parse_osc0_title;
use crate::{ProgramStatus, TITLE_GRACE_MS};

/// Не чаще одного сканирования экрана на столько миллисекунд: `screen_text()` аллоцирует,
/// а поток панели может быть 2 МБ/с (R-8).
const SCAN_THROTTLE_MS: i64 = 250;

/// Набор символов спиннера, который рисует TUI при работе (факт §3, PLAN-B для SP-4).
const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Timed {
    status: ProgramStatus,
    at_ms: i64,
}

impl Timed {
    fn observed(self, source: StatusSource) -> ObservedStatus {
        ObservedStatus {
            status: self.status.session_status(),
            source,
            at_ms: self.at_ms,
        }
    }
}

/// Состояние reducer'а. Время всегда передаётся снаружи (`now_ms`), поэтому правила
/// проверяются детерминированно, без `sleep` (запрет §8.4).
#[derive(Clone, Debug)]
pub(crate) struct StatusReducer {
    /// Последний отчёт 7501: статус и время его **изменения** (дедуп).
    last_7501: Option<Timed>,
    /// Время последнего отчёта 7501, даже если статус не изменился (правило ≥5 с).
    last_7501_wall: Option<i64>,
    /// Статус, выведенный из заголовка OSC 0.
    last_title: Option<Timed>,
    /// Статус, выведенный из экрана.
    heuristic: Option<Timed>,
    title_text: Option<String>,
    last_scan_ms: Option<i64>,
}

impl StatusReducer {
    pub(crate) fn new() -> Self {
        Self {
            last_7501: None,
            last_7501_wall: None,
            last_title: None,
            heuristic: None,
            title_text: None,
            last_scan_ms: None,
        }
    }

    /// Отчёт 7501. Возвращает статус, если он изменился (дедуп повторных отчётов).
    pub(crate) fn on_status_report(
        &mut self,
        status: ProgramStatus,
        now_ms: i64,
    ) -> Option<ProgramStatus> {
        self.last_7501_wall = Some(now_ms);
        if self.last_7501.map(|t| t.status) == Some(status) {
            return None;
        }
        self.last_7501 = Some(Timed {
            status,
            at_ms: now_ms,
        });
        Some(status)
    }

    /// Заголовок OSC 0. Возвращает текст, если он изменился (дедуп `ESC]0;Vibe` ×3).
    pub(crate) fn on_title(&mut self, title: &str, now_ms: i64) -> Option<String> {
        let changed = self.title_text.as_deref() != Some(title);
        self.title_text = Some(title.to_owned());
        if let Some(status) = parse_osc0_title(title) {
            if self.last_title.map(|t| t.status) != Some(status) {
                self.last_title = Some(Timed {
                    status,
                    at_ms: now_ms,
                });
            }
        }
        if changed {
            Some(title.to_owned())
        } else {
            None
        }
    }

    /// Результат сканирования экрана: `None` — маркеров нет, прошлый вывод сбрасывается
    /// (иначе бейдж «ждёт ответа» залип бы после ответа пользователя).
    pub(crate) fn on_screen_status(&mut self, found: Option<ProgramStatus>, now_ms: i64) {
        match found {
            None => self.heuristic = None,
            Some(status) => {
                if self.heuristic.map(|h| h.status) != Some(status) {
                    self.heuristic = Some(Timed {
                        status,
                        at_ms: now_ms,
                    });
                }
            }
        }
    }

    /// Стоит ли сканировать экран сейчас: 7501 молчит ≥5 с и прошло ≥250 мс с прошлого раза.
    pub(crate) fn should_scan(&mut self, now_ms: i64) -> bool {
        let stale = match self.last_7501_wall {
            None => true,
            Some(at) => now_ms.saturating_sub(at) >= TITLE_GRACE_MS,
        };
        if !stale {
            return false;
        }
        if let Some(at) = self.last_scan_ms {
            if now_ms.saturating_sub(at) < SCAN_THROTTLE_MS {
                return false;
            }
        }
        self.last_scan_ms = Some(now_ms);
        true
    }

    /// Разрешённый статус по приоритету. Повторный вызов при неизменных фактах даёт
    /// идентичный `ObservedStatus` (включая `at_ms`) — это и есть дедуп.
    pub(crate) fn resolve(&self, now_ms: i64) -> Option<ObservedStatus> {
        if let Some(at) = self.last_7501_wall {
            if now_ms.saturating_sub(at) < TITLE_GRACE_MS {
                if let Some(timed) = self.last_7501 {
                    return Some(timed.observed(StatusSource::Osc7501));
                }
            }
        }
        if let Some(timed) = self.last_title {
            return Some(timed.observed(StatusSource::WindowTitle));
        }
        if let Some(timed) = self.last_7501 {
            // 7501 был, но заголовок не приходил: честнее отдать факт, чем ничего.
            return Some(timed.observed(StatusSource::Osc7501));
        }
        self.heuristic
            .map(|timed| timed.observed(StatusSource::ScreenHeuristic))
    }

    pub(crate) fn title(&self) -> Option<&str> {
        self.title_text.as_deref()
    }
}

/// Эвристика по экрану — последнее звено цепочки (PLAN-B для SP-4, факт §3).
///
/// Намеренно узкая: только те маркеры, которые названы в фактах, чтобы не давать
/// ложных `blocked`/`working` на простое (T40: «0 ложных working»).
pub(crate) fn heuristic_status(screen: &str) -> Option<ProgramStatus> {
    if screen.contains("↑↓ navigate") {
        return Some(ProgramStatus::Blocked(BlockKind::Permission));
    }
    if screen.contains("› 1.") {
        return Some(ProgramStatus::Blocked(BlockKind::Question));
    }
    if screen.chars().any(|c| SPINNER.contains(&c)) {
        return Some(ProgramStatus::Working);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use vs_model::{BlockKind, SessionStatus};

    fn reducer() -> StatusReducer {
        StatusReducer::new()
    }

    #[test]
    fn three_seconds_is_not_enough_for_title() {
        let mut r = reducer();
        r.on_status_report(ProgramStatus::Working, 1_000);
        r.on_title("Vibe", 2_000); // заголовок говорит idle, но 7501 свежий
        let observed = r.resolve(3_000).unwrap();
        assert_eq!(
            observed.status,
            SessionStatus::Running { active_turn: None }
        );
        assert_eq!(observed.source, StatusSource::Osc7501);
        assert!(!observed.heuristic());
    }

    #[test]
    fn title_takes_over_after_five_seconds_of_silence() {
        let mut r = reducer();
        r.on_status_report(ProgramStatus::Working, 1_000);
        r.on_title("Vibe", 1_100);
        // Ровно 5 с после последнего 7501 — заголовок уже применяется (правило «≥5 с»).
        let observed = r.resolve(6_000).unwrap();
        assert_eq!(observed.status, SessionStatus::Idle);
        assert_eq!(observed.source, StatusSource::WindowTitle);
        assert!(observed.heuristic());
        // 4 999 мс — ещё нет.
        assert_eq!(r.resolve(5_999).unwrap().source, StatusSource::Osc7501);
    }

    #[test]
    fn title_question_marks_blocked_permission() {
        let mut r = reducer();
        r.on_title("? Vibe", 10);
        let observed = r.resolve(20).unwrap();
        assert_eq!(
            observed.status,
            SessionStatus::Blocked {
                kind: BlockKind::Permission
            }
        );
        assert!(observed.is_blocked());
        assert_eq!(observed.source, StatusSource::WindowTitle);
    }

    #[test]
    fn duplicate_reports_are_deduped() {
        let mut r = reducer();
        assert_eq!(
            r.on_status_report(ProgramStatus::Working, 100),
            Some(ProgramStatus::Working)
        );
        assert_eq!(r.on_status_report(ProgramStatus::Working, 200), None);
        assert_eq!(r.on_status_report(ProgramStatus::Working, 300), None);
        let first = r.resolve(350).unwrap();
        // Время изменения, а не последнего отчёта: дубли не двигают `at_ms`.
        assert_eq!(first.at_ms, 100);
        assert_eq!(first.at_ms, r.resolve(400).unwrap().at_ms);
        // Но «свежесть» 7501 считается по последнему отчёту (300): на 5 200 он ещё свежий.
        assert_eq!(r.resolve(5_200).unwrap().source, StatusSource::Osc7501);
    }

    #[test]
    fn title_dedup_and_broken_title() {
        let mut r = reducer();
        assert_eq!(r.on_title("Vibe", 1), Some("Vibe".to_owned()));
        assert_eq!(r.on_title("Vibe", 2), None);
        assert_eq!(r.on_title("Vibe", 3), None);
        // Неизвестный заголовок не порождает статуса, но текст запоминается.
        assert_eq!(r.on_title("bash", 4), Some("bash".to_owned()));
        assert_eq!(r.title(), Some("bash"));
        // Прежний статус из заголовка сохраняется: "bash" его не сбрасывает.
        assert_eq!(r.resolve(10).unwrap().status, SessionStatus::Idle);
    }

    #[test]
    fn blocked_statuses_keep_kind() {
        let mut r = reducer();
        r.on_status_report(ProgramStatus::Blocked(BlockKind::Permission), 1);
        let observed = r.resolve(2).unwrap();
        assert_eq!(
            observed.status,
            SessionStatus::Blocked {
                kind: BlockKind::Permission
            }
        );
        assert!(!observed.heuristic(), "7501 — не эвристика");
        r.on_status_report(ProgramStatus::Blocked(BlockKind::Question), 3);
        assert_eq!(
            r.resolve(4).unwrap().status,
            SessionStatus::Blocked {
                kind: BlockKind::Question
            }
        );
        r.on_status_report(ProgramStatus::Idle, 5);
        assert!(!r.resolve(6).unwrap().is_blocked());
    }

    #[test]
    fn heuristic_priority_and_reset() {
        let mut r = reducer();
        r.on_screen_status(Some(ProgramStatus::Blocked(BlockKind::Permission)), 10);
        let observed = r.resolve(20).unwrap();
        assert_eq!(observed.source, StatusSource::ScreenHeuristic);
        assert!(observed.is_blocked());
        // 7501 появился — он важнее эвристики.
        r.on_status_report(ProgramStatus::Idle, 30);
        assert_eq!(r.resolve(40).unwrap().source, StatusSource::Osc7501);
        // Маркеры с экрана пропали — эвристика снимается.
        r.on_screen_status(None, 50);
        assert_eq!(r.resolve(9_000).unwrap().source, StatusSource::Osc7501);
        let mut only_heuristic = reducer();
        only_heuristic.on_screen_status(Some(ProgramStatus::Working), 10);
        assert_eq!(
            only_heuristic.resolve(20).unwrap().status,
            SessionStatus::Running { active_turn: None }
        );
        only_heuristic.on_screen_status(None, 30);
        assert!(only_heuristic.resolve(40).is_none());
    }

    #[test]
    fn scan_is_throttled_and_only_while_7501_is_silent() {
        let mut r = reducer();
        assert!(r.should_scan(0), "7501 не приходил — сканируем");
        assert!(!r.should_scan(100), "троттлинг 250 мс");
        assert!(r.should_scan(300));
        r.on_status_report(ProgramStatus::Working, 400);
        assert!(!r.should_scan(500), "7501 свежий — экран не нужен");
        assert!(!r.should_scan(5_300), "прошло 4.9 с");
        assert!(r.should_scan(5_400), "прошло ≥5 с — эвристика снова в деле");
    }

    #[test]
    fn heuristic_markers_from_facts() {
        assert_eq!(
            heuristic_status("Choose an action\n↑↓ navigate\nenter select"),
            Some(ProgramStatus::Blocked(BlockKind::Permission))
        );
        assert_eq!(
            heuristic_status("Which file?\n› 1. a.txt\n  2. b.txt"),
            Some(ProgramStatus::Blocked(BlockKind::Question))
        );
        assert_eq!(
            heuristic_status("⠹ Thinking…"),
            Some(ProgramStatus::Working)
        );
        // Простой не должен давать working (T40).
        assert_eq!(heuristic_status("Vibe v3.2.0\nType /help"), None);
        assert_eq!(heuristic_status(""), None);
    }
}
