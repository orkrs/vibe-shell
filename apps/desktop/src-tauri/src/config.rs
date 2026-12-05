//! Конфигурация APP: пути и флаги из окружения.
//!
//! Задача T23 (`docs/09-engineering-plan.md` §4.9). По умолчанию крейт ничего
//! не пишет в `~/.vibe` (правило §10.4): `vibe_home` — путь **чтения**, его
//! использует `vs-store` через `vs-core`. Единственное исключение — шаг 4 MVP
//! (`docs/14-mvp-plan.md` §4): команды экрана Profiles (`src/profiles.rs`)
//! пишут в `~/.vibe` **только по явному клику пользователя** и всегда с
//! бэкапом в `~/.vibe-shell/backups/<ts>/`. Каталог состояния оболочки лежит
//! в `XDG_STATE_HOME`, сокет и токен демона — в `XDG_RUNTIME_DIR` (контракт §4.5).
//!
//! Значения по умолчанию повторяют `CoreConfig` (§4.8), чтобы APP не выдумывал
//! свои: он лишь собирает пути, а `AppCore::start` получает их как есть.

use std::path::{Path, PathBuf};

/// Подкаталог оболочки в `XDG_STATE_HOME` / `XDG_RUNTIME_DIR`.
pub const APP_SUBDIR: &str = "vibe-shell";

/// Имя файла состояния UI внутри [`APP_SUBDIR`] каталога состояния.
pub const STATE_FILE: &str = "state.json";

/// Имя сокета демона внутри [`APP_SUBDIR`] рантайм-каталога (§4.5).
pub const DAEMON_SOCKET_FILE: &str = "vsd.sock";

/// Имя файла токена демона внутри [`APP_SUBDIR`] рантайм-каталога (§4.5).
pub const DAEMON_TOKEN_FILE: &str = "vsd.token";

/// Конфигурация APP, собранная из окружения.
///
/// Все поля — вход для `vs_core::CoreConfig` (§4.8); самой склейкой владеет CORE.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppConfig {
    /// `~/.vibe` — только чтение (§10.4).
    pub vibe_home: PathBuf,
    /// Файл `state.json` (вкладки, раскладка, пины) — владелец `AppCore`.
    pub state_path: PathBuf,
    /// Бинарь `vibe` для PTY (`vibe --resume <id>`, факт §3, SP-3).
    pub vibe_bin: PathBuf,
    /// Бинарь `vibe-app-server` (нужен только при `VIBE_SHELL_RPC != off`).
    pub vibe_server_bin: PathBuf,
    /// Unix-сокет демона `vsd`.
    pub daemon_socket: PathBuf,
    /// Файл токена для `Hello` (§4.5).
    pub daemon_token: PathBuf,
    /// Бинарь `vsd`, если путь задан явно; иначе `vs-core` ищет его сам.
    pub daemon_bin: Option<PathBuf>,
    /// `false` = `RpcMode::Disabled` (§4.8): по умолчанию RPC выключен.
    pub rpc_enabled: bool,
    /// Бюджет снапшота панели, байт (по умолчанию 2 MiB, §4.6).
    pub snapshot_budget_bytes: usize,
    /// Период обновления доски, мс.
    pub board_refresh_ms: u64,
    /// Каталог паков профилей (шаг 4 MVP §4): `packs/` репозитория.
    pub packs_dir: PathBuf,
    /// Корень бэкапов установки паков: `~/.vibe-shell/backups` (НЕ в `~/.vibe`).
    pub backup_root: PathBuf,
    /// Честные предупреждения о деградации окружения (уходят в `Health::warnings`).
    pub warnings: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            vibe_home: PathBuf::from(".vibe"),
            state_path: PathBuf::from(APP_SUBDIR).join(STATE_FILE),
            vibe_bin: PathBuf::from("vibe"),
            vibe_server_bin: PathBuf::from("vibe-app-server"),
            daemon_socket: PathBuf::from(APP_SUBDIR).join(DAEMON_SOCKET_FILE),
            daemon_token: PathBuf::from(APP_SUBDIR).join(DAEMON_TOKEN_FILE),
            daemon_bin: None,
            rpc_enabled: false,
            snapshot_budget_bytes: Self::DEFAULT_SNAPSHOT_BUDGET_BYTES,
            board_refresh_ms: Self::DEFAULT_BOARD_REFRESH_MS,
            packs_dir: PathBuf::from("packs"),
            backup_root: PathBuf::from(APP_SUBDIR).join("backups"),
            warnings: Vec::new(),
        }
    }
}

