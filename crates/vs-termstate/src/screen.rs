//! `TerminalState`: vt100-экран + OSC-сканер + reducer статуса, плюс снапшот с бюджетом.
//!
//! Единственный вход байтов — [`TerminalState::feed`]; байты наружу крейт не отдаёт
//! (в PTY пишет демон, §4.3 инвариант 1).

use std::num::NonZeroU16;

use vs_model::ObservedStatus;
use vt100::Parser;

use crate::osc::{OscEvent, OscScanner};
use crate::reducer::{heuristic_status, StatusReducer};
use crate::{now_ms, TermSignal};

/// Снапшот экрана для восстановления панели (T20, DoD-5).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    /// ANSI-поток, которым можно восстановить экран в пустом терминале того же размера.
    pub ansi: Vec<u8>,
    pub rows: u16,
    pub cols: u16,
    /// `true`, если отдан не весь экран.
    pub truncated: bool,
    /// Причина усечения; `None` при `truncated = false`.
    pub reason: Option<SnapshotGap>,
}

/// Почему снапшот неполный.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SnapshotGap {
    /// Экран не влез в бюджет: отданы последние строки.
    BudgetExceeded,
    /// Парсера нет (нулевой размер экрана) — отдавать нечего.
    NoParser,
}

/// Состояние одной панели на стороне бэкенда.
pub struct TerminalState {
    parser: Option<Parser>,
    rows: u16,
    cols: u16,
    scanner: OscScanner,
    reducer: StatusReducer,
    status_queries: u64,
}

impl TerminalState {
    /// `rows`/`cols` = 0 → парсера нет (`SnapshotGap::NoParser`), OSC при этом сканируется.
    #[must_use]
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            parser: make_parser(rows, cols),
            rows,
            cols,
            scanner: OscScanner::new(),
            reducer: StatusReducer::new(),
            status_queries: 0,
        }
    }

    /// Единственный вход байтов: OSC-разбор + vt100 + сигналы в порядке появления.
    ///
    /// Сигналы отражают **то, что пришло по проводу** (дедуп повторных отчётов и
    /// повторяющегося заголовка). Разрешённый по приоритету статус — [`Self::observed`].
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<TermSignal> {
        let events = self.scanner.push(bytes);
        if let Some(parser) = self.parser.as_mut() {
            parser.process(bytes);
        }
        let now = now_ms();
        let mut signals = Vec::new();
        for event in events {
            match event {
                OscEvent::Status(report) => {
                    if let Some(status) = self.reducer.on_status_report(report.status, now) {
                        signals.push(TermSignal::ProgramStatus(status));
                    }
                }
                OscEvent::StatusQuery => self.status_queries += 1,
                OscEvent::Title(title) => {
                    if let Some(title) = self.reducer.on_title(&title, now) {
                        signals.push(TermSignal::Title(title));
                    }
                }
                OscEvent::Bell => signals.push(TermSignal::Bell),
            }
        }
        // Эвристика включается, только если 7501 молчит (приоритет §4.3 (2)), и не чаще 250 мс.
        if self.reducer.should_scan(now) {
            let found = heuristic_status(&self.screen_text());
            self.reducer.on_screen_status(found, now);
        }
        signals
    }

    /// Смена размера. Нулевой размер убирает парсер, экран перестаёт разбираться.
    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.rows = rows;
        self.cols = cols;
        match (
            self.parser.as_mut(),
            NonZeroU16::new(rows),
            NonZeroU16::new(cols),
        ) {
            (Some(parser), Some(rows), Some(cols)) => parser.set_size(rows, cols),
            (None, Some(rows), Some(cols)) => self.parser = Some(Parser::new(rows, cols, 0)),
            _ => self.parser = None,
        }
    }

    /// Видимый текст экрана (без стилей). Пустая строка, если парсера нет.
    #[must_use]
    pub fn screen_text(&self) -> String {
        self.parser
            .as_ref()
            .map(|parser| parser.screen().contents())
            .unwrap_or_default()
    }

    /// Снапшот экрана в ANSI с бюджетом `budget_bytes`.
    ///
    /// Не влез — отдаются последние строки (валидный ANSI), `truncated = true` и
    /// `reason = BudgetExceeded`: обрезка по байтам дала бы битый поток.
    #[must_use]
    pub fn snapshot(&self, budget_bytes: usize) -> Snapshot {
        let Some(parser) = self.parser.as_ref() else {
            return Snapshot {
                ansi: Vec::new(),
                rows: self.rows,
                cols: self.cols,
                truncated: true,
                reason: Some(SnapshotGap::NoParser),
            };
        };
        let screen = parser.screen();
        let mut prefix = Vec::new();
        if screen.alternate_screen() {
            // Alt-screen не теряем: восстановление обязано вернуть режим экрана.
            prefix.extend_from_slice(b"\x1b[?1049h");
        }
        let full = screen.contents_formatted();
        let mut ansi = prefix.clone();
        ansi.extend_from_slice(full.as_bytes());
        if ansi.len() <= budget_bytes {
            return Snapshot {
                ansi,
                rows: self.rows,
                cols: self.cols,
                truncated: false,
                reason: None,
            };
        }
        let Some(cols) = NonZeroU16::new(self.cols) else {
            return Snapshot {
                ansi: Vec::new(),
                rows: self.rows,
                cols: self.cols,
                truncated: true,
                reason: Some(SnapshotGap::BudgetExceeded),
            };
        };
        let rows: Vec<String> = screen.rows_formatted(0, cols.get()).collect();
        let ansi = tail_within_budget(&prefix, &rows, budget_bytes);
        Snapshot {
            ansi,
            rows: self.rows,
            cols: self.cols,
            truncated: true,
            reason: Some(SnapshotGap::BudgetExceeded),
        }
    }

    /// Разрешённый статус с обязательным источником (приоритет 7501 > заголовок > эвристика).
    #[must_use]
    pub fn observed(&self) -> Option<ObservedStatus> {
        self.reducer.resolve(now_ms())
    }

    /// Последний заголовок окна (OSC 0), как пришёл.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.reducer.title()
    }

    /// Сколько раз vibe прислал `ESC]7501;?`. Ответ не отправляется никогда (факт §3, ADR-0004).
    #[must_use]
    pub fn status_queries(&self) -> u64 {
        self.status_queries
    }

    /// Сколько OSC-последовательностей отброшено из-за переполнения.
    #[must_use]
    pub fn dropped_osc(&self) -> u64 {
        self.scanner.dropped_payloads()
    }
}

