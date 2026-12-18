//! The fabrication process a project selects, and the board checked against it.
//!
//! **A process is what one shop can make.** Its [`Limits`] (narrowest track, smallest gap,
//! smallest drill and ring, nearest copper to the edge), its largest drill, the thinnest web of
//! solder mask it keeps between two openings, how many copper layers it laminates, and whether
//! it drills blind or buried vias and routs slots. [`presets`] are three generic classes of
//! process, named by what they make and not by any shop.
//!
//! **The selection lives in the KiCad project.** [`select`] writes the limits under the keys
//! KiCad's own design rule check reads (`board.design_settings.rules`: `min_track_width`,
//! `min_clearance`, `min_through_hole_diameter`, `min_via_annular_width`,
//! `min_copper_edge_clearance`, `allow_blind_buried_vias`), so KiCad checks the same board the
//! same way, and the rest of the process under `lince.fabrication`. [`selected`] reads them
//! back; a limit retuned in KiCad wins over the one the preset wrote.
//!
//! **What the process cannot make is explained, not measured** ([`Checked::unsupported`]): more
//! copper layers than it laminates, a blind or buried via where it drills only through, a slot
//! where it drills only round holes. Each names the object. Release waits until none is left.
use super::pairs::Constraints;
use super::stack::{Reference, Stack, references};
use super::{Limits, Object, Report, Rule, Shaped, Waiver, findings, waive};
use crate::kicad::nm_to_mm;
use crate::kicad::project::{Json, ProjectFile};
use crate::routing::Layers;
use crate::{Document, Hole, Point, Result, Shape};
use rstar::RTree;

/// One fabrication process.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Process {
    pub name: String,
    pub limits: Limits,
    /// The largest hole it drills.
    pub max_drill: i64,
    /// The thinnest web of solder mask it keeps between two openings.
    pub min_mask_web: i64,
    /// The most copper layers it laminates.
    pub max_copper_layers: usize,
    /// Whether it drills a via that stops short of a face.
    pub blind_buried_vias: bool,
    /// Whether it routs a slot.
    pub slots: bool,
}

/// The process classes a builder selects from: a basic two-layer board, the same process
/// laminating four layers, and a fine-line high-density process with blind and buried vias.
pub fn presets() -> Vec<Process> {
    let basic = Limits {
        clearance: 200_000,
        min_width: 200_000,
        min_drill: 250_000,
        min_ring: 100_000,
        edge: 300_000,
    };
    vec![
        Process {
            name: "2-layer standard".to_owned(),
            limits: basic,
            max_drill: 6_300_000,
            min_mask_web: 100_000,
            max_copper_layers: 2,
            blind_buried_vias: false,
            slots: true,
        },
        Process {
            name: "4-layer standard".to_owned(),
            limits: basic,
            max_drill: 6_300_000,
            min_mask_web: 100_000,
            max_copper_layers: 4,
            blind_buried_vias: false,
            slots: true,
        },
        Process {
            name: "6-layer HDI".to_owned(),
            limits: Limits {
                clearance: 100_000,
                min_width: 100_000,
                min_drill: 150_000,
                min_ring: 75_000,
                edge: 250_000,
            },
            max_drill: 6_300_000,
            min_mask_web: 75_000,
            max_copper_layers: 6,
            blind_buried_vias: true,
            slots: true,
        },
    ]
}

/// The preset named `name`.
pub fn preset(name: &str) -> Result<Process> {
    let all = presets();
    let names: Vec<String> = all.iter().map(|p| p.name.clone()).collect();
    all.into_iter().find(|p| p.name == name.trim()).ok_or_else(|| {
        format!("no process is called {:?}; choose one of {}", name.trim(), names.join(", "))
    })
}

const RULES: [&str; 4] = ["board", "design_settings", "rules", ""];

fn rule_path(key: &'static str) -> [&'static str; 4] {
    let mut path = RULES;
    path[3] = key;
    path
}

/// Write `process` into `project` as its selected process.
pub fn select(project: &mut ProjectFile, process: &Process) -> Result<()> {
    let mm = |v: i64| Json::number(nm_to_mm(v));
    for (key, value) in [
        ("min_track_width", process.limits.min_width),
        ("min_clearance", process.limits.clearance),
        ("min_through_hole_diameter", process.limits.min_drill),
        ("min_via_annular_width", process.limits.min_ring),
        ("min_copper_edge_clearance", process.limits.edge),
    ] {
        project.set(&rule_path(key), mm(value))?;
    }
    project.set(
        &rule_path("allow_blind_buried_vias"),
        Json::Bool(process.blind_buried_vias),
    )?;
    let ours = ["lince", "fabrication"];
    for (key, value) in [
        ("process", Json::string(process.name.clone())),
        ("max_drill", mm(process.max_drill)),
        ("min_mask_web", mm(process.min_mask_web)),
        ("max_copper_layers", Json::number(process.max_copper_layers.to_string())),
        ("slots", Json::Bool(process.slots)),
    ] {
        project.set(&[ours[0], ours[1], key], value)?;
    }
    Ok(())
}

