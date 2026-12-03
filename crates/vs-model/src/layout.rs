//! Раскладка панелей вкладки: дерево сплитов с `ratio` (И5, контракт §4.1).
//!
//! Только структура, без геометрии: пиксели считает фронт из `ratio` и размера.
//! Панели одной сессии делят один PTY (И1), поэтому `PaneId` — ключ панели,
//! а не процесса.

use crate::ids::{PaneId, SessionId};
use serde::{Deserialize, Serialize};

/// Минимальная доля первого ребра сплита.
pub const RATIO_MIN: f32 = 0.1;
/// Максимальная доля первого ребра сплита.
pub const RATIO_MAX: f32 = 0.9;

/// Направление разделения.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitDir {
    /// Панели рядом, дивайдер вертикальный (слева-справа).
    Horizontal,
    /// Панели друг под другом, дивайдер горизонтальный (сверху-вниз).
    Vertical,
}

/// Узел раскладки: лист-панель или сплит с `ratio` (доля `first`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum LayoutNode {
    /// Панель.
    Leaf {
        /// Ключ панели.
        pane: PaneId,
    },
    /// Сплит: `first` занимает долю `ratio`, `second` — остальное.
    Split {
        /// Направление разделения.
        dir: SplitDir,
        /// Доля `first`, в диапазоне [`RATIO_MIN`]..=[`RATIO_MAX`].
        ratio: f32,
        /// Первая панель (слева/сверху).
        first: Box<LayoutNode>,
        /// Вторая панель (справа/снизу).
        second: Box<LayoutNode>,
    },
}

/// Раскладка одной сессии (вкладки сессии независимы, `session_id` — для стыковки).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionLayout {
    /// Сессия, которой принадлежит раскладка.
    pub session_id: SessionId,
    /// Корень дерева сплитов.
    pub root: LayoutNode,
}

/// Ошибки операций над раскладкой.
#[derive(Debug, thiserror::Error)]
pub enum LayoutError {
    /// Панели нет в дереве.
    #[error("pane {0} not found")]
    PaneNotFound(PaneId),
    /// Узел не является листом (операция применима только к листу).
    #[error("pane {0} is not a leaf")]
    NotALeaf(PaneId),
    /// `ratio` вне [`RATIO_MIN`]..=[`RATIO_MAX`] или не число.
    #[error("ratio {0} out of range")]
    RatioOutOfRange(f32),
    /// Нельзя закрыть последнюю панель (пустого дерева не бывает).
    #[error("cannot close last pane")]
    LastPane,
}

impl SessionLayout {
    /// Раскладка из одной панели.
    pub fn single(session_id: SessionId, pane: PaneId) -> Self {
        SessionLayout {
            session_id,
            root: LayoutNode::Leaf { pane },
        }
    }

    /// Делит лист `at` на два: `at` остаётся в `first`, `new_pane` — в `second`.
    ///
    /// Минимальное решение по контракту: `new_pane` не должен уже быть в дереве;
    /// такого варианта в [`LayoutError`] нет (перечень фиксирован §4.1), поэтому
    /// дубликат отвергается как `NotALeaf(new_pane)` — «этот ключ не новый лист».
    pub fn split(
        &mut self,
        at: PaneId,
        dir: SplitDir,
        new_pane: PaneId,
        ratio: f32,
    ) -> Result<(), LayoutError> {
        validate_ratio(ratio)?;
        if !self.contains(at) {
            return Err(LayoutError::PaneNotFound(at));
        }
        if self.contains(new_pane) {
            return Err(LayoutError::NotALeaf(new_pane));
        }
        let node = &mut self.root;
        if find_leaf_and_split(node, at, dir, new_pane, ratio) {
            Ok(())
        } else {
            Err(LayoutError::NotALeaf(at))
        }
    }

    /// Закрывает лист `pane`; родительский сплит схлопывается в соседа.
    ///
    /// Последнюю панель закрыть нельзя — [`LayoutError::LastPane`]: пустого
    /// дерева не бывает (вкладка без панелей не рендерится).
    pub fn close(&mut self, pane: PaneId) -> Result<(), LayoutError> {
        if !self.contains(pane) {
            return Err(LayoutError::PaneNotFound(pane));
        }
        if matches!(&self.root, LayoutNode::Leaf { pane: p } if *p == pane) {
            return Err(LayoutError::LastPane);
        }
        let root = self.root.clone();
        match remove_node(root, pane)? {
            Some(new_root) => {
                self.root = new_root;
                Ok(())
            }
            // Недостижимо: корень — сплит с ≥2 листьями. Оставляем типизированную
            // ошибку вместо паники.
            None => Err(LayoutError::LastPane),
        }
    }

