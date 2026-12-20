//! A board's copper as path calculations (Ailuros 12, **turn the estimates in
//! `ecad::routing::inspect` into selectable path calculations**).
//!
//! **The physical copper** ([`physical`]): each layer's foil thickness, the via plating, the
//! board's thickness and the conductor's material, read at a temperature. What the builder states
//! in `bench/power.json` ([`BoardCopper`]) wins; then what the board file says (its stackup's
//! copper thickness, its `general` thickness); and only then a nominal one-ounce copper on a
//! 1.6 mm board with 25 µm plating and annealed copper (IEC 60028), each such assumption said
//! in words ([`Copper::assumed`]) so the account keeps it visible.
//!
//! **A net becomes elements** ([`net_copper`]): the board's net extracted by
//! [`lince_ecad::routing::extract`], every branch split at its junctions, each element one
//! resistance between two nodes, named by the track or via it is a piece of, with where it runs,
//! the layers it spans, how its resistance was obtained and the revision it rests on. A track's or
//! via's resistance stated in the record ([`super::record::CopperOhms`]) replaces its estimate,
//! divided among its pieces by their share of it.
//!
//! **An estimated path stands for its net** until it is replaced: while one is stated for a net
//! ([`PathEstimate`]), that net is its estimated paths and nothing else, so no copper is counted
//! beside the estimate. [`PowerRecord::replace_paths`] removes them, and from then the net is its
//! extracted elements: the old resistance has left the network.
//!
//! **A path between two pads is selected and solved** ([`calculate`]): a current in at one pad
//! and out at the other, the resistance between them, each carrying element's current and loss,
//! and each loss where it is.

use std::collections::BTreeMap;

use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::layout::Layout;
use lince_ecad::kicad::mm_to_nm;
use lince_ecad::routing::extract::{self, Branch, Item, Material, PathCalculation, Physical};
use lince_ecad::{Id, Point};

use super::board::{self, BoardInput};
use super::record::{PathEstimate, Pin, PowerRecord, Stated};
use crate::objects::ObjectRef;
use crate::{Error, RevisionId};

/// The foil a board is taken with when neither the builder nor its file states one, nm.
const NOMINAL_FOIL_NM: i64 = 35_000;
/// The plating a via is taken with when the builder states none, nm.
const NOMINAL_PLATING_NM: i64 = 25_000;
/// The board thickness taken when its file states none, nm.
const NOMINAL_BOARD_NM: i64 = 1_600_000;

/// A board's physical copper, with where each figure came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Copper {
    pub physical: Physical,
    /// It in words: material, temperature, each layer's foil, plating and board, each with its
    /// source.
    pub said: String,
    /// Each figure taken for want of a statement, in words.
    pub assumed: Vec<String>,
    /// The revision its figures rest on: the board's, and the statement's when one is made.
    pub revision: RevisionId,
    /// The copper layers, from the top face down.
    pub layers: Vec<String>,
}

/// Where an element is: its board, its two ends (nm) and the layers it spans.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub board: String,
    pub from: Point,
    pub to: Point,
    pub layers: (String, String),
}

impl Place {
    /// It in words: `electronics/x.kicad_pcb (5000000, 5000000) → (25000000, 5000000) nm on
    /// F.Cu`.
    pub fn text(&self) -> String {
        let layers = if self.layers.0.is_empty() {
            String::new()
        } else if self.layers.0 == self.layers.1 {
            format!(" on {}", self.layers.0)
        } else {
            format!(" on {}–{}", self.layers.0, self.layers.1)
        };
        format!(
            "{} ({}, {}) → ({}, {}) nm{layers}",
            self.board, self.from[0], self.from[1], self.to[0], self.to[1]
        )
    }
}