impl AppConfig {
    /// Бюджет снапшота по умолчанию: 2 MiB (контракт §4.6).
    pub const DEFAULT_SNAPSHOT_BUDGET_BYTES: usize = 2 * 1024 * 1024;

    /// Период обновления доски по умолчанию.
    pub const DEFAULT_BOARD_REFRESH_MS: u64 = 1_000;

    /// Собирает конфигурацию из реального окружения процесса.
    pub fn from_env() -> Result<Self, ConfigError> {
        let home = match lookup_var("HOME") {
            Some(value) => PathBuf::from(value),
            None => return Err(ConfigError::HomeMissing),
        };
        Self::from_lookup(lookup_var, &home)
    }

    /// Собирает конфигурацию из произвольного источника значений.
    ///
    /// `lookup` возвращает `None` для незаданной переменной и `Some("")` для
    /// заданной пустой — пустая переменная считается ошибкой, а не «значением
    /// по умолчанию»: иначе путь молча станет относительным.
    pub fn from_lookup(
        lookup: impl Fn(&str) -> Option<String>,
        home: &Path,
    ) -> Result<Self, ConfigError> {
        let mut warnings = Vec::new();

        let vibe_home = match non_empty(&lookup, "VIBE_HOME")? {
            Some(value) => PathBuf::from(value),
            None => home.join(".vibe"),
        };

        let state_base = match non_empty(&lookup, "XDG_STATE_HOME")? {
            Some(value) => PathBuf::from(value),
            None => home.join(".local").join("state"),
        };
        let state_path = match non_empty(&lookup, "VIBE_SHELL_STATE")? {
            Some(value) => PathBuf::from(value),
            None => state_base.join(APP_SUBDIR).join(STATE_FILE),
        };

        let vibe_bin = match non_empty(&lookup, "VIBE_SHELL_VIBE_BIN")? {
            Some(value) => PathBuf::from(value),
            None => home.join(".local").join("bin").join("vibe"),
        };
        // `vibe-app-server` лежит рядом с `vibe` (факт §0), поэтому по умолчанию
        // берём соседа по каталогу, а не угадываем PATH.
        let vibe_server_bin = match non_empty(&lookup, "VIBE_SHELL_APP_SERVER_BIN")? {
            Some(value) => PathBuf::from(value),
            None => vibe_bin
                .parent()
                .map(|dir| dir.join("vibe-app-server"))
                .unwrap_or_else(|| PathBuf::from("vibe-app-server")),
        };

        let runtime_dir = match non_empty(&lookup, "XDG_RUNTIME_DIR")? {
            Some(value) => PathBuf::from(value).join(APP_SUBDIR),
            None => {
                // Без XDG_RUNTIME_DIR сокет и токен уходят в каталог состояния:
                // работать можно, но права 0600 обязан обеспечить демон (§4.5).
                let fallback = state_base.join(APP_SUBDIR).join("run");
                warnings.push(format!(
                    "XDG_RUNTIME_DIR не задан: сокет и токен демона размещены в {}",
                    fallback.display()
                ));
                fallback
            }
        };

        // Демон ищется так: env-переопределение → `vsd` рядом с бинарём оболочки →
        // PATH. Без этого приложение стартовало с DaemonDown «не сконфигурирован»,
        // хотя `vsd` лежит рядом (нашлось на живой проверке окна).
        let daemon_bin = match non_empty(&lookup, "VIBE_SHELL_DAEMON_BIN")? {
            Some(value) => Some(PathBuf::from(value)),
            None => default_daemon_bin(),
        };

        // RPC по умолчанию выключен: управляющие методы отвечают `conflict` до
        // `session/resume` (факт §2), а клиент `vs-rpc` появляется в M3 (T44–T47).
        let rpc_enabled = match non_empty(&lookup, "VIBE_SHELL_RPC")? {
            None => false,
            Some(value) => match value.as_str() {
                "off" | "0" | "false" => false,
                "on" | "1" | "true" | "managed" => true,
                other => {
                    return Err(ConfigError::BadValue {
                        name: "VIBE_SHELL_RPC",
                        value: other.to_string(),
                        expected: "off | on | managed",
                    })
                }
            },
        };

        let snapshot_budget_bytes = match non_empty(&lookup, "VIBE_SHELL_SNAPSHOT_BUDGET")? {
            None => Self::DEFAULT_SNAPSHOT_BUDGET_BYTES,
            Some(value) => value.parse::<usize>().map_err(|_| ConfigError::BadNumber {
                name: "VIBE_SHELL_SNAPSHOT_BUDGET",
                value: value.clone(),
            })?,
        };

        let board_refresh_ms = match non_empty(&lookup, "VIBE_SHELL_BOARD_REFRESH_MS")? {
            None => Self::DEFAULT_BOARD_REFRESH_MS,
            Some(value) => value.parse::<u64>().map_err(|_| ConfigError::BadNumber {
                name: "VIBE_SHELL_BOARD_REFRESH_MS",
                value: value.clone(),
            })?,
        };

        // Шаг 4 MVP §4: паки профилей. Каталог паков — НЕ состояние приложения:
        // это данные из репозитория. Порядок: явный env → рядом с нашим бинарём
        // (dev-сборка живёт в <repo>/target/debug, паки — в <repo>/packs) →
        // путь от Cargo-манифеста (страховка для `cargo test`).
        // Для установленного приложения путь рядом с бинарём не существует —
        // экран Profiles честно покажет «нет каталога паков», пока паки не
        // упакованы в бандл (после MVP) или не задан VIBE_SHELL_PACKS_DIR.
        let packs_dir = match non_empty(&lookup, "VIBE_SHELL_PACKS_DIR")? {
            Some(value) => PathBuf::from(value),
            None => default_packs_dir(),
        };

        // Бэкапы установки паков живут в `~/.vibe-shell/backups` — НЕ в `~/.vibe`
        // (правило §10.4: в ~/.vibe пишем только целевые файлы и только по клику).
        let backup_root = match non_empty(&lookup, "VIBE_SHELL_BACKUP_DIR")? {
            Some(value) => PathBuf::from(value),
            None => home.join(".vibe-shell").join("backups"),
        };

        Ok(Self {
            vibe_home,
            state_path,
            vibe_bin,
            vibe_server_bin,
            daemon_socket: runtime_dir.join(DAEMON_SOCKET_FILE),
            daemon_token: runtime_dir.join(DAEMON_TOKEN_FILE),
            daemon_bin,
            rpc_enabled,
            snapshot_budget_bytes,
            board_refresh_ms,
            packs_dir,
            backup_root,
            warnings,
        })
    }
}

