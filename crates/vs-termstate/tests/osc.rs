//! T08: OSC 7501 / OSC 0 на фикстурах, включая разрез потока на 1-байтовые чанки.
//!
//! `vibe-frames.bin` и `osc7501.bytes` — реальный поток `vibe 3.2.0` из PTY,
//! `osc7501.synthetic.bytes` — синтетическая последовательность состояний (см. `fixtures/README.md`).

use std::path::PathBuf;

use vs_model::BlockKind;
use vs_termstate::{parse_osc7501_report, ProgramStatus, TermSignal, TerminalState};

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("fixture {path:?}: {error}"))
}

/// Кормит поток чанками по `chunk` байт, собирает все сигналы.
fn feed_chunks(bytes: &[u8], chunk: usize) -> (Vec<TermSignal>, TerminalState) {
    let mut state = TerminalState::new(24, 80);
    let mut signals = Vec::new();
    for piece in bytes.chunks(chunk.max(1)) {
        signals.extend(state.feed(piece));
    }
    (signals, state)
}

#[test]
fn real_stream_emits_idle_title_and_counts_query() {
    let bytes = fixture("osc7501.bytes");
    let (signals, state) = feed_chunks(&bytes, bytes.len());

    assert!(
        signals.contains(&TermSignal::ProgramStatus(ProgramStatus::Idle)),
        "реальный поток обязан содержать state=idle, получено: {signals:?}"
    );
    assert!(
        signals.contains(&TermSignal::Title("Vibe".to_owned())),
        "заголовок OSC 0 не найден: {signals:?}"
    );
    // vibe сам присылает `ESC]7501;?`; считаем факт и никогда не отвечаем (факт §3).
    assert_eq!(state.status_queries(), 1);
    // Ответа на запрос нет: наружу не ушло ни одного байта — writer'а у крейта нет.
    assert_eq!(state.observed().map(|o| o.at_ms > 0), Some(true));
    assert!(!state.snapshot(1 << 20).ansi.is_empty());
}

#[test]
fn one_byte_chunks_give_the_same_signals() {
    for name in [
        "osc7501.bytes",
        "vibe-frames.bin",
        "osc7501.synthetic.bytes",
    ] {
        let bytes = fixture(name);
        let (whole, whole_state) = feed_chunks(&bytes, bytes.len());
        let (split, split_state) = feed_chunks(&bytes, 1);
        assert_eq!(whole, split, "сигналы разошлись на разрезе 1 байт ({name})");
        assert_eq!(
            whole_state.screen_text(),
            split_state.screen_text(),
            "{name}"
        );
        assert_eq!(whole_state.title(), split_state.title(), "{name}");
        assert_eq!(
            whole_state.status_queries(),
            split_state.status_queries(),
            "{name}"
        );
    }
}

#[test]
fn synthetic_stream_walks_all_states() {
    let bytes = fixture("osc7501.synthetic.bytes");
    let (signals, state) = feed_chunks(&bytes, bytes.len());

    let statuses: Vec<ProgramStatus> = signals
        .iter()
        .filter_map(|signal| match signal {
            TermSignal::ProgramStatus(status) => Some(*status),
            _ => None,
        })
        .collect();
    assert_eq!(
        statuses,
        vec![
            ProgramStatus::Idle,
            ProgramStatus::Working, // дубль working: дедуп, в списке один раз
            ProgramStatus::Done,
            ProgramStatus::Blocked(BlockKind::Permission),
            ProgramStatus::Blocked(BlockKind::Question),
            ProgramStatus::Error,
            ProgramStatus::Idle,
        ]
    );

    let titles: Vec<&str> = signals
        .iter()
        .filter_map(|signal| match signal {
            TermSignal::Title(title) => Some(title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(titles, vec!["Vibe", ">> Vibe", "? Vibe"]);

    // Последний отчёт — idle; источник — 7501.
    let observed = state.observed().unwrap();
    assert_eq!(observed.source, vs_model::StatusSource::Osc7501);
    assert!(!observed.is_blocked());
}

#[test]
fn base64_message_survives_the_wire() {
    let bytes = fixture("osc7501.synthetic.bytes");
    let mut state = TerminalState::new(24, 80);
    state.feed(&bytes);
    let payload = b"state=working:app=vibe:msg=UnVubmluZyBzYW1wbGUgcHJvbXB0";
    let report = parse_osc7501_report(payload).expect("report");
    assert_eq!(report.status, ProgramStatus::Working);
    assert_eq!(report.app.as_deref(), Some("vibe"));
    assert_eq!(report.msg.as_deref(), Some("Running sample prompt"));
}

#[test]
fn osc133_is_not_in_the_chain() {
    // Факт §3: vibe не эмитит OSC 133 → сканер обязан игнорировать его, а не выдавать статус.
    let mut state = TerminalState::new(10, 40);
    let signals = state.feed(b"\x1b]133;A\x07\x1b]133;D;0\x07\x1b]133;B\x07");
    assert!(
        signals.is_empty(),
        "OSC 133 не должен давать сигналов: {signals:?}"
    );
    assert_eq!(state.status_queries(), 0);
}

#[test]
fn unrelated_osc_does_not_touch_status() {
    // Реальный поток начинается с OSC 11/4, XTVERSION, DA1 — все они не про статус.
    let mut state = TerminalState::new(10, 40);
    let signals = state.feed(b"\x1b]11;?\x07\x1b]4;0;?\x1b\\\x1b[>q\x1b[c");
    assert!(signals.is_empty());
    assert!(state.observed().is_none());
}

#[test]
fn broken_status_payload_does_not_break_the_pipeline() {
    let mut state = TerminalState::new(24, 80);
    // Мусор внутри base64 и неизвестное состояние: сигналов нет, падения тоже.
    let signals = state.feed(b"\x1b]7501;state=working:msg=%%%\x1b\\");
    assert_eq!(
        signals,
        vec![TermSignal::ProgramStatus(ProgramStatus::Working)]
    );
    let signals = state.feed(b"\x1b]7501;state=mystery\x1b\\");
    assert!(signals.is_empty());
    // Следующий корректный отчёт разбирается.
    let signals = state.feed(b"\x1b]7501;state=done:app=vibe\x1b\\");
    assert_eq!(
        signals,
        vec![TermSignal::ProgramStatus(ProgramStatus::Done)]
    );
}

#[test]
fn bell_outside_osc_is_a_signal() {
    let mut state = TerminalState::new(5, 10);
    assert_eq!(state.feed(b"\x07"), vec![TermSignal::Bell]);
    assert!(state
        .feed(b"\x1b]0;Vibe\x07")
        .iter()
        .all(|s| *s != TermSignal::Bell));
}

#[test]
fn oversized_osc_is_dropped_but_stream_stays_alive() {
    let mut state = TerminalState::new(10, 40);
    let mut huge = Vec::from(&b"\x1b]0;"[..]);
    huge.extend(std::iter::repeat_n(b'x', 9_000));
    huge.push(0x07);
    assert!(state.feed(&huge).is_empty());
    assert_eq!(state.dropped_osc(), 1);
    // Следующий настоящий отчёт разбирается: переполнение не ломает сканер.
    assert_eq!(
        state.feed(b"\x1b]7501;state=idle:app=vibe\x1b\\"),
        vec![TermSignal::ProgramStatus(ProgramStatus::Idle)]
    );
}
