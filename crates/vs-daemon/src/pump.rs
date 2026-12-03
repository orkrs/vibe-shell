//! Батчинг вывода панели и кредитное окно клиента (T19).
//!
//! Один [`PanePump`] — это пара «клиент × панель». Он решает три задачи:
//!
//! * **Батчинг ≤ 48 KiB.** Кадр `PaneData` никогда не больше [`MAX_BATCH`]
//!   (`vs_ipc::CHUNK`, факт §4/reference и docs/03 §4 «reader 32–48 KiB»); большая порция
//!   режется на несколько кадров с монотонным `seq`.
//! * **Кредиты.** Пока окно [`CreditWindow`] не подтверждено, поток останавливается
//!   (`Pause`): демон не копит байты «в сокет», он копит их у себя — и только до
//!   [`MAX_BUFFERED`] (2 MiB, `WINDOW_MAX`).
//! * **`DropOldest` с `dropped_bytes`.** Если медленный клиент не подтверждает окно, а панель
//!   продолжает печатать, старые байты выбрасываются: поток визуально урезан, но порядок
//!   оставшихся байтов сохранён (это суффикс исходного потока), а клиент получает `Paused`
//!   с числом выброшенных байтов и рисует маркер «поток урезан» (R-8).
//!
//! Порядок байтов и монотонность `seq` — инварианты задачи: буфер только `VecDeque`, баз — нет.

use std::collections::VecDeque;

use vs_ipc::{CreditWindow, SendDecision, CHUNK, WINDOW_MAX};

/// Максимальный размер одного кадра вывода: 48 KiB (совпадает с `vs_ipc::CHUNK`).
pub const MAX_BATCH: usize = CHUNK;

/// Максимальный объём неподтверждённых байтов, которые демон держит в памяти: 2 MiB.
pub const MAX_BUFFERED: usize = WINDOW_MAX;

/// Готовая порция вывода: `seq` монотонен на панель, `bytes` ≤ [`MAX_BATCH`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    /// Монотонный номер порции (начинается с 1, растёт на каждый отправленный кадр).
    pub seq: u32,
    /// Сырые байты PTY без переупаковки.
    pub bytes: Vec<u8>,
}

/// Результат [`PanePump::push`]/[`PanePump::ack`]: что отправлять и что урезано.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PumpOut {
    /// Порции для отправки клиенту, в порядке следования байтов.
    pub batches: Vec<Batch>,
    /// Сколько байтов выброшено с прошлого `Paused`; `None` — урезания не было.
    pub paused: Option<u64>,
}

/// Кредитно-буферное окно одного клиента на одну панель.
#[derive(Debug)]
pub struct PanePump {
    credit: CreditWindow,
    pending: VecDeque<u8>,
    seq: u32,
    dropped: u64,
    reported: u64,
    max_buffered: usize,
}