fn lookup_var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn non_empty(
    lookup: &impl Fn(&str) -> Option<String>,
    name: &'static str,
) -> Result<Option<String>, ConfigError> {
    match lookup(name) {
        None => Ok(None),
        Some(value) if value.is_empty() => Err(ConfigError::EmptyVariable { name }),
        Some(value) => Ok(Some(value)),
    }
}

/// Ошибки сборки конфигурации. Типизированные (§10.11), без `anyhow`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    /// Ни `HOME`, ни явный `VIBE_HOME` не заданы — пути не из чего собрать.
    #[error("не задан $HOME: укажите HOME или VIBE_HOME")]
    HomeMissing,
    /// Переменная задана пустой строкой.
    #[error("переменная ${name} задана пустой строкой")]
    EmptyVariable {
        /// Имя переменной окружения.
        name: &'static str,
    },
    /// Значение не из допустимого набора.
    #[error("${name}={value:?}: ожидалось {expected}")]
    BadValue {
        /// Имя переменной окружения.
        name: &'static str,
        /// Фактическое значение.
        value: String,
        /// Допустимые значения.
        expected: &'static str,
    },
    /// Значение задано, но не разбирается как число.
    #[error("${name}={value:?}: ожидалось целое число")]
    BadNumber {
        /// Имя переменной окружения.
        name: &'static str,
        /// Фактическое значение.
        value: String,
    },
}

