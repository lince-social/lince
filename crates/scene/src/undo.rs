//! Undo receipts: the inverse ops of the last user actions (`02f` §15, `05h` §1).
//!
//! The thread that owns the live scene keeps an [`UndoHistory`]. Each applied op of a user
//! action gives its inverse; undoing the action applies the inverses newest first as new ops,
//! each only where its expected state still holds. Ops whose fields something else changed in
//! the meantime are reported as conflicts and left alone (R20); the ops that did apply are what
//! the caller journals.

use std::collections::VecDeque;

use crate::model::{Scene, Text};
use crate::op::{ApplyError, Expect, Guarded, SceneOp, UndoGroup};

/// At most this many receipts are kept.
pub const MAX_RECEIPTS: usize = 16;
/// At most this many bytes of inverse ops are kept.
pub const MAX_BYTES: usize = 16 << 20;

/// A live scene an undo can check and change.
pub trait SceneState {
    fn holds(&self, expect: &Expect) -> bool;
    fn apply_op(&mut self, op: &SceneOp) -> Result<Vec<Guarded>, ApplyError>;
}

impl SceneState for Scene {
    fn holds(&self, expect: &Expect) -> bool {
        Scene::holds(self, expect)
    }
    fn apply_op(&mut self, op: &SceneOp) -> Result<Vec<Guarded>, ApplyError> {
        self.apply(op)
    }
}

/// The inverse of one user action.
#[derive(Clone, Debug, PartialEq)]
pub struct UndoReceipt {
    pub group: UndoGroup,
    /// What the action was, for the user ("move of 'Kanban'"), once its owner named it.
    pub label: Option<Text>,
    /// Inverses of the action's ops, in the order the ops were applied.
    parts: Vec<Vec<Guarded>>,
    pub bytes: usize,
}

