//! Минимальный лог демона без внешних зависимостей (T16).
//!
//! `[workspace.dependencies]` не содержит `tracing`/`tracing-subscriber` (docs/09 §3.2 помечает
//! их `NEEDS-PIN`), а §10.1 запрещает кодеру править корневой `Cargo.toml`. Поэтому до решения
//! ARCH демон пишет строки сам: `<unix_ts>.<ms> <LEVEL> <event>`. Формат однострочный, чтобы
//! `grep`/`tail` по логу работали без парсера, и без `panic!`: ошибка записи логируется в stderr
//! и не роняет панель.

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Уровень записи лога.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Ошибка: демон не смог выполнить операцию.
    Error,
    /// Предупреждение: деградация (systemd-скоуп недоступен, буфер урезан).
    Warn,
    /// Информация: старт/стоп, панели, клиенты.
    Info,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
        }
    }
}

/// Лог демона: файл под [`Mutex`] плюс дублирование в stderr (лончер его уже перенаправил).
///
/// Все методы берут мьютекс и никогда не паникуют: отравленный мьютекс переоткрывается
/// (`into_inner`), ошибка записи игнорируется. Лог не должен быть источником сбоев.
#[derive(Debug)]
pub struct Logger {
    sink: Mutex<Option<File>>,
    level: Level,
    echo: bool,
}

impl Logger {
    /// Лог в файл (дописывание, каталог должен существовать) с уровнем [`Level::Info`].
    pub fn to_file(path: &Path) -> std::io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self {
            sink: Mutex::new(Some(file)),
            level: Level::Info,
            echo: false,
        })
    }

    /// Лог без файла: только память процесса (используется в тестах, чтобы не мусорить).
    #[must_use]
    pub fn silent() -> Self {
        Self {
            sink: Mutex::new(None),
            level: Level::Info,
            echo: false,
        }
    }

    /// Начать дублировать строки в stderr.
    #[must_use]
    pub fn with_stderr(mut self) -> Self {
        self.echo = true;
        self
    }

    /// Задать порог подробности: [`Level::Warn`] отбрасывает `INFO`.
    #[must_use]
    pub fn with_level(mut self, level: Level) -> Self {
        self.level = level;
        self
    }

    /// Записать строку уровня `level`, если он не подробнее порога.
    ///
    /// `self.level` — порог подробности: [`Level::Info`] (по умолчанию) пропускает всё,
    /// [`Level::Warn`] — только `WARN`/`ERROR`, [`Level::Error`] — только ошибки.
    pub fn log(&self, level: Level, event: &str) {
        if level > self.level {
            return;
        }
        let line = format!("{} {} {}\n", timestamp(), level.as_str(), event);
        let mut sink = match self.sink.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(file) = sink.as_mut() {
            let _ = file.write_all(line.as_bytes());
            let _ = file.flush();
        }
        if self.echo {
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
    }

    /// `INFO`-строка.
    pub fn info(&self, event: &str) {
        self.log(Level::Info, event);
    }

    /// `WARN`-строка.
    pub fn warn(&self, event: &str) {
        self.log(Level::Warn, event);
    }

    /// `ERROR`-строка.
    pub fn error(&self, event: &str) {
        self.log(Level::Error, event);
    }
}

/// Отметка времени `секунды.миллисекунды` от эпохи — сортируется как строка в пределах эпохи.
fn timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}.{:03}", now.as_secs(), now.subsec_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_one_line_per_event() {
        let dir = crate::testkit::TempDir::new("logger");
        let path = dir.path().join("vsd.log");
        let logger = Logger::to_file(&path).expect("лог открывается");
        logger.info("daemon.start pid=1");
        logger.warn("pane.drop_oldest bytes=10");
        logger.error("pane.spawn_failed");

        let text = std::fs::read_to_string(&path).expect("лог читается");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3, "по строке на событие: {text}");
        assert!(
            lines[0].contains(" INFO daemon.start pid=1"),
            "{:?}",
            lines[0]
        );
        assert!(lines[1].contains(" WARN pane.drop_oldest bytes=10"));
        assert!(lines[2].contains(" ERROR pane.spawn_failed"));
        assert!(lines[0]
            .split(' ')
            .next()
            .is_some_and(|ts| ts.contains('.')));
    }

    #[test]
    fn level_filter_skips_lower_levels() {
        let dir = crate::testkit::TempDir::new("logger-level");
        let path = dir.path().join("vsd.log");
        let logger = Logger::to_file(&path)
            .expect("лог открывается")
            .with_level(Level::Warn);
        logger.info("не должно попасть");
        logger.error("должно");
        let text = std::fs::read_to_string(&path).expect("лог читается");
        assert!(!text.contains("не должно попасть"), "{text}");
        assert!(text.contains("должно"));
    }

    #[test]
    fn silent_logger_does_not_touch_disk() {
        let dir = crate::testkit::TempDir::new("logger-silent");
        let logger = Logger::silent();
        logger.info("в никуда");
        assert!(!dir.path().join("vsd.log").exists());
    }
}
