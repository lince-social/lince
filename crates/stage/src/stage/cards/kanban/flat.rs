//! Ordinary Kanban columns publish their Areas in world XY. The resolved
//! owner face supplies the pick plane for a spatial pointer gesture.
use super::*;

impl<H: Host> Stage<H> {
    fn flat_kanban_face(&self, row: Row, item: ItemId) -> Option<Pose> {
        let slots = &self.shell.placements;
        let i = row as usize;
        if self.item_row(item) != Some(row)
            || slots.content.get(i) != Some(&ContentRef::Native(item))
        {
            return None;
        }
        let flags = slots.flags[i];
        let excluded = pl_flags::HIDDEN
            | pl_flags::REMOVED
            | pl_flags::PINNED
            | pl_flags::ANCHORED
            | pl_flags::PRESENTATION;
        let face = slots.resolved[i];
        let half = slots.half_ext[i];
        (flags & pl_flags::LIVE_SLOT != 0
            && flags & excluded == 0
            && !face.is_rotated()
            && face.pos[2] == 0.0
            && face.pos.iter().all(|v| v.is_finite())
            && face.scale.is_finite()
            && face.scale > 0.0
            && half[..2].iter().all(|v| v.is_finite() && *v > 0.0))
        .then_some(face)
    }

    pub(super) fn flat_kanban_area(
        &self,
        column: ItemId,
        key: u32,
        id: AreaId,
        def: &AreaDef,
    ) -> Option<ColumnArea> {
        if key != 0
            || def.key != key
            || !self.cards.kanban.columns.contains_key(&column)
            || self.cards.kanban.planes.contains_key(&column)
        {
            return None;
        }
        let group = self.cards.owners.get(&column)?;
        if !matches!(
            group.arrangement,
            Arrangement::Container(_) | Arrangement::Grid { .. }
        ) || !group
            .areas
            .iter()
            .any(|(k, a, d)| *k == key && *a == id && d == def)
        {
            return None;
        }
        let frame = self.flat_kanban_face(self.item_row(column)?, column)?;
        let spec = self.inner_area(column, def)?;
        spec.active.then_some(ColumnArea {
            owner: column,
            key,
            id,
            spec,
            frame: Some(frame),
            oriented: false,
        })
    }

    pub(super) fn flat_kanban_point(&self, owner: ItemId, row: Row) -> Option<[f64; 3]> {
        let slots = &self.shell.placements;
        let ContentRef::Native(item) = *slots.content.get(row as usize)? else {
            return None;
        };
        if self.cards.owner_of.get(&item) != Some(&owner)
            || self.saved.pid(row).is_some()
            || self.is_graph_body(row)
            || self.tiled_member(row)
        {
            return None;
        }
        let group = self.cards.owners.get(&owner)?;
        let (key, id, def) = group.areas.iter().find(|(key, ..)| *key == 0)?;
        self.flat_kanban_area(owner, *key, *id, def)?;
        if !group
            .cards
            .iter()
            .any(|card| card.item == item && !card.member)
            || slots.workspace[self.item_row(owner)? as usize] != slots.workspace[row as usize]
        {
            return None;
        }
        if matches!(group.arrangement, Arrangement::Container(_)) {
            self.layout_result_offset(owner, item)?;
        }
        Some(self.flat_kanban_face(row, item)?.pos)
    }
}
