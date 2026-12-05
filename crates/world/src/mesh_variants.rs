//! Captured edits of supplied meshes. Source geometry and instance transforms are independent.
use crate::mesh::MeshData;
use lince_scene::ids::{RevisionId, SlotId};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Operations are exact values suitable for sharing a variant across placements.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Edit {
    Colour(u32),
    UniformScalePermille(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Recipe {
    pub source: RevisionId,
    pub edits: Vec<Edit>,
}

#[derive(Debug, Clone, Copy)]
pub enum Scope {
    Selected,
    SharedDefinition,
}

/// Before and after assignments of one undoable selection edit.
#[derive(Debug, Clone)]
pub struct Batch(Vec<(SlotId, Recipe, Recipe)>);

#[derive(Default)]
pub struct Variants {
    sources: BTreeMap<RevisionId, Arc<MeshData>>,
    slots: BTreeMap<SlotId, Recipe>,
    products: BTreeMap<Recipe, Arc<MeshData>>,
}
impl Variants {
    pub fn add_source(&mut self, id: RevisionId, mesh: Arc<MeshData>) -> bool {
        if self.sources.contains_key(&id) {
            return false;
        }
        self.sources.insert(id, mesh);
        true
    }
    pub fn place(&mut self, slot: SlotId, source: RevisionId) -> bool {
        if !self.sources.contains_key(&source) || self.slots.contains_key(&slot) {
            return false;
        }
        self.slots.insert(
            slot,
            Recipe {
                source,
                edits: Vec::new(),
            },
        );
        true
    }
    pub fn recipe(&self, slot: SlotId) -> Option<&Recipe> {
        self.slots.get(&slot)
    }
    pub fn mesh(&self, slot: SlotId) -> Option<&Arc<MeshData>> {
        let recipe = self.recipe(slot)?;
        if recipe.edits.is_empty() {
            self.sources.get(&recipe.source)
        } else {
            self.products.get(recipe)
        }
    }
    /// Capture the whole target set, including each expected input revision, before preview.
    pub fn capture(&self, selected: &BTreeSet<SlotId>, scope: Scope, edit: Edit) -> Option<Batch> {
        if selected.is_empty() || matches!(edit, Edit::UniformScalePermille(0)) {
            return None;
        }
        let sources = selected
            .iter()
            .map(|s| self.recipe(*s).map(|r| r.source))
            .collect::<Option<BTreeSet<_>>>()?;
        let mut changes = Vec::new();
        for (id, recipe) in &self.slots {
            if selected.contains(id)
                || (matches!(scope, Scope::SharedDefinition) && sources.contains(&recipe.source))
            {
                let mut next = recipe.clone();
                next.edits.push(edit.clone());
                changes.push((*id, recipe.clone(), next));
            }
        }
        Some(Batch(changes))
    }
    /// Check every captured assignment before replacing any; return one guarded inverse.
    pub fn apply(&mut self, batch: Batch) -> Option<Batch> {
        let mut pending = BTreeMap::new();
        for (slot, from, to) in &batch.0 {
            if self.slots.get(slot) != Some(from) {
                return None;
            }
            if !to.edits.is_empty() && !self.products.contains_key(to) && !pending.contains_key(to)
            {
                let mut mesh = self.sources.get(&to.source)?.as_ref().clone();
                for edit in &to.edits {
                    match edit {
                        Edit::Colour(c) => {
                            for v in &mut mesh.vertices {
                                v.colour = *c;
                            }
                        }
                        Edit::UniformScalePermille(n) => {
                            let factor = *n as f32 / 1000.;
                            for v in &mut mesh.vertices {
                                for x in &mut v.pos {
                                    *x *= factor;
                                    if !x.is_finite() {
                                        return None;
                                    }
                                }
                            }
                            for l in &mut mesh.levels {
                                l.error *= factor;
                                if !l.error.is_finite() {
                                    return None;
                                }
                            }
                        }
                    }
                }
                pending.insert(to.clone(), Arc::new(mesh));
            }
        }
        self.products.extend(pending);
        let mut inverse = Vec::new();
        for (slot, from, to) in batch.0 {
            self.slots.insert(slot, to.clone());
            inverse.push((slot, to, from));
        }
        self.collect();
        Some(Batch(inverse))
    }
    pub fn remove(&mut self, slot: SlotId) {
        self.slots.remove(&slot);
        self.collect();
    }
    fn collect(&mut self) {
        let live: BTreeSet<_> = self.slots.values().collect();
        self.products.retain(|key, _| live.contains(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_selected_copies_share_geometry_through_undo_and_collection() {
        let mut v = Variants::default();
        let source = RevisionId::generate();
        let original = Arc::new(crate::mesh::unit_box());
        v.add_source(source, original.clone());
        let [a, b, c] = std::array::from_fn(|_| SlotId::generate());
        for id in [a, b, c] {
            assert!(v.place(id, source));
        }
        let batch = v
            .capture(&[a, b].into(), Scope::Selected, Edit::Colour(0x12345678))
            .unwrap();
        let undo = v.apply(batch).unwrap();
        assert!(Arc::ptr_eq(v.mesh(a).unwrap(), v.mesh(b).unwrap()));
        assert!(Arc::ptr_eq(v.mesh(c).unwrap(), &original));
        let redo = v.apply(undo).unwrap();
        assert!(v.products.is_empty());
        v.apply(redo).unwrap();
        v.remove(a);
        v.remove(b);
        assert!(v.products.is_empty());
    }
}

/// A stable desktop asset id for immutable source content and exact shape scale.
pub fn scaled_asset_id(source: &[u8], permille: u32) -> String {
    let mut h = blake3::Hasher::new_derive_key("Lince model uniform shape variant v1");
    h.update(&permille.to_le_bytes());
    h.update(source);
    h.finalize().to_hex()[..32].to_owned()
}
