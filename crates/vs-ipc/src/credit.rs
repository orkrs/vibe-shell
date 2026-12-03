//! Кредитные окна вывода панели (T14): 512 KiB старт, 2 MiB максимум, ACK каждые 192 KiB
//! (docs/09 §4.5, docs/03 §4).
//!
//! Окно считает байты «в полёте» (отправлены демоном, но ещё не подтверждены клиентом).
//! Состояния ровно три и они монотонны внутри цикла окна:
//!
//! * [`SendDecision::Continue`] — байты ушли в сокет и учтены; если [`CreditWindow::should_ack`]
//!   стало `true`, отправитель обязан запросить подтверждение (клиент отвечает `Ack`);
//! * [`SendDecision::Pause`] — окно исчерпано: байты **не** отправлены и **не** учтены,
//!   панель переходит в паузу ([`Op::Paused`](crate::Op::Paused) уходит клиенту);
//! * [`SendDecision::DropOldest`] — уже в паузе пришли новые байты: они отброшены и
//!   посчитаны в [`CreditWindow::dropped_bytes`], поток визуально урезан, логика цела.

/// Стартовый размер окна: 512 KiB.
pub const WINDOW_START: usize = 512 * 1024;
/// Максимальный размер окна: 2 MiB.
pub const WINDOW_MAX: usize = 2 * 1024 * 1024;
/// Порог, после которого отправитель запрашивает подтверждение: 192 KiB.
pub const ACK_EVERY: usize = 192 * 1024;

/// Решение отправителя по очередной порции байтов.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendDecision {
    /// Байты учтены в окне, можно продолжать.
    Continue,
    /// Окно исчерпано — остановить поток.
    Pause,
    /// Поток уже на паузе, эти байты выброшены.
    DropOldest,
}

/// Кредитное окно одной панели.
#[derive(Clone, Debug)]
pub struct CreditWindow {
    window: usize,
    max_window: usize,
    ack_every: usize,
    in_flight: usize,
    unacked: usize,
    paused: bool,
    dropped_bytes: u64,
}

impl CreditWindow {
    /// Окно с параметрами по умолчанию (512 KiB → 2 MiB, ACK каждые 192 KiB).
    #[must_use]
    pub fn new() -> Self {
        Self {
            window: WINDOW_START,
            max_window: WINDOW_MAX,
            ack_every: ACK_EVERY,
            in_flight: 0,
            unacked: 0,
            paused: false,
            dropped_bytes: 0,
        }
    }

    /// Окно с явными параметрами: нужно демону для тестов и для PLAN-B SP-6 (CHUNK 16 KiB).
    ///
    /// `window` усекается диапазоном `1..=max_window`, чтобы окно не могло стать нулевым.
    #[must_use]
    pub fn with_params(window: usize, max_window: usize, ack_every: usize) -> Self {
        let max_window = max_window.max(1);
        Self {
            window: window.clamp(1, max_window),
            max_window,
            ack_every: ack_every.max(1),
            in_flight: 0,
            unacked: 0,
            paused: false,
            dropped_bytes: 0,
        }
    }

    /// Учесть отправку `n` байтов и получить решение.
    pub fn on_sent(&mut self, n: usize) -> SendDecision {
        if self.paused {
            self.dropped_bytes = self.dropped_bytes.saturating_add(n as u64);
            return SendDecision::DropOldest;
        }
        if self.in_flight.saturating_add(n) > self.window {
            self.paused = true;
            return SendDecision::Pause;
        }
        self.in_flight += n;
        self.unacked = self.unacked.saturating_add(n);
        SendDecision::Continue
    }

    /// Учесть подтверждение клиента на `n` байтов: окно открывается и растёт к максимуму.
    ///
    /// Окно удваивается только когда подтверждение закрыло достигнутый порог [`ACK_EVERY`];
    /// мелкие ack'и окно не растягивают.
    pub fn on_ack(&mut self, n: usize) {
        let threshold_reached = self.unacked >= self.ack_every;
        self.in_flight = self.in_flight.saturating_sub(n);
        self.unacked = self.unacked.saturating_sub(n);
        if threshold_reached && self.unacked == 0 {
            self.window = self.window.saturating_mul(2).min(self.max_window);
        }
        self.paused = false;
    }

    /// Демон сообщил, что урезал поток и выбросил `dropped_bytes` байтов.
    pub fn on_paused(&mut self, dropped_bytes: u64) {
        self.paused = true;
        self.dropped_bytes = self.dropped_bytes.saturating_add(dropped_bytes);
    }

    /// Текущий размер окна в байтах.
    #[must_use]
    pub fn window(&self) -> usize {
        self.window
    }

    /// Байты в полёте (отправлены, не подтверждены).
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    /// Сколько байтов накоплено с последнего подтверждения.
    #[must_use]
    pub fn unacked(&self) -> usize {
        self.unacked
    }

