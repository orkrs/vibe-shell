//! Снапшот экрана панели с бюджетом 2 MiB (T20, DoD-5).
//!
//! Снапшот доступен **в любой момент**, в том числе пока панель печатает и пока к ней не
//! подключён ни один клиент (§4.6 (3)): экран живёт в [`TerminalState`] панели, а не в UI.
//!
//! Бюджет — 2 MiB (`SNAPSHOT_BUDGET`). Больше не отдаём никогда: `PaneData`/`SnapshotOk`
//! упаковывают ANSI в base64 (+33 %), а `MAX_FRAME` — 8 MiB, поэтому 2 MiB экрана остаются
//! в кадре с запасом. Меньший бюджет уважается (тесты и узкие каналы), `truncated` при этом
//! честный: `vs-termstate` отдаёт последние строки валидным ANSI, а не обрезок по байтам.
//!
//! Писателя не блокируем: мьютекс экрана берётся на время рендера снапшота, а рендер ограничен
//! бюджетом — поток-читатель панели ждёт не дольше этого рендера и никогда не ждёт сеть/клиента.

use std::sync::{Mutex, MutexGuard};

use vs_termstate::{Snapshot, TerminalState};

/// Бюджет снапшота по умолчанию и максимум: 2 MiB (§4.6).
pub const SNAPSHOT_BUDGET: usize = 2 * 1024 * 1024;

/// Привести запрошенный бюджет к допустимому: `0` — дефолт, больше [`SNAPSHOT_BUDGET`] — потолок.
#[must_use]
pub fn budget_bytes(configured: usize) -> usize {
    if configured == 0 {
        SNAPSHOT_BUDGET
    } else {
        configured.min(SNAPSHOT_BUDGET)
    }
}

/// Снапшот панели: `rows`/`cols` — размер экрана панели на момент снимка.
pub fn pane_snapshot(screen: &Mutex<TerminalState>, budget_bytes: usize) -> Snapshot {
    let screen: MutexGuard<'_, TerminalState> = match screen.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    screen.snapshot(budget_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panes::Pane;
    use crate::testkit::{bash_spec, collector, TempDir, WAIT};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use vs_model::{PaneId, TabId};
    use vs_termstate::{SnapshotGap, TerminalState};

    fn pane_id(tab: u32) -> PaneId {
        PaneId {
            tab: TabId(tab),
            leaf: 0,
        }
    }

    /// Переиграть снапшот в чистом терминале — так же, как это сделает xterm.js.
    fn replay(snapshot: &vs_termstate::Snapshot) -> String {
        let mut state = TerminalState::new(snapshot.rows, snapshot.cols);
        state.feed(&snapshot.ansi);
        state.screen_text()
    }

    #[test]
    fn five_hundred_lines_snapshot_keeps_tail_and_size() {
        let _dir = TempDir::new("snapshot-500");
        let (sink, mut collector) = collector();
        let (pane, _warnings) = Pane::spawn(
            pane_id(1),
            "session-snapshot".to_owned(),
            &bash_spec(24, 80),
            false,
            sink,
            Arc::new(crate::Logger::silent()),
        )
        .expect("bash стартует");

        pane.write(b"printf 'line%s\\n' {1..500}\n").expect("ввод");
        collector.wait_data_containing("line500", WAIT);

        let snapshot = pane.snapshot(budget_bytes(0));
        assert_eq!(
            (snapshot.rows, snapshot.cols),
            (24, 80),
            "размер экрана панели"
        );
        assert!(!snapshot.truncated, "24 строки влезают в 2 MiB");
        assert!(snapshot.reason.is_none());

        let text = replay(&snapshot);
        assert!(
            text.contains("line500"),
            "последняя строка на экране: {text:?}"
        );
        assert!(text.contains("line478"), "экран 24 строки: {text:?}");
        assert!(
            !text.contains("line477"),
            "старые строки вытеснены: {text:?}"
        );
        let _ = pane.close();
    }

    #[test]
    fn small_budget_is_truncated_and_still_ansi() {
        let mut screen = TerminalState::new(24, 80);
        for index in 0..500 {
            screen.feed(format!("line{index}\r\n").as_bytes());
        }
        let screen = Mutex::new(screen);

        let snapshot = pane_snapshot(&screen, 64);
        assert!(snapshot.truncated, "64 байта не вмещают экран");
        assert!(
            snapshot.ansi.len() <= 64,
            "бюджет не превышен: {}",
            snapshot.ansi.len()
        );
        assert_eq!(snapshot.reason, Some(SnapshotGap::BudgetExceeded));
        let text = replay(&snapshot);
        assert!(
            !text.trim().is_empty(),
            "отдаются последние строки валидным ANSI, а не обрезок: {text:?}"
        );
    }

    #[test]
    fn empty_screen_snapshot_is_not_truncated() {
        let screen = Mutex::new(TerminalState::new(10, 40));
        let snapshot = pane_snapshot(&screen, SNAPSHOT_BUDGET);
        assert_eq!((snapshot.rows, snapshot.cols), (10, 40));
        assert!(!snapshot.truncated);
        assert!(
            replay(&snapshot).trim().is_empty(),
            "пустой экран восстанавливается в пустой текст"
        );
    }

    #[test]
    fn budget_is_clamped_to_two_mib() {
        assert_eq!(budget_bytes(0), SNAPSHOT_BUDGET);
        assert_eq!(budget_bytes(1024), 1024);
        assert_eq!(budget_bytes(64 * 1024 * 1024), SNAPSHOT_BUDGET);
    }

    #[test]
    fn snapshot_does_not_stop_the_writer() {
        let (sink, mut collector) = collector();
        let (pane, _warnings) = Pane::spawn(
            pane_id(2),
            "session-snapshot-writer".to_owned(),
            &bash_spec(24, 80),
            false,
            sink,
            Arc::new(crate::Logger::silent()),
        )
        .expect("bash стартует");

        pane.write(b"for i in $(seq 1 2000); do echo n$i; done; echo DONE\n")
            .expect("ввод");
        let deadline = Instant::now() + WAIT;
        let mut seen = String::new();
        let mut snapshots = 0_u32;
        while Instant::now() < deadline {
            // Снимаем снапшот так же часто, как это делал бы UI при перерисовке.
            let snapshot = pane.snapshot(SNAPSHOT_BUDGET);
            assert!(!snapshot.ansi.is_empty() || snapshots == 0);
            snapshots += 1;
            seen.push_str(&String::from_utf8_lossy(&snapshot.ansi));
            if seen.contains("DONE") {
                break;
            }
            let pending = collector.drain();
            for signal in pending {
                if let crate::panes::PaneSignal::Data(bytes) = signal {
                    seen.push_str(&String::from_utf8_lossy(&bytes));
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            seen.contains("DONE"),
            "поток-читатель не встал из-за снапшотов (снимков: {snapshots})"
        );
        assert!(snapshots > 0, "снапшоты снимались во время работы панели");
        let _ = pane.close();
    }
}