/// One resistance of a board net: a piece of a track, a via's barrel, or an estimated path.
#[derive(Clone, Debug, PartialEq)]
pub struct CopperElement {
    /// Its two nodes, by index in [`NetCopper::nodes`].
    pub a: usize,
    pub b: usize,
    /// The track or via it is a piece of, or the pad an estimated path starts at.
    pub at: ObjectRef,
    /// It in a builder's words: `track … piece 1 of 2 (net VIN)`.
    pub what: String,
    pub ohms: f64,
    pub basis: Stated,
    /// Where its resistance came from.
    pub source: String,
    pub revision: RevisionId,
    pub place: Place,
    /// The extracted branch it is; `None` for an estimated path.
    pub branch: Option<Branch>,
}

/// A board net as the account and the path calculation take it.
#[derive(Clone, Debug, PartialEq)]
pub struct NetCopper {
    pub board: String,
    pub net: String,
    /// Each node: where it is and the pads standing at it.
    pub nodes: Vec<(Point, Vec<Pin>)>,
    pub elements: Vec<CopperElement>,
    /// The estimated paths that stand for the net; empty when its copper is extracted.
    pub estimated: Vec<PathEstimate>,
}

impl NetCopper {
    /// The node pad `pin` stands at.
    pub fn node_of(&self, pin: &Pin) -> Option<usize> {
        self.nodes.iter().position(|(_, pads)| pads.contains(pin))
    }
}

/// The revision an estimated path is taken at.
pub(crate) fn path_revision(p: &PathEstimate) -> RevisionId {
    RevisionId(format!(
        "{} path {} {}–{} revision {}",
        super::record::PATH,
        p.board,
        p.from.label(),
        p.to.label(),
        p.revision
    ))
}

/// The thickness the file's `(general (thickness t))` states, nm.
fn file_board(file: &BoardFile) -> Option<i64> {
    let text = file.source().root().child("general")?.child("thickness")?.text(1)?;
    mm_to_nm(text, "general thickness").ok().filter(|t| *t > 0)
}

/// The foil each copper layer `names` has in the file's stackup, nm.
fn file_foils(file: &BoardFile, names: &[String]) -> Vec<Option<i64>> {
    let stated: BTreeMap<String, i64> = file
        .source()
        .root()
        .child("setup")
        .and_then(|s| s.child("stackup"))
        .map(|stackup| {
            stackup
                .children("layer")
                .filter(|l| l.child("type").and_then(|t| t.text(1)) == Some("copper"))
                .filter_map(|l| {
                    let name = l.text(1)?.to_owned();
                    let t = mm_to_nm(l.child("thickness")?.text(1)?, "stackup thickness").ok()?;
                    (t > 0).then_some((name, t))
                })
                .collect()
        })
        .unwrap_or_default();
    names.iter().map(|n| stated.get(n).copied()).collect()
}