impl PanePump {
    /// Окно по умолчанию: 512 KiB → 2 MiB, ACK каждые 192 KiB, буфер 2 MiB.
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(CreditWindow::new(), MAX_BUFFERED)
    }

    /// Окно с явными параметрами — для тестов и PLAN-B SP-6 (CHUNK 16 KiB).
    #[must_use]
    pub fn with_limits(credit: CreditWindow, max_buffered: usize) -> Self {
        Self {
            credit,
            pending: VecDeque::new(),
            seq: 0,
            dropped: 0,
            reported: 0,
            max_buffered: max_buffered.max(MAX_BATCH),
        }
    }

    /// Добавить порцию из PTY; вернуть кадры к отправке и признак урезания.
    ///
    /// Вызывается из потока-читателя панели, поэтому не блокирует и не аллоцирует сверх
    /// буфера: если кредит исчерпан, байты остаются здесь, но не больше [`MAX_BUFFERED`].
    pub fn push(&mut self, bytes: &[u8]) -> PumpOut {
        if !bytes.is_empty() {
            self.pending.extend(bytes.iter().copied());
            if self.pending.len() > self.max_buffered {
                let excess = self.pending.len() - self.max_buffered;
                self.pending.drain(..excess);
                self.dropped = self.dropped.saturating_add(excess as u64);
            }
        }
        self.outcome()
    }

    /// Учесть подтверждение клиента (`Ack`) и дослать удержанное.
    pub fn ack(&mut self, bytes: usize) -> PumpOut {
        self.credit.on_ack(bytes);
        self.outcome()
    }

    /// Сколько байтов удержано в буфере.
    #[must_use]
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Сколько байтов выброшено за всю жизнь окна (сумма всех `Paused`).
    #[must_use]
    pub fn dropped_bytes(&self) -> u64 {
        self.dropped
    }

    /// Последний выданный `seq` (0 — ещё ничего не отправлено).
    #[must_use]
    pub fn last_seq(&self) -> u32 {
        self.seq
    }

    /// Поток на паузе: окно не подтверждено.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.credit.is_paused()
    }

    /// Байты в полёте (отправлены, не подтверждены).
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.credit.in_flight()
    }

    fn outcome(&mut self) -> PumpOut {
        let batches = self.flush();
        PumpOut {
            batches,
            paused: self.take_pause_report(),
        }
    }

    /// Дренаж буфера порциями ≤ [`MAX_BATCH`], пока окно открыто.
    fn flush(&mut self) -> Vec<Batch> {
        let mut batches = Vec::new();
        while !self.pending.is_empty() && !self.credit.is_paused() {
            let n = self.pending.len().min(MAX_BATCH);
            match self.credit.on_sent(n) {
                SendDecision::Continue => {
                    let bytes: Vec<u8> = self.pending.drain(..n).collect();
                    self.seq = self.seq.saturating_add(1);
                    batches.push(Batch {
                        seq: self.seq,
                        bytes,
                    });
                }
                // `Pause` ставит окно на паузу: байты остаются в буфере до `Ack`.
                // `DropOldest` здесь недостижим — выше проверено `is_paused`, а двойной счёт
                // выброшенных байтов недопустим.
                SendDecision::Pause | SendDecision::DropOldest => break,
            }
        }
        batches
    }

    fn take_pause_report(&mut self) -> Option<u64> {
        if self.dropped > self.reported {
            let delta = self.dropped - self.reported;
            self.reported = self.dropped;
            Some(delta)
        } else {
            None
        }
    }
}

impl Default for PanePump {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_all(pump: &mut PanePump, data: &[u8]) -> Vec<Batch> {
        let mut batches = Vec::new();
        for chunk in data.chunks(MAX_BATCH) {
            let out = pump.push(chunk);
            batches.extend(out.batches);
        }
        batches
    }

    fn flat(batches: &[Batch]) -> Vec<u8> {
        let mut out = Vec::new();
        for batch in batches {
            out.extend_from_slice(&batch.bytes);
        }
        out
    }

    #[test]
    fn batches_never_exceed_48_kib_and_keep_order() {
        let mut pump = PanePump::new();
        let source: Vec<u8> = (0..(MAX_BATCH * 3 + 123))
            .map(|i| (i % 251) as u8)
            .collect();
        let batches = push_all(&mut pump, &source);

        assert!(
            !batches.is_empty(),
            "байты должны уехать сразу: окно открыто"
        );
        for batch in &batches {
            assert!(
                batch.bytes.len() <= MAX_BATCH,
                "кадр {} байт > {MAX_BATCH}",
                batch.bytes.len()
            );
            assert!(!batch.bytes.is_empty(), "пустые кадры не отправляем");
        }
        assert_eq!(flat(&batches), source, "порядок байтов сохранён");
        let seqs: Vec<u32> = batches.iter().map(|batch| batch.seq).collect();
        let mut sorted = seqs.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(seqs, sorted, "seq строго возрастает: {seqs:?}");
        assert_eq!(pump.last_seq(), batches.last().map_or(0, |batch| batch.seq));
        assert_eq!(pump.dropped_bytes(), 0, "медленного клиента не было");
        assert_eq!(pump.pending_len(), 0);
    }

