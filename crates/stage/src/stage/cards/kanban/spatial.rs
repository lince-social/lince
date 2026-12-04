//! A held result card is lifted out of its layout until the actual pointer release.
//! Only the source and target's installed face frames can authorize the crossing.
use super::*;
use crate::stage::{
    input::Hit,
    spatial::pick::{face_hit, ray},
};
use lince_world::math::{DVec3, Quat};

pub(super) struct Plane {
    definition: AreaDef,
    exclude_right_edge: bool,
    pub(super) installed: Option<(AreaId, Pose, AreaSpec)>,
}

#[derive(Clone, Copy)]
pub(super) struct HeldPlane {
    item: ItemId,
    row: Row,
    view: u32,
    board: Pid,
    owner: ItemId,
    presenting: bool,
    original: Pose,
    grip: [f64; 2],
}

impl<H: Host> Stage<H> {
    pub(crate) fn clear_kanban_edge(&mut self, owner: ItemId) {
        self.cards.kanban.flat_edges.remove(&owner);
    }

    pub(crate) fn kanban_edge(&self, owner: ItemId) -> Option<bool> {
        self.cards.kanban.flat_edges.get(&owner).copied()
    }

    pub(crate) fn set_kanban_area(
        &mut self,
        owner: ItemId,
        definition: AreaDef,
        exclude_right_edge: bool,
        oriented: bool,
    ) {
        if !oriented {
            self.cards
                .kanban
                .flat_edges
                .insert(owner, exclude_right_edge);
            self.set_owner_areas(owner, &[definition]);
            return;
        }
        self.clear_kanban_edge(owner);
        if !self.cards.kanban.planes.contains_key(&owner)
            && self
                .cards
                .owners
                .get(&owner)
                .is_some_and(|g| !g.areas.is_empty())
        {
            self.set_owner_areas(owner, &[]);
        }
        let p = self
            .cards
            .kanban
            .planes
            .entry(owner)
            .or_insert_with(|| Plane {
                definition: definition.clone(),
                exclude_right_edge,
                installed: None,
            });
        p.definition = definition;
        p.exclude_right_edge = exclude_right_edge;
        self.publish_card_plane(owner);
    }

    pub(crate) fn publish_card_plane(&mut self, owner: ItemId) {
        let Some(p) = self.cards.kanban.planes.get(&owner) else {
            if self.kanban_edge(owner).is_some() {
                self.cancel_kanban_owner(owner);
            }
            return;
        };
        let old = p.installed.as_ref().map(|(id, ..)| *id);
        let next = self.card_plane_layout(owner).and_then(|_| {
            let row = self.item_row(owner)? as usize;
            let pl = &self.shell.placements;
            let frame = pl.resolved[row];
            let h = pl.half_ext[row];
            let d = &p.definition;
            if pl.flags[row] & (pl_flags::PINNED | pl_flags::REMOVED) != 0
                || !frame.scale.is_finite()
                || frame.scale <= 0.0
                || !frame.pos.iter().all(|v| v.is_finite())
                || !frame.rot.iter().all(|v| v.is_finite())
            {
                return None;
            }
            let [x, y, w, height] = d.rect.map(f64::from);
            let mut spec = AreaSpec::rect(
                [
                    x + w * 0.5 - f64::from(h[0]),
                    y + height * 0.5 - f64::from(h[1]),
                ],
                [w * 0.5, height * 0.5],
            );
            d.drawn.as_ref()?.apply(&mut spec, 1.);
            spec.exclude_right_edge = p.exclude_right_edge;
            Some((pl.workspace[row], frame, spec))
        });
        if let Some((ws, frame, spec)) = next {
            if p.installed
                .as_ref()
                .is_some_and(|(_, f, s)| *f == frame && *s == spec)
            {
                return;
            }
            self.cancel_kanban_owner(owner);
            let world = self.ensure_world(ws);
            let area = old.unwrap_or_else(|| {
                let id = self.cards.next_area;
                self.cards.next_area += 1;
                id
            });
            self.links.dyn_cmd.send(DynCmd::SetCardPlane {
                world,
                area,
                frame,
                spec: Box::new(spec.clone()),
            });
            if old.is_none() {
                self.links.ui_tx.send(UiEvent::AreaOf {
                    item: owner,
                    key: 0,
                    world,
                    area,
                });
            }
            self.cards.kanban.planes.get_mut(&owner).unwrap().installed = Some((area, frame, spec));
        } else if let Some(area) = old {
            self.cancel_kanban_owner(owner);
            self.links.dyn_cmd.send(DynCmd::RemoveArea { area });
            self.links
                .ui_tx
                .send(UiEvent::CardPlaneGone { item: owner, area });
            self.cards.kanban.planes.get_mut(&owner).unwrap().installed = None;
        }
    }

