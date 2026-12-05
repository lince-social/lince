//! Drawn Areas whose force target follows an anchor (Workspace stage 021; contract 04 R0327): the
//! pointer over the canvas, the canvas's camera, or another element of the Area's workspace, plus
//! an offset in the Area's own units (`lince_wire::TargetBinding`).
//!
//! ```text
//! ShellRequest::Areas with a binding   the owner is tracked; its anchor resolved at once, so
//!                                          the Area's first definition already aims there
//! once per turn (`on_mail`)            each tracked anchor resolved again; one that moved
//!                                          takes its new point and the Area is sent to Dynamics
//!                                          again (`DynCmd::SetArea`), its targets moved
//! an anchor that cannot be resolved    the pointer off that canvas, the element gone or on
//!                                          another workspace: the target stays where it was
//!                                          last resolved, never at the origin
//! ```
//!
//! The region never moves with its target: only the forces' targets change, so membership is
//! untouched. An anchor at rest sends nothing, and Dynamics, which hears nothing, does nothing;
//! with nothing bound, the turn's check is one branch.

use crate::host::Host;
use crate::shell::placements::{Row, pl_flags};
use crate::stage::Stage;
use lince_wire::{
    AreaDef, AreaId, AreaSpec, DrawnArea, DynCmd, ItemId, TargetAnchor, TargetBinding, WorldId,
};
use std::collections::HashMap;
use std::sync::Arc;

/// A move of an anchor smaller than this, in world units, is no move.
const STILL: f64 = 1e-9;

/// The owners whose drawn Area's target follows an anchor.
#[derive(Debug, Default)]
pub(crate) struct AreaTargets {
    /// Each such owner, with its anchor's point when last resolved (world units); `None` until it
    /// first is.
    at: HashMap<ItemId, Option<[f64; 2]>>,
    /// The owners looked at this turn; kept for the next.
    scratch: Vec<ItemId>,
    /// Definitions sent to Dynamics because an anchor moved.
    sent: u64,
}

impl<H: Host> Stage<H> {
    /// How many Area definitions the Stage sent Dynamics because a bound target's anchor moved
    /// (Workspace stage 021): none while every anchor rests.
    pub fn area_targets_sent(&self) -> u64 {
        self.cards.targets.sent
    }

    /// The binding of `owner`'s drawn Area, if its target follows an anchor.
    fn binding_of(&self, owner: ItemId) -> Option<TargetBinding> {
        self.cards
            .owners
            .get(&owner)?
            .areas
            .iter()
            .find_map(|(_, _, d)| d.drawn.as_ref()?.binding)
    }

    fn owner_workspace(&self, owner: ItemId) -> Option<u8> {
        let row = self.item_row(owner)?;
        self.shell.placements.workspace.get(row as usize).copied()
    }

    /// Where `anchor` is now for an Area of workspace `ws`, in world units; `None` when it cannot
    /// be resolved (the pointer is not over the canvas that shows `ws`, the element is gone or on
    /// another workspace).
    fn anchor_point(&self, ws: u8, anchor: TargetAnchor) -> Option<[f64; 2]> {
        match anchor {
            TargetAnchor::Cursor => {
                let (v, p) = self.view_at(self.seat.output, self.seat.pos)?;
                (self.shell.views[v as usize].workspace == ws).then_some(p)
            }
            TargetAnchor::Camera => {
                let v = self.camera_view_of(ws)?;
                Some(self.shell.views[v as usize].camera.centre)
            }
            TargetAnchor::Item(item) => {
                let row = self.item_row(item)? as usize;
                let pl = &self.shell.placements;
                (pl.flags[row] & pl_flags::REMOVED == 0 && pl.workspace[row] == ws)
                    .then(|| [pl.resolved[row].pos[0], pl.resolved[row].pos[1]])
            }
        }
    }