    #[test]
    fn slow_client_memory_is_bounded() {
        let mut pump = PanePump::new();
        let iterations: u64 = 1365; // 1365 × 48 KiB ≈ 64 MiB ровно, без остатка
        let total: u64 = iterations * MAX_BATCH as u64;
        let chunk = vec![b'x'; MAX_BATCH];
        let mut emitted = 0_u64;
        let mut paused_reports = 0_u64;
        let mut paused_sum = 0_u64;

        for _ in 0..iterations {
            let out = pump.push(&chunk);
            emitted += out
                .batches
                .iter()
                .map(|b| b.bytes.len() as u64)
                .sum::<u64>();
            if let Some(dropped) = out.paused {
                assert!(dropped > 0, "Paused с нулём не сообщаем");
                paused_reports += 1;
                paused_sum += dropped;
            }
            assert!(
                pump.pending_len() <= MAX_BUFFERED,
                "буфер расползся: {} > {MAX_BUFFERED}",
                pump.pending_len()
            );
        }

        assert!(pump.is_paused(), "без Ack поток обязан встать на паузу");
        assert!(paused_reports > 0, "клиент должен узнать об урезании");
        assert_eq!(
            paused_sum,
            pump.dropped_bytes(),
            "сумма Paused равна счётчику выброшенных байтов"
        );
        assert!(emitted > 0, "первое окно обязано уехать");
        assert!(pump.pending_len() > 0, "неподтверждённое удержано в буфере");
        assert_eq!(
            emitted + pump.dropped_bytes() + pump.pending_len() as u64,
            total,
            "ни один байт не потерян и не выдан дважды"
        );
        assert!(
            pump.pending_len() <= MAX_BUFFERED,
            "после прогона буфер в пределах 2 MiB"
        );
    }

    #[test]
    fn ack_resumes_and_drains_in_order() {
        let mut pump = PanePump::new();
        let source: Vec<u8> = (0..(MAX_BATCH * 20)).map(|i| (i % 97) as u8).collect();
        let first = push_all(&mut pump, &source);
        assert!(pump.is_paused(), "20 чанков больше стартового окна");
        let mut got = flat(&first);
        assert!(
            pump.dropped_bytes() == 0,
            "без выброса: буфер 2 MiB больше потока"
        );

        // Клиент подтверждает всё, что получил, пока буфер не опустеет.
        for _ in 0..200 {
            if pump.pending_len() == 0 {
                break;
            }
            let out = pump.ack(MAX_BATCH);
            got.extend(flat(&out.batches));
        }
        assert_eq!(pump.pending_len(), 0, "после Ack буфер пуст");
        assert_eq!(got, source, "байты дошли в исходном порядке и без потерь");
        assert!(!pump.is_paused());
    }

    #[test]
    fn drop_oldest_keeps_newest_suffix() {
        let mut pump = PanePump::new();
        // Заполняем стартовое окно и уходим в паузу.
        let filler = vec![b'a'; 600 * 1024];
        let out = pump.push(&filler);
        assert!(out.batches.len() >= 10, "окно 512 KiB уехало");
        assert!(pump.is_paused());

        // Панель печатает быстрее, чем клиент подтверждает: выживает свежий суффикс.
        let fresh = vec![b'b'; 3 * MAX_BUFFERED];
        let out = pump.push(&fresh);
        assert!(out.batches.is_empty(), "на паузе не отправляем");
        assert!(out.paused.is_some(), "урезание сообщается сразу");
        assert_eq!(pump.pending_len(), MAX_BUFFERED, "держим ровно бюджет");

        let mut tail = Vec::new();
        // Акс полностью открывает окно и отдаёт буфер.
        for _ in 0..100 {
            let out = pump.ack(MAX_BATCH);
            tail.extend(flat(&out.batches));
            if pump.pending_len() == 0 {
                break;
            }
        }
        assert_eq!(tail.len(), MAX_BUFFERED, "отдан весь удержанный суффикс");
        assert_eq!(tail[0], b'b', "старые 'a' выброшены первыми");
        assert_eq!(*tail.last().expect("непустой"), b'b');
    }

    #[test]
    fn seq_is_monotonic_across_pauses() {
        let mut pump = PanePump::new();
        let mut seqs = Vec::new();
        for _ in 0..30 {
            let out = pump.push(&vec![b'z'; MAX_BATCH]);
            seqs.extend(out.batches.iter().map(|batch| batch.seq));
            let out = pump.ack(MAX_BATCH);
            seqs.extend(out.batches.iter().map(|batch| batch.seq));
        }
        assert!(seqs.len() >= 30, "по кадру на итерацию: {}", seqs.len());
        for pair in seqs.windows(2) {
            assert!(pair[1] > pair[0], "seq монотонен: {pair:?} в {seqs:?}");
        }
    }

    #[test]
    fn empty_push_is_noop() {
        let mut pump = PanePump::new();
        let out = pump.push(&[]);
        assert!(out.batches.is_empty());
        assert!(out.paused.is_none());
        assert_eq!(pump.last_seq(), 0);
    }
}