fn make_parser(rows: u16, cols: u16) -> Option<Parser> {
    let rows = NonZeroU16::new(rows)?;
    let cols = NonZeroU16::new(cols)?;
    // Скроллбэк не держим: снапшот описывает экран, а бюджет памяти — NFR (RSS ≤150 МБ).
    Some(Parser::new(rows, cols, 0))
}

/// Собирает ANSI из последних строк, пока влезает в бюджет.
fn tail_within_budget(prefix: &[u8], rows: &[String], budget: usize) -> Vec<u8> {
    if prefix.len() > budget {
        return Vec::new();
    }
    let mut total = prefix.len();
    let mut kept: Vec<(usize, String)> = Vec::new();
    for (index, row) in rows.iter().enumerate().rev() {
        let piece = format!("\x1b[{};1H{}", index + 1, row);
        if total + piece.len() > budget {
            break;
        }
        total += piece.len();
        kept.push((index, piece));
    }
    kept.reverse();
    let mut ansi = prefix.to_vec();
    for (_, piece) in kept {
        ansi.extend_from_slice(piece.as_bytes());
    }
    ansi
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_parser_reports_gap() {
        let mut state = TerminalState::new(0, 0);
        assert_eq!(state.screen_text(), "");
        let snapshot = state.snapshot(1_024);
        assert_eq!(snapshot.reason, Some(SnapshotGap::NoParser));
        assert!(snapshot.truncated);
        assert!(snapshot.ansi.is_empty());
        // OSC при этом разбирается — статус панели не зависит от парсера.
        let signals = state.feed(b"\x1b]7501;blocked:kind=permission\x1b\\");
        assert!(
            signals.is_empty(),
            "неизвестный формат без state= не даёт сигнала"
        );
        let signals = state.feed(b"\x1b]7501;state=blocked:kind=permission:app=vibe\x1b\\");
        assert_eq!(
            signals,
            vec![TermSignal::ProgramStatus(crate::ProgramStatus::Blocked(
                vs_model::BlockKind::Permission
            ))]
        );
        assert!(state.observed().unwrap().is_blocked());
    }

    #[test]
    fn resize_updates_size_and_snapshot() {
        let mut state = TerminalState::new(24, 80);
        state.feed(b"hello");
        state.resize(40, 100);
        let snapshot = state.snapshot(1 << 20);
        assert_eq!((snapshot.rows, snapshot.cols), (40, 100));
        assert!(state.screen_text().contains("hello"));
        state.resize(12, 40);
        let snapshot = state.snapshot(1 << 20);
        assert_eq!((snapshot.rows, snapshot.cols), (12, 40));
        // Возврат к нулевому размеру снова убирает парсер.
        state.resize(0, 40);
        assert_eq!(state.snapshot(1 << 20).reason, Some(SnapshotGap::NoParser));
    }

    #[test]
    fn full_snapshot_replays_to_same_screen() {
        let mut state = TerminalState::new(10, 40);
        state.feed(b"\x1b[1;1Hred \x1b[31mtext\x1b[0m\r\nline two\x1b[4;5Hcursor");
        let snapshot = state.snapshot(1 << 20);
        assert!(!snapshot.truncated);
        assert_eq!(snapshot.reason, None);
        let mut replay = TerminalState::new(10, 40);
        replay.feed(&snapshot.ansi);
        assert_eq!(replay.screen_text(), state.screen_text());
    }

    #[test]
    fn small_budget_truncates_tail_but_stays_valid_ansi() {
        let mut state = TerminalState::new(24, 80);
        for line in 1..=24 {
            state.feed(format!("line{line}\r\n").as_bytes());
        }
        let snapshot = state.snapshot(64);
        assert!(snapshot.truncated);
        assert_eq!(snapshot.reason, Some(SnapshotGap::BudgetExceeded));
        assert!(snapshot.ansi.len() <= 64);
        // Хвост экрана сохранён, поток остаётся разбираемым.
        let mut replay = TerminalState::new(24, 80);
        replay.feed(&snapshot.ansi);
        assert!(replay.screen_text().contains("line24") || replay.screen_text().contains("line23"));
    }

    #[test]
    fn zero_budget_gives_empty_snapshot() {
        let mut state = TerminalState::new(5, 10);
        state.feed(b"x");
        let snapshot = state.snapshot(0);
        assert!(snapshot.ansi.is_empty());
        assert!(snapshot.truncated);
        assert_eq!(snapshot.reason, Some(SnapshotGap::BudgetExceeded));
    }

    #[test]
    fn alternate_screen_is_recorded_in_snapshot() {
        let mut state = TerminalState::new(5, 20);
        state.feed(b"\x1b[?1049halt");
        let snapshot = state.snapshot(1 << 20);
        assert!(snapshot.ansi.starts_with(b"\x1b[?1049h"));
        assert!(!snapshot.truncated);
    }
}