    /// Пора запрашивать подтверждение (порог [`ACK_EVERY`] достигнут).
    #[must_use]
    pub fn should_ack(&self) -> bool {
        self.unacked >= self.ack_every
    }

    /// Поток на паузе.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Сколько байтов выброшено с начала жизни окна.
    #[must_use]
    pub fn dropped_bytes(&self) -> u64 {
        self.dropped_bytes
    }
}

impl Default for CreditWindow {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_contract() {
        let w = CreditWindow::new();
        assert_eq!(w.window(), 512 * 1024);
        assert_eq!(w.in_flight(), 0);
        assert_eq!(w.unacked(), 0);
        assert_eq!(w.dropped_bytes(), 0);
        assert!(!w.is_paused());
        assert!(!w.should_ack());
        assert_eq!(CreditWindow::default().window(), WINDOW_START);
    }

    #[test]
    fn exact_ack_boundary() {
        let mut w = CreditWindow::new();
        assert_eq!(w.on_sent(ACK_EVERY), SendDecision::Continue);
        assert!(w.should_ack(), "ровно на пороге подтверждение обязательно");
        assert_eq!(w.unacked(), ACK_EVERY);
        assert_eq!(w.in_flight(), ACK_EVERY);
        assert_eq!(w.window(), WINDOW_START, "окно растёт только по ack");

        w.on_ack(ACK_EVERY);
        assert!(!w.should_ack());
        assert_eq!(w.in_flight(), 0);
        assert_eq!(w.window(), 2 * WINDOW_START);
    }

    #[test]
    fn ack_below_threshold_does_not_grow_window() {
        let mut w = CreditWindow::new();
        assert_eq!(w.on_sent(ACK_EVERY - 1), SendDecision::Continue);
        assert!(!w.should_ack());
        w.on_ack(ACK_EVERY - 1);
        assert_eq!(w.window(), WINDOW_START);
    }

    #[test]
    fn window_grows_to_max_and_stops() {
        let mut w = CreditWindow::new();
        for expected in [2 * WINDOW_START, WINDOW_MAX, WINDOW_MAX] {
            assert_eq!(w.on_sent(ACK_EVERY), SendDecision::Continue);
            w.on_ack(ACK_EVERY);
            assert_eq!(w.window(), expected);
        }
    }

    #[test]
    fn exceeding_max_pauses_then_drops() {
        let mut w = CreditWindow::new();
        // Доводим окно до максимума.
        for _ in 0..3 {
            w.on_sent(ACK_EVERY);
            w.on_ack(ACK_EVERY);
        }
        assert_eq!(w.window(), WINDOW_MAX);

        assert_eq!(w.on_sent(WINDOW_MAX), SendDecision::Continue);
        assert_eq!(w.in_flight(), WINDOW_MAX);
        assert!(!w.is_paused());

        assert_eq!(w.on_sent(1), SendDecision::Pause);
        assert!(w.is_paused());
        assert_eq!(
            w.in_flight(),
            WINDOW_MAX,
            "отклонённые байты не учитываются"
        );

        assert_eq!(w.on_sent(10), SendDecision::DropOldest);
        assert_eq!(w.dropped_bytes(), 10);
        assert_eq!(w.on_sent(5), SendDecision::DropOldest);
        assert_eq!(w.dropped_bytes(), 15);
    }

    #[test]
    fn ack_resumes_paused_window() {
        let mut w = CreditWindow::new();
        assert_eq!(w.on_sent(WINDOW_START + 1), SendDecision::Pause);
        assert!(w.is_paused());
        w.on_ack(WINDOW_START + 1);
        assert!(!w.is_paused());
        assert_eq!(w.in_flight(), 0);
        assert_eq!(w.on_sent(1), SendDecision::Continue);
    }

    #[test]
    fn on_paused_counts_dropped_bytes() {
        let mut w = CreditWindow::new();
        w.on_paused(4096);
        assert!(w.is_paused());
        assert_eq!(w.dropped_bytes(), 4096);
        assert_eq!(w.on_sent(3), SendDecision::DropOldest);
        assert_eq!(w.dropped_bytes(), 4099);
        w.on_ack(0);
        assert!(!w.is_paused());
    }

    #[test]
    fn zero_send_is_continue() {
        let mut w = CreditWindow::new();
        assert_eq!(w.on_sent(0), SendDecision::Continue);
        assert_eq!(w.in_flight(), 0);
        assert!(!w.should_ack());
    }

    #[test]
    fn custom_params_are_clamped() {
        let w = CreditWindow::with_params(0, 0, 0);
        assert_eq!(w.window(), 1);
        let w = CreditWindow::with_params(10_000_000, 16 * 1024, 1024);
        assert_eq!(w.window(), 16 * 1024);
        assert_eq!(w.max_window, 16 * 1024);
    }
}