    /// `ShellRequest::Areas` for `owner`: whether its target follows an anchor now. One that does
    /// is resolved at once (an anchor that cannot be keeps the point resolved before).
    pub(super) fn track_target(&mut self, owner: ItemId, areas: &[AreaDef]) {
        let Some(b) = areas.iter().find_map(|d| d.drawn.as_ref()?.binding) else {
            self.cards.targets.at.remove(&owner);
            return;
        };
        let now = self
            .owner_workspace(owner)
            .and_then(|ws| self.anchor_point(ws, b.anchor));
        let kept = self.cards.targets.at.get(&owner).copied().flatten();
        self.cards.targets.at.insert(owner, now.or(kept));
    }

    /// The targets of every force of `drawn` (an Area of `owner` at the owner's scale `s`, put
    /// into `spec`) at its anchor's point plus the offset, once the anchor was resolved.
    pub(super) fn bind_target(
        &self,
        owner: ItemId,
        drawn: &DrawnArea,
        s: f64,
        spec: &mut AreaSpec,
    ) {
        let Some(b) = drawn.binding else {
            return;
        };
        let Some(at) = self.cards.targets.at.get(&owner).copied().flatten() else {
            return;
        };
        let target = [
            at[0] + b.offset[0] * s - spec.centre[0],
            at[1] + b.offset[1] * s - spec.centre[1],
        ];
        if !target.iter().all(|v| v.is_finite()) {
            return;
        }
        for f in &mut spec.forces {
            f.target = Some(target);
        }
    }

    /// The rows of `items` that the Stage holds, sorted, each once.
    pub(super) fn rows_of(&self, items: &[ItemId]) -> Arc<[Row]> {
        let mut rows: Vec<Row> = items.iter().filter_map(|&i| self.item_row(i)).collect();
        rows.sort_unstable();
        rows.dedup();
        Arc::from(rows)
    }

    /// Once per turn: each bound target whose anchor moved takes its new point, and its Area
    /// follows in Dynamics. Whether anything was sent.
    pub(crate) fn area_targets_due(&mut self) -> bool {
        if self.cards.targets.at.is_empty() {
            return false;
        }
        let mut owners = std::mem::take(&mut self.cards.targets.scratch);
        owners.clear();
        owners.extend(self.cards.targets.at.keys().copied());
        let mut any = false;
        for &owner in &owners {
            let Some(b) = self.binding_of(owner) else {
                self.cards.targets.at.remove(&owner);
                continue;
            };
            let Some(now) = self
                .owner_workspace(owner)
                .and_then(|ws| self.anchor_point(ws, b.anchor))
            else {
                continue;
            };
            let last = self.cards.targets.at.get(&owner).copied().flatten();
            if last
                .is_some_and(|l| (l[0] - now[0]).abs() <= STILL && (l[1] - now[1]).abs() <= STILL)
            {
                continue;
            }
            self.cards.targets.at.insert(owner, Some(now));
            any |= self.send_bound_areas(owner);
        }
        self.cards.targets.scratch = owners;
        any
    }

    /// Sends Dynamics the bound drawn Areas of `owner` again. Whether one was sent.
    fn send_bound_areas(&mut self, owner: ItemId) -> bool {
        let Some(row) = self.item_row(owner) else {
            return false;
        };
        let world = WorldId::from(self.shell.placements.workspace[row as usize]);
        let Some(o) = self.cards.owners.get(&owner) else {
            return false;
        };
        let specs: Vec<(AreaId, AreaSpec)> = o
            .areas
            .iter()
            .filter(|(_, _, d)| d.drawn.as_ref().is_some_and(|d| d.binding.is_some()))
            .filter_map(|(_, id, d)| Some((*id, self.inner_area(owner, d)?)))
            .collect();
        let sent = !specs.is_empty();
        for (area, spec) in specs {
            self.links.dyn_cmd.send(DynCmd::SetArea {
                world,
                area,
                spec: Box::new(spec),
            });
            self.cards.targets.sent += 1;
        }
        sent
    }
}
