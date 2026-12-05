//! Профили экономии (шаг 4 плана MVP, `docs/14-mvp-plan.md` §4): паки, превью,
//! установка с бэкапом и uninstall.
//!
//! Это **единственный** модуль APP, который пишет в `~/.vibe` — и только по
//! явному клику пользователя (команды `profiles_install`/`profiles_uninstall`
//! вызываются исключительно с экрана Profiles). Правила модуля:
//!
//! * **Сначала бэкап, потом запись.** `install` копирует ВСЕ затрагиваемые
//!   файлы в `backup_root/<ts>/` (структура повторяет `~/.vibe`) и пишет
//!   `manifest.json` (какие файлы записаны, sha256 до/после). Любой отказ
//!   на этой фазе — полный отказ: в `~/.vibe` не пишется ни байта,
//!   недописанный бэкап удаляется.
//! * **Uninstall = восстановление из бэкапа** по `manifest.json`: файлы,
//!   которых до установки не было, удаляются; существовавшие — возвращаются
//!   в бэкапную версию. Пустые каталоги (например `prompts/`, созданный
//!   установкой) подчищаются.
//! * **Merge `config.toml`** — разбор TOML и наложение ключей сниппета поверх:
//!   значения сниппета перезаписывают совпадающие ключи, **чужие ключи
//!   сохраняются**, порядок примерно как был (крейт `toml` с фичей
//!   `preserve_order` — она уже есть в графе зависимостей Tauri, новых пакетов
//!   в lock не появляется). Комментарии при этом теряются: превью обязано
//!   об этом предупреждать (и предупреждает последней строкой).
//! * Записи вне `~/.vibe/agents/*.toml`, `~/.vibe/prompts/*.md` и
//!   `~/.vibe/config.toml` нет; пути из манифеста проверяются на
//!   «нормальные» компоненты (никаких `..` и абсолютных путей).
//!
//! Источник паков — каталог `packs/` репозитория (см. `AppConfig::packs_dir`):
//! для dev-сборок путь ищется рядом с бинарём, для установленного приложения —
//! только через `VIBE_SHELL_PACKS_DIR` (упаковка паков в бандл — после MVP).
//!
//! Весь модуль — чистые функции над путями (`ProfilePaths`), поэтому тесты
//! гоняют полный цикл во временном каталоге, не трогая реальный `~/.vibe`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::dto::{BackupDto, PackAgentDto, PackDto, PackPromptDto};

/// Пути, над которыми работает модуль. Явные поля вместо «парочка аргументов»:
/// тесты подставляют временные каталоги, команды — значения из `AppConfig`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfilePaths {
    /// `~/.vibe` — цель записи (только агенты/промпты/config.toml).
    pub vibe_home: PathBuf,
    /// Каталог паков (`packs/` репозитория или `VIBE_SHELL_PACKS_DIR`).
    pub packs_root: PathBuf,
    /// `~/.vibe-shell/backups` — корень бэкапов установки.
    pub backup_root: PathBuf,
}

/// Ошибки профилей. Типизированные (§10.11), без `anyhow`; команды переводят
/// их в `Problem` (см. `commands.rs`).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProfilesError {
    /// Каталога паков нет — экран честно скажет, что ставить нечего.
    #[error("нет каталога паков: {}", .0.display())]
    PacksRootMissing(PathBuf),
    /// Пак с таким именем не найден.
    #[error("пак {pack} не найден в {}", root.display())]
    PackNotFound {
        /// Имя пака из аргумента команды.
        pack: String,
        /// Каталог, в котором искали.
        root: PathBuf,
    },
    /// Пак есть, но содержимое не проходит проверку (битый TOML, нет сниппета).
    #[error("пак {pack}: {reason}")]
    BadPack {
        /// Имя пака.
        pack: String,
        /// Что именно не так.
        reason: String,
    },
    /// Чтение не удалось.
    #[error("не читается {}: {reason}", path.display())]
    Read {
        /// Путь.
        path: PathBuf,
        /// Причина (текст io-ошибки).
        reason: String,
    },
    /// Запись не удалось.
    #[error("не пишется {}: {reason}", path.display())]
    Write {
        /// Путь.
        path: PathBuf,
        /// Причина (текст io-ошибки).
        reason: String,
    },
    /// Существующий `config.toml` не разбирается как TOML — merge молча
    /// портить его нельзя.
    #[error("конфиг {}: {reason}", path.display())]
    BadConfig {
        /// Путь к config.toml.
        path: PathBuf,
        /// Причина (текст ошибки разбора).
        reason: String,
    },
    /// Бэкап не найден или повреждён (нет манифеста, нет файла из манифеста).
    #[error("бэкап {ts}: {reason}")]
    BadBackup {
        /// Имя каталога бэкапа (ts).
        ts: String,
        /// Причина.
        reason: String,
    },
}

// ── манифест бэкапа ────────────────────────────────────────────────────────

/// `manifest.json` внутри каталога бэкапа: что установка собиралась изменить.
///
/// `target` — путь **относительно** `~/.vibe` (например `agents/scout.toml`);
/// копия бэкапа лежит в каталоге бэкапа по тому же относительному пути.
/// У файлов, которых до установки не было (`existed == false`), копии нет —
/// uninstall их удаляет.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Имя каталога бэкапа (то же, что выбирает uninstall).
    pub ts: String,
    /// Какой пак ставился.
    pub pack: String,
    /// Момент установки, unix-миллисекунды.
    pub created_at_ms: u64,
    /// Файлы, затронутые установкой, в порядке записи.
    pub files: Vec<ManifestFile>,
}

/// Один файл манифеста.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestFile {
    /// Путь относительно `~/.vibe` (только нормальные компоненты).
    pub target: String,
    /// Был ли файл до установки.
    pub existed: bool,
    /// sha256 до установки (`null`, если файла не было).
    pub sha256_before: Option<String>,
    /// sha256 содержимого, записанного установкой.
    pub sha256_after: String,
}

// ── структуры установки ───────────────────────────────────────────────────

/// Статус файла для превью и маркеров diff (не только цвет: маркер + слово).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileStatus {
    /// Файла нет — будет создан, маркер `+`.
    New,
    /// Файл есть и отличается — будет заменён, маркер `~`.
    Modified,
    /// Совпадает байт-в-байт — не тронем, маркер `=`.
    Unchanged,
}

