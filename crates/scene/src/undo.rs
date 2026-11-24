//! Undo receipts: the inverse ops of the last user actions (`02f` §15, `05h` §1).
//!
//! The thread that owns the live scene keeps an [`UndoHistory`]. Each applied op of a user
//! action gives its inverse; undoing the action applies the inverses newest first as new ops,
//! each only where its expected state still holds. Ops whose fields something else changed in
//! the meantime are reported as conflicts and left alone (R20); the ops that did apply are what
//! the caller journals.

use std::collections::VecDeque;

use crate::codec::encoded_len;
use crate::model::Scene;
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

/// What an undo did.
#[derive(Clone, Debug, PartialEq)]
pub struct Undone {
    pub group: UndoGroup,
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
        let bytes: usize = inverse.iter().map(|g| encoded_len(&g.op) + 32).sum();
        match self.receipts.back_mut() {
            Some(last) if last.group == group => {
                last.parts.push(inverse);
                last.bytes += bytes;
            }
            _ => self.receipts.push_back(UndoReceipt { group, parts: vec![inverse], bytes }),
        }
        self.bytes += bytes;
        while self.receipts.len() > MAX_RECEIPTS || (self.bytes > MAX_BYTES && self.receipts.len() > 1) {
            if let Some(old) = self.receipts.pop_front() {
                self.bytes -= old.bytes;
            }
        }
    }

    /// Applies `op` to `state` as part of action `group` and records its inverse.
    pub fn apply<S: SceneState>(&mut self, state: &mut S, group: UndoGroup, op: &SceneOp) -> Result<(), ApplyError> {
        let inverse = state.apply_op(op)?;
        self.record(group, inverse);
        Ok(())
    }

    /// Undoes the newest action against `state`. `None` when there is nothing to undo.
    pub fn undo<S: SceneState>(&mut self, state: &mut S) -> Option<Undone> {
        let receipt = self.receipts.pop_back()?;
        self.bytes -= receipt.bytes;
        let mut applied = Vec::new();
        let mut conflicts = Vec::new();
        for part in receipt.parts.into_iter().rev() {
            for guarded in part {
                if !state.holds(&guarded.expect) {
                    conflicts.push(Conflict::Changed { op: guarded.op, expected: guarded.expect });
                    continue;
                }
                match state.apply_op(&guarded.op) {
                    Ok(_) => applied.push(guarded.op),
                    Err(error) => conflicts.push(Conflict::Failed { op: guarded.op, error }),
                }
            }
        }
        Some(Undone { group: receipt.group, applied, conflicts })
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
        SceneOp::SetPlacement { pid, value: PlacementValue::Pos(WorldPos::from_units([x, 0.0, 0.0])) }
    }

    fn scene_with_cards(n: u128) -> (Scene, Vec<Pid>) {
        let mut s = Scene::new();
        let w = Pid(1);
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace { workspace: Workspace::new(w, "w", 0), settings: vec![] }))).expect("ws");
        let cards = (0..n)
            .map(|i| {
                let pid = Pid(100 + i);
                let p = Placement::new(pid, w, Content::Native { kind: "card".into() }, WorldPos::ORIGIN, [320.0, 96.0]);
                s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement { placement: p, at: ZAt::Top, area: None, settings: vec![] }))).expect("card");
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
            history.apply(&mut s, 7, &moved(*pid, 1_000.0 + i as f64)).expect("move");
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
        // Physics settles card 1 elsewhere; that change is not the user's action.
        s.apply(&moved(cards[1], 777.0)).expect("settle");
        let undone = history.undo(&mut s).expect("receipt");
        assert_eq!(undone.applied.len(), 2);
        assert_eq!(undone.conflicts.len(), 1);
        assert_eq!(s.placements[&cards[1]].pos, WorldPos::from_units([777.0, 0.0, 0.0]), "not overwritten");
        assert_eq!(s.placements[&cards[0]].pos, WorldPos::ORIGIN);
    }

    #[test]
    fn two_changes_to_one_field_in_one_action_undo_in_order() {
        let (mut s, cards) = scene_with_cards(1);
        let mut history = UndoHistory::new();
        history.apply(&mut s, 3, &moved(cards[0], 10.0)).expect("first");
        history.apply(&mut s, 3, &moved(cards[0], 20.0)).expect("second");
        let undone = history.undo(&mut s).expect("receipt");
        assert!(undone.conflicts.is_empty(), "{:?}", undone.conflicts);
        assert_eq!(s.placements[&cards[0]].pos, WorldPos::ORIGIN);
    }

    #[test]
    fn at_most_sixteen_receipts() {
        let (mut s, cards) = scene_with_cards(1);
        let mut history = UndoHistory::new();
        for g in 1..=40 {
            history.apply(&mut s, g, &moved(cards[0], g as f64)).expect("move");
        }
        assert_eq!(history.len(), MAX_RECEIPTS);
        let mut undone = 0;
        while let Some(u) = history.undo(&mut s) {
            assert!(u.conflicts.is_empty());
            undone += 1;
        }
        assert_eq!(undone, 16);
        assert_eq!(s.placements[&cards[0]].pos, WorldPos::from_units([24.0, 0.0, 0.0]), "back to before action 25");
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
