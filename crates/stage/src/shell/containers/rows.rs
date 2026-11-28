//! Query cards in an authored layout are real child placements. Update the
//! family once per publication; the ordinary solver owns placement, scrolling
//! and the cut used by drawing and hit testing.
use super::*;
use std::collections::HashSet;

impl<H: Host> Stage<H> {
    pub(crate) fn layout_reflowing(&self) -> bool { self.shell.layouts.placing }

    pub(crate) fn layout_result_offset(&self, owner: ItemId, item: ItemId) -> Option<[f32; 2]> {
        let layouts = &self.shell.layouts;
        (layouts.parent.get(&item) == Some(&owner)).then(|| layouts.offset.get(&item).copied()).flatten()
    }

    pub(crate) fn restore_free_result_offsets(&mut self, owner: ItemId, rows: &HashMap<ItemId, (ItemId, [f32; 2])>) {
        let layouts = &mut self.shell.layouts;
        if !layouts.rules.get(&owner).is_some_and(|r| r.flow == Flow::Free) { return; }
        let mut changed = false;
        for (&item, &(parent, offset)) in rows {
            if parent == owner && layouts.parent.get(&item) == Some(&owner) {
                changed |= layouts.offset.insert(item, offset) != Some(offset);
            }
        }
        if changed { self.layout_solve(owner); }
    }

    pub(crate) fn layout_result_rows(&mut self, owner: ItemId, before: &[ItemId], after: &[ItemId]) {
        if self.shell.layouts.placing || self.item_row(owner).is_none() { return; }
        let wanted: HashSet<_> = after.iter().copied().collect();
        let child_rules = LayoutRules {
            axes: [
                lince_wire::container::AxisRule { sizing: Sizing::Fill, ..Default::default() },
                lince_wire::container::AxisRule { sizing: Sizing::Fit, ..Default::default() },
            ],
            ..Default::default()
        };
        let mut removed = HashSet::new();
        {
            let layouts = &mut self.shell.layouts;
            layouts.placing = true;
            for &child in before {
                if wanted.contains(&child) || layouts.parent.get(&child) != Some(&owner) { continue; }
                layouts.parent.remove(&child);
                layouts.offset.remove(&child);
                if layouts.rules.get(&child) == Some(&child_rules) { layouts.rules.remove(&child); }
                removed.insert(child);
            }
            if let Some(members) = layouts.members.get_mut(&owner) {
                members.retain(|child| !removed.contains(child));
                if members.is_empty() { layouts.members.remove(&owner); }
            }
        }
        // The detached roots lose the saved cut, including a freely held row.
        for &child in &removed { self.layout_clips(child); }
        for &child in after {
            if self.shell.layouts.parent.contains_key(&child) { continue; }
            if self.set_layout_parent(child, Some(owner)).is_ok() {
                self.set_layout_rules(child, Some(child_rules));
            }
        }
        let layouts = &mut self.shell.layouts;
        let parents = &layouts.parent;
        if let Some(members) = layouts.members.get_mut(&owner) {
            // The authored children keep their order. The query family follows
            // the Protein's order, including a reorder without new records.
            members.retain(|item| !wanted.contains(item));
            members.extend(after.iter().copied().filter(|item| parents.get(item) == Some(&owner)));
        }
        layouts.placing = false;
        self.layout_solve(owner);
    }
}