impl FileStatus {
    /// Маркер строки превью (a11y: различие не только цветом).
    #[must_use]
    fn marker(self) -> char {
        match self {
            Self::New => '+',
            Self::Modified => '~',
            Self::Unchanged => '=',
        }
    }

    /// Слово статуса в строке превью.
    #[must_use]
    fn word(self) -> &'static str {
        match self {
            Self::New => "NEW",
            Self::Modified => "MODIFIED",
            Self::Unchanged => "UNCHANGED",
        }
    }
}

/// Изменение одного ключа конфига (для секции config.toml в превью).
#[derive(Clone, Debug, PartialEq, Eq)]
struct KeyChange {
    /// Путь ключа точками: `tools.bash.max_output_bytes`.
    dotted: String,
    status: FileStatus,
    /// Значение до установки (`None` — ключ новый).
    before: Option<String>,
    /// Значение из сниппета.
    after: String,
}

/// Загруженный пак: файлы источники и их цели (относительно `~/.vibe`).
#[derive(Clone, Debug)]
struct LoadedPack {
    /// Имя пака (имя каталога).
    name: String,
    /// `(rel, source)`: агенты и промпты.
    entries: Vec<(String, PathBuf)>,
    /// Путь `config-snippet.toml` (цель — merge в `config.toml`).
    snippet: PathBuf,
}

// ── чтение паков ───────────────────────────────────────────────────────────

/// Каталоги паков: только простые имена (без разделителей, `.`, `..`, NUL).
fn safe_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', '\0']) && name != "." && name != ".."
}

/// `true` для относительного пути без `..`/`.`/пустых частей (манифест,
/// имена файлов пака): защита от выхода за `~/.vibe` и абсолютных путей.
fn safe_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.contains(['\\', '\0'])
        && !rel.starts_with('/')
        && rel
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn read_required(path: &Path) -> Result<Vec<u8>, ProfilesError> {
    fs::read(path).map_err(|err| ProfilesError::Read {
        path: path.to_path_buf(),
        reason: err.to_string(),
    })
}

fn read_text_required(path: &Path) -> Result<String, ProfilesError> {
    // Пак и конфиг в репо — UTF-8; lossy-чтение скрыло бы битые файлы.
    String::from_utf8(read_required(path)?).map_err(|_| ProfilesError::Read {
        path: path.to_path_buf(),
        reason: "не UTF-8".to_string(),
    })
}

/// Имена файлов каталога с данным расширением, отсортированные.
fn list_dir(dir: &Path, ext: &str) -> Result<Vec<PathBuf>, ProfilesError> {
    let entries = fs::read_dir(dir).map_err(|err| ProfilesError::Read {
        path: dir.to_path_buf(),
        reason: err.to_string(),
    })?;
    let mut names = Vec::new();
    for entry in entries {
        let path = entry
            .map_err(|err| ProfilesError::Read {
                path: dir.to_path_buf(),
                reason: err.to_string(),
            })?
            .path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some(ext) {
            names.push(path);
        }
    }
    names.sort();
    Ok(names)
}

/// Загружает структуру пака: агенты, промпты и сниппет. Агент без промпта —
/// норм (промпт подключается ключом `system_prompt_id`), сниппет обязателен:
/// без него merge — не merge.
fn load_pack(paths: &ProfilePaths, pack: &str) -> Result<LoadedPack, ProfilesError> {
    if !safe_name(pack) {
        return Err(ProfilesError::PackNotFound {
            pack: pack.to_string(),
            root: paths.packs_root.clone(),
        });
    }
    let root = paths.packs_root.join(pack);
    if !root.is_dir() {
        return Err(ProfilesError::PackNotFound {
            pack: pack.to_string(),
            root: paths.packs_root.clone(),
        });
    }
    let mut entries = Vec::new();
    for path in list_dir(&root.join("agents"), "toml")? {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| ProfilesError::BadPack {
                pack: pack.to_string(),
                reason: format!("имя файла агента не UTF-8: {}", path.display()),
            })?
            .to_string();
        entries.push((format!("agents/{stem}.toml"), path));
    }
    for path in list_dir(&root.join("prompts"), "md")? {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| ProfilesError::BadPack {
                pack: pack.to_string(),
                reason: format!("имя файла промпта не UTF-8: {}", path.display()),
            })?
            .to_string();
        entries.push((format!("prompts/{stem}.md"), path));
    }
    let snippet = root.join("config-snippet.toml");
    if !snippet.is_file() {
        return Err(ProfilesError::BadPack {
            pack: pack.to_string(),
            reason: "нет config-snippet.toml".to_string(),
        });
    }
    Ok(LoadedPack {
        name: pack.to_string(),
        entries,
        snippet,
    })
}