/// `input`'s physical copper at `celsius` (the material's reference temperature when `None`):
/// the builder's statement first, then the board file, then the nominal figures, each named.
pub fn physical(
    input: &BoardInput<'_>,
    layout: &Layout,
    record: &PowerRecord,
    celsius: Option<f64>,
) -> Result<Copper, Error> {
    lince_ecad::kicad::finished::current(input.file).map_err(Error::Refused)?;
    let names = layout.layers.names.clone();
    let stated = record.board_copper(input.path);
    let mut assumed = Vec::new();
    let (material, material_said) = match stated {
        Some(b) => (
            Material {
                resistivity_ohm_m: b.resistivity_ohm_m,
                reference_c: b.reference_c,
                alpha_per_k: b.alpha_per_k,
            },
            format!(
                "{} {} Ω·m at {} °C, α {}/K ({}, {})",
                b.material,
                b.resistivity_ohm_m,
                b.reference_c,
                b.alpha_per_k,
                b.basis.estimate().label(),
                b.source
            ),
        ),
        None => {
            assumed.push(format!(
                "the copper of {} is taken as annealed copper (IEC 60028): state its material to \
                 replace it",
                input.path
            ));
            let m = Material::ANNEALED_COPPER;
            (
                m,
                format!(
                    "annealed copper {} Ω·m at {} °C, α {}/K (IEC 60028, assumed)",
                    m.resistivity_ohm_m, m.reference_c, m.alpha_per_k
                ),
            )
        }
    };
    let celsius = match celsius {
        Some(t) => t,
        None => {
            assumed.push(format!(
                "the copper of {} is read at {} °C, its material's reference: no temperature is \
                 given",
                input.path, material.reference_c
            ));
            material.reference_c
        }
    };
    let foils = file_foils(input.file, &names);
    let mut copper_nm = Vec::new();
    let mut foil_said = Vec::new();
    for (name, from_file) in names.iter().zip(&foils) {
        let (nm, whence) = match (stated, from_file) {
            (Some(b), _) => ((b.copper_um * 1000.0).round() as i64, "stated"),
            (None, Some(nm)) => (*nm, "board file"),
            (None, None) => (NOMINAL_FOIL_NM, "assumed"),
        };
        copper_nm.push(nm);
        foil_said.push(format!("{name} {} µm ({whence})", nm as f64 / 1000.0));
    }
    if stated.is_none() && foils.iter().any(Option::is_none) {
        assumed.push(format!(
            "{}: a copper layer's foil is taken as {} µm, the board file states none",
            input.path,
            NOMINAL_FOIL_NM as f64 / 1000.0
        ));
    }
    let (plating_nm, plating_whence) = match stated {
        Some(b) => ((b.plating_um * 1000.0).round() as i64, "stated"),
        None => {
            assumed.push(format!(
                "{}: a via's plating is taken as {} µm: state the board's copper to replace it",
                input.path,
                NOMINAL_PLATING_NM as f64 / 1000.0
            ));
            (NOMINAL_PLATING_NM, "assumed")
        }
    };
    let (board_nm, board_whence) = match file_board(input.file) {
        _ if input.file.source().root().child("setup").and_then(|s| s.child("stackup")).is_some() =>
            (lince_ecad::kicad::layout::stack(input.file).map_err(Error::Refused)?.thickness(), "board stack"),
        Some(nm) => (nm, "board file"),
        None => {
            assumed.push(format!(
                "{}: the board is taken as {} mm thick, its file states none",
                input.path,
                NOMINAL_BOARD_NM as f64 / 1e6
            ));
            (NOMINAL_BOARD_NM, "assumed")
        }
    };
    let revision = match stated {
        Some(b) => RevisionId(format!(
            "{} · {} board copper {} revision {}",
            input.revision.0,
            super::record::PATH,
            input.path,
            b.revision
        )),
        None => input.revision.clone(),
    };
    let physical = Physical {
        copper_nm,
        board_nm,
        plating_nm,
        material,
        celsius,
    };
    let rho = material
        .at(celsius)
        .map_err(|why| Error::Refused(format!("{}: {why}", input.path)))?;
    Ok(Copper {
        said: format!(
            "extracted: {material_said}, read at {celsius} °C as {rho:e} Ω·m; foil {}; plating {} \
             µm ({plating_whence}); board {} mm ({board_whence})",
            foil_said.join(", "),
            plating_nm as f64 / 1000.0,
            board_nm as f64 / 1e6
        ),
        physical,
        assumed,
        revision,
        layers: names,
    })
}

/// The record pin each design pin of `layout` is: its placement's reference and its pad number.
pub(crate) fn pins_of(layout: &Layout) -> BTreeMap<lince_ecad::Pin, Pin> {
    let mut out = BTreeMap::new();
    for (&instance, inst) in &layout.design.instances {
        let Some(part) = layout.design.parts.get(&inst.part) else {
            continue;
        };
        for (&terminal, t) in &part.terminals {
            out.insert(
                lince_ecad::Pin { instance, terminal },
                Pin {
                    part: inst.label.clone(),
                    pin: t.pad.clone(),
                },
            );
        }
    }
    out
}

/// The design pin of `pin`, and the name of the net it is on, if any.
pub(crate) fn net_name(layout: &Layout, pin: &Pin) -> Option<(lince_ecad::Pin, Option<String>)> {
    let (design_pin, _) = pins_of(layout).into_iter().find(|(_, p)| p == pin)?;
    let net = layout
        .design
        .nets
        .values()
        .find(|n| n.pins.contains(&design_pin))
        .map(|n| n.name.clone());
    Some((design_pin, net))
}

