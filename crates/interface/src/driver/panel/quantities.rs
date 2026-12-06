//! The Quantities page (stage 030a): fixture B49's room of lamp housings counted by definition on
//! the incremental engine. Each listed definition shows its count, unit, mesh-measured area and
//! volume; the summary names the recipe, the revision counted and what recomputed. "Delete a
//! module" removes one module placement through an ordinary document op and one row changes.
use std::collections::BTreeSet;
use std::{cell::RefCell, rc::Rc};

use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_incremental::counts::{
    self, AREA_UNIT, COUNT_UNIT, Count, ERROR_CLASS, LampRoom, Missing, Pick, Quantity, Query,
    Recipe, Row, Scope, Takeoff, VOLUME_UNIT,
};
use lince_incremental::query::Outcome;
use lince_scene::doc::DocOp;
use lince_scene::ids::RevisionId;

pub const TITLE: &str = "Quantities";

pub struct Bench {
    room: LampRoom,
    takeoff: Takeoff,
    /// The inverses of the deletions made, newest last.
    undo: Vec<DocOp>,
    /// The rows last shown.
    shown: Vec<(RevisionId, Row)>,
    /// The rows whose value changed at the last read.
    changed: BTreeSet<RevisionId>,
    revision: String,
    recipe: Recipe,
    recomputed: String,
    status: String,
}

impl Default for Bench {
    fn default() -> Self {
        let room = counts::lamp_room();
        let mut takeoff = Takeoff::new(Recipe::parts());
        let status = match takeoff.sync(&room.doc, &Pick::Everything) {
            Ok(()) => String::new(),
            Err(e) => format!("The room could not be counted: {e}"),
        };
        takeoff.load_mesh(room.housing, room.housing_mesh.clone());
        takeoff.load_mesh(room.shade, room.shade_mesh.clone());
        let mut bench = Self {
            room,
            takeoff,
            undo: Vec::new(),
            shown: Vec::new(),
            changed: BTreeSet::new(),
            revision: String::new(),
            recipe: Recipe::parts(),
            recomputed: String::new(),
            status,
        };
        bench.read();
        bench.changed.clear();
        bench
    }
}

impl Bench {
    fn name(&self, key: RevisionId) -> String {
        self.room
            .doc
            .definitions
            .get(&key)
            .map_or_else(|| "Unknown definition".into(), |d| d.name.to_string())
    }

    /// Reads the takeoff again and notes which rows changed and what recomputed.
    fn read(&mut self) {
        let table = self.takeoff.table();
        let log = self.takeoff.take_log();
        self.changed = table
            .rows
            .iter()
            .filter(|(key, row)| !self.shown.contains(&(*key, *row)))
            .map(|(key, _)| *key)
            .collect();
        let mut ran = Vec::new();
        let mut recalled = 0usize;
        for entry in &log {
            let what = match entry.query {
                Query::Tally(d) => self.part(d, "contents"),
                Query::Selected(_) => "selection tally".to_owned(),
                Query::Measure(d) => self.part(d, "mesh measure"),
                Query::Header(_) => "listing".to_owned(),
                Query::Row(_, d) => self.part(d, "row"),
            };
            match entry.outcome {
                Outcome::Ran => ran.push(what),
                Outcome::Unchanged => ran.push(format!("{what} (unchanged)")),
                Outcome::Recalled => recalled = recalled.saturating_add(1),
                Outcome::Reused => {}
            }
        }
        self.recomputed = if ran.is_empty() {
            format!("Recomputed nothing · recalled {recalled}")
        } else {
            format!(
                "Recomputed {} · recalled {recalled}: {}",
                ran.len(),
                ran.join(", ")
            )
        };
        self.revision = table.revision.to_hex().chars().take(12).collect();
        self.recipe = table.recipe;
        self.shown = table.rows;
    }

    fn part(&self, definition: counts::Def, what: &str) -> String {
        let name = self
            .takeoff
            .key(definition)
            .map_or_else(|| "Unknown definition".into(), |k| self.name(k));
        format!("{name} {what}")
    }

    fn resync(&mut self) {
        if let Err(e) = self.takeoff.sync(&self.room.doc, &Pick::Everything) {
            self.status = format!("The room could not be counted: {e}");
        }
        self.read();
    }

    fn delete_module(&mut self) {
        let Some(slot) = self
            .room
            .modules
            .iter()
            .copied()
            .find(|s| self.room.doc.placements.contains_key(s))
        else {
            self.status = "No module placement is left to delete.".into();
            return;
        };
        let Some(was) = self.room.doc.placements.get(&slot).cloned() else {
            return;
        };
        match (DocOp::Remove { slot, was }).apply(&mut self.room.doc) {
            Ok(inverse) => {
                self.undo.push(inverse);
                self.status = "Deleted one module placement.".into();
                self.resync();
            }
            Err(e) => self.status = format!("The module was not deleted: {e}"),
        }
    }

    fn undo_delete(&mut self) {
        let Some(op) = self.undo.pop() else {
            self.status = "Nothing to undo.".into();
            return;
        };
        match op.apply(&mut self.room.doc) {
            Ok(_) => {
                self.status = "Restored the module placement.".into();
                self.resync();
            }
            Err(e) => self.status = format!("The undo did not apply: {e}"),
        }
    }