/// Первый абзац README без заголовков — «что это за пак» для карточки экрана.
fn read_about(pack_root: &Path) -> String {
    let readme = pack_root.join("README.md");
    let Ok(text) = fs::read_to_string(&readme) else {
        return String::new();
    };
    let paragraph: Vec<&str> = text
        .lines()
        .skip_while(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
        .take_while(|line| !line.trim().is_empty())
        .collect();
    if paragraph.is_empty() {
        return String::new();
    }
    paragraph.join(" ").trim().to_string()
    // Имя пака в карточке и так есть; `pack` здесь только для сообщений об ошибке.
}

/// Список паков для экрана Profiles. Ошибка разбора одного пака валит весь
/// список: паки в репо проходят `scripts/check-packs.sh`, а тихо пропустить
/// битый пак — показать неполную правду.
pub fn list_packs(paths: &ProfilePaths) -> Result<Vec<PackDto>, ProfilesError> {
    if !paths.packs_root.is_dir() {
        return Err(ProfilesError::PacksRootMissing(paths.packs_root.clone()));
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(&paths.packs_root).map_err(|err| ProfilesError::Read {
        path: paths.packs_root.clone(),
        reason: err.to_string(),
    })? {
        let path = entry
            .map_err(|err| ProfilesError::Read {
                path: paths.packs_root.clone(),
                reason: err.to_string(),
            })?
            .path();
        if path.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                names.push(name.to_string());
            }
        }
    }
    names.sort();

    let mut packs = Vec::new();
    for name in names {
        let pack_root = paths.packs_root.join(&name);
        let mut agents = Vec::new();
        for path in list_dir(&pack_root.join("agents"), "toml")? {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            let text = read_text_required(&path)?;
            let table = table_from_str(&text).map_err(|reason| ProfilesError::BadPack {
                pack: name.clone(),
                reason,
            })?;
            let string_of = |key: &str| -> String {
                table
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            agents.push(PackAgentDto {
                name: stem.clone(),
                display_name: if string_of("display_name").is_empty() {
                    stem
                } else {
                    string_of("display_name")
                },
                description: string_of("description"),
            });
        }
        let prompts = list_dir(&pack_root.join("prompts"), "md")?
            .into_iter()
            .map(|path| PackPromptDto {
                id: path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_string(),
            })
            .collect();
        packs.push(PackDto {
            about: read_about(&pack_root),
            snippet: read_text_required(&pack_root.join("config-snippet.toml"))?,
            name,
            agents,
            prompts,
        });
    }
    Ok(packs)
}

/// Ответ `profiles_pack` одной функцией: паки + бэкапы (команда остаётся
/// тонкой обёрткой — «одна команда = один вызов», как у `AppCore`-команд).
pub fn listing(paths: &ProfilePaths) -> Result<crate::dto::ProfilesDto, ProfilesError> {
    Ok(crate::dto::ProfilesDto {
        packs: list_packs(paths)?,
        backups: list_backups(paths),
    })
}

/// Список бэкапов (новые сверху). Битые каталоги без манифеста пропускаются:
/// список не должен падать из-за мусора, но и восстановить по ним нельзя.
pub fn list_backups(paths: &ProfilePaths) -> Vec<BackupDto> {
    let Ok(entries) = fs::read_dir(&paths.backup_root) else {
        return Vec::new();
    };
    let mut backups = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(ts) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(text) = fs::read_to_string(path.join("manifest.json")) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<Manifest>(&text) else {
            continue;
        };
        backups.push(BackupDto {
            ts: ts.to_string(),
            pack: manifest.pack,
            created_at_ms: manifest.created_at_ms,
            files: manifest.files.into_iter().map(|f| f.target).collect(),
        });
    }
    backups.sort_by(|a, b| b.ts.cmp(&a.ts));
    backups
}

// ── TOML: merge и превью ключей ────────────────────────────────────────────

fn table_from_str(text: &str) -> Result<Table, String> {
    text.parse::<Table>()
        .map_err(|err| format!("не разбирается как TOML: {err}"))
}

/// Накладывает ключи сниппета поверх конфига. Совпадающие ключи перезаписываются,
/// таблицы сливаются рекурсивно, **чужие ключи сохраняются**, порядок — как был
/// (`preserve_order`: существующие ключи на месте, новые — в конец).
fn merge_tables(base: &mut Table, overlay: &Table) {
    for (key, value) in overlay {
        match (base.get_mut(key), value) {
            (Some(Value::Table(base_sub)), Value::Table(overlay_sub)) => {
                merge_tables(base_sub, overlay_sub);
            }
            _ => {
                base.insert(key.clone(), value.clone());
            }
        }
    }
}

/// Разбирает текущий `config.toml`; `Ok(None)` — файла нет (будет создан).
/// Битый TOML — `BadConfig`: merge поверх непонятного файла не делаем.
fn parse_current_config(vibe_home: &Path) -> Result<Option<Table>, ProfilesError> {
    let path = vibe_home.join("config.toml");
    if !path.is_file() {
        return Ok(None);
    }
    let text = read_text_required(&path)?;
    Some(table_from_str(&text))
        .transpose()
        .map_err(|reason| ProfilesError::BadConfig {
            path: path.clone(),
            reason,
        })
}

/// Merge сниппета в текущий конфиг: текст для записи.
fn merge_config(current: Option<&Table>, snippet: &Table) -> Result<String, ProfilesError> {
    let mut merged = current.cloned().unwrap_or_default();
    merge_tables(&mut merged, snippet);
    toml::to_string(&merged).map_err(|err| ProfilesError::Write {
        // Название пути здесь условно: текст ещё никуда не пишется.
        path: PathBuf::from("config.toml"),
        reason: format!("не собирается в TOML: {err}"),
    })
}

/// Значение в одну строку и не длиннее 72 символов — превью читается в UI.
fn render_value(value: &Value) -> String {
    let one_line: String = value
        .to_string()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if one_line.chars().count() > 72 {
        let head: String = one_line.chars().take(72).collect();
        format!("{head}…")
    } else {
        one_line
    }
}

/// Листовые ключи сниппета: новый / изменится / тот же. Сравнение — по
/// отрендеренному значению (достаточно для превью и дешевле, чем дерево).
fn snippet_changes(base: Option<&Table>, snippet: &Table) -> Vec<KeyChange> {
    let mut changes = Vec::new();
    walk_changes(base, snippet, "", &mut changes);
    changes
}

fn walk_changes(base: Option<&Table>, overlay: &Table, prefix: &str, out: &mut Vec<KeyChange>) {
    for (key, value) in overlay {
        let dotted = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        if let Value::Table(sub) = value {
            let sub_base = base.and_then(|b| b.get(key)).and_then(Value::as_table);
            walk_changes(sub_base, sub, &dotted, out);
            continue;
        }
        let after = render_value(value);
        let before = base.and_then(|b| b.get(key)).map(render_value);
        let status = match &before {
            None => FileStatus::New,
            Some(old) if *old == after => FileStatus::Unchanged,
            Some(_) => FileStatus::Modified,
        };
        out.push(KeyChange {
            dotted,
            status,
            before,
            after,
        });
    }
}

// ── превью ─────────────────────────────────────────────────────────────────