/// The id of the net called `name`.
fn net_id(layout: &Layout, name: &str) -> Option<Id> {
    layout
        .design
        .nets
        .iter()
        .find(|(_, n)| n.name == name)
        .map(|(id, _)| *id)
}

/// Where pad `pin` stands on the board: the middle of its land.
fn pad_point(layout: &Layout, pin: &Pin) -> Point {
    let Some(outline) = net_name(layout, pin).and_then(|(p, _)| layout.design.pad_outline(p))
    else {
        return [0, 0];
    };
    let n = outline.len().max(1) as i128;
    let sum = outline.iter().fold([0i128, 0i128], |s, p| {
        [s[0] + i128::from(p[0]), s[1] + i128::from(p[1])]
    });
    [(sum[0] / n) as i64, (sum[1] / n) as i64]
}

/// The net `net` of `input`'s board as elements: its estimated paths while any is stated, its
/// extracted copper otherwise, with every stated track or via resistance in place of its
/// estimate.
pub fn net_copper(
    input: &BoardInput<'_>,
    layout: &Layout,
    copper: &Copper,
    record: &PowerRecord,
    project: &crate::ProjectId,
    net: &str,
) -> Result<NetCopper, Error> {
    let estimated: Vec<PathEstimate> = record
        .paths_of(input.path, net)
        .into_iter()
        .cloned()
        .collect();
    let mut nodes: Vec<(Point, Vec<Pin>)> = Vec::new();
    let mut elements = Vec::new();
    if !estimated.is_empty() {
        let node = |pin: &Pin, nodes: &mut Vec<(Point, Vec<Pin>)>| -> usize {
            if let Some(k) = nodes.iter().position(|(_, pads)| pads.contains(pin)) {
                return k;
            }
            nodes.push((pad_point(layout, pin), vec![pin.clone()]));
            nodes.len() - 1
        };
        for e in &estimated {
            let (a, b) = (node(&e.from, &mut nodes), node(&e.to, &mut nodes));
            elements.push(CopperElement {
                a,
                b,
                at: board::pad_ref(project, input, &e.from)?,
                what: e.what(),
                ohms: e.ohms,
                basis: e.basis,
                source: e.source.clone(),
                revision: path_revision(e),
                place: Place {
                    board: input.path.to_owned(),
                    from: nodes[a].0,
                    to: nodes[b].0,
                    layers: (String::new(), String::new()),
                },
                branch: None,
            });
        }
        return Ok(NetCopper {
            board: input.path.to_owned(),
            net: net.to_owned(),
            nodes,
            elements,
            estimated,
        });
    }
    let id = net_id(layout, net)
        .ok_or_else(|| Error::Refused(format!("net {net} is not on {}", input.path)))?;
    let x = extract::extract(&layout.design, &layout.layers, id, &copper.physical)
        .map_err(|why| Error::Refused(format!("net {net} of {}: {why}", input.path)))?;
    let pins = pins_of(layout);
    for j in &x.junctions {
        nodes.push((
            j.at,
            j.pads.iter().filter_map(|p| pins.get(p).cloned()).collect(),
        ));
    }
    let layer = |k: usize| copper.layers.get(k).cloned().unwrap_or_default();
    for branch in &x.branches {
        let uuid = branch.uuid.clone().ok_or_else(|| {
            Error::Refused(format!(
                "copper item {} of net {net} has no stored identity: save the board first",
                branch.copper
            ))
        })?;
        let what = match branch.item {
            Item::Track if branch.pieces > 1 => format!(
                "track {uuid} piece {} of {} (net {net})",
                branch.piece, branch.pieces
            ),
            Item::Track => format!("track {uuid} (net {net})"),
            Item::Via => format!(
                "via {uuid} {}–{} (net {net})",
                layer(branch.layers.0),
                layer(branch.layers.1)
            ),
        };
        let (ohms, basis, source, revision) = match record.copper_of(input.path, &uuid) {
            Some(stated) => (
                stated.ohms * branch.share,
                stated.basis,
                if branch.share < 1.0 {
                    format!("{}, × {:.6} of the item", stated.source, branch.share)
                } else {
                    stated.source.clone()
                },
                board::copper_revision(&uuid, stated.revision),
            ),
            None => (
                branch.ohms,
                Stated::Estimated,
                copper.said.clone(),
                copper.revision.clone(),
            ),
        };
        elements.push(CopperElement {
            a: branch.a,
            b: branch.b,
            at: board::copper(project, input.path, &uuid)?,
            what,
            ohms,
            basis,
            source,
            revision,
            place: Place {
                board: input.path.to_owned(),
                from: branch.from,
                to: branch.to,
                layers: (layer(branch.layers.0), layer(branch.layers.1)),
            },
            branch: Some(branch.clone()),
        });
    }
    Ok(NetCopper {
        board: input.path.to_owned(),
        net: net.to_owned(),
        nodes,
        elements,
        estimated,
    })
}

