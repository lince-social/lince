//! The Exact takeoff page (stage 063, Workspace 11.T05, D11.7, D10.9): fixture B50's door set
//! taken off on the incremental engine, its exact parts measured by stage 062's kernel
//! (`lince_world::exact_finish`) through the same rows as stage 030a's counts. Each line shows
//! its count, length, area and volume with their units and where they come from; the summary
//! names the revision, the earlier takeoff kept and what changed between them. "Add a panel"
//! places one more door panel through an ordinary document op; "Make one panel 45 mm" gives one
//! panel another history, so the panel's measure is ambiguous and named for repair until
//! "Repair the panel".
use std::{cell::RefCell, rc::Rc};

use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_incremental::counts::exact::{self, DoorSet, Revisions};
use lince_incremental::counts::{
    AREA_UNIT, ExactSolid, LENGTH_UNIT, Pick, Recipe, Repair, Row, Table, Takeoff, VOLUME_UNIT,
};
use lince_scene::doc::DocOp;
use lince_scene::doc::finish::Shape;
use lince_scene::ids::{RevisionId, SlotId};

use super::quantities::{count_text, quantity_text};

pub const TITLE: &str = "Exact takeoff";

/// The kernel: stage 062's exact adapter, its area, volume and overall size.
pub fn kernel(shape: &Shape) -> Result<ExactSolid, String> {
    lince_world::exact_finish::evaluate(&shape.features)
        .map(|solid| ExactSolid {
            size: solid.size,
            area: solid.area(),
            volume: solid.volume(),
        })
        .map_err(|failure| failure.to_string())
}

pub struct Bench {
    set: DoorSet,
    takeoff: Takeoff,
    kept: Revisions,
    /// The panels added, newest last, with the inverse of each placement.
    added: Vec<(SlotId, DocOp)>,
    /// The inverse of the edit that made one panel 45 mm thick, while it stands.
    odd: Option<DocOp>,
    kernel_calls: u64,
    status: String,
}

impl Default for Bench {
    fn default() -> Self {
        let set = exact::door_set();
        let mut bench = Self {
            set,
            takeoff: Takeoff::new(Recipe::parts()),
            kept: Revisions::default(),
            added: Vec::new(),
            odd: None,
            kernel_calls: 0,
            status: String::new(),
        };
        bench.resync();
        bench
    }
}

fn short(table: &Table) -> String {
    table.revision.to_hex().chars().take(12).collect()
}

impl Bench {
    fn name(&self, key: RevisionId) -> String {
        self.set
            .doc
            .definitions
            .get(&key)
            .map_or_else(|| "Unknown definition".into(), |d| d.name.to_string())
    }

    /// Takes the door set off again and keeps the takeoff by its revision.
    fn resync(&mut self) {
        match self
            .takeoff
            .sync_exact(&self.set.doc, &Pick::Everything, &kernel)
        {
            Ok(()) => {
                let table = self.takeoff.table();
                self.kept.keep(table);
            }
            Err(e) => self.status = format!("The door set could not be taken off: {e}"),
        }
        self.kernel_calls = self
            .kernel_calls
            .saturating_add(self.takeoff.take_kernel_calls());
    }

    fn apply(&mut self, op: &DocOp) -> Result<DocOp, String> {
        op.apply(&mut self.set.doc).map_err(|e| e.to_string())
    }

    fn add_panel(&mut self) {
        let x = self.set.panels.len().saturating_add(self.added.len()) as f64;
        let slot = SlotId::generate();
        let op = DocOp::Place {
            slot,
            placement: exact::panel_placement(self.set.panel, x),
        };
        match self.apply(&op) {
            Ok(inverse) => {
                self.added.push((slot, inverse));
                self.status = "Added one door panel.".into();
                self.resync();
            }
            Err(e) => self.status = format!("The panel was not added: {e}"),
        }
    }

    fn undo_add(&mut self) {
        let Some((_, inverse)) = self.added.pop() else {
            self.status = "No added panel to undo.".into();
            return;
        };
        match self.apply(&inverse) {
            Ok(_) => {
                self.status = "Removed the added panel.".into();
                self.resync();
            }
            Err(e) => self.status = format!("The undo did not apply: {e}"),
        }
    }