/// Diff-подобное превью установки пака: построчный текст с маркерами
/// `[+]`/`[~]`/`[=]` (NEW/MODIFIED/UNCHANGED). Фронт рисует его моноширинно
/// и раскрашивает по маркеру — маркер виден и без цвета.
pub fn preview(paths: &ProfilePaths, pack: &str) -> Result<String, ProfilesError> {
    let loaded = load_pack(paths, pack)?;
    let mut lines = vec![format!(
        "Пак {} — что изменится в {}:",
        loaded.name,
        paths.vibe_home.display()
    )];
    for (rel, source) in &loaded.entries {
        let target = paths.vibe_home.join(rel);
        let status = if !target.is_file() {
            FileStatus::New
        } else {
            let pack_bytes = read_required(source)?;
            let current_bytes = read_required(&target)?;
            if pack_bytes == current_bytes {
                FileStatus::Unchanged
            } else {
                FileStatus::Modified
            }
        };
        lines.push(file_line(status, rel));
    }

    // Секция config.toml: какие ключи изменятся, какие останутся.
    let current = parse_current_config(&paths.vibe_home)?;
    let snippet_text = read_text_required(&loaded.snippet)?;
    let snippet = table_from_str(&snippet_text).map_err(|reason| ProfilesError::BadPack {
        pack: loaded.name.clone(),
        reason: format!("config-snippet.toml: {reason}"),
    })?;
    if current.is_none() {
        lines.push("  config.toml — файла нет, будет создан из сниппета:".to_string());
    } else {
        lines.push("  config.toml — merge с config-snippet.toml:".to_string());
    }
    for change in snippet_changes(current.as_ref(), &snippet) {
        match change.status {
            FileStatus::New => lines.push(file_line(FileStatus::New, &change.dotted)),
            FileStatus::Unchanged => lines.push(file_line(FileStatus::Unchanged, &change.dotted)),
            FileStatus::Modified => lines.push(format!(
                "  [{}] {:<9} {}: {} → {}",
                FileStatus::Modified.marker(),
                FileStatus::Modified.word(),
                change.dotted,
                change.before.unwrap_or_default(),
                change.after
            )),
        }
    }
    // Обязательное предупреждение (план §4): merge теряет комментарии.
    lines.push(
        "  Внимание: config.toml переписывается целиком — комментарии в нём теряются.".to_string(),
    );
    Ok(lines.join("\n"))
}

fn file_line(status: FileStatus, rel: &str) -> String {
    format!("  [{}] {:<9} {}", status.marker(), status.word(), rel)
}

// ── sha256 (контрольные суммы манифеста) ──────────────────────────────────

/// sha256 в hex для манифеста. Сторонний крейт не подключаем — алгоритм
/// стандартный (FIPS 180-4), для контрольных сумм этого достаточно; тесты
/// сверяют с эталонными векторами.
fn sha256_hex(bytes: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    // Паддинг: 0x80, нули до 56 по модулю 64, длина в битах big-endian.
    let mut msg = bytes.to_vec();
    let bit_len = u64::try_from(bytes.len()).unwrap_or(u64::MAX) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let (blocks, _) = msg.as_chunks::<64>();
    for block in blocks {
        let mut w = [0u32; 64];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d) = (h[0], h[1], h[2], h[3]);
        let (mut e, mut f, mut g, mut hh) = (h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}

// ── время ──────────────────────────────────────────────────────────────────

/// Дни юканонической эпохи → (год, месяц, день) UTC (алгоритм Говарда Хиннанта).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}

/// Имя каталога бэкапа: `YYYYMMDDTHHMMSSZ-<millis>` (сортируется и читается).
#[must_use]
pub fn backup_ts_from_ms(unix_ms: u128) -> String {
    let secs = (unix_ms / 1000) as i64;
    let millis = (unix_ms % 1000) as u64;
    let days = secs.div_euclid(86_400);
    let time = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z-{millis:03}",
        year,
        month,
        day,
        time / 3600,
        (time / 60) % 60,
        time % 60
    )
}

/// Свежее уникальное имя бэкапа: при коллизии (две установки в одну миллисекунду)
/// добавляет суффикс-счётчик.
fn fresh_backup_ts(backup_root: &Path) -> String {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let base = backup_ts_from_ms(now_ms);
    let mut candidate = base.clone();
    let mut attempt = 1;
    while backup_root.join(&candidate).exists() {
        attempt += 1;
        candidate = format!("{base}-{attempt}");
    }
    candidate
}

// ── запись ─────────────────────────────────────────────────────────────────

/// Запись «во временному файлу + rename»: файл либо старый, либо новый целиком,
/// без усечённых посередине состояний.
fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), ProfilesError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| ProfilesError::Write {
            path: parent.to_path_buf(),
            reason: err.to_string(),
        })?;
    }
    let tmp = path.with_file_name(format!(
        "{}.vibe-shell.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
    ));
    fs::write(&tmp, bytes).map_err(|err| ProfilesError::Write {
        path: tmp.clone(),
        reason: err.to_string(),
    })?;
    fs::rename(&tmp, path).map_err(|err| ProfilesError::Write {
        path: path.to_path_buf(),
        reason: err.to_string(),
    })
}

/// Удаляет пустые каталоги от `dir` вверх до `stop` (не включая `stop`):
/// после uninstall пустой `prompts/`, созданный установкой, не должен остаться.
fn prune_empty_dirs(dir: &Path, stop: &Path) {
    let mut current = Some(dir);
    while let Some(d) = current {
        if d == stop || fs::remove_dir(d).is_err() {
            break;
        }
        current = d.parent();
    }
}

/// Запланированная запись: цель относительно `~/.vibe` и новое содержимое.
struct PlannedFile {
    rel: String,
    content: Vec<u8>,
}

