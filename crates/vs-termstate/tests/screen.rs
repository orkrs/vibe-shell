//! T09: vt100-экран, `screen_text`, `snapshot(budget)` и восстановление из снапшота.
//!
//! Эталонный текст — реальный поток `vibe 3.2.0` (`fixtures/vibe-frames.bin`).

use std::path::PathBuf;

use vs_model::StatusSource;
use vs_termstate::{SnapshotGap, TerminalState};

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("fixture {path:?}: {error}"))
}

#[test]
fn real_vibe_stream_renders_reference_text() {
    let bytes = fixture("vibe-frames.bin");
    let mut state = TerminalState::new(24, 80);
    state.feed(&bytes);
    let text = state.screen_text();
    assert!(text.contains("Mistral Vibe"), "текст экрана: {text:?}");
    assert!(text.contains("v3.2.0"), "текст экрана: {text:?}");
    assert!(text.contains("/help"), "текст экрана: {text:?}");
    assert_eq!(state.title(), Some("Vibe"));
    let observed = state.observed().unwrap();
    assert_eq!(observed.source, StatusSource::Osc7501);
}

#[test]
fn chunking_does_not_change_the_screen() {
    let bytes = fixture("vibe-frames.bin");
    let mut whole = TerminalState::new(24, 80);
    whole.feed(&bytes);
    let mut split = TerminalState::new(24, 80);
    for byte in &bytes {
        split.feed(&[*byte]);
    }
    assert_eq!(whole.screen_text(), split.screen_text());
    assert_eq!(whole.snapshot(1 << 20).ansi, split.snapshot(1 << 20).ansi);
}

#[test]
fn snapshot_within_budget_replays_to_identical_screen() {
    let bytes = fixture("vibe-frames.bin");
    let mut state = TerminalState::new(24, 80);
    state.feed(&bytes);

    let snapshot = state.snapshot(2 * 1024 * 1024);
    assert!(!snapshot.truncated, "2 MiB хватает на 80×24");
    assert_eq!(snapshot.reason, None);
    assert_eq!((snapshot.rows, snapshot.cols), (24, 80));

    let mut replay = TerminalState::new(snapshot.rows, snapshot.cols);
    replay.feed(&snapshot.ansi);
    assert_eq!(replay.screen_text(), state.screen_text());
}

#[test]
fn snapshot_over_budget_is_truncated_and_still_parseable() {
    let bytes = fixture("vibe-frames.bin");
    let mut state = TerminalState::new(24, 80);
    state.feed(&bytes);

    // Граница бюджета честная: ровно размер полного снапшота — не усечён, на байт меньше — усечён.
    let full = state.snapshot(1 << 20);
    assert!(!full.truncated);
    let exact = state.snapshot(full.ansi.len());
    assert!(!exact.truncated);
    assert_eq!(exact.ansi, full.ansi);

    let narrow = state.snapshot(full.ansi.len() - 1);
    assert!(
        narrow.truncated,
        "бюджет на байт меньше обязан усечь снапшот"
    );
    assert_eq!(narrow.reason, Some(SnapshotGap::BudgetExceeded));
    assert!(narrow.ansi.len() < full.ansi.len());

    let mut replay = TerminalState::new(narrow.rows, narrow.cols);
    replay.feed(&narrow.ansi);
    assert!(
        !replay.screen_text().trim().is_empty(),
        "хвост экрана потерян"
    );
}

#[test]
fn snapshot_1024_truncates_a_full_screen() {
    // Критерий приёмки T09: `snapshot(1024)` → `truncated = true` (экран 80×24 со стилями).
    let mut state = TerminalState::new(24, 80);
    for row in 0..24u16 {
        state.feed(format!("\x1b[{};1H\x1b[3{}m", row + 1, row % 8).as_bytes());
        state.feed(format!("row{row:02} {}", "x".repeat(70)).as_bytes());
    }
    let full = state.snapshot(1 << 20);
    assert!(
        full.ansi.len() > 1_024,
        "полный снапшот: {} байт",
        full.ansi.len()
    );
    let snapshot = state.snapshot(1_024);
    assert!(snapshot.truncated);
    assert_eq!(snapshot.reason, Some(SnapshotGap::BudgetExceeded));
    assert!(snapshot.ansi.len() <= 1_024);
    let mut replay = TerminalState::new(snapshot.rows, snapshot.cols);
    replay.feed(&snapshot.ansi);
    assert!(
        replay.screen_text().contains("row23"),
        "нижние строки обязаны остаться"
    );
}

#[test]
fn resize_keeps_screen_and_updates_snapshot_size() {
    let mut state = TerminalState::new(24, 80);
    state.feed(b"\x1b[1;1Hstable\r\n");
    state.resize(40, 120);
    let snapshot = state.snapshot(1 << 20);
    assert_eq!((snapshot.rows, snapshot.cols), (40, 120));
    assert!(state.screen_text().contains("stable"));

    let mut replay = TerminalState::new(40, 120);
    replay.feed(&snapshot.ansi);
    assert!(replay.screen_text().contains("stable"));
}

#[test]
fn alternate_screen_survives_snapshot() {
    let mut state = TerminalState::new(10, 40);
    state.feed(b"\x1b[?1049h\x1b[1;1Halt screen");
    let snapshot = state.snapshot(1 << 20);
    assert!(snapshot.ansi.starts_with(b"\x1b[?1049h"));
    let mut replay = TerminalState::new(10, 40);
    replay.feed(&snapshot.ansi);
    assert!(replay.screen_text().contains("alt screen"));
}

#[test]
fn zero_sized_state_reports_no_parser() {
    let mut state = TerminalState::new(0, 0);
    state.feed(b"\x1b]7501;state=idle:app=vibe\x1b\\");
    assert_eq!(state.screen_text(), "");
    let snapshot = state.snapshot(4_096);
    assert_eq!(snapshot.reason, Some(SnapshotGap::NoParser));
    assert!(snapshot.ansi.is_empty());
    // Статус не зависит от парсера: OSC обрабатывается всегда.
    assert!(
        state.observed().is_some(),
        "статус обязан приходить даже без парсера"
    );
}