    pub(crate) fn forget_card_plane(&mut self, item: ItemId) {
        self.cancel_kanban_owner(item);
        if let Some(p) = self.cards.kanban.planes.remove(&item)
            && let Some((area, ..)) = p.installed
        {
            self.links.dyn_cmd.send(DynCmd::RemoveArea { area });
            self.links.ui_tx.send(UiEvent::CardPlaneGone { item, area });
        }
        if self
            .cards
            .kanban
            .drag
            .as_ref()
            .is_some_and(|d| d.gesture.point.item == item)
        {
            self.cancel_kanban_drag();
        }
    }

    pub(super) fn pickup_kanban_plane(
        &self,
        board: Pid,
        p: &CardPoint,
        view: u32,
        pos: [f64; 2],
    ) -> Option<(HeldPlane, [f64; 3], [f64; 3])> {
        let pl = &self.shell.placements;
        let centre = self
            .card_plane_point(p.owner, p.row)
            .or_else(|| self.flat_kanban_point(p.owner, p.row))?;
        let original = pl.resolved[p.row as usize];
        let h = pl.half_ext[p.row as usize];
        let v = self.shell.views.get(view as usize)?;
        let (origin, direction) = ray(&self.spatial.view(view)?.camera, v.target, pos);
        let (_, at) = face_hit(origin, direction, &original, h)?;
        let grip = [f64::from(at[0] - h[0]), f64::from(at[1] - h[1])];
        let frame = pl.resolved[self.item_row(p.owner)? as usize];
        let h = pl.half_ext[self.item_row(p.owner)? as usize];
        let (distance, _) = face_hit(origin, direction, &frame, h)?;
        let pointer = (origin + direction.as_dvec3() * distance).to_array();
        Some((
            HeldPlane {
                item: p.item,
                row: p.row,
                view,
                board,
                owner: p.owner,
                presenting: true,
                original,
                grip,
            },
            centre,
            pointer,
        ))
    }

    fn held_at(
        &self,
        held: &HeldPlane,
        view: u32,
        pos: [f64; 2],
        frame: Pose,
        lift: f64,
    ) -> Option<(Pose, [f64; 3])> {
        let (origin, direction) = ray(
            &self.spatial.view(view)?.camera,
            self.shell.views.get(view as usize)?.target,
            pos,
        );
        let rot = Quat::from_array(frame.rot).normalize();
        let normal = rot.rotate_d(DVec3::new(0., 0., 1.));
        let lift = normal * (lift * f64::from(frame.scale));
        let face = DVec3::from_array(frame.pos) + lift;
        let dir = direction.as_dvec3();
        let cosine = dir.dot(normal);
        if cosine >= -1e-9 {
            return None;
        }
        let distance = (face - origin).dot(normal) / cosine;
        if !distance.is_finite() || distance <= 0. {
            return None;
        }
        let grip =
            rot.rotate_d(DVec3::new(held.grip[0], held.grip[1], 0.) * f64::from(frame.scale));
        let centre = origin + dir * distance - grip;
        Some((
            Pose {
                pos: centre.to_array(),
                ..frame
            },
            (centre - lift).to_array(),
        ))
    }