/// The net pad `pin` is on, on `input`'s board as `layout` reads it.
fn net_on(input: &BoardInput<'_>, layout: &Layout, pin: &Pin) -> Result<String, Error> {
    match net_name(layout, pin) {
        Some((_, Some(net))) => Ok(net),
        Some((_, None)) => Err(Error::Refused(format!(
            "pad {} is on no net of {}",
            pin.label(),
            input.path
        ))),
        None => Err(Error::Refused(format!(
            "{} places no pad {}",
            input.path,
            pin.label()
        ))),
    }
}

/// The net pad `pin` of `input`'s board is on: the net whose estimated paths a replacement
/// removes.
pub fn pad_net(input: &BoardInput<'_>, pin: &Pin) -> Result<String, Error> {
    let layout = input.layout()
        .map_err(|why| Error::Refused(format!("{}: {why}", input.path)))?;
    net_on(input, &layout, pin)
}

/// A path between two pads, selected and solved.
#[derive(Clone, Debug, PartialEq)]
pub struct Calculated {
    pub net: NetCopper,
    pub from: Pin,
    pub to: Pin,
    /// The resistance between them, Ω, the voltage across it at `amps`, and the loss.
    pub ohms: f64,
    pub amps: f64,
    pub volts: f64,
    pub watts: f64,
    /// Each carrying element by index in [`NetCopper::elements`], with its current (A) and loss
    /// (W), from `from` towards `to`.
    pub flows: Vec<(usize, f64, f64)>,
    /// Whether the whole current runs through every carrying element.
    pub series: bool,
    /// What the copper rests on, each assumption in words.
    pub copper: Copper,
}

impl Calculated {
    /// Each carrying element's loss where it is: the place, the element and its watts. What 07
    /// takes as a heat source.
    pub fn losses(&self) -> Vec<(Place, String, f64)> {
        self.flows
            .iter()
            .filter_map(|&(k, _, watts)| {
                let e = self.net.elements.get(k)?;
                Some((e.place.clone(), e.what.clone(), watts))
            })
            .collect()
    }

    /// The calculation in words: the path, its resistance, and each element with its share.
    pub fn text(&self) -> String {
        let each: Vec<String> = self
            .flows
            .iter()
            .filter_map(|&(k, amps, watts)| {
                let e = self.net.elements.get(k)?;
                Some(format!(
                    "{} {:.6} Ω ({}) {:.6} A {:.6} W at {} · {}",
                    e.what,
                    e.ohms,
                    e.basis.estimate().label(),
                    amps.abs(),
                    watts,
                    e.place.text(),
                    e.revision.0
                ))
            })
            .collect();
        format!(
            "{} → {} on net {} of {}: {:.6} Ω, {:.6} V and {:.6} W at {} A{}{} | {} | {}",
            self.from.label(),
            self.to.label(),
            self.net.net,
            self.net.board,
            self.ohms,
            self.volts,
            self.watts,
            self.amps,
            if self.series {
                ", one route"
            } else {
                ", divided among branches"
            },
            if self.net.estimated.is_empty() {
                String::new()
            } else {
                format!(
                    " · estimated: {} stand(s) for this net; Replace estimated path with \
                     extracted elements to use these",
                    self.net.estimated.len()
                )
            },
            each.join(" | "),
            self.copper.said
        )
    }
}

