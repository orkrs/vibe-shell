//! Вкладки и раскладка сессии (T29, T30).
//!
//! Вкладка — представление сессии; панель — лист раскладки **той же** сессии (И1/И5).
//! Новых процессов здесь не появляется: `split` только добавляет лист в дерево.
//!
//! Инварианты:
//! 1. Ровно одна вкладка `Terminal` на сессию; повторный `add` возвращает существующую.
//! 2. `Subagents` возможна только при непустых вложениях, `Approvals|History|Packages`
//!    в v0.1 не реализованы (`TabKind::is_implemented_v01`) → [`CoreError::Unsupported`].
//! 3. Последнюю вкладку сессии закрыть нельзя (иначе сессия теряет представление).
//! 4. Панели закрытой вкладки исчезают из раскладки; пустая раскладка удаляется.
//! 5. `ratio` сплита — в `[RATIO_MIN, RATIO_MAX]` (проверяет `SessionLayout`).

use vs_model::{LayoutError, PaneId, SessionId, SessionLayout, SplitDir, Tab, TabId, TabKind};

use crate::state::UiState;
use crate::CoreError;

/// Следующий свободный идентификатор вкладки (`t<max+1>`).
pub(crate) fn next_tab_id(state: &UiState) -> TabId {
    let max = state.tabs.iter().map(|tab| tab.id.0).max().unwrap_or(0);
    TabId(max.saturating_add(1))
}

/// Добавить вкладку. Идемпотентно для `Terminal`/`Subagents` (И1).
pub(crate) fn add(
    state: &mut UiState,
    session_id: &SessionId,
    kind: TabKind,
    has_children: bool,
) -> Result<TabId, CoreError> {
    if !kind.is_implemented_v01() {
        return Err(CoreError::Unsupported(
            "вкладки «Одобрения», «История» и «Пакеты» появятся после v0.1",
        ));
    }
    if let Some(existing) = state
        .tabs
        .iter()
        .find(|tab| &tab.session_id == session_id && tab.kind == kind)
    {
        return Ok(existing.id);
    }
    if matches!(kind, TabKind::Subagents) && !has_children {
        return Err(CoreError::Invalid(format!(
            "у сессии {session_id} нет вложений: вкладка «{}» не нужна",
            kind.default_title()
        )));
    }
    let id = next_tab_id(state);
    state.tabs.push(Tab {
        id,
        session_id: session_id.clone(),
        kind,
        title: kind.default_title().to_string(),
        closeable: true,
    });
    Ok(id)
}

/// Вкладки по умолчанию для сессии: всегда `Terminal`, `Subagents` — при вложениях (T29).
pub(crate) fn defaults(state: &mut UiState, session_id: &SessionId, has_children: bool) {
    // Ошибки здесь невозможны: `Terminal` реализована в v0.1, а `Subagents`
    // вызывается только при `has_children == true`.
    let _ = add(state, session_id, TabKind::Terminal, has_children);
    if has_children {
        let _ = add(state, session_id, TabKind::Subagents, has_children);
    }
}

/// Закрыть вкладку. Последнюю вкладку сессии закрыть нельзя (T29).
pub(crate) fn close(state: &mut UiState, tab: TabId) -> Result<(), CoreError> {
    let Some(index) = state.tabs.iter().position(|candidate| candidate.id == tab) else {
        return Err(CoreError::NotFound(format!("вкладка {tab} не найдена")));
    };
    let session_id = state.tabs[index].session_id.clone();
    let same_session = state.tabs_of(&session_id).len();
    if same_session <= 1 {
        return Err(CoreError::Invalid(format!(
            "нельзя закрыть последнюю вкладку сессии {session_id}"
        )));
    }
    state.tabs.remove(index);
    prune_tab_panes(state, tab);
    Ok(())
}

/// Удалить из раскладок панели закрытой вкладки (инвариант 4).
fn prune_tab_panes(state: &mut UiState, tab: TabId) {
    let mut drop_layout = Vec::new();
    for (index, layout) in state.layouts.iter_mut().enumerate() {
        let panes = layout.panes();
        let doomed: Vec<PaneId> = panes
            .iter()
            .copied()
            .filter(|pane| pane.tab == tab)
            .collect();
        if doomed.is_empty() {
            continue;
        }
        if doomed.len() == panes.len() {
            // Вся раскладка состояла из панелей этой вкладки — удаляем целиком.
            drop_layout.push(index);
            continue;
        }
        for pane in doomed {
            if layout.close(pane).is_err() {
                drop_layout.push(index);
                break;
            }
        }
    }
    for index in drop_layout.into_iter().rev() {
        state.layouts.remove(index);
    }
}