    pub(super) fn kanban_plane_target(
        &self,
        held: &HeldPlane,
        view: u32,
        output: usize,
        pos: [f64; 2],
    ) -> Option<(ItemId, Pose, [f64; 3], [f64; 3])> {
        if held.view != view || self.item_row(held.item)? != held.row {
            return None;
        }
        let Hit::Item {
            view: hit_view,
            item,
            row,
            ..
        } = self.card_drop_hit(output, pos, view, held.row)?
        else {
            return None;
        };
        if hit_view != view {
            return None;
        }
        let owner = if self.cards.kanban.columns.contains_key(&item) {
            item
        } else {
            let owner = *self.cards.owner_of.get(&item)?;
            self.card_plane_point(owner, row)
                .or_else(|| self.flat_kanban_point(owner, row))?;
            owner
        };
        if self.cards.kanban.columns.get(&owner)?.board != held.board {
            return None;
        }
        let r = self.item_row(owner)? as usize;
        let (frame, active, lift) = if let Some((_, frame, spec)) = self
            .cards
            .kanban
            .planes
            .get(&owner)
            .and_then(|p| p.installed.as_ref())
        {
            (*frame, spec.active, super::super::plane::FACE_LIFT)
        } else {
            let (key, id, def) = self
                .cards
                .owners
                .get(&owner)?
                .areas
                .iter()
                .find(|(k, ..)| *k == 0)?;
            let area = self.flat_kanban_area(owner, *key, *id, def)?;
            (area.frame?, area.spec.active, 0.)
        };
        if !active || self.shell.placements.resolved[r] != frame {
            return None;
        }
        let (origin, direction) = ray(
            &self.spatial.view(view)?.camera,
            self.shell.views.get(view as usize)?.target,
            pos,
        );
        let (distance, _) = face_hit(origin, direction, &frame, self.shell.placements.half_ext[r])?;
        let at = (origin + direction.as_dvec3() * distance).to_array();
        let (pose, centre) = self.held_at(held, view, pos, frame, lift)?;
        Some((owner, pose, centre, at))
    }

    /// The held layout slot remains reserved until release or revocation.
    pub(crate) fn holds_kanban_plane(&self, item: ItemId) -> bool {
        self.cards
            .kanban
            .held_plane
            .is_some_and(|h| h.item == item && h.presenting)
    }

    pub(crate) fn move_kanban_plane(
        &mut self,
        row: Row,
        view: u32,
        output: usize,
        pos: [f64; 2],
    ) -> bool {
        let Some(held) = self
            .cards
            .kanban
            .held_plane
            .filter(|h| h.row == row && h.view == view)
        else {
            return false;
        };
        if self
            .cards
            .kanban
            .drag
            .as_ref()
            .is_some_and(|d| Instant::now() >= d.gesture.deadline)
        {
            self.cancel_kanban_drag();
        }
        if held.presenting
            && self.item_row(held.item) == Some(row)
            && self.cards.kanban.drag.is_some()
        {
            let pose = self
                .kanban_plane_target(&held, view, output, pos)
                .map(|(_, pose, ..)| pose)
                .or_else(|| {
                    self.held_at(&held, view, pos, held.original, 0.)
                        .map(|p| p.0)
                });
            if let Some(pose) = pose {
                self.place_row_box(row, pose, self.shell.placements.half_ext[row as usize]);
                self.seat.react(true);
            }
        }
        true
    }

    pub(super) fn restore_kanban_plane(&mut self) {
        let Some(held) = self.cards.kanban.held_plane.as_mut() else {
            return;
        };
        if !held.presenting {
            return;
        }
        held.presenting = false;
        let held = *held;
        if self.item_row(held.item) == Some(held.row)
            && self.cards.owner_of.get(&held.item) == Some(&held.owner)
        {
            self.place_row_box(
                held.row,
                held.original,
                self.shell.placements.half_ext[held.row as usize],
            );
            self.release_kanban_layout(held.item);
            if self
                .cards
                .owners
                .get(&held.owner)
                .is_some_and(|o| matches!(o.arrangement, Arrangement::Grid { .. }))
            {
                self.place_cards(held.owner);
            }
        }
    }

    pub(crate) fn end_kanban_plane(&mut self, row: Row) -> bool {
        if self.cards.kanban.held_plane.is_none_or(|h| h.row != row) {
            return false;
        }
        self.restore_kanban_plane();
        self.cards.kanban.held_plane = None;
        true
    }
}