/// The path between pads `from` and `to` of `input`'s board, at `amps` and with the copper at
/// `celsius`: the net they share as elements, solved by `lince-network-solver`.
///
/// The extracted copper is calculated even while an estimated path stands for the net, so the
/// two can be compared before the estimate is replaced. Refused when the board does not place
/// either pad, when they are on two nets, or when the net's copper does not join them.
pub fn calculate(
    project: &crate::ProjectId,
    input: &BoardInput<'_>,
    record: &PowerRecord,
    (from, to): (&Pin, &Pin),
    amps: f64,
    celsius: Option<f64>,
) -> Result<Calculated, Error> {
    let layout = input.layout()
        .map_err(|why| Error::Refused(format!("{}: {why}", input.path)))?;
    let (net, other) = (net_on(input, &layout, from)?, net_on(input, &layout, to)?);
    if net != other {
        return Err(Error::Refused(format!(
            "{} is on net {net} and {} on net {other}: a path runs within one net",
            from.label(),
            to.label()
        )));
    }
    let copper = physical(input, &layout, record, celsius)?;
    // The extracted copper, whatever estimate stands for the net.
    let mut bare = record.clone();
    bare.paths.retain(|p| !(p.board == input.path && p.net == net));
    let extracted = net_copper(input, &layout, &copper, &bare, project, &net)?;
    let solved = solve(&extracted, from, to, amps)?;
    let mut shown = extracted;
    shown.estimated = record
        .paths_of(input.path, &net)
        .into_iter()
        .cloned()
        .collect();
    Ok(Calculated {
        net: shown,
        from: from.clone(),
        to: to.clone(),
        ohms: solved.ohms,
        amps,
        volts: solved.volts,
        watts: solved.watts,
        flows: solved
            .flows
            .iter()
            .map(|f| (f.branch, f.amps, f.watts))
            .collect(),
        series: solved.series,
        copper,
    })
}

/// `net`'s elements as one network, each element its own branch with its stated or extracted
/// resistance (an estimated path one branch between its two pads), solved between `from` and
/// `to` at `amps` by [`lince_ecad::routing::extract::Extraction::between`]. Each flow names its
/// element by index in [`NetCopper::elements`].
pub(crate) fn solve(
    net: &NetCopper,
    from: &Pin,
    to: &Pin,
    amps: f64,
) -> Result<PathCalculation, Error> {
    let refuse = |why: String| Error::Refused(format!("net {} of {}: {why}", net.net, net.board));
    let branches: Vec<Branch> = net
        .elements
        .iter()
        .map(|e| {
            let mut branch = e.branch.clone().unwrap_or(Branch {
                copper: 0,
                uuid: None,
                item: Item::Track,
                piece: 1,
                pieces: 1,
                a: e.a,
                b: e.b,
                from: e.place.from,
                to: e.place.to,
                layers: (0, 0),
                length_m: 0.0,
                share: 1.0,
                ohms: e.ohms,
            });
            branch.ohms = e.ohms;
            branch.a = e.a;
            branch.b = e.b;
            branch
        })
        .collect();
    let node_from = net
        .node_of(from)
        .ok_or_else(|| refuse(format!("pad {} is not on its copper", from.label())))?;
    let node_to = net
        .node_of(to)
        .ok_or_else(|| refuse(format!("pad {} is not on its copper", to.label())))?;
    // Each node stands for itself: the first pad at it marks it for the solver.
    let mark = |k: usize| lince_ecad::Pin {
        instance: u64::MAX,
        terminal: k as Id,
    };
    let x = extract::Extraction {
        net: 0,
        resistivity_ohm_m: 0.0,
        junctions: net
            .nodes
            .iter()
            .enumerate()
            .map(|(k, (at, _))| extract::Junction {
                at: *at,
                layers: (0, 0),
                pads: vec![mark(k)],
            })
            .collect(),
        branches,
    };
    x.between(mark(node_from), mark(node_to), amps)
        .map_err(refuse)
}
