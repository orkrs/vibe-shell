//! `state.json` — UI-состояние оболочки (T28, И6).
//!
//! # Инварианты
//!
//! 1. Файл принадлежит только CORE; запись атомарная: `tmp → fsync → rename`.
//! 2. Схема `{"schema":1,…}`; неизвестная схема и битый JSON — типизированная
//!    [`CoreError`], а не паника и не «тихий» сброс в пустоту.
//! 3. Состояние **сессии** здесь не хранится (И6): только UI-мета — вкладки, раскладки,
//!    пины, алиасы, архив, фокус. Данные сессий приходят из `~/.vibe` (STORE).
//! 4. Запись внутрь `~/.vibe` запрещена (правило §10.4, R-10): путь проверяется
//!    по префиксу [`CoreError::StateInVibeHome`].
//! 5. Неизвестные поля при чтении игнорируются (serde по умолчанию) — файл переживает
//!    добавление ключей будущими версиями.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vs_model::{PaneId, SessionId, SessionLayout, Tab, TabId};

use crate::CoreError;

/// Поддерживаемая версия схемы `state.json`.
pub(crate) const SCHEMA_VERSION: u32 = 1;

/// Расширение временного файла при атомарной записи.
const TMP_SUFFIX: &str = ".tmp";

/// UI-мета, которая не привязана к сущностям (фокус вкладок/панелей).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct UiMeta {
    /// Панель с фокусом (для восстановления после перезапуска).
    #[serde(default)]
    pub(crate) active_pane: Option<PaneId>,
    /// Вкладка с фокусом.
    #[serde(default)]
    pub(crate) active_tab: Option<TabId>,
}

/// Состояние UI в памяти и на диске (сериализуется как [`StateDoc`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct UiState {
    /// Вкладки всех сессий (T29).
    pub(crate) tabs: Vec<Tab>,
    /// Раскладки по сессиям (T30).
    pub(crate) layouts: Vec<SessionLayout>,
    /// Пины сессий, отсортированы (детерминированный JSON).
    pub(crate) pins: Vec<SessionId>,
    /// Алиасы: `session_id → имя` (алиас перекрывает `display_name`).
    pub(crate) aliases: BTreeMap<SessionId, String>,
    /// Локально архивные сессии, отсортированы.
    pub(crate) archived: Vec<SessionId>,
    /// Фокус и прочая мелочь.
    pub(crate) ui: UiMeta,
}

/// Документ на диске. `schema` читается и проверяется отдельно от данных.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct StateDoc {
    schema: u32,
    #[serde(default)]
    tabs: Vec<Tab>,
    #[serde(default)]
    layouts: Vec<SessionLayout>,
    #[serde(default)]
    pins: Vec<SessionId>,
    #[serde(default)]
    aliases: BTreeMap<SessionId, String>,
    #[serde(default)]
    archived: Vec<SessionId>,
    #[serde(default)]
    ui: UiMeta,
}