    /// Меняет долю ближайшего сплита-предка панели `at` (дивайдер двигает человек).
    ///
    /// У панели ровно один родительский сплит, поэтому операция однозначна.
    /// Панель без сплита (единственная в раскладке) — [`LayoutError::NotALeaf`].
    pub fn set_ratio(&mut self, at: PaneId, ratio: f32) -> Result<(), LayoutError> {
        validate_ratio(ratio)?;
        if !self.contains(at) {
            return Err(LayoutError::PaneNotFound(at));
        }
        match set_ratio_for(&mut self.root, at, ratio) {
            RatioOutcome::Updated => Ok(()),
            RatioOutcome::NoSplit => Err(LayoutError::NotALeaf(at)),
            RatioOutcome::Missing => Err(LayoutError::PaneNotFound(at)),
        }
    }

    /// Ключи панелей в порядке чтения: слева-направо / сверху-вниз.
    pub fn panes(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        collect_panes(&self.root, &mut out);
        out
    }

    /// Есть ли панель в раскладке.
    pub fn contains(&self, pane: PaneId) -> bool {
        contains_in(&self.root, pane)
    }
}

fn validate_ratio(ratio: f32) -> Result<(), LayoutError> {
    if ratio.is_finite() && (RATIO_MIN..=RATIO_MAX).contains(&ratio) {
        Ok(())
    } else {
        Err(LayoutError::RatioOutOfRange(ratio))
    }
}

/// Возвращает `true`, если лист найден и заменён сплитом.
fn find_leaf_and_split(
    node: &mut LayoutNode,
    at: PaneId,
    dir: SplitDir,
    new_pane: PaneId,
    ratio: f32,
) -> bool {
    match node {
        LayoutNode::Leaf { pane } if *pane == at => {
            let first = Box::new(LayoutNode::Leaf { pane: *pane });
            let second = Box::new(LayoutNode::Leaf { pane: new_pane });
            *node = LayoutNode::Split {
                dir,
                ratio,
                first,
                second,
            };
            true
        }
        LayoutNode::Leaf { .. } => false,
        LayoutNode::Split { first, second, .. } => {
            find_leaf_and_split(first, at, dir, new_pane, ratio)
                || find_leaf_and_split(second, at, dir, new_pane, ratio)
        }
    }
}

/// Удаляет лист `pane`. `Ok(None)` — поддерево растворилось (лист был его корнем).
fn remove_node(node: LayoutNode, pane: PaneId) -> Result<Option<LayoutNode>, LayoutError> {
    match node {
        LayoutNode::Leaf { pane: p } if p == pane => Ok(None),
        leaf @ LayoutNode::Leaf { .. } => Ok(Some(leaf)),
        LayoutNode::Split {
            dir,
            ratio,
            first,
            second,
        } => {
            if contains_in(&first, pane) {
                match remove_node(*first, pane)? {
                    Some(new_first) => Ok(Some(LayoutNode::Split {
                        dir,
                        ratio,
                        first: Box::new(new_first),
                        second,
                    })),
                    None => Ok(Some(*second)),
                }
            } else if contains_in(&second, pane) {
                match remove_node(*second, pane)? {
                    Some(new_second) => Ok(Some(LayoutNode::Split {
                        dir,
                        ratio,
                        first,
                        second: Box::new(new_second),
                    })),
                    None => Ok(Some(*first)),
                }
            } else {
                Err(LayoutError::PaneNotFound(pane))
            }
        }
    }
}

enum RatioOutcome {
    /// Сплит найден и обновлён.
    Updated,
    /// Панель есть, но сплита-предка нет (единственная панель).
    NoSplit,
    /// Панели нет в этом поддереве.
    Missing,
}

/// Обновляет сплит, лежащий **непосредственно** над листом `at`, иначе
/// рекурсивно ищет лист глубже. `Updated` возвращается только из ближайшего предка.
fn set_ratio_for(node: &mut LayoutNode, at: PaneId, ratio: f32) -> RatioOutcome {
    match node {
        LayoutNode::Leaf { pane } => {
            if *pane == at {
                RatioOutcome::NoSplit
            } else {
                RatioOutcome::Missing
            }
        }
        LayoutNode::Split {
            ratio: slot,
            first,
            second,
            ..
        } => {
            if is_leaf(first, at) || is_leaf(second, at) {
                *slot = ratio;
                return RatioOutcome::Updated;
            }
            if contains_in(first, at) {
                return set_ratio_for(first, at, ratio);
            }
            if contains_in(second, at) {
                return set_ratio_for(second, at, ratio);
            }
            RatioOutcome::Missing
        }
    }
}

