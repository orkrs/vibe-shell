//! Тестовые утилиты STORE: фикстуры из `tests/fixtures/vibe` и временные каталоги в `/tmp`.
//!
//! Фикстуры анонимизированы (пути `/home/u/...`, нейтральные имена проектов) и сняты
//! чтением из `~/.vibe`; тесты пишут только в собственный временный каталог.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Каталог фикстур крейта: `crates/vs-store/tests/fixtures/vibe`.
pub(crate) fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vibe")
}

/// Путь к фикстуре по имени.
pub(crate) fn fixture(name: &str) -> PathBuf {
    fixtures_root().join(name)
}

/// Байты фикстуры.
pub(crate) fn fixture_bytes(name: &str) -> Vec<u8> {
    std::fs::read(fixture(name)).unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

/// Временный каталог, удаляемый вместе с тестом.
pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(crate) fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("vs-store-test-{}-{}-{n}", std::process::id(), tag));
        if path.exists() {
            let _ = std::fs::remove_dir_all(&path);
        }
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Временный `vibe_home` с `logs/session/{unified,active}`.
pub(crate) fn make_home(tag: &str) -> TempDir {
    let tmp = TempDir::new(tag);
    std::fs::create_dir_all(tmp.path().join("logs/session/unified")).expect("unified dir");
    std::fs::create_dir_all(tmp.path().join("logs/session/active")).expect("active dir");
    tmp
}

/// Записывает файл, создавая каталоги.
pub(crate) fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create parent dir");
    }
    std::fs::write(path, contents).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

/// Кладёт фикстуру в `<home>/logs/session/unified/<id>/<каноническое имя файла>`.
pub(crate) fn install_fixture(home: &Path, id: &str, fixture_name: &str) -> PathBuf {
    let dest = home
        .join("logs/session/unified")
        .join(id)
        .join(canonical_file_name(fixture_name));
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).expect("create session dir");
    }
    std::fs::copy(fixture(fixture_name), &dest)
        .unwrap_or_else(|e| panic!("copy fixture {fixture_name}: {e}"));
    dest
}

fn canonical_file_name(fixture_name: &str) -> &'static str {
    if fixture_name.starts_with("listing-summary") {
        "listing-summary.json"
    } else if fixture_name.starts_with("meta") {
        "meta.json"
    } else if fixture_name == "subagents-closed.jsonl" {
        "subagents-closed.jsonl"
    } else {
        panic!("unknown fixture kind: {fixture_name}")
    }
}
