//! Derived Kanban cards use the layout solver's coordinates in their owner's face plane.
use super::*;
use lince_wire::container::LayoutRules;
use lince_world::math::{DVec3, Quat};

pub(super) const FACE_LIFT: f64 = 0.125;

impl<H: Host> Stage<H> {
    pub(crate) fn card_plane_layout(&self, owner: ItemId) -> Option<(LayoutRules, Option<f32>)> {
        match &self.cards.owners.get(&owner)?.arrangement {
            Arrangement::Plane { rules, card_width } => Some((*rules, *card_width)),
            _ => None,
        }
    }

    pub(crate) fn plane_parent_row(&self, item: ItemId) -> Option<Row> {
        let owner = *self.cards.owner_of.get(&item)?;
        self.card_plane_layout(owner)?;
        if self.saved.pid(self.item_row(item)?).is_some() {
            return None;
        }
        self.layout_result_offset(owner, item)?;
        self.item_row(owner)
    }

    pub(crate) fn plane_offset(&self, owner: ItemId, item: ItemId) -> Option<[f32; 2]> {
        let parent = self.plane_parent_row(item)?;
        if Some(parent) != self.item_row(owner) {
            return None;
        }
        let row = self.item_row(item)? as usize;
        let pl = &self.shell.placements;
        let frame = pl.resolved[parent as usize];
        let delta = DVec3::from_array(pl.resolved[row].pos) - DVec3::from_array(frame.pos);
        let local =
            Quat::from_array(frame.rot).conjugate().rotate_d(delta) * (1. / f64::from(frame.scale));
        let half = pl.half_ext[parent as usize];
        Some([
            local.x as f32 + half[0] - pl.half_ext[row][0],
            local.y as f32 + half[1] - pl.half_ext[row][1],
        ])
    }

    /// Keep the world's top-left corner fixed when an authored plane fits its content.
    pub(crate) fn resized_plane(&self, item: ItemId, size: [f32; 2]) -> Option<(Pose, [f32; 3])> {
        self.card_plane_layout(item)?;
        let row = self.item_row(item)? as usize;
        let frame = self.shell.placements.resolved[row];
        let half = self.shell.placements.half_ext[row];
        let next = [size[0] * 0.5, size[1] * 0.5, half[2]];
        let shift = DVec3::new(
            f64::from(next[0] - half[0]),
            f64::from(next[1] - half[1]),
            0.,
        ) * f64::from(frame.scale);
        let centre = DVec3::from_array(frame.pos) + Quat::from_array(frame.rot).rotate_d(shift);
        Some((
            Pose {
                pos: centre.to_array(),
                ..frame
            },
            next,
        ))
    }

    /// The current card centre without the draw separation, for a spatial gesture.
    pub(crate) fn card_plane_point(&self, owner: ItemId, row: Row) -> Option<[f64; 3]> {
        use crate::shell::placements::ContentRef;
        let pl = &self.shell.placements;
        let ContentRef::Native(item) = *pl.content.get(row as usize)? else {
            return None;
        };
        if self.cards.owner_of.get(&item) != Some(&owner) {
            return None;
        }
        let parent = pl.resolved[self.plane_parent_row(item)? as usize];
        let card = pl.resolved[row as usize];
        if card.rot != parent.rot || card.scale != parent.scale {
            return None;
        }
        let lift = Quat::from_array(parent.rot).rotate_d(DVec3::new(
            0.,
            0.,
            FACE_LIFT * f64::from(parent.scale),
        ));
        Some((DVec3::from_array(card.pos) - lift).to_array())
    }

    pub(crate) fn place_plane_card(
        &mut self,
        owner: ItemId,
        item: ItemId,
        offset: [f32; 2],
        size: [f32; 2],
    ) -> bool {
        if self.cards.owner_of.get(&item) != Some(&owner) {
            return false;
        }
        let Some(parent) = self.plane_parent_row(item) else {
            return false;
        };
        let Some(row) = self.item_row(item) else {
            return false;
        };
        let pl = &self.shell.placements;
        let p = pl.resolved[parent as usize];
        let h = pl.half_ext[parent as usize];
        let local = DVec3::new(
            f64::from(offset[0]) + f64::from(size[0]) * 0.5 - f64::from(h[0]),
            f64::from(offset[1]) + f64::from(size[1]) * 0.5 - f64::from(h[1]),
            FACE_LIFT,
        );
        let pos =
            DVec3::from_array(p.pos) + Quat::from_array(p.rot).rotate_d(local * f64::from(p.scale));
        let pose = Pose {
            pos: pos.to_array(),
            ..p
        };
        let outside =
            lince_wire::unvalidated::allows(lince_wire::unvalidated::path::PLACEMENT_CLIP)
                && self.card_plane_layout(owner).is_some_and(|(rules, _)| {
                    (0..2).any(|axis| {
                        rules.overflow[axis] != lince_wire::container::Overflow::Visible
                            && (offset[axis] >= 2. * h[axis] || offset[axis] + size[axis] <= 0.)
                    })
                });
        let hidden = pl.hidden(parent) || outside;
        self.stop_row_slide(row);
        self.place_row_box(row, pose, [size[0] * 0.5, size[1] * 0.5, 0.]);
        self.set_hidden(row, hidden);
        true
    }
}