/// Разделить панель: новая панель — лист **той же** сессии и той же вкладки (И1, T30).
pub(crate) fn split(
    state: &mut UiState,
    at: PaneId,
    dir: SplitDir,
    ratio: f32,
) -> Result<PaneId, CoreError> {
    let session_id = session_of_pane(state, at)?;
    // Работаем на копии: неудачный сплит (ratio вне диапазона, занятый ключ)
    // не оставляет за собой ни раскладки, ни панели.
    let mut layout = match state.layout_of(&session_id) {
        Some(layout) => layout.clone(),
        None => SessionLayout::single(session_id.clone(), at),
    };
    let new_pane = PaneId {
        tab: at.tab,
        leaf: next_leaf_in(&layout, at.tab),
    };
    layout
        .split(at, dir, new_pane, ratio)
        .map_err(|err| layout_error(&session_id, err))?;
    match state.layout_of_mut(&session_id) {
        Some(slot) => *slot = layout,
        None => state.layouts.push(layout),
    }
    Ok(new_pane)
}

/// Изменить `ratio` ближайшего сплита (И5, T30).
pub(crate) fn set_ratio(state: &mut UiState, at: PaneId, ratio: f32) -> Result<(), CoreError> {
    let session_id = session_of_pane(state, at)?;
    let layout = state
        .layout_of_mut(&session_id)
        .ok_or_else(|| CoreError::NotFound(format!("раскладка сессии {session_id} не найдена")))?;
    layout
        .set_ratio(at, ratio)
        .map_err(|err| layout_error(&session_id, err))
}

/// Сессия панели: единственный источник — вкладка панели (`PaneId::tab`), затем раскладка.
fn session_of_pane(state: &UiState, pane: PaneId) -> Result<SessionId, CoreError> {
    if let Some(tab) = state.tabs.iter().find(|tab| tab.id == pane.tab) {
        return Ok(tab.session_id.clone());
    }
    if let Some(layout) = state.layouts.iter().find(|layout| layout.contains(pane)) {
        return Ok(layout.session_id.clone());
    }
    Err(CoreError::NotFound(format!(
        "вкладка {} не найдена",
        pane.tab
    )))
}

/// Следующий свободный лист вкладки: `max(leaf) + 1` по панелям раскладки.
///
/// Раскладка в v0.1 одна на сессию (§4.1), поэтому панели вкладки лежат в ней же.
fn next_leaf_in(layout: &SessionLayout, tab: TabId) -> u16 {
    let mut next = 0_u16;
    for pane in layout.panes() {
        if pane.tab == tab {
            next = pane.leaf.saturating_add(1);
        }
    }
    next
}