fn is_leaf(node: &LayoutNode, pane: PaneId) -> bool {
    matches!(node, LayoutNode::Leaf { pane: p } if *p == pane)
}

fn contains_in(node: &LayoutNode, pane: PaneId) -> bool {
    match node {
        LayoutNode::Leaf { pane: p } => *p == pane,
        LayoutNode::Split { first, second, .. } => {
            contains_in(first, pane) || contains_in(second, pane)
        }
    }
}

fn collect_panes(node: &LayoutNode, out: &mut Vec<PaneId>) {
    match node {
        LayoutNode::Leaf { pane } => out.push(*pane),
        LayoutNode::Split { first, second, .. } => {
            collect_panes(first, out);
            collect_panes(second, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::TabId;

    fn pane(leaf: u16) -> PaneId {
        PaneId {
            tab: TabId(7),
            leaf,
        }
    }

    fn session() -> SessionId {
        "ad589cf8-0000-4000-8000-000000000001".to_string()
    }

    fn layout_with_three() -> SessionLayout {
        // t7:0 | (t7:1 / t7:2)  — корень Horizontal, правый ребёнок Vertical
        let mut layout = SessionLayout::single(session(), pane(0));
        layout
            .split(pane(0), SplitDir::Horizontal, pane(1), 0.3)
            .unwrap();
        layout
            .split(pane(1), SplitDir::Vertical, pane(2), 0.7)
            .unwrap();
        layout
    }

    fn root_json(layout: &SessionLayout) -> serde_json::Value {
        serde_json::to_value(&layout.root).unwrap()
    }

    /// `f32` в `serde_json::Value` хранится как `f64`, поэтому сравниваем,
    /// приводя обратно к `f32` (в тексте JSON serde_json пишет кратчайшую форму).
    fn as_f32(value: &serde_json::Value) -> f32 {
        value.as_f64().expect("number") as f32
    }

    #[test]
    fn split_root() {
        let mut layout = SessionLayout::single(session(), pane(0));
        assert_eq!(layout.panes(), vec![pane(0)]);
        layout
            .split(pane(0), SplitDir::Vertical, pane(1), 0.5)
            .unwrap();
        assert_eq!(layout.panes(), vec![pane(0), pane(1)]);
        assert!(layout.contains(pane(0)) && layout.contains(pane(1)));
        assert_eq!(
            root_json(&layout),
            serde_json::json!({
                "Split": {
                    "dir": "Vertical",
                    "ratio": 0.5,
                    "first": { "Leaf": { "pane": { "tab": 7, "leaf": 0 } } },
                    "second": { "Leaf": { "pane": { "tab": 7, "leaf": 1 } } }
                }
            })
        );
    }

    #[test]
    fn nested_split_keeps_order_and_ratios() {
        let layout = layout_with_three();
        assert_eq!(layout.panes(), vec![pane(0), pane(1), pane(2)]);
        let root = root_json(&layout);
        assert_eq!(root["Split"]["dir"], "Horizontal");
        assert_eq!(as_f32(&root["Split"]["ratio"]), 0.3);
        assert_eq!(root["Split"]["second"]["Split"]["dir"], "Vertical");
        assert_eq!(as_f32(&root["Split"]["second"]["Split"]["ratio"]), 0.7);
        assert_eq!(
            root["Split"]["second"]["Split"]["second"]["Leaf"]["pane"]["leaf"],
            2
        );
    }

    #[test]
    fn close_collapses_parent() {
        let mut layout = layout_with_three();
        // закрываем t7:1 — вертикальный сплит схлопывается в t7:2
        layout.close(pane(1)).unwrap();
        assert_eq!(layout.panes(), vec![pane(0), pane(2)]);
        let root = root_json(&layout);
        assert_eq!(root["Split"]["dir"], "Horizontal");
        assert_eq!(root["Split"]["second"]["Leaf"]["pane"]["leaf"], 2);
    }

    #[test]
    fn close_root_child_collapses_to_sibling() {
        let mut layout = layout_with_three();
        layout.close(pane(0)).unwrap();
        // корень-сплит растворился: остался вертикальный сплит t7:1 / t7:2
        assert_eq!(layout.panes(), vec![pane(1), pane(2)]);
        assert_eq!(root_json(&layout)["Split"]["dir"], "Vertical");
    }

    #[test]
    fn close_last_pane_errors_and_keeps_layout() {
        let mut layout = SessionLayout::single(session(), pane(0));
        let err = layout.close(pane(0)).unwrap_err();
        assert!(matches!(err, LayoutError::LastPane));
        assert_eq!(layout.panes(), vec![pane(0)]);
        assert!(err.to_string().contains("cannot close last pane"));
    }

    #[test]
    fn close_unknown_pane_errors() {
        let mut layout = layout_with_three();
        let err = layout.close(pane(9)).unwrap_err();
        assert!(matches!(err, LayoutError::PaneNotFound(p) if p == pane(9)));
        assert_eq!(layout.panes(), vec![pane(0), pane(1), pane(2)]);
    }

    #[test]
    fn split_ratio_out_of_range() {
        let mut layout = SessionLayout::single(session(), pane(0));
        for bad in [0.0, 0.09, 0.91, 1.0, -0.5, f32::NAN, f32::INFINITY] {
            let err = layout
                .split(pane(0), SplitDir::Horizontal, pane(1), bad)
                .unwrap_err();
            assert!(
                matches!(err, LayoutError::RatioOutOfRange(v) if v.to_bits() == bad.to_bits()),
                "ratio {bad} must be rejected"
            );
        }
        // границы включительно
        layout
            .split(pane(0), SplitDir::Horizontal, pane(1), RATIO_MIN)
            .unwrap();
        let mut layout = SessionLayout::single(session(), pane(0));
        layout
            .split(pane(0), SplitDir::Horizontal, pane(1), RATIO_MAX)
            .unwrap();
    }

    #[test]
    fn split_rejects_unknown_and_duplicate_pane() {
        let mut layout = SessionLayout::single(session(), pane(0));
        let err = layout
            .split(pane(4), SplitDir::Horizontal, pane(1), 0.5)
            .unwrap_err();
        assert!(matches!(err, LayoutError::PaneNotFound(p) if p == pane(4)));

        let err = layout
            .split(pane(0), SplitDir::Horizontal, pane(0), 0.5)
            .unwrap_err();
        assert!(matches!(err, LayoutError::NotALeaf(p) if p == pane(0)));
        // раскладка не изменилась ни в одном из отказов
        assert_eq!(layout.panes(), vec![pane(0)]);
    }

    #[test]
    fn set_ratio_updates_parent_split() {
        let mut layout = layout_with_three();
        layout.set_ratio(pane(0), 0.2).unwrap();
        let root = root_json(&layout);
        assert_eq!(as_f32(&root["Split"]["ratio"]), 0.2);
        assert_eq!(as_f32(&root["Split"]["second"]["Split"]["ratio"]), 0.7);

        // t7:2 — лист внутри вложенного сплита: меняется ближайший предок
        layout.set_ratio(pane(2), 0.4).unwrap();
        let root = root_json(&layout);
        assert_eq!(as_f32(&root["Split"]["second"]["Split"]["ratio"]), 0.4);
        assert_eq!(as_f32(&root["Split"]["ratio"]), 0.2);
    }

    #[test]
    fn set_ratio_errors() {
        let mut single = SessionLayout::single(session(), pane(0));
        assert!(matches!(
            single.set_ratio(pane(0), 0.5).unwrap_err(),
            LayoutError::NotALeaf(p) if p == pane(0)
        ));

        let mut layout = layout_with_three();
        assert!(matches!(
            layout.set_ratio(pane(5), 0.5).unwrap_err(),
            LayoutError::PaneNotFound(p) if p == pane(5)
        ));
        assert!(matches!(
            layout.set_ratio(pane(0), 0.95).unwrap_err(),
            LayoutError::RatioOutOfRange(_)
        ));
        // отказ не меняет раскладку
        assert_eq!(as_f32(&root_json(&layout)["Split"]["ratio"]), 0.3);
    }

    #[test]
    fn layout_serde_roundtrip() {
        let layout = layout_with_three();
        let json = serde_json::to_string(&layout).unwrap();
        let back: SessionLayout = serde_json::from_str(&json).unwrap();
        assert_eq!(back.session_id, layout.session_id);
        assert_eq!(back.panes(), layout.panes());
        assert_eq!(root_json(&back), root_json(&layout));
    }
}
