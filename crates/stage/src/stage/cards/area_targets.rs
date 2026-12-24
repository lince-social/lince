use crate::host::Host;
use crate::shell::placements::{Row, pl_flags};
use crate::stage::Stage;
use lince_wire::{
    AreaDef, AreaId, AreaSpec, DrawnArea, DynCmd, ItemId, TargetAnchor, TargetBinding, WorldId,
};
use std::collections::HashMap;
use std::sync::Arc;

const STILL: f64 = 1e-9;

#[derive(Debug, Default)]
pub(crate) struct AreaTargets {
    at: HashMap<ItemId, Option<[f64; 2]>>,
    scratch: Vec<ItemId>,
    sent: u64,
}

impl<H: Host> Stage<H> {
    pub fn area_targets_sent(&self) -> u64 {
        self.cards.targets.sent
    }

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

    pub(super) fn rows_of(&self, items: &[ItemId]) -> Arc<[Row]> {
        let mut rows: Vec<Row> = items.iter().filter_map(|&i| self.item_row(i)).collect();
        rows.sort_unstable();
        rows.dedup();
        Arc::from(rows)
    }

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
