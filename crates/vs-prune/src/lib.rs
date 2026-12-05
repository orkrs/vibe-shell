//! vs-prune — движок урезания закрытых сессий Vibe (шаг 5 плана MVP,
//! `docs/14-mvp-plan.md`, секция «Разведка шага 5 по исходникам Vibe»).
//!
//! Это НЕ UI-задача: крейт — чистый Rust-движок, UI вызовет его позже.
//!
//! # Инварианты протокола (из разведки `_storage.py` mistral_vibe 3.2.1)
//!
//! 1. Урезать можно ТОЛЬКО закрытую quiescent-сессию layout'а generation:
//!    у такой сессии recovery-журнал пуст, поэтому sha-цепь журнала при
//!    загрузке вообще не проверяется. Все предусловия проверяет
//!    [`load_and_check`] (crate::store) и возвращает типизированную ошибку
//!    [`PruneError`] — каждая причина своим вариантом.
//! 2. Сообщения модели лежат в content-addressed чанках `chunks/<sha256>.json`
//!    (корень — каталог сессии), порядок задаёт `manifest.checkpoint.chunks`.
//!    Digest = sha256 канонического тела БЕЗ `\n`; файл = тело + `\n`.
//! 3. Канонический JSON Vibe (`canonical_json`, `_storage.py:5518`):
//!    ключи отсортированы, разделители `","` и `":"` без пробелов, UTF-8 без
//!    `\u`-эскейпов, целые числа записаны точно. Воспроизведено в
//!    [crate::canon] собственной сериализацией (не полагаемся на порядок
//!    ключей `serde_json::Map`, который меняет фича `preserve_order`).
//! 4. Урезание = НОВЫЕ чанки (только `content` у tool-записей старше последних
//!    N ходов → заглушка `[output pruned: <tool> <bytes>B]`, `role` /
//!    `tool_call_id` / `name` / `outcome` и структура сохранены) + manifest с
//!    новым списком chunks + переписанный `CURRENT.manifest_sha256`.
//!    Запись атомарная (временный файл + rename), права 0600.
//! 5. НЕ трогаем: `journal/`, `checkpoint.json`, `runtime-state.json`,
//!    `projection-state.json` (UI-история остаётся полной), `history-index/`.
//!    Старые чанки не удаляем — content-addressed, Vibe соберёт их сам.
//! 6. `plan_prune` — только чтение и оценка (сколько записей, байт, чанков,
//!    оценка токенов). `prune` — бэкап всей папки сессии в
//!    `<backup_root>/<session_id>-<ts>/`, затем протокол из п. 4.
//!    `restore` возвращает состояние байт-в-байт.
//! 7. Допущение оценки токенов: `байты / 4` (средняя длина токена ~4 байта
//!    для смешанного англо-русского текста; грубая, но честная оценка для UI).
//!
//! # Границы (что НЕ делает крейт)
//!
//! - Живой гейт `vibe --resume` на ужатой копии — отдельный шаг (нужна
//!   песочница `VIBE_HOME`); для него есть хелпер [`copy_session_tree`],
//!   копирующий реальную сессию в любой каталог.
//! - Движок не резолвит лизы демона и не следит за файлами: актуальность
//!   предусловий гарантирует только момент вызова (UI обязан не давать
//!   кнопку «Ужать» для запущенных сессий).

#![forbid(unsafe_code)]

mod canon;
mod engine;
mod fsio;
mod sha256;
mod store;

use std::path::{Path, PathBuf};

/// Максимальный `store_format_minor`, который движок понимает.
/// Выше — формат писала более новая версия Vibe, трогать нельзя.
pub const SUPPORTED_STORE_FORMAT_MINOR: u16 = 10;

/// Сколько последних ходов (по `turn_id`) остаются нетронутыми по умолчанию.
pub const DEFAULT_KEEP_TURNS: usize = 6;

/// Префикс заглушки, которой заменяется урезанный `content` tool-записи.
/// По нему же заглушки опознаются при повторном `plan_prune` (идемпотентность).
pub const STUB_PREFIX: &str = "[output pruned: ";

/// Ошибки движка урезания. Типизированные, `Send + Sync + 'static`.
#[derive(Debug, thiserror::Error)]
pub enum PruneError {
    /// Лиз сессии занят: в `<sessions_root>/active/` лежит `<id>.lock*`.
    #[error("active lease: {0}")]
    ActiveLease(PathBuf),
    /// `CURRENT` указывает на log-layout сторе (journal-only); не урезаем.
    #[error("CURRENT points to a log-layout store")]
    LogLayout,
    /// Сессия не quiescent — либо живая, либо не дошла до спокойного состояния.
    #[error("session is not quiescent: execution_state = {0:?}")]
    NotQuiescent(String),
    /// Recovery-сегмент журнала из manifest не пуст — цепь нельзя разрывать.
    #[error("recovery journal segment is not empty: {0}")]
    NonEmptyJournal(PathBuf),
    /// Сессия дочерняя (`identity.depth != 0`): отдельно её не resume-ят.
    #[error("session is a child (identity.depth = {0})")]
    ChildSession(u64),
    /// `store_format_minor` новее поддерживаемого: писал более новый Vibe.
    #[error("store_format_minor {0} is newer than supported (<= {SUPPORTED_STORE_FORMAT_MINOR})")]
    NewerFormat(u16),
    /// Структурно невалидный стор: отсутствует CURRENT, не канонический JSON,
    /// digest не сходится, поля manifest/CURRENT противоречат друг другу.
    #[error("invalid store: {0}")]
    InvalidStore(String),
    /// Ошибка файловой системы.
    #[error("io {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl PruneError {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }

    pub(crate) fn invalid(msg: impl Into<String>) -> Self {
        Self::InvalidStore(msg.into())
    }
}

/// Настройки урезания. Собирается под будущий UI: всё с разумными дефолтами.
#[derive(Clone, Debug)]
pub struct PruneOpts {
    /// Сколько последних ходов (по `turn_id`) не трогаем. 0 — урезать всё.
    pub keep_turns: usize,
    /// Корень сессий (`.../logs/session`), где ищется `active/<id>.lock*`.
    /// `None` — вычислить от каталога сессии: `dir.parent().parent()`
    /// (стандартная раскладка `unified/<id>`).
    pub sessions_root: Option<PathBuf>,
}

impl Default for PruneOpts {
    fn default() -> Self {
        Self {
            keep_turns: DEFAULT_KEEP_TURNS,
            sessions_root: None,
        }
    }
}

/// Read-only оценка урезания: что попадёт под заглушку и сколько это стоит.
/// Ничего не пишет и ничего не меняет.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrunePlan {
    /// `session_id` из CURRENT.
    pub session_id: String,
    /// Поколение (generation), которое урежем.
    pub generation: String,
    /// Сколько последних ходов сохраняем (копия `opts.keep_turns`).
    pub keep_turns: usize,
    /// Всего tool-записей в чанках checkpoint.
    pub total_tool_entries: u64,
    /// Tool-записи, попадающие под урезание (уже урезанные не считаются).
    pub prunable_entries: u64,
    /// Байты их `content` (канонический JSON исходного content).
    pub prunable_bytes: u64,
    /// Оценка экономии токенов: `prunable_bytes / 4` (допущение из докстринга
    /// крейта: средняя длина токена ~4 байта).
    pub estimated_tokens_saved: u64,
    /// Всего чанков в `manifest.checkpoint.chunks`.
    pub total_chunks: u64,
    /// Чанков, которые придётся переписать (содержат хоть одну урезаемую запись).
    pub chunks_to_rewrite: u64,
}

/// Отчёт о выполненном урезании (факт бэкапа — часть отчёта).
#[derive(Clone, Debug)]
pub struct PruneReport {
    /// Оценка, снятая ДО урезания (для «токены до и после» в UI).
    pub plan: PrunePlan,
    /// Куда легла копия: `<backup_root>/<session_id>-<ts>/`.
    /// `None` — урезать было нечего, бэкап и запись не выполнялись.
    pub backup_dir: Option<PathBuf>,
    /// Сколько новых чанков записано на диск.
    pub new_chunks: u64,
    /// sha256 нового manifest (тело без `\n`); записан в `CURRENT.manifest_sha256`.
    /// `None` — ничего не менялось (no-op).
    pub manifest_sha256: Option<String>,
}

/// Read-only оценка: проверить предусловия и посчитать урезание.
///
/// Ошибки — только предусловия/валидность стора; файлы не меняются.
pub fn plan_prune(dir: &Path, opts: &PruneOpts) -> Result<PrunePlan, PruneError> {
    engine::plan(dir, opts)
}

/// Урезание по протоколу: бэкап → новые чанки → manifest → CURRENT.
///
/// Если план пуст (резать нечего), это no-op без бэкапа —
/// `PruneReport.backup_dir` и `manifest_sha256` будут `None`.
pub fn prune(dir: &Path, opts: &PruneOpts, backup_root: &Path) -> Result<PruneReport, PruneError> {
    engine::prune(dir, opts, backup_root)
}

/// Восстановление сессии из бэкапа (кнопка «Восстановить»).
///
/// Копирует бэкап во временный каталог-сосед и атомарно (rename) меняет
/// местами с `session_dir`, поэтому на диске не бывает недособранного состояния.
pub fn restore(backup_dir: &Path, session_dir: &Path) -> Result<(), PruneError> {
    engine::restore(backup_dir, session_dir)
}

/// Рекурсивно копирует дерево каталогов (сессию) `src` в несуществующий `dst`.
///
/// Файлы — с сохранением прав (`fs::copy`), каталоги — 0700, symlink — отказ.
/// Это и механизм бэкапа/restore, и тест-хелпер для будущего живого гейта
/// `vibe --resume`: копирует указанную реальную сессию в tempdir.
pub fn copy_session_tree(src: &Path, dst: &Path) -> Result<(), PruneError> {
    fsio::copy_tree(src, dst)
}