impl UndoReceipt {
    /// Number of inverse ops.
    pub fn len(&self) -> usize {
        self.parts.iter().map(Vec::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Why one inverse op was not applied.
#[derive(Clone, Debug, PartialEq)]
pub enum Conflict {
    /// The state it expected is gone: something changed it after the action.
    Changed { op: SceneOp, expected: Expect },
    /// The state matched but the op still failed.
    Failed { op: SceneOp, error: ApplyError },
}

/// What a user action was, for the user ("move of 'Kanban'", "removal of 3 items"), from its ops
/// and `scene` as it was before them: an Undo command's name and an undo's notice say it. The
/// heaviest kind of change in the action names it: a removal, an addition, a move to another
/// workspace, a resize, a move, a workspace's change, then any other change.
pub fn label(scene: &Scene, ops: &[SceneOp]) -> Text {
    use crate::op::{PlacementValue as P, WorkspaceValue as W};
    const KINDS: usize = 8;
    let mut touched: [Vec<crate::pid::Pid>; KINDS] = Default::default();
    let mut names: Vec<(crate::pid::Pid, Text)> = Vec::new();
    let mut to: Option<crate::pid::Pid> = None;
    let note = |k: usize, pid: crate::pid::Pid, touched: &mut [Vec<crate::pid::Pid>; KINDS]| {
        if !touched[k].contains(&pid) {
            touched[k].push(pid);
        }
    };
    for op in ops {
        match op {
            SceneOp::RemovePlacement(pid) => note(0, *pid, &mut touched),
            SceneOp::AddPlacement(np) => {
                names.push((np.placement.pid, np.placement.summary.title.clone()));
                note(1, np.placement.pid, &mut touched);
            }
            SceneOp::Stack { pid, workspace, .. }
                if scene
                    .placements
                    .get(pid)
                    .is_some_and(|p| p.workspace != *workspace) =>
            {
                to = Some(*workspace);
                note(2, *pid, &mut touched);
            }
            SceneOp::SetPlacement {
                pid,
                value: P::Natural(_) | P::Depth(_),
            } => note(3, *pid, &mut touched),
            SceneOp::SetPlacement {
                pid,
                value: P::Pos(_) | P::Pin(_) | P::Orientation(_),
            } => note(4, *pid, &mut touched),
            SceneOp::AddWorkspace(nw) => {
                names.push((nw.workspace.pid, nw.workspace.name.clone()));
                note(5, nw.workspace.pid, &mut touched);
            }
            SceneOp::RemoveWorkspace(pid)
            | SceneOp::SetWorkspace {
                pid,
                value: W::Name(_) | W::Physics(_) | W::View3d(_) | W::Arrangement(_) | W::Order(_),
            } => note(5, *pid, &mut touched),
            SceneOp::SetPlacement { pid, .. } | SceneOp::Stack { pid, .. } => {
                note(6, *pid, &mut touched)
            }
            SceneOp::Setting { pid, .. } if scene.placements.contains_key(pid) => {
                note(6, *pid, &mut touched)
            }
            _ => note(7, crate::pid::Pid::NIL, &mut touched),
        }
    }
    let name = |pid: crate::pid::Pid| -> Option<Text> {
        names
            .iter()
            .find(|(p, _)| *p == pid)
            .map(|(_, n)| n.clone())
            .or_else(|| scene.placements.get(&pid).map(|p| p.summary.title.clone()))
            .or_else(|| scene.workspaces.get(&pid).map(|w| w.name.clone()))
            .filter(|n| !n.is_empty())
    };
    let what = |pids: &[crate::pid::Pid]| match pids {
        [one] => name(*one).map_or_else(|| "an item".to_string(), |n| format!("'{n}'")),
        many => format!("{} items", many.len()),
    };
    let Some(k) = touched.iter().position(|t| !t.is_empty()) else {
        return Text::from("change");
    };
    let pids = &touched[k];
    Text::from(match k {
        0 => format!("removal of {}", what(pids)),
        1 => format!("addition of {}", what(pids)),
        2 => match to.and_then(name) {
            Some(w) => format!("move of {} to '{w}'", what(pids)),
            None => format!("move of {} to another workspace", what(pids)),
        },
        3 => format!("resize of {}", what(pids)),
        4 => format!("move of {}", what(pids)),
        5 => match pids.as_slice() {
            [one] => name(*one).map_or_else(
                || "change of a workspace".to_string(),
                |n| format!("change of workspace '{n}'"),
            ),
            many => format!("change of {} workspaces", many.len()),
        },
        6 => format!("change of {}", what(pids)),
        _ => "change".to_string(),
    })
}

/// What an undo did.
#[derive(Clone, Debug, PartialEq)]
pub struct Undone {
    pub group: UndoGroup,
    /// The receipt's label.
    pub label: Option<Text>,
    /// Ops applied, in order: journal them as one batch.
    pub applied: Vec<SceneOp>,
    pub conflicts: Vec<Conflict>,
}

/// The last user actions, newest last.
#[derive(Clone, Debug, Default)]
pub struct UndoHistory {
    receipts: VecDeque<UndoReceipt>,
    bytes: usize,
}

impl UndoHistory {
    pub fn new() -> UndoHistory {
        UndoHistory::default()
    }

    pub fn len(&self) -> usize {
        self.receipts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.receipts.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Package references a future undo or redo can put back into the scene.
    pub fn model_sources(&self, mut visit: impl FnMut(&Text)) {
        use crate::model::{Content, Value};
        use crate::op::PlacementValue;
        for guarded in self.receipts.iter().flat_map(|r| r.parts.iter().flatten()) {
            match &guarded.op {
                SceneOp::AddPlacement(new) => {
                    if let Content::Model { source } = &new.placement.content {
                        visit(source);
                    }
                    for (_, value) in &new.settings {
                        if let Value::Text(source) = value {
                            visit(source);
                        }
                    }
                }
                SceneOp::SetPlacement {
                    value: PlacementValue::Content(Content::Model { source }),
                    ..
                }
                | SceneOp::Setting {
                    value: Some(Value::Text(source)),
                    ..
                } => visit(source),
                _ => {}
            }
        }
    }

    pub fn clear(&mut self) {
        self.receipts.clear();
        self.bytes = 0;
    }

    /// Records the inverse of one applied op of action `group`. Consecutive records of one group
    /// form one receipt; group 0 is not undoable and is not recorded.
    pub fn record(&mut self, group: UndoGroup, inverse: Vec<Guarded>) {
        if group == 0 || inverse.is_empty() {
            return;
        }
        let bytes: usize = inverse.iter().map(|g| g.op.weight() + 32).sum();
        match self.receipts.back_mut() {
            Some(last) if last.group == group => {
                last.parts.push(inverse);
                last.bytes += bytes;
            }
            _ => self.receipts.push_back(UndoReceipt {
                group,
                label: None,
                parts: vec![inverse],
                bytes,
            }),
        }
        self.bytes += bytes;
        while self.receipts.len() > MAX_RECEIPTS
            || (self.bytes > MAX_BYTES && self.receipts.len() > 1)
        {
            if let Some(old) = self.receipts.pop_front() {
                self.bytes -= old.bytes;
            }
        }
    }

    /// Names the newest receipt, when it is action `group`'s.
    pub fn label(&mut self, group: UndoGroup, label: Option<Text>) {
        if let Some(last) = self.receipts.back_mut().filter(|r| r.group == group) {
            last.label = label;
        }
    }

    /// The newest receipt's label: what an undo would undo now.
    pub fn newest_label(&self) -> Option<&Text> {
        self.receipts.back().and_then(|r| r.label.as_ref())
    }

    /// Applies `op` to `state` as part of action `group` and records its inverse.
    pub fn apply<S: SceneState>(
        &mut self,
        state: &mut S,
        group: UndoGroup,
        op: &SceneOp,
    ) -> Result<(), ApplyError> {
        let inverse = state.apply_op(op)?;
        self.record(group, inverse);
        Ok(())
    }

    /// Undoes the newest action against `state`. `None` when there is nothing to undo.
    pub fn undo<S: SceneState>(&mut self, state: &mut S) -> Option<Undone> {
        self.undo_into(state, &mut UndoHistory::new())
    }

    /// [`UndoHistory::undo`], recording the inverses of what it applied into `into` as one
    /// receipt of the same group and label: undoing it there redoes the action (and redoing it
    /// records into the undo history again).
    pub fn undo_into<S: SceneState>(
        &mut self,
        state: &mut S,
        into: &mut UndoHistory,
    ) -> Option<Undone> {
        let receipt = self.receipts.pop_back()?;
        self.bytes -= receipt.bytes;
        let mut applied = Vec::new();
        let mut conflicts = Vec::new();
        for part in receipt.parts.into_iter().rev() {
            for guarded in part {
                if !state.holds(&guarded.expect) {
                    conflicts.push(Conflict::Changed {
                        op: guarded.op,
                        expected: guarded.expect,
                    });
                    continue;
                }
                match state.apply_op(&guarded.op) {
                    Ok(inverse) => {
                        into.record(receipt.group, inverse);
                        applied.push(guarded.op);
                    }
                    Err(error) => conflicts.push(Conflict::Failed {
                        op: guarded.op,
                        error,
                    }),
                }
            }
        }
        into.label(receipt.group, receipt.label.clone());
        Some(Undone {
            group: receipt.group,
            label: receipt.label,
            applied,
            conflicts,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use crate::op::*;
    use crate::pid::Pid;
    use crate::testkit::{Rng, random_op, seed_scene};

    fn moved(pid: Pid, x: f64) -> SceneOp {
        SceneOp::SetPlacement {
            pid,
            value: PlacementValue::Pos(WorldPos::from_units([x, 0.0, 0.0])),
        }
    }

    fn scene_with_cards(n: u128) -> (Scene, Vec<Pid>) {
        let mut s = Scene::new();
        let w = Pid(1);
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(w, "w", 0),
            settings: vec![],
        })))
        .expect("ws");
        let cards = (0..n)
            .map(|i| {
                let pid = Pid(100 + i);
                let p = Placement::new(
                    pid,
                    w,
                    Content::Native {
                        kind: "card".into(),
                    },
                    WorldPos::ORIGIN,
                    [320.0, 96.0],
                );
                s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                    placement: p,
                    at: ZAt::Top,
                    area: None,
                    settings: vec![],
                })))
                .expect("card");
                pid
            })
            .collect();
        (s, cards)
    }

    #[test]
    fn one_undo_puts_a_moved_selection_back() {
        let (mut s, cards) = scene_with_cards(300);
        let before = s.clone();
        let mut history = UndoHistory::new();
        for (i, pid) in cards.iter().enumerate() {
            history
                .apply(&mut s, 7, &moved(*pid, 1_000.0 + i as f64))
                .expect("move");
        }
        assert_eq!(history.len(), 1, "one receipt for the whole move (05al §5)");
        let undone = history.undo(&mut s).expect("something to undo");
        assert_eq!(undone.applied.len(), 300);
        assert!(undone.conflicts.is_empty());
        assert_eq!(s, before);
        assert!(history.undo(&mut s).is_none());
    }

    #[test]
    fn items_changed_since_are_conflicts_and_left_alone() {
        let (mut s, cards) = scene_with_cards(3);
        let mut history = UndoHistory::new();
        for pid in &cards {
            history.apply(&mut s, 1, &moved(*pid, 500.0)).expect("move");
        }
        s.apply(&moved(cards[1], 777.0)).expect("settle");
        let undone = history.undo(&mut s).expect("receipt");
        assert_eq!(undone.applied.len(), 2);
        assert_eq!(undone.conflicts.len(), 1);
        assert_eq!(
            s.placements[&cards[1]].pos,
            WorldPos::from_units([777.0, 0.0, 0.0]),
            "not overwritten"
        );
        assert_eq!(s.placements[&cards[0]].pos, WorldPos::ORIGIN);
    }

    #[test]
    fn two_changes_to_one_field_in_one_action_undo_in_order() {
        let (mut s, cards) = scene_with_cards(1);
        let mut history = UndoHistory::new();
        history
            .apply(&mut s, 3, &moved(cards[0], 10.0))
            .expect("first");
        history
            .apply(&mut s, 3, &moved(cards[0], 20.0))
            .expect("second");
        let undone = history.undo(&mut s).expect("receipt");
        assert!(undone.conflicts.is_empty(), "{:?}", undone.conflicts);
        assert_eq!(s.placements[&cards[0]].pos, WorldPos::ORIGIN);
    }

    #[test]
    fn an_action_is_named_by_its_heaviest_change() {
        let (s, cards) = scene_with_cards(3);
        let title = |s: &mut Scene, pid: Pid, t: &str| {
            let mut summary = s.placements[&pid].summary.clone();
            summary.title = t.into();
            s.apply(&SceneOp::SetPlacement {
                pid,
                value: PlacementValue::Summary(summary),
            })
            .expect("title");
        };
        let mut s = s;
        title(&mut s, cards[0], "Kanban");
        assert_eq!(&*label(&s, &[moved(cards[0], 5.0)]), "move of 'Kanban'");
        assert_eq!(
            &*label(&s, &[moved(cards[1], 5.0), moved(cards[2], 6.0)]),
            "move of 2 items"
        );
        let resize = [
            SceneOp::SetPlacement {
                pid: cards[0],
                value: PlacementValue::Natural([10.0, 10.0]),
            },
            moved(cards[0], 5.0),
        ];
        assert_eq!(&*label(&s, &resize), "resize of 'Kanban'");
        assert_eq!(
            &*label(
                &s,
                &[SceneOp::RemovePlacement(cards[0]), moved(cards[1], 1.0)]
            ),
            "removal of 'Kanban'"
        );
        assert_eq!(
            &*label(&s, &[SceneOp::RemovePlacement(cards[1])]),
            "removal of an item",
            "an untitled item"
        );
        let other = Pid(2);
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(other, "Daily", 1),
            settings: vec![],
        })))
        .expect("ws");
        assert_eq!(
            &*label(
                &s,
                &[SceneOp::Stack {
                    pid: cards[0],
                    workspace: other,
                    at: ZAt::Top
                }]
            ),
            "move of 'Kanban' to 'Daily'"
        );
        assert_eq!(
            &*label(
                &s,
                &[SceneOp::SetWorkspace {
                    pid: other,
                    value: WorkspaceValue::Name("Week".into())
                }]
            ),
            "change of workspace 'Daily'"
        );
        assert_eq!(&*label(&s, &[]), "change");
    }

    #[test]
    fn an_undone_action_is_redone_and_undone_again_with_its_label() {
        let (mut s, cards) = scene_with_cards(2);
        let start = s.clone();
        let (mut undo, mut redo) = (UndoHistory::new(), UndoHistory::new());
        undo.apply(&mut s, 5, &moved(cards[0], 100.0))
            .expect("move");
        undo.apply(&mut s, 5, &moved(cards[1], 200.0))
            .expect("move");
        undo.label(5, Some(Text::from("move of 2 items")));
        undo.label(4, Some(Text::from("not the newest")));
        assert_eq!(undo.newest_label().map(|t| &**t), Some("move of 2 items"));
        let moved_state = s.clone();
        let u = undo
            .undo_into(&mut s, &mut redo)
            .expect("something to undo");
        assert_eq!(
            (u.group, u.label.as_deref(), u.applied.len()),
            (5, Some("move of 2 items"), 2)
        );
        assert_eq!(s, start);
        assert!(undo.is_empty());
        assert_eq!(
            redo.newest_label().map(|t| &**t),
            Some("move of 2 items"),
            "the redo keeps the label"
        );
        let r = redo
            .undo_into(&mut s, &mut undo)
            .expect("something to redo");
        assert!(r.conflicts.is_empty());
        assert_eq!(s, moved_state, "redone");
        assert_eq!(undo.newest_label().map(|t| &**t), Some("move of 2 items"));
        undo.undo_into(&mut s, &mut redo).expect("undone again");
        assert_eq!(s, start);
    }

    #[test]
    fn at_most_sixteen_receipts() {
        let (mut s, cards) = scene_with_cards(1);
        let mut history = UndoHistory::new();
        for g in 1..=40 {
            history
                .apply(&mut s, g, &moved(cards[0], g as f64))
                .expect("move");
        }
        assert_eq!(history.len(), MAX_RECEIPTS);
        let mut undone = 0;
        while let Some(u) = history.undo(&mut s) {
            assert!(u.conflicts.is_empty());
            undone += 1;
        }
        assert_eq!(undone, 16);
        assert_eq!(
            s.placements[&cards[0]].pos,
            WorldPos::from_units([24.0, 0.0, 0.0]),
            "back to before action 25"
        );
    }

    #[test]
    fn random_actions_undo_to_the_start() {
        let mut rng = Rng::new(99);
        for _ in 0..100 {
            let mut s = seed_scene(&mut rng, 2, 10);
            let start = s.clone();
            let mut history = UndoHistory::new();
            let mut states = vec![s.clone()];
            for group in 1..=10u64 {
                let receipts = history.len();
                for _ in 0..1 + rng.below(4) {
                    let op = random_op(&mut rng, &s);
                    let _ = history.apply(&mut s, group, &op);
                }
                if history.len() > receipts {
                    states.push(s.clone());
                }
            }
            states.pop();
            while let Some(u) = history.undo(&mut s) {
                assert!(u.conflicts.is_empty(), "{:?}", u.conflicts);
                assert_eq!(&s, states.last().expect("state"));
                states.pop();
            }
            assert_eq!(s, start);
        }
    }
}
