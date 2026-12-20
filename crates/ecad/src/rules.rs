//! Synchronous checks over an ordered copper stack. The R-tree only identifies candidate pairs.
//! Land contact and clearance measure the real copper: a circular pad, a track and a via barrel
//! are round-ended segments in board nanometres, every other land is its exact board polygon,
//! and a copper region is measured by its boundary. A clearance to a rectangular pad therefore
//! reads at its corner, which is where a short would actually happen. Physical islands are
//! reconstructed by [`crate::routing::islands`] before any net attribute is read.
//!
//! **Layers, not faces.** Two pieces of copper are compared only where their layer spans meet
//! on the ordered stack ([`Layers`]): an inner-layer track is never measured against a track on
//! the front, and a blind via only against the layers it reaches. The dielectric between them,
//! the reference planes, differential pairs, length constraints and the fabrication process the
//! project selects are in [`stack`], [`pairs`] and [`process`].
pub mod link;
pub mod pairs;
pub mod process;
pub mod stack;

use crate::routing::{Island, Layers, try_islands};
use crate::{
    Design, Document, Id, LayerSet, MAX_COORD, Pin, Point, Result, Role, Shape, Side,
    geometry::{Indexed, Land, Sets, bounds_of, spacing_with},
    contact_at, contact_land_outline, contact_side,
};
use rstar::RTree;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Object {
    Pin(Pin),
    Copper(Id),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Rule {
    MissingSupply,
    MissingReference,
    RequiredPin,
    ConflictingDrivers,
    Short,
    /// One island of touching copper carrying more than one net, whatever the names are.
    CrossNetShort,
    Open,
    Clearance,
    Width,
    Drill,
    AnnularRing,
    Edge,
    /// Two mask openings closer than the process can keep a web of solder mask between.
    Mask,
    /// A net's routed length outside its length constraint.
    Length,
    /// The two nets of a differential pair differing in length by more than their skew allows.
    Skew,
    /// The two nets of a differential pair closer than their gap allows.
    DiffPairGap,
    /// More of a differential pair run apart than its uncoupled length allows.
    DiffPairUncoupled,
    /// A track of a differential pair with no reference plane beside it.
    Reference,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub clearance: i64,
    pub min_width: i64,
    pub min_drill: i64,
    pub min_ring: i64,
    pub edge: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiver {
    pub document: Id,
    pub revision: u64,
    pub limits: Limits,
    pub rule: Rule,
    pub objects: Vec<Object>,
    pub reason: String,
}
#[derive(Clone, Debug, serde::Serialize)]
pub struct Finding {
    pub rule: Rule,
    pub objects: Vec<Object>,
    pub location: Point,
    pub measured_nm: Option<f64>,
    pub limit_nm: Option<i64>,
    /// The net names an island carries, for [`Rule::CrossNetShort`]; empty for every other rule.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nets: Vec<String>,
    pub waiver: Option<String>,
}
#[derive(Debug, serde::Serialize)]
pub struct Report {
    pub document: Id,
    pub revision: u64,
    pub limits: Limits,
    pub findings: Vec<Finding>,
}
impl Report {
    pub fn passes(&self, doc: &Document, limits: Limits) -> bool {
        self.document == doc.id
            && self.revision == doc.revision()
            && self.limits == limits
            && self.findings.iter().all(|f| f.waiver.is_some())
    }
    fn add(
        &mut self,
        rule: Rule,
        objects: &[Object],
        location: Point,
        measured_nm: Option<f64>,
        limit_nm: Option<i64>,
    ) -> Result<()> {
        if self.findings.len() >= 65536 {
            return Err("diagnostic budget exhausted; check incomplete".into());
        }
        let mut objects = objects.to_vec();
        objects.sort();
        self.findings.push(Finding {
            rule,
            objects,
            location,
            measured_nm,
            limit_nm,
            nets: Vec::new(),
            waiver: None,
        });
        Ok(())
    }
}
/// The findings of `doc` against `limits` on a two-layer board.
pub fn check(doc: &Document, limits: Limits, waivers: &[Waiver]) -> Result<Report> {
    check_on(doc, limits, waivers, &Layers::two_sided())
}

/// Where each object of a finding stands on the board.
fn locate(design: &Design, object: Object) -> Option<Point> {
    match object {
        Object::Pin(pin) => design.select(pin).map(|s| s.board_at),
        Object::Copper(id) => design.board.copper.get(&id).map(|c| c.at),
    }
}

/// The shorts across differently named nets: an island of touching copper whose pieces claim
/// more than one net. The finding names both net names and every touching object, and is
/// reached without reading a net attribute until the islands are already built.
pub fn cross_net_shorts(islands: &[Island], design: &Design) -> Vec<Finding> {
    let mut findings = Vec::new();
    for island in islands.iter().filter(|i| i.nets.len() > 1) {
        let mut objects = island.objects.clone();
        objects.sort();
        findings.push(Finding {
            rule: Rule::CrossNetShort,
            location: objects
                .first()
                .and_then(|o| locate(design, *o))
                .unwrap_or([0, 0]),
            nets: island
                .nets
                .iter()
                .filter_map(|n| design.nets.get(n).map(|net| net.name.clone()))
                .collect(),
            objects,
            measured_nm: Some(0.),
            limit_nm: Some(0),
            waiver: None,
        });
    }
    findings
}

/// The findings of `doc` against `limits` on the copper stack `layers`.
pub fn check_on(
    doc: &Document,
    limits: Limits,
    waivers: &[Waiver],
    layers: &Layers,
) -> Result<Report> {
    let (mut report, _) = findings(doc, limits, layers)?;
    waive(&mut report, doc, waivers);
    Ok(report)
}

/// The findings of `doc` against `limits` on `layers`, unwaived, with the copper they measured.
fn findings(doc: &Document, limits: Limits, layers: &Layers) -> Result<(Report, Vec<Shaped>)> {
    if [
        limits.clearance,
        limits.min_width,
        limits.min_drill,
        limits.min_ring,
        limits.edge,
    ]
    .iter()
    .any(|x| !(0..=MAX_COORD).contains(x))
    {
        return Err("rule limits outside board frame".into());
    }
    let design = doc.design();
    let mut report = Report {
        document: doc.id,
        revision: doc.revision(),
        limits,
        findings: Vec::new(),
    };
    let lands = electrical(design, layers, &mut report)?;
    physical(design, &lands, &mut report)?;
    // Physical islands first, net names second: a short is a fact about copper.
    for finding in cross_net_shorts(&try_islands(design, layers)?, design) {
        if report.findings.len() >= 65536 {
            return Err("diagnostic budget exhausted; check incomplete".into());
        }
        report.findings.push(finding);
    }
    Ok((report, lands))
}

/// Sorts the findings and marks each one a current waiver names.
fn waive(report: &mut Report, doc: &Document, waivers: &[Waiver]) {
    report
        .findings
        .sort_by(|a, b| (a.rule, &a.objects).cmp(&(b.rule, &b.objects)));
    let mut active = BTreeMap::new();
    for w in waivers {
        if w.document == doc.id
            && w.revision == doc.revision()
            && w.limits == report.limits
            && !w.reason.trim().is_empty()
        {
            let mut objects = w.objects.clone();
            objects.sort();
            active.insert((w.rule, objects), &w.reason);
        }
    }
    for f in &mut report.findings {
        if let Some(reason) = active.get(&(f.rule, f.objects.clone())) {
            f.waiver = Some((*reason).clone());
        }
    }
}
/// A piece of copper with the exact board polygon of a land that is not round. An empty
/// outline means the round-ended segment in `land` already is the exact copper.
struct Shaped {
    land: Land,
    outline: Vec<Point>,
    /// The copper layers it occupies, from the top face down ([`Layers`]).
    span: (usize, usize),
    /// Whether the solder mask is opened over it on the front and on the back: a pad's mask
    /// layers. Tracks, vias and regions stay covered.
    mask: [bool; 2],
}

/// Whether two layer spans share a copper layer.
fn meet(a: (usize, usize), b: (usize, usize)) -> bool {
    a.0 <= b.1 && b.0 <= a.1
}

/// The faces whose solder mask a pad's layer set opens.
fn mask_faces(set: &LayerSet) -> [bool; 2] {
    let has = |name: &str| set.mask.iter().any(|m| m == name || m == "*.Mask");
    [has("F.Mask"), has("B.Mask")]
}

fn electrical(design: &Design, layers: &Layers, report: &mut Report) -> Result<Vec<Shaped>> {
    let mut lands = Vec::new();
    let mut membership = BTreeMap::new();
    let mut drivers = BTreeMap::new();
    let mut power = BTreeMap::new();
    for (&id, net) in &design.nets {
        for &pin in &net.pins {
            membership.insert(pin, id);
            let inst = &design.instances[&pin.instance];
            let t = &design.parts[&inst.part].terminals[&pin.terminal];
            let flags = power.entry(id).or_insert((false, false));
            flags.0 |= t.role == Role::PowerSource;
            flags.1 |= t.role == Role::ReferenceSource;
            if matches!(
                t.role,
                Role::Output | Role::PowerSource | Role::ReferenceSource
            ) {
                if let Some(other) = drivers.insert(id, pin) {
                    report.add(
                        Rule::ConflictingDrivers,
                        &[Object::Pin(other), Object::Pin(pin)],
                        crate::symbol_at(inst, t).ok_or("invalid pin position")?,
                        None,
                        None,
                    )?;
                }
            }
        }
    }
    for (&id, inst) in &design.instances {
        for (&terminal, t) in &design.parts[&inst.part].terminals {
            let pin = Pin {
                instance: id,
                terminal,
            };
            let net = membership.get(&pin).copied();
            let object = Object::Pin(pin);
            let flags = net.and_then(|n| power.get(&n).copied()).unwrap_or_default();
            let missing = match t.role {
                Role::Supply if t.required && !flags.0 => Some(Rule::MissingSupply),
                Role::Reference if t.required && !flags.1 => Some(Rule::MissingReference),
                _ if t.required && net.is_none_or(|n| design.nets[&n].pins.len() < 2) => {
                    Some(Rule::RequiredPin)
                }
                _ => None,
            };
            if let Some(rule) = missing {
                report.add(
                    rule,
                    &[object],
                    crate::symbol_at(inst, t).ok_or("invalid pin position")?,
                    None,
                    None,
                )?;
            }
            // Every package contact of the terminal is copper of its own: a repeated ground or
            // an exposed pad is checked for edge, drill, ring, short and clearance like the first.
            for c in t.resolved_contacts() {
                let at = contact_at(inst, c.offset).ok_or("invalid pad position")?;
                // A round land is exactly its own capsule; anything else is measured by the
                // real polygon the island reconstruction already uses.
                let outline = match c.land {
                    crate::Land::Circle { .. } => Vec::new(),
                    _ => contact_land_outline(inst, &c),
                };
                // The layers it reaches, as the island reconstruction reads them: a mirrored
                // package's set on the other face, a hole through the board on every layer.
                let set = if inst.mirrored {
                    c.layers.flipped()
                } else {
                    c.layers.clone()
                };
                let set = if set.is_unset() {
                    LayerSet::for_side(&contact_side(inst, &c))
                } else {
                    set
                };
                let span = layers.span_of_set(&set, c.hole.through());
                let mask = mask_faces(&set);
                lands.push(Shaped {
                    land: Land {
                        id: object,
                        net,
                        side: if c.hole.through() {
                            Side::Both
                        } else {
                            contact_side(inst, &c)
                        },
                        start: at,
                        end: at,
                        diameter: c.land.min_extent(),
                        drill: c.hole.drill(),
                    },
                    outline,
                    span,
                    mask,
                });
            }
        }
    }
    for (&id, c) in &design.board.copper {
        let span = layers.span_of(id, &c.shape);
        let (side, end, diameter, drill) = match &c.shape {
            Shape::Track { end, width, side } => (side.clone(), *end, *width, 0),
            Shape::Via { diameter, drill } => (Side::Both, c.at, *diameter, *drill),
            Shape::Region { outline, side } => {
                // A region is checked by its boundary: one zero-width edge at a time, all
                // carrying the region's own identity.
                for i in 0..outline.len() {
                    let a = outline[i];
                    let b = outline[(i + 1) % outline.len()];
                    lands.push(Shaped {
                        land: Land {
                            id: Object::Copper(id),
                            net: Some(c.net),
                            side: side.clone(),
                            start: [c.at[0] + a[0], c.at[1] + a[1]],
                            end: [c.at[0] + b[0], c.at[1] + b[1]],
                            diameter: 0,
                            drill: 0,
                        },
                        outline: Vec::new(),
                        span,
                        mask: [false; 2],
                    });
                }
                continue;
            }
        };
        lands.push(Shaped {
            land: Land {
                id: Object::Copper(id),
                net: Some(c.net),
                side,
                start: c.at,
                end,
                diameter,
                drill,
            },
            outline: Vec::new(),
            span,
            mask: [false; 2],
        });
    }
    Ok(lands)
}
/// The physical rules. The R-tree stays the broad phase: it indexes each piece by the box of
/// its real copper, so a corner is never dropped before the exact measure runs.
fn physical(design: &Design, lands: &[Shaped], report: &mut Report) -> Result<()> {
    let limits = report.limits;
    let tree = RTree::bulk_load(
        lands
            .iter()
            .enumerate()
            .map(|(i, s)| Indexed(i, bounds_of(&s.land, &s.outline, 0)))
            .collect(),
    );
    let mut sets = Sets::new(lands.len());
    let mut candidates = 0;
    for (i, shaped) in lands.iter().enumerate() {
        let l = &shaped.land;
        let radius = l.diameter as f64 / 2.;
        let (edge, edge_at) = [l.start, l.end]
            .into_iter()
            .map(|p| {
                let gap = (0..2)
                    .map(|k| (p[k] - design.board.min[k]).min(design.board.max[k] - p[k]))
                    .min()
                    .unwrap() as f64
                    - radius;
                (gap, p)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        for (rule, applies, measured, min) in [
            (Rule::Edge, true, edge, limits.edge),
            (
                Rule::Width,
                matches!(l.id, Object::Copper(_)) && l.drill == 0 && l.diameter > 0,
                l.diameter as f64,
                limits.min_width,
            ),
            (Rule::Drill, l.drill > 0, l.drill as f64, limits.min_drill),
            (
                Rule::AnnularRing,
                l.drill > 0,
                (l.diameter - l.drill) as f64 / 2.,
                limits.min_ring,
            ),
        ] {
            if applies && measured < (min as f64) {
                report.add(
                    rule,
                    &[l.id],
                    if rule == Rule::Edge { edge_at } else { l.start },
                    Some(measured),
                    Some(min),
                )?;
            }
        }
        for p in
            tree.locate_in_envelope_intersecting(&bounds_of(l, &shaped.outline, limits.clearance))
        {
            if p.0 <= i {
                continue;
            }
            candidates += 1;
            if candidates > 4_000_000 {
                return Err("copper pair budget exhausted; check incomplete".into());
            }
            let other = &lands[p.0];
            let r = &other.land;
            // Copper on layers that never meet is separated by dielectric, not by clearance.
            if !meet(shaped.span, other.span) {
                continue;
            }
            let (distance, location) = spacing_with(l, &shaped.outline, r, &other.outline);
            // Two contacts of one terminal are one function, joined inside the package: never a
            // short or a clearance against each other, whether or not a net is attached yet.
            if (l.net.is_some() && l.net == r.net) || (l.id == r.id && matches!(l.id, Object::Pin(_)))
            {
                if distance <= 0. {
                    sets.join(i, p.0);
                }
                continue;
            }
            let rule = if distance <= 0. {
                Some(Rule::Short)
            } else if distance < (limits.clearance as f64) {
                Some(Rule::Clearance)
            } else {
                None
            };
            if let Some(rule) = rule {
                report.add(
                    rule,
                    &[l.id, r.id],
                    location,
                    Some(distance),
                    Some(if rule == Rule::Short {
                        0
                    } else {
                        limits.clearance
                    }),
                )?;
            }
        }
    }
    let mut first = BTreeMap::new();
    for (i, shaped) in lands.iter().enumerate() {
        let l = &shaped.land;
        if let Some(net) = l.net {
            let root = sets.root(i);
            let (main, id) = *first.entry(net).or_insert((root, l.id));
            if root != main {
                report.add(Rule::Open, &[id, l.id], l.start, None, None)?;
            }
        }
    }
    Ok(())
}
