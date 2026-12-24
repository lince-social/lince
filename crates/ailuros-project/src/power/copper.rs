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

const NOMINAL_FOIL_NM: i64 = 35_000;
const NOMINAL_PLATING_NM: i64 = 25_000;
const NOMINAL_BOARD_NM: i64 = 1_600_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Copper {
    pub physical: Physical,
    pub said: String,
    pub assumed: Vec<String>,
    pub revision: RevisionId,
    pub layers: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub board: String,
    pub from: Point,
    pub to: Point,
    pub layers: (String, String),
}

impl Place {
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

#[derive(Clone, Debug, PartialEq)]
pub struct CopperElement {
    pub a: usize,
    pub b: usize,
    pub at: ObjectRef,
    pub what: String,
    pub ohms: f64,
    pub basis: Stated,
    pub source: String,
    pub revision: RevisionId,
    pub place: Place,
    pub branch: Option<Branch>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NetCopper {
    pub board: String,
    pub net: String,
    pub nodes: Vec<(Point, Vec<Pin>)>,
    pub elements: Vec<CopperElement>,
    pub estimated: Vec<PathEstimate>,
}

impl NetCopper {
    pub fn node_of(&self, pin: &Pin) -> Option<usize> {
        self.nodes.iter().position(|(_, pads)| pads.contains(pin))
    }
}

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

fn file_board(file: &BoardFile) -> Option<i64> {
    let text = file.source().root().child("general")?.child("thickness")?.text(1)?;
    mm_to_nm(text, "general thickness").ok().filter(|t| *t > 0)
}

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

fn net_id(layout: &Layout, name: &str) -> Option<Id> {
    layout
        .design
        .nets
        .iter()
        .find(|(_, n)| n.name == name)
        .map(|(id, _)| *id)
}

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

pub fn pad_net(input: &BoardInput<'_>, pin: &Pin) -> Result<String, Error> {
    let layout = input.layout()
        .map_err(|why| Error::Refused(format!("{}: {why}", input.path)))?;
    net_on(input, &layout, pin)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Calculated {
    pub net: NetCopper,
    pub from: Pin,
    pub to: Pin,
    pub ohms: f64,
    pub amps: f64,
    pub volts: f64,
    pub watts: f64,
    pub flows: Vec<(usize, f64, f64)>,
    pub series: bool,
    pub copper: Copper,
}

impl Calculated {
    pub fn losses(&self) -> Vec<(Place, String, f64)> {
        self.flows
            .iter()
            .filter_map(|&(k, _, watts)| {
                let e = self.net.elements.get(k)?;
                Some((e.place.clone(), e.what.clone(), watts))
            })
            .collect()
    }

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