    fn toggle_odd(&mut self) {
        if let Some(inverse) = self.odd.take() {
            match self.apply(&inverse) {
                Ok(_) => self.status = "Repaired: every panel carries one history.".into(),
                Err(e) => {
                    self.status = format!("The repair did not apply: {e}");
                    self.odd = Some(inverse);
                    return;
                }
            }
        } else {
            let Some(slot) = self.set.panels.get(1).copied() else {
                return;
            };
            let from = self
                .set
                .doc
                .placements
                .get(&slot)
                .and_then(|p| p.shape.clone());
            let op = DocOp::Shape {
                slot,
                from,
                to: Some(exact::panel_of(0.045)),
            };
            match self.apply(&op) {
                Ok(inverse) => {
                    self.odd = Some(inverse);
                    self.status = "Made one panel 45 mm thick.".into();
                }
                Err(e) => {
                    self.status = format!("The panel was not changed: {e}");
                    return;
                }
            }
        }
        self.resync();
    }

    /// The summary: the revision, the lines, the kernel's calls and the earlier takeoff kept.
    fn summary(&self) -> String {
        let Some(latest) = self.kept.latest() else {
            return format!("{TITLE} · nothing taken off");
        };
        let mut text = format!(
            "{TITLE} · {} · revision {} · {} rows · kernel asked {} times · mass unknown (no material)",
            latest.recipe.name,
            short(latest),
            latest.rows.len(),
            self.kernel_calls
        );
        if let Some(earlier) = self.kept.previous() {
            text.push_str(&format!(" · earlier revision {}", short(earlier)));
        }
        text
    }

    /// What changed from the earlier takeoff to the latest, one phrase a line.
    fn changes(&self) -> Option<String> {
        let (earlier, latest) = (self.kept.previous()?, self.kept.latest()?);
        let phrases: Vec<String> = exact::compare(earlier, latest)
            .iter()
            .map(|delta| {
                let count = |row: Option<Row>| row.map(|r| r.count);
                let name = self.name(delta.definition);
                match (count(delta.before), count(delta.after)) {
                    (Some(before), Some(after)) if before == after => {
                        format!("{name} measures")
                    }
                    (before, after) => {
                        let text = |c: Option<_>| c.map_or_else(|| "none".into(), count_text);
                        format!("{name} {} → {}", text(before), text(after))
                    }
                }
            })
            .collect();
        Some(if phrases.is_empty() {
            "Changed since the earlier takeoff: nothing".into()
        } else {
            format!("Changed since the earlier takeoff: {}", phrases.join(", "))
        })
    }

    fn repair_text(&self, repair: &Repair) -> String {
        match repair {
            Repair::Gone(slot) => format!("Repair · the picked placement {slot} is gone"),
            Repair::Ambiguous {
                definition,
                placements,
            } => format!(
                "Repair · {}: its {} placements carry different histories",
                self.name(*definition),
                placements.len()
            ),
            Repair::Failed { definition, why } => {
                format!("Repair · {}: {why}", self.name(*definition))
            }
        }
    }
}

/// A line: the definition's name, count, length, area, volume and where they come from.
fn row_text(name: &str, row: &Row) -> String {
    format!(
        "{name} · {} · length {} · area {} · volume {} · {}",
        count_text(row.count),
        quantity_text(row.length, LENGTH_UNIT),
        quantity_text(row.area, AREA_UNIT),
        quantity_text(row.volume, VOLUME_UNIT),
        row.provenance.class().unwrap_or("unmeasured"),
    )
}

pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    let s = b.borrow();
    look::label(w, body, look::TITLE, look::INK, TITLE);
    look::paragraph(w, body, look::BODY, look::INK, &s.summary());
    if !s.status.is_empty() {
        look::paragraph(w, body, look::SMALL, look::INK, &s.status);
    }
    if let Some(changes) = s.changes() {
        look::label(w, body, look::SMALL, look::INK, &changes);
    }
    if let Some(latest) = s.kept.latest() {
        for repair in &latest.repair {
            look::label(w, body, look::SMALL, look::INK, &s.repair_text(repair));
        }
    }
    let row = look::wrap_row(w, body);
    let odd_label = if s.odd.is_some() {
        "Repair the panel"
    } else {
        "Make one panel 45 mm"
    };
    for label in ["Add a panel", "Undo add", odd_label] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            {
                let mut s = b.borrow_mut();
                match label {
                    "Add a panel" => s.add_panel(),
                    "Undo add" => s.undo_add(),
                    _ => s.toggle_odd(),
                }
            }
            let n = w.get(changed);
            w.set(changed, n.wrapping_add(1));
        });
    }
    if let Some(latest) = s.kept.latest() {
        for (key, r) in &latest.rows {
            look::label(w, body, look::BODY, look::INK, &row_text(&s.name(*key), r));
        }
    }
    if let Some(earlier) = s.kept.previous() {
        for (key, r) in &earlier.rows {
            look::label(
                w,
                body,
                look::SMALL,
                look::MUTED,
                &format!("Earlier · {}", row_text(&s.name(*key), r)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(b: &Bench, key: RevisionId) -> String {
        let latest = b.kept.latest().expect("a takeoff");
        let (_, row) = latest
            .rows
            .iter()
            .find(|(k, _)| *k == key)
            .expect("the definition is listed");
        row_text(&b.name(key), row)
    }

    /// The completion check on the page: one panel added, the count and the exact measures
    /// change, the earlier takeoff stays readable; one panel given another history stays listed
    /// and is named for repair.
    #[test]
    fn adding_a_panel_keeps_the_earlier_takeoff_and_an_odd_panel_asks_repair() {
        let mut b = Bench::default();
        assert!(b.status.is_empty(), "{}", b.status);
        let (panel, bracket, handle) = (b.set.panel, b.set.bracket, b.set.handle);
        assert_eq!(
            line(&b, panel),
            "Door panel · 4 ea · length 3.600 m · area 16.080 m² · volume 0.302 m³ · exact"
        );
        assert!(line(&b, bracket).starts_with("Mounting bracket · 8 ea · length 0.960 m"));
        assert!(line(&b, bracket).ends_with(" · exact"));
        assert!(line(&b, handle).starts_with("Handle · 4 ea · length unknown (mesh unloaded)"));
        assert_eq!(b.kernel_calls, 2);
        assert!(b.changes().is_none());

        b.add_panel();
        assert_eq!(
            line(&b, panel),
            "Door panel · 5 ea · length 4.500 m · area 20.100 m² · volume 0.378 m³ · exact"
        );
        assert_eq!(b.kernel_calls, 2, "the new panel's history was measured");
        assert_eq!(
            b.changes().as_deref(),
            Some("Changed since the earlier takeoff: Door panel 4 ea → 5 ea")
        );
        let earlier = b.kept.previous().expect("the earlier takeoff");
        assert!(
            earlier
                .rows
                .iter()
                .any(|(k, r)| *k == panel && row_text("Door panel", r).starts_with("Door panel · 4 ea"))
        );
        assert!(b.summary().contains(" · earlier revision "));

        b.toggle_odd();
        assert_eq!(
            line(&b, panel),
            "Door panel · 5 ea · length unknown (ambiguous history) · area unknown (ambiguous history) · volume unknown (ambiguous history) · unmeasured"
        );
        let latest = b.kept.latest().expect("a takeoff");
        assert_eq!(
            latest
                .repair
                .iter()
                .map(|r| b.repair_text(r))
                .collect::<Vec<_>>(),
            vec!["Repair · Door panel: its 5 placements carry different histories".to_owned()]
        );
        b.toggle_odd();
        assert!(line(&b, panel).ends_with(" · exact"));
        assert!(b.kept.latest().is_some_and(|t| t.repair.is_empty()));
        b.undo_add();
        assert!(line(&b, panel).starts_with("Door panel · 4 ea"));
    }

    /// The kernel is stage 062's adapter: its measures match the faces added up by hand.
    #[test]
    fn the_kernel_measures_the_fixture_exactly() {
        let panel = kernel(&exact::panel_shape()).expect("a panel");
        assert!((panel.area - 4.02).abs() < 1e-12);
        assert!((panel.volume - 0.0756).abs() < 1e-15);
        assert_eq!(panel.size, [0.9, 0.04, 2.1]);
        let bracket = kernel(&exact::bracket_shape()).expect("a bracket");
        let disc = std::f64::consts::PI * 0.004 * 0.004;
        assert!((bracket.volume - (0.12 * 0.04 * 0.006 - 2.0 * disc * 0.006)).abs() < 1e-15);
        let wide = Shape {
            features: vec![
                lince_scene::doc::finish::Feature::Block {
                    size: [0.12, 0.04, 0.006],
                },
                lince_scene::doc::finish::Feature::Pattern {
                    count: 3,
                    pitch: 0.06,
                    diameter: 0.008,
                },
            ],
            anchors: Vec::new(),
        };
        assert!(kernel(&wide).is_err_and(|why| why.contains("leave")));
    }
}