/// Установка пака. Атомарность — на уровне фаз: **сначала** бэкап всех
/// затрагиваемых файлов и манифест, и только потом запись в `~/.vibe`.
/// Отказ на фазе бэкапа — полный отказ (в `~/.vibe` не пишем ничего).
/// Возвращает имя созданного бэкапа (ts) — его показывает UI.
pub fn install(paths: &ProfilePaths, pack: &str) -> Result<String, ProfilesError> {
    let loaded = load_pack(paths, pack)?;

    // ── план: содержимое каждого файла готовится ДО первой записи ──
    let mut planned = Vec::new();
    for (rel, source) in &loaded.entries {
        if !safe_rel(rel) {
            return Err(ProfilesError::BadPack {
                pack: loaded.name.clone(),
                reason: format!("небезопасное имя файла в паке: {rel}"),
            });
        }
        planned.push(PlannedFile {
            rel: rel.clone(),
            content: read_required(source)?,
        });
    }
    let snippet_text = read_text_required(&loaded.snippet)?;
    let snippet = table_from_str(&snippet_text).map_err(|reason| ProfilesError::BadPack {
        pack: loaded.name.clone(),
        reason: format!("config-snippet.toml: {reason}"),
    })?;
    let current = parse_current_config(&paths.vibe_home)?;
    let merged = merge_config(current.as_ref(), &snippet)?;
    planned.push(PlannedFile {
        rel: "config.toml".to_string(),
        content: merged.into_bytes(),
    });

    // ── фаза 1: бэкап. Любая ошибка — недописанный бэкап удаляем,
    //    в ~/.vibe не записано ничего. ──
    let ts = fresh_backup_ts(&paths.backup_root);
    let backup_dir = paths.backup_root.join(&ts);
    let created_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default();
    let manifest = match backup_phase(
        paths,
        &backup_dir,
        &loaded.name,
        ts.clone(),
        created_ms,
        &planned,
    ) {
        Ok(manifest) => manifest,
        Err(err) => {
            let _ = fs::remove_dir_all(&backup_dir);
            return Err(err);
        }
    };
    if let Err(err) = serde_json::to_string_pretty(&manifest)
        .map_err(|err| ProfilesError::Write {
            path: backup_dir.join("manifest.json"),
            reason: err.to_string(),
        })
        .and_then(|json| atomic_write(&backup_dir.join("manifest.json"), json.as_bytes()))
    {
        let _ = fs::remove_dir_all(&backup_dir);
        return Err(err);
    }

    // ── фаза 2: запись в ~/.vibe (только теперь) ──
    for file in &planned {
        atomic_write(&paths.vibe_home.join(&file.rel), &file.content)?;
    }
    Ok(ts)
}

/// Копирует существующие затрагиваемые файлы в каталог бэкапа и собирает
/// манифест с sha256 до/после. Ничего не пишет в `~/.vibe`.
fn backup_phase(
    paths: &ProfilePaths,
    backup_dir: &Path,
    pack: &str,
    ts: String,
    created_ms: u64,
    planned: &[PlannedFile],
) -> Result<Manifest, ProfilesError> {
    fs::create_dir_all(backup_dir).map_err(|err| ProfilesError::Write {
        path: backup_dir.to_path_buf(),
        reason: err.to_string(),
    })?;
    let mut files = Vec::new();
    for file in planned {
        let target = paths.vibe_home.join(&file.rel);
        let (existed, sha_before) = if target.is_file() {
            let bytes = read_required(&target)?;
            let sha = sha256_hex(&bytes);
            let copy = backup_dir.join(&file.rel);
            if let Some(parent) = copy.parent() {
                fs::create_dir_all(parent).map_err(|err| ProfilesError::Write {
                    path: parent.to_path_buf(),
                    reason: err.to_string(),
                })?;
            }
            fs::write(&copy, &bytes).map_err(|err| ProfilesError::Write {
                path: copy,
                reason: err.to_string(),
            })?;
            (true, Some(sha))
        } else {
            (false, None)
        };
        files.push(ManifestFile {
            target: file.rel.clone(),
            existed,
            sha256_before: sha_before,
            sha256_after: sha256_hex(&file.content),
        });
    }
    Ok(Manifest {
        ts,
        pack: pack.to_string(),
        created_at_ms: created_ms,
        files,
    })
}