impl UiState {
    /// Прочитать `state.json`. Отсутствие файла — пустое состояние (не ошибка).
    pub(crate) fn load(path: &Path) -> Result<Self, CoreError> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => {
                return Err(CoreError::StateIo {
                    path: path.to_path_buf(),
                    source,
                })
            }
        };
        let doc: StateDoc =
            serde_json::from_slice(&bytes).map_err(|source| CoreError::StateJson {
                path: path.to_path_buf(),
                source,
            })?;
        if doc.schema != SCHEMA_VERSION {
            return Err(CoreError::UnsupportedStateSchema { found: doc.schema });
        }
        let mut pins = doc.pins;
        pins.sort();
        pins.dedup();
        let mut archived = doc.archived;
        archived.sort();
        archived.dedup();
        Ok(Self {
            tabs: doc.tabs,
            layouts: doc.layouts,
            pins,
            aliases: doc.aliases,
            archived,
            ui: doc.ui,
        })
    }

    /// Записать `state.json` атомарно (`tmp → fsync → rename`).
    pub(crate) fn save(&self, path: &Path, vibe_home: &Path) -> Result<(), CoreError> {
        if path.starts_with(vibe_home) {
            return Err(CoreError::StateInVibeHome {
                path: path.to_path_buf(),
            });
        }
        let doc = StateDoc {
            schema: SCHEMA_VERSION,
            tabs: self.tabs.clone(),
            layouts: self.layouts.clone(),
            pins: self.pins.clone(),
            aliases: self.aliases.clone(),
            archived: self.archived.clone(),
            ui: self.ui.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|source| CoreError::StateJson {
            path: path.to_path_buf(),
            source,
        })?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| CoreError::StateIo {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let tmp = tmp_path(path);
        {
            let mut file = std::fs::File::create(&tmp).map_err(|source| CoreError::StateIo {
                path: tmp.clone(),
                source,
            })?;
            file.write_all(&bytes)
                .map_err(|source| CoreError::StateIo {
                    path: tmp.clone(),
                    source,
                })?;
            file.sync_all().map_err(|source| CoreError::StateIo {
                path: tmp.clone(),
                source,
            })?;
        }
        std::fs::rename(&tmp, path).map_err(|source| {
            let _ = std::fs::remove_file(&tmp);
            CoreError::StateIo {
                path: path.to_path_buf(),
                source,
            }
        })
    }

    /// Пин сессии.
    pub(crate) fn is_pinned(&self, session_id: &SessionId) -> bool {
        self.pins.iter().any(|id| id == session_id)
    }

    /// Поставить/снять пин.
    pub(crate) fn set_pinned(&mut self, session_id: &SessionId, pinned: bool) {
        self.pins.retain(|id| id != session_id);
        if pinned {
            self.pins.push(session_id.clone());
            self.pins.sort();
        }
    }

    /// Архивный флаг сессии (локальный, файлы Vibe не трогаются).
    pub(crate) fn is_archived(&self, session_id: &SessionId) -> bool {
        self.archived.iter().any(|id| id == session_id)
    }

    /// Поставить/снять локальный архив.
    pub(crate) fn set_archived(&mut self, session_id: &SessionId, archived: bool) {
        self.archived.retain(|id| id != session_id);
        if archived {
            self.archived.push(session_id.clone());
            self.archived.sort();
        }
    }

    /// Алиас сессии, если задан.
    pub(crate) fn alias(&self, session_id: &SessionId) -> Option<&str> {
        self.aliases.get(session_id).map(String::as_str)
    }

    /// Задать (`Some`) или снять (`None`) алиас.
    pub(crate) fn set_alias(&mut self, session_id: &SessionId, alias: Option<String>) {
        match alias.map(|value| value.trim().to_string()) {
            Some(value) if !value.is_empty() => {
                self.aliases.insert(session_id.clone(), value);
            }
            _ => {
                self.aliases.remove(session_id);
            }
        }
    }

    /// Вкладки сессии в порядке добавления.
    pub(crate) fn tabs_of(&self, session_id: &SessionId) -> Vec<&Tab> {
        self.tabs
            .iter()
            .filter(|tab| &tab.session_id == session_id)
            .collect()
    }

    /// Раскладка сессии, если есть.
    pub(crate) fn layout_of(&self, session_id: &SessionId) -> Option<&SessionLayout> {
        self.layouts
            .iter()
            .find(|layout| &layout.session_id == session_id)
    }

    /// Изменяемая раскладка сессии.
    pub(crate) fn layout_of_mut(&mut self, session_id: &SessionId) -> Option<&mut SessionLayout> {
        self.layouts
            .iter_mut()
            .find(|layout| &layout.session_id == session_id)
    }
}