/// Ошибка раскладки → ошибка CORE (на границу выйдет `Problem`).
fn layout_error(session_id: &SessionId, err: LayoutError) -> CoreError {
    CoreError::Invalid(format!("раскладка {session_id}: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vs_model::{LayoutNode, RATIO_MAX};

    fn pane(tab: u32, leaf: u16) -> PaneId {
        PaneId {
            tab: TabId(tab),
            leaf,
        }
    }

    fn terminal_tab(state: &mut UiState, session_id: &str) -> TabId {
        add(state, &session_id.to_string(), TabKind::Terminal, false).expect("terminal")
    }

    #[test]
    fn defaults_give_two_tabs_for_parent_with_children() {
        // Приёмка T29: сессия с детьми получает 2 вкладки.
        let mut state = UiState::default();
        defaults(&mut state, &"parent".to_string(), true);
        let kinds: Vec<TabKind> = state.tabs.iter().map(|tab| tab.kind).collect::<Vec<_>>();
        assert_eq!(kinds, vec![TabKind::Terminal, TabKind::Subagents]);
        assert_eq!(state.tabs.len(), 2);

        let mut leaf_state = UiState::default();
        defaults(&mut leaf_state, &"leaf".to_string(), false);
        assert_eq!(leaf_state.tabs.len(), 1);
        assert_eq!(leaf_state.tabs[0].kind, TabKind::Terminal);
    }

    #[test]
    fn terminal_tab_is_singleton_per_session() {
        // И1: ровно одна `Terminal` на сессию.
        let mut state = UiState::default();
        let first = terminal_tab(&mut state, "s1");
        let second = terminal_tab(&mut state, "s1");
        assert_eq!(first, second);
        assert_eq!(state.tabs.len(), 1);
        let other = terminal_tab(&mut state, "s2");
        assert_ne!(first, other);
        assert_eq!(next_tab_id(&state), TabId(3));
    }

    #[test]
    fn subagents_tab_requires_children_and_v01_kinds() {
        let mut state = UiState::default();
        let err = add(&mut state, &"s1".to_string(), TabKind::Subagents, false)
            .expect_err("без вложений нельзя");
        assert!(matches!(err, CoreError::Invalid(_)));
        assert!(add(&mut state, &"s1".to_string(), TabKind::Subagents, true).is_ok());

        for kind in [TabKind::Approvals, TabKind::History, TabKind::Packages] {
            let err =
                add(&mut state, &"s2".to_string(), kind, true).expect_err("не реализовано в v0.1");
            assert!(matches!(err, CoreError::Unsupported(_)), "{kind:?}");
        }
    }

    #[test]
    fn last_tab_cannot_be_closed() {
        let mut state = UiState::default();
        let tab = terminal_tab(&mut state, "s1");
        let err = close(&mut state, tab).expect_err("последняя вкладка");
        assert!(matches!(err, CoreError::Invalid(_)));
        assert_eq!(state.tabs.len(), 1);

        let subagents = add(&mut state, &"s1".to_string(), TabKind::Subagents, true).expect("sub");
        close(&mut state, subagents).expect("вторая вкладка закрывается");
        assert_eq!(state.tabs.len(), 1);
        let err = close(&mut state, TabId(99)).expect_err("нет такой вкладки");
        assert!(matches!(err, CoreError::NotFound(_)));
    }

    #[test]
    fn closing_tab_drops_its_panes_from_layout() {
        let mut state = UiState::default();
        let terminal = terminal_tab(&mut state, "s1");
        let subagents = add(&mut state, &"s1".to_string(), TabKind::Subagents, true).expect("sub");
        state.layouts.push(SessionLayout {
            session_id: "s1".to_string(),
            root: LayoutNode::Split {
                dir: SplitDir::Horizontal,
                ratio: 0.5,
                first: Box::new(LayoutNode::Leaf {
                    pane: pane(terminal.0, 0),
                }),
                second: Box::new(LayoutNode::Leaf {
                    pane: pane(subagents.0, 0),
                }),
            },
        });
        close(&mut state, subagents).expect("закрытие вкладки");
        let layout = state.layout_of(&"s1".to_string()).expect("раскладка жива");
        assert_eq!(layout.panes(), vec![pane(terminal.0, 0)]);
    }

    #[test]
    fn split_adds_leaf_of_same_session_and_same_tab() {
        // Приёмка T30: сплит даёт 2 панели с общим `session_id`, новых процессов нет.
        let mut state = UiState::default();
        let tab = terminal_tab(&mut state, "s1");
        let first = pane(tab.0, 0);
        assert_eq!(state.layouts.len(), 0, "раскладка создаётся первым сплитом");
        let second = split(&mut state, first, SplitDir::Vertical, 0.3).expect("split");
        assert_eq!(second, pane(tab.0, 1));
        let layout = state.layout_of(&"s1".to_string()).expect("раскладка");
        assert_eq!(layout.session_id, "s1");
        assert_eq!(layout.panes(), vec![first, second]);
        assert_eq!(state.tabs.len(), 1, "новых вкладок не появилось");

        let third = split(&mut state, second, SplitDir::Horizontal, 0.5).expect("вложенный split");
        assert_eq!(third, pane(tab.0, 2));
        assert_eq!(
            state
                .layout_of(&"s1".to_string())
                .expect("раскладка")
                .panes()
                .len(),
            3
        );
    }

    #[test]
    fn split_ratio_and_unknown_pane_are_typed_errors() {
        let mut state = UiState::default();
        let tab = terminal_tab(&mut state, "s1");
        let first = pane(tab.0, 0);
        let err = split(&mut state, first, SplitDir::Vertical, RATIO_MAX + 0.5)
            .expect_err("ratio вне диапазона");
        assert!(matches!(err, CoreError::Invalid(_)));
        assert_eq!(state.layouts.len(), 0, "неудачный сплит ничего не создал");

        let err =
            split(&mut state, pane(42, 0), SplitDir::Vertical, 0.5).expect_err("нет такой вкладки");
        assert!(matches!(err, CoreError::NotFound(_)));
    }

    #[test]
    fn set_ratio_updates_split() {
        let mut state = UiState::default();
        let tab = terminal_tab(&mut state, "s1");
        let first = pane(tab.0, 0);
        let _second = split(&mut state, first, SplitDir::Vertical, 0.5).expect("split");
        set_ratio(&mut state, first, 0.75).expect("set_ratio");
        let layout = state.layout_of(&"s1".to_string()).expect("раскладка");
        match &layout.root {
            LayoutNode::Split { ratio, .. } => assert!((ratio - 0.75).abs() < f32::EPSILON),
            other => panic!("ожидался сплит, получено {other:?}"),
        }
        let err = set_ratio(&mut state, first, 0.0).expect_err("ratio вне диапазона");
        assert!(matches!(err, CoreError::Invalid(_)));
    }
}