/// Восстановление из бэкапа `<ts>`: существовавшие файлы возвращаются в
/// бэкапную версию, созданные установкой — удаляются. Трогаются **только**
/// файлы из манифеста.
pub fn uninstall(paths: &ProfilePaths, ts: &str) -> Result<(), ProfilesError> {
    if !safe_name(ts) {
        return Err(ProfilesError::BadBackup {
            ts: ts.to_string(),
            reason: "недопустимое имя бэкапа".to_string(),
        });
    }
    let backup_dir = paths.backup_root.join(ts);
    if !backup_dir.is_dir() {
        return Err(ProfilesError::BadBackup {
            ts: ts.to_string(),
            reason: format!("каталог не найден: {}", backup_dir.display()),
        });
    }
    let manifest_text =
        read_text_required(&backup_dir.join("manifest.json")).map_err(|err| match err {
            ProfilesError::Read {
                path,
                reason: source,
            } => ProfilesError::BadBackup {
                ts: ts.to_string(),
                reason: format!("нет manifest.json ({source}: {})", path.display()),
            },
            other => other,
        })?;
    let manifest: Manifest =
        serde_json::from_str(&manifest_text).map_err(|err| ProfilesError::BadBackup {
            ts: ts.to_string(),
            reason: format!("manifest.json не разбирается: {err}"),
        })?;

    // Сначала читаем всё, что будем писать/удалять: частичное восстановление
    // из битого бэкапа хуже, чем честный отказ.
    let mut restores: Vec<(String, Vec<u8>)> = Vec::new();
    let mut deletes: Vec<String> = Vec::new();
    for file in &manifest.files {
        if !safe_rel(&file.target) {
            return Err(ProfilesError::BadBackup {
                ts: ts.to_string(),
                reason: format!("небезопасный путь в манифесте: {}", file.target),
            });
        }
        if file.existed {
            let copy = backup_dir.join(&file.target);
            restores.push((
                file.target.clone(),
                read_required(&copy).map_err(|err| ProfilesError::BadBackup {
                    ts: ts.to_string(),
                    reason: format!("нет бэкапной копии {}: {}", copy.display(), err),
                })?,
            ));
        } else {
            deletes.push(file.target.clone());
        }
    }

    for (rel, bytes) in restores {
        atomic_write(&paths.vibe_home.join(&rel), &bytes)?;
    }
    for rel in deletes {
        let target = paths.vibe_home.join(&rel);
        if target.is_file() {
            fs::remove_file(&target).map_err(|err| ProfilesError::Write {
                path: target.clone(),
                reason: err.to_string(),
            })?;
        }
        if let Some(parent) = target.parent() {
            prune_empty_dirs(parent, &paths.vibe_home);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Уникальный временный каталог: `std::env::temp_dir` + pid + счётчик
    /// (сторонних крейтов не подключаем — как просила задача).
    fn temp_root(label: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "vs-app-profiles-{}-{}-{n}",
            label,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("временный каталог");
        dir
    }

    fn write_file(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().expect("родитель")).expect("каталог");
        fs::write(path, text).expect("файл");
    }

    /// Минимальный пак «demo»: агент, промпт, сниппет.
    fn make_pack(paths: &ProfilePaths) {
        let pack = paths.packs_root.join("demo");
        write_file(&pack, "agents/scout.toml", "agent_type = \"subagent\"\n");
        write_file(&pack, "prompts/scout.md", "будь краток\n");
        write_file(
            &pack,
            "config-snippet.toml",
            "disabled_tools = [\"powershell\"]\n\n[tools.bash]\nmax_output_bytes = 8000\n",
        );
        write_file(
            &pack,
            "README.md",
            "# Demo\n\nДемо-пак для тестов установки.\n",
        );
    }

    fn paths(root: &Path) -> ProfilePaths {
        ProfilePaths {
            vibe_home: root.join("vibe"),
            packs_root: root.join("packs"),
            backup_root: root.join("vibe-shell").join("backups"),
        }
    }

    // ── sha256: эталонные векторы FIPS 180-4 ────────────────────────

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // Больше одного блока (64 байта).
        assert_eq!(
            sha256_hex(b"The quick brown fox jumps over the lazy dog"),
            "d7a8fbb307d7809469ca9abcb0082e4f8d5651e46d3cdb762d02d0bf37c9e592"
        );
    }

    // ── время ──────────────────────────────────────────────────────

    #[test]
    fn civil_from_days_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_792), (2026, 12, 5));
    }

    #[test]
    fn backup_ts_format_is_sortable_and_readable() {
        // 2026-12-05T12:00:00.123Z → читаемое имя, сортируемое по строке.
        let ms = 1_796_472_000_123u128;
        assert_eq!(backup_ts_from_ms(ms), "20261205T120000Z-123");
        assert!(backup_ts_from_ms(ms) < backup_ts_from_ms(ms + 1000));
    }

    // ── merge ──────────────────────────────────────────────────────

    #[test]
    fn merge_preserves_foreign_keys_and_order() {
        let current = table_from_str(
            "active_model = \"mistral-large-4-0\"\n\n[tools.bash]\nmax_output_bytes = 65536\n\n[user]\nname = \"ada\"\n",
        )
        .expect("base");
        let snippet = table_from_str(
            "disabled_tools = [\"powershell\"]\n\n[tools.bash]\nmax_output_bytes = 8000\n",
        )
        .expect("snippet");
        let merged = merge_config(Some(&current), &snippet).expect("merge");
        // Сниппет: новое значение + новый ключ.
        assert!(merged.contains("max_output_bytes = 8000"));
        assert!(merged.contains("disabled_tools"));
        // Чужие ключи сохранены.
        assert!(merged.contains("active_model = \"mistral-large-4-0\""));
        assert!(merged.contains("[user]"));
        assert!(merged.contains("name = \"ada\""));
        // Порядок примерно как был: active_model остался до [tools.bash].
        let top = merged.find("active_model").expect("active_model есть");
        let bash = merged.find("[tools.bash]").expect("tools.bash есть");
        let user = merged.find("[user]").expect("user есть");
        assert!(top < bash && bash < user);
        // Старое значение затерто.
        assert!(!merged.contains("65536"));
    }

    #[test]
    fn merge_into_missing_config_creates_snippet_only() {
        let snippet = table_from_str("[tools.bash]\nmax_output_bytes = 8000\n").expect("snippet");
        let merged = merge_config(None, &snippet).expect("merge");
        assert_eq!(merged, "[tools.bash]\nmax_output_bytes = 8000\n");
    }

    #[test]
    fn parse_current_config_rejects_broken_toml() {
        let root = temp_root("badcfg");
        let p = paths(&root);
        write_file(&p.vibe_home, "config.toml", "active_model = \"unclosed\n");
        let err = parse_current_config(&p.vibe_home).expect_err("битый конфиг");
        assert!(matches!(err, ProfilesError::BadConfig { .. }));
        assert!(err.to_string().contains("config.toml"));
    }

    // ── превью ─────────────────────────────────────────────────────

    #[test]
    fn preview_marks_new_modified_unchanged() {
        let root = temp_root("preview");
        let p = paths(&root);
        make_pack(&p);
        // Существующий агент с другим содержимым и совпадающий промпт.
        write_file(
            &p.vibe_home,
            "agents/scout.toml",
            "agent_type = \"agent\"\n",
        );
        write_file(&p.vibe_home, "prompts/scout.md", "будь краток\n");
        // В config.toml: один ключ изменится, другой не тронется.
        write_file(
            &p.vibe_home,
            "config.toml",
            "[tools.bash]\nmax_output_bytes = 65536\n\n[user]\nname = \"ada\"\n",
        );

        let text = preview(&p, "demo").expect("превью");
        assert!(text.contains("[+] NEW"), "нет строки NEW: {text}");
        assert!(text.contains("[~] MODIFIED"), "нет строки MODIFIED: {text}");
        assert!(
            text.contains("[=] UNCHANGED"),
            "нет строки UNCHANGED: {text}"
        );
        // config: изменённый ключ со старым и новым значением; чужие ключи
        // (user.name) в diff не попадают — их установка не трогает.
        assert!(
            text.contains("tools.bash.max_output_bytes: 65536 → 8000"),
            "{text}"
        );
        assert!(!text.contains("user.name"), "{text}");
        // В превью нет ни одного файла со статусом UNCHANGED? Есть — промпт.
        assert!(text.contains("[=] UNCHANGED prompts/scout.md"), "{text}");
        // Предупреждение про комментарии обязано быть в превью.
        assert!(text.contains("комментарии"), "нет предупреждения: {text}");
    }

    // ── полный цикл install/uninstall ──────────────────────────────

    #[test]
    fn install_then_uninstall_restores_vibe_home() {
        let root = temp_root("cycle");
        let p = paths(&root);
        make_pack(&p);
        // До установки: свой scout (другой вариант), свой оркестратор
        // и чужой ключ в конфиге; промпта ещё нет.
        write_file(
            &p.vibe_home,
            "agents/scout.toml",
            "agent_type = \"agent\"\n",
        );
        write_file(&p.vibe_home, "agents/orchestrator.toml", "old = 1\n");
        write_file(
            &p.vibe_home,
            "config.toml",
            "# мой комментарий\nactive_model = \"mistral-large-4-0\"\n",
        );
        let before_config = fs::read_to_string(p.vibe_home.join("config.toml")).expect("конфиг до");

        let ts = install(&p, "demo").expect("установка");
        let backup_dir = p.backup_root.join(&ts);
        assert!(backup_dir.is_dir(), "каталог бэкапа создан");

        // Установлено: файлы пака записаны, конфиг слит.
        assert_eq!(
            fs::read_to_string(p.vibe_home.join("agents/scout.toml")).expect("scout"),
            "agent_type = \"subagent\"\n"
        );
        assert!(p.vibe_home.join("prompts/scout.md").is_file());
        let merged = fs::read_to_string(p.vibe_home.join("config.toml")).expect("конфиг");
        assert!(merged.contains("active_model = \"mistral-large-4-0\""));
        assert!(merged.contains("max_output_bytes = 8000"));
        assert!(!merged.contains("мой комментарий"), "комментарии теряются");

        // Манифест: ровно три затронутых файла, sha256 до/после заполнены.
        let manifest: Manifest = serde_json::from_str(
            &fs::read_to_string(backup_dir.join("manifest.json")).expect("manifest"),
        )
        .expect("манифест");
        assert_eq!(manifest.pack, "demo");
        assert_eq!(manifest.ts, ts);
        assert_eq!(manifest.files.len(), 3);
        // Чужой файл (orchestrator) установкой не трогается и в манифест не входит.
        assert!(manifest
            .files
            .iter()
            .all(|f| f.target != "agents/orchestrator.toml"));
        let scout = manifest
            .files
            .iter()
            .find(|f| f.target == "agents/scout.toml")
            .expect("scout в манифесте");
        assert!(scout.existed);
        assert_eq!(
            scout.sha256_before,
            Some(sha256_hex(b"agent_type = \"agent\"\n"))
        );
        assert_eq!(
            scout.sha256_after,
            sha256_hex(b"agent_type = \"subagent\"\n")
        );
        let prompt = manifest
            .files
            .iter()
            .find(|f| f.target == "prompts/scout.md")
            .expect("промпт в манифесте");
        assert!(!prompt.existed);
        assert_eq!(prompt.sha256_before, None);
        let config = manifest
            .files
            .iter()
            .find(|f| f.target == "config.toml")
            .expect("конфиг в манифесте");
        assert!(config.existed);
        // Бэкапные копии лежат по тем же относительным путям.
        assert!(backup_dir.join("config.toml").is_file());
        assert!(backup_dir.join("agents/scout.toml").is_file());

        // Uninstall: конфиг и scout возвращены, созданные файлы удалены.
        uninstall(&p, &ts).expect("восстановление");
        assert_eq!(
            fs::read_to_string(p.vibe_home.join("config.toml")).expect("конфиг после"),
            before_config
        );
        assert_eq!(
            fs::read_to_string(p.vibe_home.join("agents/scout.toml")).expect("scout после"),
            "agent_type = \"agent\"\n"
        );
        assert_eq!(
            fs::read_to_string(p.vibe_home.join("agents/orchestrator.toml"))
                .expect("оркестратор не тронут"),
            "old = 1\n"
        );
        assert!(
            !p.vibe_home.join("prompts/scout.md").exists(),
            "промпт удалён"
        );
        assert!(
            !p.vibe_home.join("prompts").exists(),
            "пустой prompts/ подчищен"
        );
        // Бэкап остаётся (история восстановлений), в списке он виден.
        assert!(backup_dir.join("manifest.json").is_file());
    }

    #[test]
    fn install_into_empty_vibe_home_and_uninstall_removes_all() {
        let root = temp_root("empty");
        let p = paths(&root);
        make_pack(&p);
        let ts = install(&p, "demo").expect("установка в пустой ~/.vibe");
        assert!(p.vibe_home.join("agents/scout.toml").is_file());
        assert!(p.vibe_home.join("prompts/scout.md").is_file());
        assert!(p.vibe_home.join("config.toml").is_file());

        uninstall(&p, &ts).expect("восстановление");
        assert!(!p.vibe_home.join("agents/scout.toml").exists());
        assert!(!p.vibe_home.join("prompts/scout.md").exists());
        // config.toml создан установкой — удалён; agents/ и prompts/ подчищены.
        assert!(!p.vibe_home.join("config.toml").exists());
        assert!(!p.vibe_home.join("agents").exists());
        assert!(!p.vibe_home.join("prompts").exists());
    }

    // ── отказ при неудачном бэкапе ─────────────────────────────────

    #[test]
    fn install_fails_without_backup_and_writes_nothing() {
        let root = temp_root("nobackup");
        let p = paths(&root);
        make_pack(&p);
        write_file(&p.vibe_home, "config.toml", "active_model = \"x\"\n");
        // Портим корень бэкапов: путь занят файлом → create_dir_all упадёт.
        let backups_parent = p
            .backup_root
            .parent()
            .expect("родитель backups")
            .to_path_buf();
        fs::create_dir_all(&backups_parent).expect("родитель");
        fs::write(backups_parent.join("backups"), b"file").expect("файл-заглушка");

        let err = install(&p, "demo").expect_err("бэкап невозможен");
        assert!(matches!(err, ProfilesError::Write { .. }), "{err}");
        // В ~/.vibe не записано ничего: конфиг нетронут, файлов пака нет.
        assert_eq!(
            fs::read_to_string(p.vibe_home.join("config.toml")).expect("конфиг цел"),
            "active_model = \"x\"\n"
        );
        assert!(!p.vibe_home.join("agents/scout.toml").exists());
        assert!(!p.vibe_home.join("prompts/scout.md").exists());
    }

    #[test]
    fn install_rejects_broken_snippet_before_any_write() {
        let root = temp_root("badsnippet");
        let p = paths(&root);
        make_pack(&p);
        write_file(
            &p.packs_root.join("demo"),
            "config-snippet.toml",
            "disabled_tools = [\"unclosed\n",
        );
        write_file(&p.vibe_home, "config.toml", "active_model = \"x\"\n");
        let err = install(&p, "demo").expect_err("битый сниппет");
        assert!(matches!(err, ProfilesError::BadPack { .. }), "{err}");
        assert_eq!(
            fs::read_to_string(p.vibe_home.join("config.toml")).expect("конфиг цел"),
            "active_model = \"x\"\n"
        );
        assert!(p
            .backup_root
            .read_dir()
            .map(|d| d.count() == 0)
            .unwrap_or(true));
    }

    // ── uninstall: защита и честные отказы ──────────────────────────

    #[test]
    fn uninstall_rejects_traversal_and_missing_backup() {
        let root = temp_root("baduninstall");
        let p = paths(&root);
        assert!(matches!(
            uninstall(&p, "..").expect_err("traversal"),
            ProfilesError::BadBackup { .. }
        ));
        assert!(matches!(
            uninstall(&p, "19700101T000000Z-000").expect_err("нет бэкапа"),
            ProfilesError::BadBackup { .. }
        ));
    }

    #[test]
    fn uninstall_rejects_unsafe_manifest_paths() {
        let root = temp_root("evilmanifest");
        let p = paths(&root);
        let ts = "20260101T000000Z-000";
        let backup_dir = p.backup_root.join(ts);
        fs::create_dir_all(&backup_dir).expect("каталог");
        let manifest = Manifest {
            ts: ts.to_string(),
            pack: "demo".to_string(),
            created_at_ms: 0,
            files: vec![ManifestFile {
                target: "../evil.toml".to_string(),
                existed: false,
                sha256_before: None,
                sha256_after: String::new(),
            }],
        };
        fs::write(
            backup_dir.join("manifest.json"),
            serde_json::to_string(&manifest).expect("json"),
        )
        .expect("manifest");
        assert!(matches!(
            uninstall(&p, ts).expect_err("небезопасный путь"),
            ProfilesError::BadBackup { .. }
        ));
        assert!(
            !root.join("evil.toml").exists(),
            "за пределами vibe_home не пишем"
        );
    }

    // ── список паков и бэкапов ─────────────────────────────────────

    #[test]
    fn list_packs_reads_agents_prompts_and_snippet() {
        let root = temp_root("list");
        let p = paths(&root);
        make_pack(&p);
        let packs = list_packs(&p).expect("список");
        assert_eq!(packs.len(), 1);
        let pack = &packs[0];
        assert_eq!(pack.name, "demo");
        assert_eq!(pack.about, "Демо-пак для тестов установки.");
        assert_eq!(pack.agents.len(), 1);
        assert_eq!(pack.agents[0].name, "scout");
        assert_eq!(pack.prompts.len(), 1);
        assert_eq!(pack.prompts[0].id, "scout");
        assert!(pack.snippet.contains("max_output_bytes"));
    }

    #[test]
    fn list_packs_reads_real_repo_pack() {
        // Реальные данные: packs/default из репозитория (только чтение).
        // Каталог пака — <repo>/packs, он же дефолт `AppConfig::packs_dir`.
        let packs_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../packs");
        let p = ProfilePaths {
            vibe_home: std::env::temp_dir(),
            packs_root,
            backup_root: std::env::temp_dir(),
        };
        let packs = list_packs(&p).expect("пак default читается");
        let pack = packs
            .iter()
            .find(|pack| pack.name == "default")
            .expect("пак default в репо");
        assert!(pack.agents.iter().any(|agent| agent.name == "scout"));
        assert!(pack
            .agents
            .iter()
            .all(|agent| !agent.description.is_empty()));
        assert!(pack
            .prompts
            .iter()
            .any(|prompt| prompt.id == "orchestrator"));
        assert!(pack.snippet.contains("max_output_bytes"));
        assert!(!pack.about.is_empty());
    }

    #[test]
    fn list_packs_fails_without_packs_root() {
        let root = temp_root("nopacks");
        let p = paths(&root);
        assert!(matches!(
            list_packs(&p).expect_err("нет каталога"),
            ProfilesError::PacksRootMissing(_)
        ));
    }

    #[test]
    fn list_backups_sorts_newest_first_and_skips_junk() {
        let root = temp_root("backups");
        let p = paths(&root);
        for ts in ["20260101T000000Z-000", "20260102T000000Z-000"] {
            let dir = p.backup_root.join(ts);
            fs::create_dir_all(&dir).expect("каталог");
            let manifest = Manifest {
                ts: ts.to_string(),
                pack: "demo".to_string(),
                created_at_ms: 1,
                files: vec![ManifestFile {
                    target: "config.toml".to_string(),
                    existed: true,
                    sha256_before: Some("a".to_string()),
                    sha256_after: "b".to_string(),
                }],
            };
            fs::write(
                dir.join("manifest.json"),
                serde_json::to_string(&manifest).expect("json"),
            )
            .expect("manifest");
        }
        // Мусор без манифеста и файл-заглушка не ломают список.
        fs::create_dir_all(p.backup_root.join("junk")).expect("junk");
        fs::write(p.backup_root.join("loose.txt"), b"x").expect("файл");

        let backups = list_backups(&p);
        assert_eq!(backups.len(), 2);
        assert_eq!(backups[0].ts, "20260102T000000Z-000", "новые сверху");
        assert_eq!(backups[0].files, vec!["config.toml"]);
    }

    // ── имена и пути ───────────────────────────────────────────────

    #[test]
    fn safe_name_and_safe_rel_guards() {
        assert!(safe_name("default"));
        assert!(!safe_name(""));
        assert!(!safe_name("."));
        assert!(!safe_name(".."));
        assert!(!safe_name("a/b"));
        assert!(!safe_name("a\\b"));
        assert!(safe_rel("agents/scout.toml"));
        assert!(safe_rel("config.toml"));
        assert!(!safe_rel("../escape.toml"));
        assert!(!safe_rel("agents/../scout.toml"));
        assert!(!safe_rel("./config.toml"));
        assert!(!safe_rel("/abs.toml"));
        assert!(!safe_rel(""));
    }
}