/// The process `project` selects, or `None` when it selects none.
pub fn selected(project: &ProjectFile) -> Result<Option<Process>> {
    let ours = project.value().get("lince").and_then(|l| l.get("fabrication"));
    let Some(ours) = ours else {
        return Ok(None);
    };
    let file = project.file();
    let name = ours
        .get("process")
        .and_then(Json::text)
        .ok_or_else(|| format!("{file}: lince.fabrication names no process"))?;
    let mut process = preset(name).map_err(|why| format!("{file}: {why}"))?;
    let length = |node: Option<&Json>, key: &str| -> Result<Option<i64>> {
        match node {
            None => Ok(None),
            Some(Json::Number(text)) => crate::kicad::mm_to_nm(text, key).map(Some),
            Some(_) => Err(format!("{file}: {key} is not a number of millimetres")),
        }
    };
    let rules = project
        .value()
        .get("board")
        .and_then(|b| b.get("design_settings"))
        .and_then(|d| d.get("rules"));
    let rule = |key: &str| rules.and_then(|r| r.get(key));
    for (key, slot) in [
        ("min_track_width", &mut process.limits.min_width),
        ("min_clearance", &mut process.limits.clearance),
        ("min_through_hole_diameter", &mut process.limits.min_drill),
        ("min_via_annular_width", &mut process.limits.min_ring),
        ("min_copper_edge_clearance", &mut process.limits.edge),
    ] {
        if let Some(v) = length(rule(key), key)? {
            *slot = v;
        }
    }
    if let Some(Json::Bool(allowed)) = rule("allow_blind_buried_vias") {
        process.blind_buried_vias = *allowed;
    }
    for (key, slot) in [
        ("max_drill", &mut process.max_drill),
        ("min_mask_web", &mut process.min_mask_web),
    ] {
        if let Some(v) = length(ours.get(key), key)? {
            *slot = v;
        }
    }
    if let Some(layers) = ours.get("max_copper_layers").and_then(Json::as_f64) {
        process.max_copper_layers = layers as usize;
    }
    if let Some(Json::Bool(slots)) = ours.get("slots") {
        process.slots = *slots;
    }
    Ok(Some(process))
}

impl Process {
    /// The process in words: its limits, capacity and what it does not make.
    pub fn text(&self) -> String {
        let l = &self.limits;
        format!(
            "{}: clearance {} mm, width {} mm, drill {} mm, ring {} mm, edge {} mm, drill at most \
             {} mm, mask web {} mm, up to {} copper layers{}{}",
            self.name,
            nm_to_mm(l.clearance),
            nm_to_mm(l.min_width),
            nm_to_mm(l.min_drill),
            nm_to_mm(l.min_ring),
            nm_to_mm(l.edge),
            nm_to_mm(self.max_drill),
            nm_to_mm(self.min_mask_web),
            self.max_copper_layers,
            if self.blind_buried_vias { ", blind and buried vias" } else { ", through vias only" },
            if self.slots { "" } else { ", no slots" }
        )
    }
}

/// Something the board needs that the process does not make.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Unsupported {
    /// What it is and why the process cannot make it.
    pub what: String,
    pub objects: Vec<Object>,
    pub at: Option<Point>,
}

/// A board checked against one process.
#[derive(Debug, serde::Serialize)]
pub struct Checked {
    pub process: Process,
    pub report: Report,
    pub unsupported: Vec<Unsupported>,
    /// Every track's reference planes and impedance.
    pub references: Vec<Reference>,
}

impl Checked {
    /// Whether this board may be released to this process: every finding waived and nothing
    /// the process cannot make.
    pub fn releasable(&self, doc: &Document) -> bool {
        self.unsupported.is_empty() && self.report.passes(doc, self.process.limits)
    }
}

