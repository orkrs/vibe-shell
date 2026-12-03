//! T10: reducer статуса через публичный API — источник всегда выставлен, приоритеты соблюдены.
//!
//! Правила с временными порогами (7501 молчит ≥5 с) проверяются в юнит-тестах
//! `reducer::tests` на явном времени: `sleep` в тестах запрещён (§8.4).

use vs_model::{BlockKind, SessionStatus, StatusSource};
use vs_termstate::{ProgramStatus, TerminalState};

#[test]
fn blocked_from_osc7501_is_not_a_heuristic() {
    let mut state = TerminalState::new(24, 80);
    state.feed(b"\x1b]7501;state=blocked:kind=permission:app=vibe\x1b\\");
    let observed = state.observed().expect("статус");
    assert_eq!(
        observed.status,
        SessionStatus::Blocked {
            kind: BlockKind::Permission
        }
    );
    assert_eq!(observed.source, StatusSource::Osc7501);
    assert!(observed.is_blocked());
    assert!(!observed.heuristic(), "7501 — факт с провода, не эвристика");

    // Ответ получен — программа вернулась в idle, бейдж снимается следующим отчётом.
    state.feed(b"\x1b]7501;state=idle:app=vibe\x1b\\");
    assert!(!state.observed().unwrap().is_blocked());
}

#[test]
fn question_block_keeps_its_kind() {
    let mut state = TerminalState::new(24, 80);
    state.feed(b"\x1b]7501;state=blocked:kind=question:app=vibe\x1b\\");
    assert_eq!(
        state.observed().unwrap().status,
        SessionStatus::Blocked {
            kind: BlockKind::Question
        }
    );
}

#[test]
fn done_maps_to_idle_and_error_to_failed() {
    let mut state = TerminalState::new(24, 80);
    state.feed(b"\x1b]7501;state=done:app=vibe\x1b\\");
    assert_eq!(state.observed().unwrap().status, SessionStatus::Idle);
    state.feed(b"\x1b]7501;state=error:app=vibe\x1b\\");
    match state.observed().unwrap().status {
        SessionStatus::Failed { message } => assert!(!message.is_empty()),
        other => panic!("ожидался Failed, получено {other:?}"),
    }
}

#[test]
fn screen_heuristic_marks_its_source_when_7501_is_silent() {
    let mut state = TerminalState::new(24, 80);
    // Ни 7501, ни заголовка — единственный доступный источник это экран (PLAN-B для SP-4).
    state.feed("Choose an action\r\n↑↓ navigate\r\nenter select\r\n".as_bytes());
    let observed = state.observed().expect("эвристика должна сработать");
    assert_eq!(observed.source, StatusSource::ScreenHeuristic);
    assert!(observed.heuristic());
    assert!(observed.is_blocked());
}

#[test]
fn osc7501_wins_over_screen_heuristic() {
    let mut state = TerminalState::new(24, 80);
    state.feed("↑↓ navigate\r\n".as_bytes());
    assert_eq!(
        state.observed().unwrap().source,
        StatusSource::ScreenHeuristic
    );
    state.feed(b"\x1b]7501;state=working:app=vibe\x1b\\");
    let observed = state.observed().unwrap();
    assert_eq!(observed.source, StatusSource::Osc7501);
    assert_eq!(
        observed.status,
        SessionStatus::Running { active_turn: None }
    );
}

#[test]
fn title_alone_gives_window_title_source() {
    let mut state = TerminalState::new(24, 80);
    state.feed(b"\x1b]0;>> Vibe\x07");
    let observed = state.observed().expect("заголовок работает как фолбэк");
    assert_eq!(observed.source, StatusSource::WindowTitle);
    assert_eq!(
        observed.status,
        SessionStatus::Running { active_turn: None }
    );
    assert!(observed.heuristic());
    // `? Vibe` — блокировка, вид из заголовка неизвестен → permission + маркер «эвристика».
    state.feed(b"\x1b]0;? Vibe\x07");
    let observed = state.observed().unwrap();
    assert_eq!(
        observed.status,
        SessionStatus::Blocked {
            kind: BlockKind::Permission
        }
    );
    assert!(observed.heuristic());
}

#[test]
fn program_status_variants_map_to_model() {
    assert_eq!(ProgramStatus::Idle.session_status(), SessionStatus::Idle);
    assert_eq!(ProgramStatus::Done.session_status(), SessionStatus::Idle);
    assert_eq!(
        ProgramStatus::Working.session_status(),
        SessionStatus::Running { active_turn: None }
    );
    assert_eq!(
        ProgramStatus::Blocked(BlockKind::Question).session_status(),
        SessionStatus::Blocked {
            kind: BlockKind::Question
        }
    );
}
