//! Query cards in an authored layout are real child placements. Update the
//! family once per publication; the ordinary solver owns placement, scrolling
//! and the cut used by drawing and hit testing.
use super::*;
use std::collections::HashSet;

impl<H: Host> Stage<H> {
    pub(crate) fn layout_reflowing(&self) -> bool {
        self.shell.layouts.placing
    }

    fn kanban_layout_owner(&self, item: ItemId) -> Option<ItemId> {
        let owner = *self.shell.layouts.parent.get(&item)?;
        self.is_layout_result(owner, item).then_some(owner)
    }

    pub(crate) fn holds_kanban_layout(&self, item: ItemId) -> bool {
        self.holds_kanban_plane(item) && self.kanban_layout_owner(item).is_some()
    }

    /// The pointer released its row. Reapply the source's current solved slot,
    /// including any scroll or content-size change since pickup.
    pub(crate) fn release_kanban_layout(&mut self, item: ItemId) {
        if let Some(owner) = self.kanban_layout_owner(item) {
            self.layout_solve(owner);
        }
    }

    pub(crate) fn layout_result_offset(&self, owner: ItemId, item: ItemId) -> Option<[f32; 2]> {
        let layouts = &self.shell.layouts;
        (layouts.parent.get(&item) == Some(&owner))
            .then(|| layouts.offset.get(&item).copied())
            .flatten()
    }

    pub(crate) fn restore_free_result_offsets(
        &mut self,
        owner: ItemId,
        rows: &HashMap<ItemId, (ItemId, [f32; 2])>,
    ) {
        let layouts = &mut self.shell.layouts;
        if !layouts
            .rules
            .get(&owner)
            .is_some_and(|r| r.flow == Flow::Free)
        {
            return;
        }
        let mut changed = false;
        for (&item, &(parent, offset)) in rows {
            if parent == owner && layouts.parent.get(&item) == Some(&owner) {
                changed |= layouts.offset.insert(item, offset) != Some(offset);
            }
        }
        if changed {
            self.layout_solve(owner);
        }
    }

    pub(crate) fn layout_result_rows(
        &mut self,
        owner: ItemId,
        before: &[ItemId],
        after: &[ItemId],
    ) {
        if self.shell.layouts.placing || self.item_row(owner).is_none() {
            return;
        }
        let wanted: HashSet<_> = after.iter().copied().collect();
        let plane = self.card_plane_layout(owner);
        let width = plane.and_then(|(_, width)| width);
        let child_rules = LayoutRules {
            axes: [
                width.map_or_else(
                    || lince_wire::container::AxisRule {
                        sizing: Sizing::Fill,
                        ..Default::default()
                    },
                    |width| lince_wire::container::AxisRule {
                        sizing: Sizing::Fixed,
                        min: width,
                        max: width,
                    },
                ),
                lince_wire::container::AxisRule {
                    sizing: Sizing::Fit,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut removed = HashSet::new();
        {
            let layouts = &mut self.shell.layouts;
            layouts.placing = true;
            for &child in before {
                if wanted.contains(&child) || layouts.parent.get(&child) != Some(&owner) {
                    continue;
                }
                layouts.parent.remove(&child);
                layouts.offset.remove(&child);
                if layouts.rules.get(&child).is_some_and(|old| {
                    let width = old.axes[0];
                    *old == child_rules
                        || (width.sizing == Sizing::Fixed
                            && width.min == width.max
                            && *old
                                == LayoutRules {
                                    axes: [width, child_rules.axes[1]],
                                    ..child_rules
                                })
                }) {
                    layouts.rules.remove(&child);
                }
                removed.insert(child);
            }
            if let Some(members) = layouts.members.get_mut(&owner) {
                members.retain(|child| !removed.contains(child));
                if members.is_empty() {
                    layouts.members.remove(&owner);
                }
            }
        }
        for &child in &removed {
            self.layout_clips(child);
        }
        let mut next_y = plane.map_or(0., |(rules, _)| rules.padding);
        for &child in after {
            let joined = !self.shell.layouts.parent.contains_key(&child)
                && self.set_layout_parent(child, Some(owner)).is_ok();
            if self.shell.layouts.parent.get(&child) != Some(&owner) {
                continue;
            }
            self.set_layout_rules(child, Some(child_rules));
            if let Some((rules, _)) = plane
                && rules.flow == Flow::Free
            {
                if joined {
                    self.shell
                        .layouts
                        .offset
                        .insert(child, [rules.padding, next_y]);
                }
                let y = self
                    .shell
                    .layouts
                    .offset
                    .get(&child)
                    .map_or(next_y, |p| p[1]);
                let height = self.layout_frame(child).map_or(0., |(_, size, _)| size[1]);
                next_y = next_y.max(y + height + rules.gap);
            }
        }
        let layouts = &mut self.shell.layouts;
        let parents = &layouts.parent;
        if let Some(members) = layouts.members.get_mut(&owner) {
            members.retain(|item| !wanted.contains(item));
            members.extend(
                after
                    .iter()
                    .copied()
                    .filter(|item| parents.get(item) == Some(&owner)),
            );
        }
        layouts.placing = false;
        self.layout_solve(owner);
    }
}