/// What the process cannot make, each named.
fn unsupported(doc: &Document, layers: &Layers, process: &Process) -> Vec<Unsupported> {
    let design = doc.design();
    let mut out = Vec::new();
    if layers.names.len() > process.max_copper_layers {
        out.push(Unsupported {
            what: format!(
                "the board has {} copper layers; {} laminates at most {}",
                layers.names.len(),
                process.name,
                process.max_copper_layers
            ),
            objects: Vec::new(),
            at: None,
        });
    }
    if !process.blind_buried_vias {
        for (&id, c) in &design.board.copper {
            if !matches!(c.shape, Shape::Via { .. }) {
                continue;
            }
            let (low, high) = layers.span_of(id, &c.shape);
            if (low, high) != (0, layers.bottom()) {
                out.push(Unsupported {
                    what: format!(
                        "via {} from {} to {} is blind or buried; {} drills vias only through the \
                         whole board",
                        c.uuid.clone().unwrap_or_else(|| id.to_string()),
                        layers.names[low],
                        layers.names[high],
                        process.name
                    ),
                    objects: vec![Object::Copper(id)],
                    at: Some(c.at),
                });
            }
        }
    }
    if !process.slots {
        for (&instance, inst) in &design.instances {
            let Some(part) = design.parts.get(&inst.part) else {
                continue;
            };
            for (&terminal, t) in &part.terminals {
                for c in t.resolved_contacts() {
                    if let Hole::Slot { size, .. } = c.hole {
                        out.push(Unsupported {
                            what: format!(
                                "{}.{} has a {} × {} mm slot; {} drills only round holes",
                                inst.label,
                                c.pad,
                                nm_to_mm(size[0]),
                                nm_to_mm(size[1]),
                                process.name
                            ),
                            objects: vec![Object::Pin(crate::Pin { instance, terminal })],
                            at: crate::contact_at(inst, c.offset),
                        });
                    }
                }
            }
        }
    }
    out
}

/// Holes larger than the process drills, and mask webs thinner than it keeps between openings
/// that stand `expansion` back from their pads' copper.
fn holes_and_mask(
    lands: &[Shaped],
    process: &Process,
    expansion: i64,
    report: &mut Report,
) -> Result<()> {
    for s in lands.iter().filter(|s| s.land.drill > process.max_drill) {
        report.add(
            Rule::Drill,
            &[s.land.id],
            s.land.start,
            Some(s.land.drill as f64),
            Some(process.max_drill),
        )?;
    }
    // Two openings on one face: the web between them is the copper gap less both expansions.
    let opened: Vec<&Shaped> = lands.iter().filter(|s| s.mask.iter().any(|m| *m)).collect();
    let reach = process.min_mask_web + 2 * expansion;
    let tree = RTree::bulk_load(
        opened
            .iter()
            .enumerate()
            .map(|(i, s)| crate::geometry::Indexed(i, crate::geometry::bounds_of(&s.land, &s.outline, 0)))
            .collect(),
    );
    for (i, a) in opened.iter().enumerate() {
        for hit in tree.locate_in_envelope_intersecting(&crate::geometry::bounds_of(&a.land, &a.outline, reach)) {
            if hit.0 <= i {
                continue;
            }
            let b = opened[hit.0];
            if a.land.id == b.land.id || !(0..2).any(|f| a.mask[f] && b.mask[f]) {
                continue;
            }
            let (copper, at) = crate::geometry::spacing_with(&a.land, &a.outline, &b.land, &b.outline);
            let web = copper - 2.0 * expansion as f64;
            if web < process.min_mask_web as f64 {
                report.add(Rule::Mask, &[a.land.id, b.land.id], at, Some(web), Some(process.min_mask_web))?;
            }
        }
    }
    Ok(())
}

/// The board a [`check`] reads besides its design: its copper stack with every item's span, its
/// cross-section, how far its mask openings stand back from their pads, and the length and pair
/// constraints its project states.
pub struct Board<'a> {
    pub layers: &'a Layers,
    pub stack: &'a Stack,
    pub mask_expansion: i64,
    pub constraints: &'a Constraints,
}

/// `doc` checked against `process`: every rule finding, waived where `waivers` name it, what
/// the process cannot make, and every track's reference planes.
pub fn check(
    doc: &Document,
    board: &Board<'_>,
    process: &Process,
    waivers: &[Waiver],
) -> Result<Checked> {
    let layers = board.layers;
    let (mut report, lands) = findings(doc, process.limits, layers)?;
    holes_and_mask(&lands, process, board.mask_expansion, &mut report)?;
    let stack = board.stack;
    let constraints = board.constraints;
    let references = references(doc.design(), layers, stack)?;
    super::pairs::check(doc.design(), layers, constraints, &references, &mut report)?;
    waive(&mut report, doc, waivers);
    Ok(Checked {
        process: process.clone(),
        report,
        unsupported: unsupported(doc, layers, process),
        references,
    })
}