    fn toggle_meshes(&mut self) {
        if self.takeoff.meshes_loaded() {
            self.takeoff.unload_meshes();
            self.status = "Unloaded the meshes: counts stay, measures are unknown.".into();
        } else {
            self.takeoff
                .load_mesh(self.room.housing, self.room.housing_mesh.clone());
            self.takeoff
                .load_mesh(self.room.shade, self.room.shade_mesh.clone());
            self.status = "Loaded the meshes.".into();
        }
        self.read();
    }

    fn toggle_recipe(&mut self) {
        let next = match self.recipe.scope {
            Scope::Parts => Recipe::every_definition(),
            Scope::All => Recipe::parts(),
        };
        self.takeoff.set_recipe(next);
        self.status = String::new();
        self.read();
    }
}

pub(super) fn count_text(count: Count) -> String {
    match count {
        Count::Exact(n) => format!("{n} {COUNT_UNIT}"),
        Count::AtLeast(n) => format!("at least {n} {COUNT_UNIT}"),
    }
}

pub(super) fn quantity_text(quantity: Quantity, unit: &str) -> String {
    match quantity {
        Quantity::Known(value) => format!("{value:.3} {unit}"),
        Quantity::Unknown(Missing::MeshUnloaded) => "unknown (mesh unloaded)".into(),
        Quantity::Unknown(Missing::OpenMesh) => "none (open mesh)".into(),
        Quantity::Unknown(Missing::InvalidMesh) => "unknown (invalid mesh)".into(),
        Quantity::Unknown(Missing::Incomplete) => "unknown (incomplete count)".into(),
        Quantity::Unknown(Missing::NotExact) => "unknown (not exact)".into(),
        Quantity::Unknown(Missing::Ambiguous) => "unknown (ambiguous history)".into(),
        Quantity::Unknown(Missing::KernelFailed) => "unknown (history failed)".into(),
    }
}

/// The line a row shows: it begins with the definition's name, count and unit.
fn row_text(name: &str, row: &Row, changed: bool) -> String {
    let mut text = format!(
        "{name} · {} · area {} · volume {} · {ERROR_CLASS}",
        count_text(row.count),
        quantity_text(row.area, AREA_UNIT),
        quantity_text(row.volume, VOLUME_UNIT),
    );
    if changed {
        text.push_str(" · changed");
    }
    text
}

pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    let s = b.borrow();
    look::label(w, body, look::TITLE, look::INK, TITLE);
    look::label(
        w,
        body,
        look::BODY,
        look::INK,
        &format!(
            "Recipe {} · revision {} · {} rows",
            s.recipe.name,
            s.revision,
            s.shown.len()
        ),
    );
    look::paragraph(w, body, look::SMALL, look::INK, &s.recomputed);
    if !s.status.is_empty() {
        look::paragraph(w, body, look::SMALL, look::INK, &s.status);
    }
    let row = look::wrap_row(w, body);
    let mesh_label = if s.takeoff.meshes_loaded() {
        "Unload meshes"
    } else {
        "Load meshes"
    };
    let recipe_label = match s.recipe.scope {
        Scope::Parts => "Count every definition",
        Scope::All => "Count parts",
    };
    for label in ["Delete a module", "Undo delete", mesh_label, recipe_label] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            {
                let mut s = b.borrow_mut();
                match label {
                    "Delete a module" => s.delete_module(),
                    "Undo delete" => s.undo_delete(),
                    "Unload meshes" | "Load meshes" => s.toggle_meshes(),
                    _ => s.toggle_recipe(),
                }
            }
            let n = w.get(changed);
            w.set(changed, n.wrapping_add(1));
        });
    }
    for (key, r) in &s.shown {
        look::label(
            w,
            body,
            look::BODY,
            look::INK,
            &row_text(&s.name(*key), r, s.changed.contains(key)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(b: &Bench, key: RevisionId) -> String {
        let (_, row) = b
            .shown
            .iter()
            .find(|(k, _)| *k == key)
            .expect("the definition is listed");
        row_text(&b.name(key), row, b.changed.contains(&key))
    }

    #[test]
    fn deleting_a_module_changes_one_row() {
        let mut b = Bench::default();
        assert!(b.status.is_empty(), "{}", b.status);
        let (housing, shade) = (b.room.housing, b.room.shade);
        assert!(line(&b, housing).starts_with("Lamp housing · 5 ea · area 7.500 m²"));
        assert_eq!(
            line(&b, shade),
            "Lamp shade · 1 ea · area 1.250 m² · volume none (open mesh) · mesh-measured"
        );
        b.delete_module();
        assert_eq!(b.changed, BTreeSet::from([housing]));
        assert!(line(&b, housing).starts_with("Lamp housing · 3 ea"));
        assert!(line(&b, housing).ends_with(" · changed"));
        assert!(b.recomputed.contains("Lamp shade row (unchanged)"));
        assert!(!b.recomputed.contains("contents"));
        b.toggle_meshes();
        assert!(line(&b, housing).starts_with("Lamp housing · 3 ea · area unknown"));
        b.undo_delete();
        assert!(line(&b, housing).starts_with("Lamp housing · 5 ea"));
        b.toggle_recipe();
        assert!(line(&b, b.room.module).starts_with("Lamp module · 2 ea"));
    }
}