/// Путь временного файла рядом с целевым (`state.json` → `state.json.tmp`).
fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(TMP_SUFFIX);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs;
    use crate::testkit::TempDir;
    use vs_model::{LayoutNode, SplitDir, TabKind};

    /// «Настоящий» `~/.vibe` для проверки запрета записи: он не является предком путей теста.
    fn vibe_home(root: &Path) -> PathBuf {
        root.join(".vibe")
    }

    fn pane(tab: u32, leaf: u16) -> PaneId {
        PaneId {
            tab: TabId(tab),
            leaf,
        }
    }

    #[test]
    fn missing_file_is_default_state() {
        let tmp = TempDir::new("state-missing");
        let state = UiState::load(&tmp.path().join("state.json")).expect("нет файла — не ошибка");
        assert!(state.tabs.is_empty());
        assert!(state.pins.is_empty());
    }

    #[test]
    fn roundtrip_keeps_tabs_layouts_pins_aliases_archived() {
        let tmp = TempDir::new("state-roundtrip");
        let mut state = UiState::default();
        state.tabs.push(Tab {
            id: TabId(1),
            session_id: "sess-1".to_string(),
            kind: TabKind::Terminal,
            title: TabKind::Terminal.default_title().to_string(),
            closeable: true,
        });
        state
            .layouts
            .push(SessionLayout::single("sess-1".to_string(), pane(1, 0)));
        state.set_pinned(&"sess-1".to_string(), true);
        state.set_archived(&"sess-2".to_string(), true);
        state.set_alias(&"sess-1".to_string(), Some("  мой проект ".to_string()));
        state.ui.active_tab = Some(TabId(1));

        let path = tmp.path().join("nested/dir/state.json");
        state.save(&path, &vibe_home(tmp.path())).expect("save");
        assert!(path.is_file());
        assert!(
            !tmp_path(&path).exists(),
            "временный файл не должен оставаться"
        );

        let back = UiState::load(&path).expect("load");
        assert_eq!(back.tabs.len(), 1);
        assert_eq!(back.layouts.len(), 1);
        assert!(back.is_pinned(&"sess-1".to_string()));
        assert!(back.is_archived(&"sess-2".to_string()));
        assert_eq!(back.alias(&"sess-1".to_string()), Some("мой проект"));
        assert_eq!(back.ui.active_tab, Some(TabId(1)));
    }

    #[test]
    fn broken_json_is_problem_not_panic() {
        // T28: битый файл даёт `Problem`, а не панику.
        let tmp = TempDir::new("state-broken");
        let path = tmp.path().join("state.json");
        std::fs::write(&path, "{не json").expect("write");
        let err = UiState::load(&path).expect_err("битый файл");
        let problem = vs_model::Problem::from(err);
        assert_eq!(problem.code, vs_model::ProblemCode::Internal);
        assert!(!problem.retryable);
        assert!(problem.message.contains("state.json"));
    }

    #[test]
    fn unknown_schema_is_problem() {
        let tmp = TempDir::new("state-schema");
        let path = tmp.path().join("state.json");
        std::fs::write(&path, r#"{"schema":99,"tabs":[]}"#).expect("write");
        let err = UiState::load(&path).expect_err("схема 99");
        let problem = vs_model::Problem::from(err);
        assert_eq!(problem.code, vs_model::ProblemCode::Internal);
        assert!(problem.message.contains("99"));
    }

    #[test]
    fn unknown_fields_are_ignored() {
        // Файл переживает добавление ключей будущими версиями.
        let tmp = TempDir::new("state-forward");
        let path = tmp.path().join("state.json");
        std::fs::write(
            &path,
            r#"{"schema":1,"tabs":[],"future_key":{"a":1},"pins":["s2","s1","s1"]}"#,
        )
        .expect("write");
        let state = UiState::load(&path).expect("load");
        assert_eq!(state.pins, vec!["s1".to_string(), "s2".to_string()]);
    }

    #[test]
    fn write_inside_vibe_home_is_refused() {
        // Правило §10.4 / R-10: в `~/.vibe` не пишем даже своё состояние.
        let tmp = TempDir::new("state-vibe-home");
        let home = tmp.path().join(".vibe");
        std::fs::create_dir_all(&home).expect("home");
        let path = home.join("vibe-shell-state.json");
        let err = UiState::default()
            .save(&path, &home)
            .expect_err("запись в ~/.vibe запрещена");
        let problem = vs_model::Problem::from(err);
        assert_eq!(problem.code, vs_model::ProblemCode::Internal);
        assert!(!path.exists(), "файл не должен появиться");
    }

    #[test]
    fn tab_helpers_are_per_session() {
        let mut state = UiState::default();
        state.tabs.push(Tab {
            id: TabId(1),
            session_id: "s1".to_string(),
            kind: TabKind::Terminal,
            title: "Терминал".to_string(),
            closeable: true,
        });
        state.tabs.push(Tab {
            id: TabId(2),
            session_id: "s2".to_string(),
            kind: TabKind::Terminal,
            title: "Терминал".to_string(),
            closeable: true,
        });
        assert_eq!(state.tabs_of(&"s1".to_string()).len(), 1);
        assert_eq!(state.tabs_of(&"s3".to_string()).len(), 0);

        let layout = SessionLayout {
            session_id: "s1".to_string(),
            root: LayoutNode::Split {
                dir: SplitDir::Vertical,
                ratio: 0.4,
                first: Box::new(LayoutNode::Leaf { pane: pane(1, 0) }),
                second: Box::new(LayoutNode::Leaf { pane: pane(1, 1) }),
            },
        };
        state.layouts.push(layout);
        assert!(state.layout_of(&"s1".to_string()).is_some());
        assert_eq!(
            state
                .layout_of_mut(&"s1".to_string())
                .map(|l| l.panes().len()),
            Some(2)
        );
        // `tabs` не участвует в раскладке — просто проверяем доступность модуля.
        assert_eq!(tabs::next_tab_id(&state), TabId(3));
    }

    #[test]
    fn save_overwrites_previous_document() {
        let tmp = TempDir::new("state-overwrite");
        let path = tmp.path().join("state.json");
        let mut state = UiState::default();
        state.set_pinned(&"s1".to_string(), true);
        state.save(&path, &vibe_home(tmp.path())).expect("save 1");
        state.set_pinned(&"s1".to_string(), false);
        state.set_pinned(&"s2".to_string(), true);
        state.save(&path, &vibe_home(tmp.path())).expect("save 2");
        let back = UiState::load(&path).expect("load");
        assert_eq!(back.pins, vec!["s2".to_string()]);
    }
}