/// Путь к демон-бинарю по умолчанию: сначала сосед нашего собственного бинаря
/// (`target/debug/vsd` рядом с `target/debug/vibe-shell`), затем PATH.
fn default_daemon_bin() -> Option<PathBuf> {
    const NAME: &str = "vsd";
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(NAME);
            if sibling.is_file() {
                return Some(sibling);
            }
            let exe_variant = dir.join(format!("{NAME}.exe"));
            if exe_variant.is_file() {
                return Some(exe_variant);
            }
        }
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(NAME);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Каталог паков по умолчанию (шаг 4 MVP §4). В dev-сборке бинарь лежит в
/// `<repo>/target/<profile>/`, паки — в `<repo>/packs`: два уровня вверх от
/// бинаря. Если там паков нет (установленное приложение) — fallback на путь
/// манифеста крейта, чтобы `cargo test` на той же машине находил репо.
/// В установленном приложении каталога нет: экран Profiles покажет честное
/// «нет паков», а настройка — через `VIBE_SHELL_PACKS_DIR`.
fn default_packs_dir() -> PathBuf {
    const NAME: &str = "packs";
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // target/debug → target → repo (то же правило соседа, что у vsd).
            if let Some(repo) = dir.parent().and_then(|target| target.parent()) {
                let candidate = repo.join(NAME);
                if candidate.is_dir() {
                    return candidate;
                }
            }
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../packs")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn cfg(pairs: &[(&str, &str)], home: &str) -> Result<AppConfig, ConfigError> {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        AppConfig::from_lookup(|name| map.get(name).cloned(), Path::new(home))
    }

    #[test]
    fn defaults_derive_from_home() {
        let config = cfg(&[], "/home/u").expect("defaults");
        assert_eq!(config.vibe_home, PathBuf::from("/home/u/.vibe"));
        assert_eq!(
            config.state_path,
            PathBuf::from("/home/u/.local/state/vibe-shell/state.json")
        );
        assert_eq!(config.vibe_bin, PathBuf::from("/home/u/.local/bin/vibe"));
        assert_eq!(
            config.vibe_server_bin,
            PathBuf::from("/home/u/.local/bin/vibe-app-server")
        );
        assert!(!config.rpc_enabled, "RPC по умолчанию выключен до M3 (R-4)");
        assert_eq!(
            config.snapshot_budget_bytes,
            AppConfig::DEFAULT_SNAPSHOT_BUDGET_BYTES
        );
        assert_eq!(config.board_refresh_ms, AppConfig::DEFAULT_BOARD_REFRESH_MS);
        assert_eq!(config.daemon_bin, None);
        // XDG_RUNTIME_DIR нет → фолбэк в каталог состояния + честное предупреждение
        assert_eq!(
            config.daemon_socket,
            PathBuf::from("/home/u/.local/state/vibe-shell/run/vsd.sock")
        );
        assert_eq!(config.warnings.len(), 1);
        assert!(config.warnings[0].contains("XDG_RUNTIME_DIR"));
    }

    #[test]
    fn xdg_and_explicit_vars_win() {
        let config = cfg(
            &[
                ("XDG_RUNTIME_DIR", "/run/user/1000"),
                ("XDG_STATE_HOME", "/state"),
                ("VIBE_HOME", "/custom/vibe"),
                ("VIBE_SHELL_VIBE_BIN", "/opt/vibe"),
                ("VIBE_SHELL_DAEMON_BIN", "/opt/vsd"),
                ("VIBE_SHELL_SNAPSHOT_BUDGET", "4096"),
                ("VIBE_SHELL_BOARD_REFRESH_MS", "250"),
            ],
            "/home/u",
        )
        .expect("explicit");
        assert_eq!(config.vibe_home, PathBuf::from("/custom/vibe"));
        assert_eq!(
            config.state_path,
            PathBuf::from("/state/vibe-shell/state.json")
        );
        assert_eq!(config.vibe_bin, PathBuf::from("/opt/vibe"));
        assert_eq!(config.daemon_bin, Some(PathBuf::from("/opt/vsd")));
        assert_eq!(
            config.daemon_socket,
            PathBuf::from("/run/user/1000/vibe-shell/vsd.sock")
        );
        assert_eq!(
            config.daemon_token,
            PathBuf::from("/run/user/1000/vibe-shell/vsd.token")
        );
        assert_eq!(config.snapshot_budget_bytes, 4096);
        assert_eq!(config.board_refresh_ms, 250);
        assert!(config.warnings.is_empty());
    }

    #[test]
    fn state_file_override() {
        let config = cfg(&[("VIBE_SHELL_STATE", "/tmp/x/state.json")], "/home/u").expect("state");
        assert_eq!(config.state_path, PathBuf::from("/tmp/x/state.json"));
    }

    #[test]
    fn rpc_switch_follows_contract() {
        assert!(
            !cfg(&[("VIBE_SHELL_RPC", "off")], "/home/u")
                .expect("off")
                .rpc_enabled
        );
        assert!(
            cfg(&[("VIBE_SHELL_RPC", "managed")], "/home/u")
                .expect("managed")
                .rpc_enabled
        );
        let err = cfg(&[("VIBE_SHELL_RPC", "yes")], "/home/u").expect_err("bad mode");
        assert_eq!(
            err,
            ConfigError::BadValue {
                name: "VIBE_SHELL_RPC",
                value: "yes".to_string(),
                expected: "off | on | managed",
            }
        );
    }

    #[test]
    fn empty_variable_is_an_error_not_a_default() {
        let err = cfg(&[("VIBE_HOME", "")], "/home/u").expect_err("empty");
        assert_eq!(err, ConfigError::EmptyVariable { name: "VIBE_HOME" });
    }

    #[test]
    fn bad_numbers_are_typed_errors() {
        let err = cfg(&[("VIBE_SHELL_SNAPSHOT_BUDGET", "2MiB")], "/home/u").expect_err("bad size");
        assert_eq!(
            err,
            ConfigError::BadNumber {
                name: "VIBE_SHELL_SNAPSHOT_BUDGET",
                value: "2MiB".to_string(),
            }
        );
        let err = cfg(&[("VIBE_SHELL_BOARD_REFRESH_MS", "-1")], "/home/u").expect_err("bad ms");
        assert_eq!(
            err,
            ConfigError::BadNumber {
                name: "VIBE_SHELL_BOARD_REFRESH_MS",
                value: "-1".to_string(),
            }
        );
    }

    #[test]
    fn config_never_points_into_vibe_for_writes() {
        // Инвариант §10.4: единственный путь в ~/.vibe — `vibe_home` (чтение).
        // Исключение — целевые записи Profiles (install), но и они идут
        // через `vibe_home`, а не через отдельное поле; бэкапы — снаружи.
        let config = cfg(&[], "/home/u").expect("defaults");
        let vibe_prefix = PathBuf::from("/home/u/.vibe");
        assert!(config.vibe_home.starts_with(&vibe_prefix));
        for path in [
            &config.state_path,
            &config.daemon_socket,
            &config.daemon_token,
            &config.vibe_bin,
            &config.vibe_server_bin,
            &config.backup_root,
        ] {
            assert!(
                !path.starts_with(&vibe_prefix),
                "{} не должен указывать в ~/.vibe",
                path.display()
            );
        }
    }

    #[test]
    fn profiles_paths_default_and_override() {
        // По умолчанию: бэкапы в ~/.vibe-shell/backups (НЕ в ~/.vibe),
        // паки — рядом с бинарём/dev-репо (см. `default_packs_dir`).
        let config = cfg(&[], "/home/u").expect("defaults");
        assert_eq!(
            config.backup_root,
            PathBuf::from("/home/u/.vibe-shell/backups")
        );
        assert!(
            config.packs_dir.ends_with("packs"),
            "{}",
            config.packs_dir.display()
        );
        // Явные env выигрывают.
        let config = cfg(
            &[
                ("VIBE_SHELL_PACKS_DIR", "/opt/packs"),
                ("VIBE_SHELL_BACKUP_DIR", "/var/keep"),
            ],
            "/home/u",
        )
        .expect("explicit");
        assert_eq!(config.packs_dir, PathBuf::from("/opt/packs"));
        assert_eq!(config.backup_root, PathBuf::from("/var/keep"));
        // Пустые значения — ошибка, как у остальных переменных.
        let err = cfg(&[("VIBE_SHELL_PACKS_DIR", "")], "/home/u").expect_err("empty");
        assert_eq!(
            err,
            ConfigError::EmptyVariable {
                name: "VIBE_SHELL_PACKS_DIR"
            }
        );
    }
}
