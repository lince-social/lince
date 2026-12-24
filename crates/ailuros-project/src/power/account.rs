use std::collections::{BTreeMap, BTreeSet};

use lince_network_solver::{Element, ElementId, Group, Model, Node};

use super::board::{self, BoardInput};
use super::copper::{self, Place};
use super::record::{Converter, ConverterKind, Figure, Load, Pin, PowerRecord, SourceKind, Stated};
use super::route::{conductor, conductor_revision, contact, revision};
use crate::bench::{Contacts, LayoutDoc};
use crate::objects::ObjectRef;
use crate::{Error, ProjectId, RevisionId};

const MAX_ROUNDS: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum At {
    Strip(String),
    Lead(Pin),
    Joint(String),
    Device(Pin),
    Copper(String),
}

impl At {
    fn text(&self) -> String {
        match self {
            At::Strip(group) => format!("strip {group}"),
            At::Lead(pin) => format!("lead {}", pin.label()),
            At::Joint(part) => format!("joint after {part}"),
            At::Device(pin) => format!("terminal {}", pin.label()),
            At::Copper(key) => key.clone(),
        }
    }
}

#[derive(Clone, Debug)]
struct Wire {
    a: At,
    b: At,
    at: ObjectRef,
    what: String,
    stated: Option<(f64, Stated, String, RevisionId)>,
    place: Option<Place>,
}

struct Sets<T> {
    parent: BTreeMap<T, T>,
}

impl<T: Ord + Clone> Sets<T> {
    fn new() -> Sets<T> {
        Sets {
            parent: BTreeMap::new(),
        }
    }

    fn add(&mut self, x: &T) {
        self.parent.entry(x.clone()).or_insert_with(|| x.clone());
    }

    fn find(&self, x: &T) -> T {
        let mut at = x.clone();
        while let Some(next) = self.parent.get(&at) {
            if *next == at {
                break;
            }
            at = next.clone();
        }
        at
    }

    fn join(&mut self, a: &T, b: &T) {
        self.add(a);
        self.add(b);
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            let (low, high) = if ra <= rb { (ra, rb) } else { (rb, ra) };
            self.parent.insert(high, low);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub at: ObjectRef,
    pub what: String,
    pub ohms: f64,
    pub basis: Stated,
    pub source: String,
    pub revision: RevisionId,
    pub amps: f64,
    pub watts: f64,
    pub place: Option<Place>,
    pub nodes: (String, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct LoadFlow {
    pub part: String,
    pub chain: Vec<String>,
    pub via: Vec<String>,
    pub volts: f64,
    pub amps: f64,
    pub watts: f64,
    pub supply: Vec<usize>,
    pub returns: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConverterFlow {
    pub part: String,
    pub kind: ConverterKind,
    pub chain: Vec<String>,
    pub in_volts: f64,
    pub in_amps: f64,
    pub in_watts: f64,
    pub out_volts: f64,
    pub out_amps: f64,
    pub out_watts: f64,
    pub loss_w: f64,
    pub idle_w: Option<f64>,
    pub supply: Vec<usize>,
    pub returns: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
    AtMost,
    AtLeast,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub what: String,
    pub bound: Bound,
    pub limit: Option<f64>,
    pub actual: f64,
    pub unit: &'static str,
    pub evidence: String,
}

impl Limit {
    pub fn margin(&self) -> Option<f64> {
        self.limit.map(|limit| match self.bound {
            Bound::AtMost => limit - self.actual,
            Bound::AtLeast => self.actual - limit,
        })
    }

    pub fn text(&self) -> String {
        let bound = match self.bound {
            Bound::AtMost => "at most",
            Bound::AtLeast => "at least",
        };
        match (self.limit, self.margin()) {
            (Some(limit), Some(margin)) => format!(
                "{}: {:.4} {u} against {bound} {limit} {u} ({}) · margin {margin:+.4} {u} · {}",
                self.what,
                self.actual,
                self.evidence,
                if margin < 0.0 { "breached" } else { "within" },
                u = self.unit
            ),
            _ => format!(
                "{}: {:.4} {} against an unknown limit · unknown",
                self.what, self.actual, self.unit
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub ambient_c: Option<f64>,
    pub source_kind: SourceKind,
    pub source_name: String,
    pub source_volts: f64,
    pub source_amps: f64,
    pub source_watts: f64,
    pub loads: Vec<LoadFlow>,
    pub converters: Vec<ConverterFlow>,
    pub unfed: Vec<(String, String)>,
    pub pieces: Vec<Piece>,
    pub conduction_w: f64,
    pub idle: Result<(f64, f64), Vec<String>>,
    pub startup_amps: Result<f64, Vec<String>>,
    pub usable_j: Option<f64>,
    pub runtime_s: Option<f64>,
    pub idle_runtime_s: Option<f64>,
    pub limits: Vec<Limit>,
    pub unknown: Vec<String>,
}

#[derive(Clone, Debug)]
struct Rail {
    converter: Option<String>,
    name: String,
    plus: At,
    minus: At,
    plus_pin: Pin,
    minus_pin: Pin,
}

struct Operating {
    source_amps: f64,
    wires: Vec<(f64, f64)>,
    loads: BTreeMap<String, f64>,
    converters: BTreeMap<String, (f64, f64, f64)>,
}

fn refuse(why: String) -> Error {
    Error::Refused(why)
}

struct Medium {
    lead: BTreeMap<Pin, At>,
    wires: Vec<Wire>,
    parts: BTreeSet<String>,
    assumed: Vec<String>,
}

impl Medium {
    fn lead(&self, pin: &Pin) -> At {
        self.lead
            .get(pin)
            .cloned()
            .unwrap_or_else(|| At::Lead(pin.clone()))
    }
}

fn pad_contact_revision(board: &str, pin: &Pin, n: u32) -> RevisionId {
    RevisionId(format!(
        "{} pad contact {board} {} revision {n}",
        super::record::PATH,
        pin.label()
    ))
}

fn medium(
    project: &ProjectId,
    boards: &[BoardInput<'_>],
    record: &PowerRecord,
    terminals: &BTreeSet<Pin>,
    ambient_c: Option<f64>,
) -> Result<Medium, Error> {
    let mut m = Medium {
        lead: BTreeMap::new(),
        wires: Vec::new(),
        parts: BTreeSet::new(),
        assumed: Vec::new(),
    };
    for input in boards {
        let placed: Vec<&Pin> = terminals
            .iter()
            .filter(|p| board::places(input.file, &p.part))
            .collect();
        if placed.is_empty() {
            continue;
        }
        let here: BTreeSet<String> = placed.iter().map(|p| p.part.clone()).collect();
        if let Some(part) = here.iter().find(|p| m.parts.contains(*p)) {
            return Err(refuse(format!(
                "{part} is placed on two boards; power is followed through one of them"
            )));
        }
        m.parts.extend(here);
        let layout = input.layout()
            .map_err(|why| refuse(format!("{}: {why}", input.path)))?;
        let physical = copper::physical(input, &layout, record, ambient_c)?;
        m.assumed.extend(physical.assumed.iter().cloned());
        let nets: BTreeSet<String> = placed
            .iter()
            .filter_map(|p| copper::net_name(&layout, p).and_then(|(_, net)| net))
            .collect();
        let mut pads: BTreeMap<Pin, (At, lince_ecad::Point)> = BTreeMap::new();
        for net in &nets {
            let found = copper::net_copper(input, &layout, &physical, record, project, net)?;
            let key = |k: usize| At::Copper(format!("{}#{net}#{k}", input.path));
            for (k, (at, on)) in found.nodes.iter().enumerate() {
                for pad in on {
                    pads.insert(pad.clone(), (key(k), *at));
                }
            }
            for e in found.elements {
                m.wires.push(Wire {
                    a: key(e.a),
                    b: key(e.b),
                    at: e.at,
                    what: e.what,
                    stated: Some((e.ohms, e.basis, e.source, e.revision)),
                    place: Some(e.place),
                });
            }
        }
        for pin in placed {
            let Some((node, point)) = pads.get(pin).cloned() else {
                continue;
            };
            match record.pad_contact(input.path, pin) {
                Some(c) => {
                    m.wires.push(Wire {
                        a: At::Lead(pin.clone()),
                        b: node,
                        at: board::pad_ref(project, input, pin)?,
                        what: format!("contact on pad {} of {}", pin.label(), input.path),
                        stated: Some((
                            c.ohms,
                            c.basis,
                            c.source.clone(),
                            pad_contact_revision(input.path, pin, c.revision),
                        )),
                        place: Some(Place {
                            board: input.path.to_owned(),
                            from: point,
                            to: point,
                            layers: (String::new(), String::new()),
                        }),
                    });
                    m.lead.insert(pin.clone(), At::Lead(pin.clone()));
                }
                None => {
                    if !record.cables_of(pin).is_empty() {
                        m.assumed.push(format!(
                            "no contact is stated where a cable lands on pad {} of {}: the cable \
                             is taken as soldered to it",
                            pin.label(),
                            input.path
                        ));
                    }
                    m.lead.insert(pin.clone(), node);
                }
            }
        }
    }
    Ok(m)
}

fn wires(
    project: &ProjectId,
    bench: Option<(&LayoutDoc, &Contacts)>,
    record: &PowerRecord,
    terminals: &BTreeSet<Pin>,
    medium: &Medium,
) -> Result<Vec<Wire>, Error> {
    let mut out = Vec::new();
    if let Some((layout, contacts)) = bench {
        let groups = layout.conductors(None);
        let strip = |hole: &str| groups.get(hole).map(|&group| At::Strip(group.to_owned()));
        let place = |from: Option<&str>, to: Option<&str>| -> Option<Place> {
            let at = |h: Option<&str>| h.and_then(|h| layout.holes.get(h)).map(|h| h.at);
            Some(Place {
                board: "bench/layout.json".to_owned(),
                from: at(from)?,
                to: at(to)?,
                layers: (String::new(), String::new()),
            })
        };
        let mut leads: BTreeSet<Pin> = terminals
            .iter()
            .filter(|p| !medium.parts.contains(&p.part))
            .cloned()
            .collect();
        for part in layout.jumper_parts() {
            let mut ends: Vec<_> = contacts.rows().iter().filter(|r| r.part == part).collect();
            ends.sort_by(|a, b| a.pin.cmp(&b.pin));
            let [first, second] = ends.as_slice() else {
                continue;
            };
            let holes = (first.socket.clone(), second.socket.clone());
            let pin = |r: &crate::bench::Contact| Pin {
                part: r.part.clone(),
                pin: r.pin.clone(),
            };
            let (first, second) = (pin(first), pin(second));
            leads.insert(first.clone());
            leads.insert(second.clone());
            let stated = record.conductor(part).map(|c| {
                (
                    c.ohms,
                    c.basis,
                    c.source.clone(),
                    conductor_revision(part, c.revision),
                )
            });
            out.push(Wire {
                a: At::Lead(first),
                b: At::Lead(second),
                at: conductor(project, part)?,
                what: format!("jumper {part}"),
                stated,
                place: place(Some(holes.0.as_str()), Some(holes.1.as_str())),
            });
        }
        for pin in &leads {
            let Some(hole) = contacts.socket_of(&pin.part, &pin.pin) else {
                continue;
            };
            let Some(strip) = strip(hole) else {
                continue;
            };
            let stated = record.contact(hole).map(|c| {
                (
                    c.ohms,
                    c.basis,
                    c.source.clone(),
                    revision(hole, c.revision),
                )
            });
            out.push(Wire {
                a: At::Lead(pin.clone()),
                b: strip,
                at: contact(project, hole)?,
                what: format!("contact {hole} ({})", pin.label()),
                stated,
                place: place(Some(hole), Some(hole)),
            });
        }
    }
    for pin in terminals {
        let cables = record.cables_of(pin);
        let mut from = At::Device(pin.clone());
        for (index, cable) in cables.iter().enumerate() {
            let to = if index + 1 == cables.len() {
                medium.lead(pin)
            } else {
                At::Joint(cable.part.clone())
            };
            out.push(Wire {
                a: from.clone(),
                b: to.clone(),
                at: conductor(project, &cable.part)?,
                what: format!("cable {} on {}", cable.part, pin.label()),
                stated: Some((
                    cable.ohms,
                    cable.basis,
                    cable.source.clone(),
                    conductor_revision(&cable.part, cable.revision),
                )),
                place: None,
            });
            from = to;
        }
    }
    out.extend(medium.wires.iter().cloned());
    Ok(out)
}

fn prune(mut wires: Vec<Wire>, anchors: &BTreeSet<At>) -> Vec<Wire> {
    loop {
        let mut degree: BTreeMap<At, usize> = BTreeMap::new();
        for w in &wires {
            *degree.entry(w.a.clone()).or_default() += 1;
            *degree.entry(w.b.clone()).or_default() += 1;
        }
        let dangling = |at: &At| degree.get(at) == Some(&1) && !anchors.contains(at);
        let before = wires.len();
        wires.retain(|w| !(dangling(&w.a) || dangling(&w.b)));
        if wires.len() == before {
            return wires;
        }
    }
}

fn run(wires: &[Wire], from: &At, to: &At) -> Vec<usize> {
    if from == to {
        return Vec::new();
    }
    let mut nodes: BTreeMap<&At, Node> = BTreeMap::new();
    for w in wires {
        for at in [&w.a, &w.b] {
            let next = nodes.len() as Node;
            nodes.entry(at).or_insert(next);
        }
    }
    let (Some(&start), Some(&end)) = (nodes.get(from), nodes.get(to)) else {
        return Vec::new();
    };
    let mut joined: BTreeSet<Node> = BTreeSet::from([start]);
    loop {
        let before = joined.len();
        for w in wires {
            let (a, b) = (nodes[&w.a], nodes[&w.b]);
            if joined.contains(&a) || joined.contains(&b) {
                joined.insert(a);
                joined.insert(b);
            }
        }
        if joined.len() == before {
            break;
        }
    }
    if !joined.contains(&end) {
        return Vec::new();
    }
    let mut elements = vec![Element {
        id: 1,
        a: end,
        b: start,
        model: Model::Current { amps: 1.0 },
    }];
    let mut ids: Vec<(usize, ElementId, Node, Node)> = Vec::new();
    for (index, w) in wires.iter().enumerate() {
        let (a, b) = (nodes[&w.a], nodes[&w.b]);
        if !joined.contains(&a) {
            continue;
        }
        let id = elements.len() as ElementId + 1;
        ids.push((index, id, a, b));
        elements.push(Element {
            id,
            a,
            b,
            model: Model::Resistor {
                ohms: w.stated.as_ref().map_or(f64::NAN, |s| s.0),
            },
        });
    }
    let Ok(groups) = lince_network_solver::groups(1, 1, &elements, &[end]) else {
        return Vec::new();
    };
    let [group] = groups.as_slice() else {
        return Vec::new();
    };
    let mut carrying: Vec<(f64, usize)> = ids
        .into_iter()
        .filter_map(|(index, id, a, b)| {
            let amps = group.amps(id).ok()?;
            let high = group.volts(a).ok()?.max(group.volts(b).ok()?);
            (amps.abs() > 1e-9).then_some((high, index))
        })
        .collect();
    carrying.sort_by(|x, y| y.0.total_cmp(&x.0));
    carrying.into_iter().map(|(_, index)| index).collect()
}

fn read(
    figure: Option<&Figure>,
    ambient: Option<f64>,
    what: &str,
    unknown: &mut Vec<String>,
) -> Option<f64> {
    match figure?.at(ambient, what) {
        Ok((value, note)) => {
            unknown.extend(note);
            Some(value)
        }
        Err(why) => {
            unknown.push(why);
            None
        }
    }
}

pub fn account(
    project: &ProjectId,
    bench: Option<(&LayoutDoc, &Contacts)>,
    boards: &[BoardInput<'_>],
    record: &PowerRecord,
    ambient_c: Option<f64>,
) -> Result<Account, Error> {
    account_with(project, bench, boards, record, ambient_c, 0.0)
}

pub fn account_with(
    project: &ProjectId,
    bench: Option<(&LayoutDoc, &Contacts)>,
    boards: &[BoardInput<'_>],
    record: &PowerRecord,
    ambient_c: Option<f64>,
    source_ohms: f64,
) -> Result<Account, Error> {
    if !(source_ohms.is_finite() && source_ohms >= 0.0) {
        return Err(refuse(format!(
            "{source_ohms} Ω is not a source's internal resistance"
        )));
    }
    if bench.is_none() && boards.is_empty() {
        return Err(refuse(
            "the project has neither a bench nor a board to follow power through".to_owned(),
        ));
    }
    if ambient_c.is_some_and(|t| !(t.is_finite() && (-273.15..=1000.0).contains(&t))) {
        return Err(refuse(format!(
            "{} °C is not an ambient temperature",
            ambient_c.unwrap_or(f64::NAN)
        )));
    }
    let supply = record.supply.as_ref().ok_or_else(|| {
        refuse(
            "no source is stated: state the external supply or the removable battery, its two \
             leads and its voltage"
                .to_owned(),
        )
    })?;
    let mut terminals: BTreeSet<Pin> = BTreeSet::new();
    terminals.insert(supply.plus.clone());
    terminals.insert(supply.minus.clone());
    for l in &record.loads {
        terminals.insert(l.supply.clone());
        terminals.insert(l.ret.clone());
    }
    for c in &record.converters {
        for pin in [&c.input, &c.input_return, &c.output, &c.output_return] {
            terminals.insert(pin.clone());
        }
    }
    let boarded = medium(project, boards, record, &terminals, ambient_c)?;
    let device = |pin: &Pin| -> At {
        if record.cables_of(pin).is_empty() {
            boarded.lead(pin)
        } else {
            At::Device(pin.clone())
        }
    };
    let anchors: BTreeSet<At> = terminals.iter().map(device).collect();
    let wires = prune(
        wires(project, bench, record, &terminals, &boarded)?,
        &anchors,
    );
    let mut sets: Sets<At> = Sets::new();
    for a in &anchors {
        sets.add(a);
    }
    for w in &wires {
        sets.join(&w.a, &w.b);
    }
    let comp = |at: &At| sets.find(at);

    let mut rails = vec![Rail {
        converter: None,
        name: format!("{} {}", supply.kind.label(), supply.plus.part),
        plus: device(&supply.plus),
        minus: device(&supply.minus),
        plus_pin: supply.plus.clone(),
        minus_pin: supply.minus.clone(),
    }];
    let short = |rail: &Rail| -> Result<(), Error> {
        if comp(&rail.plus) == comp(&rail.minus) {
            return Err(refuse(format!(
                "{}: {} and {} are joined through the bench with no load between them, a short \
                 circuit",
                rail.name,
                rail.plus_pin.label(),
                rail.minus_pin.label()
            )));
        }
        Ok(())
    };
    short(&rails[0])?;
    let fed_by = |rails: &[Rail], input: &Pin, ret: &Pin| -> Vec<usize> {
        rails
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                comp(&device(input)) == comp(&r.plus) && comp(&device(ret)) == comp(&r.minus)
            })
            .map(|(index, _)| index)
            .collect()
    };
    let competing = |rails: &[Rail], part: &str, feeders: &[usize]| -> Error {
        let names: Vec<&str> = feeders.iter().map(|&i| rails[i].name.as_str()).collect();
        refuse(format!(
            "{part} is fed by {} at once: competing sources on one rail",
            names.join(" and ")
        ))
    };
    let mut feeder: BTreeMap<String, usize> = BTreeMap::new();
    let mut pending: Vec<&Converter> = record.converters.iter().collect();
    loop {
        let mut grew = false;
        let mut left = Vec::new();
        for c in pending {
            match fed_by(&rails, &c.input, &c.input_return).as_slice() {
                [] => left.push(c),
                [one] => {
                    feeder.insert(c.part.clone(), *one);
                    let rail = Rail {
                        converter: Some(c.part.clone()),
                        name: format!("{} ({} {} V)", c.part, c.kind.label(), c.volts),
                        plus: device(&c.output),
                        minus: device(&c.output_return),
                        plus_pin: c.output.clone(),
                        minus_pin: c.output_return.clone(),
                    };
                    short(&rail)?;
                    rails.push(rail);
                    grew = true;
                }
                many => return Err(competing(&rails, &c.part, many)),
            }
        }
        pending = left;
        if !grew {
            break;
        }
    }
    for (i, a) in rails.iter().enumerate() {
        for b in &rails[i + 1..] {
            if comp(&a.plus) == comp(&b.plus) {
                return Err(refuse(format!(
                    "{} and {} both drive the rail at {}: competing sources",
                    a.name,
                    b.name,
                    b.plus_pin.label()
                )));
            }
        }
    }
    let why_unfed = |input: &Pin, ret: &Pin| -> String {
        if let Some(r) = rails.iter().find(|r| comp(&device(input)) == comp(&r.plus)) {
            return format!(
                "{} reaches the supply of {}, but {} does not come back to its return {}",
                input.label(),
                r.name,
                ret.label(),
                r.minus_pin.label()
            );
        }
        if let Some(dead) = record
            .converters
            .iter()
            .find(|c| comp(&device(input)) == comp(&device(&c.output)))
        {
            return format!(
                "{} is on the output of {}, which no live rail feeds",
                input.label(),
                dead.part
            );
        }
        format!("{} joins no live rail", input.label())
    };
    let mut unfed: Vec<(String, String)> = pending
        .iter()
        .map(|c| (c.part.clone(), why_unfed(&c.input, &c.input_return)))
        .collect();
    let mut fed_loads: Vec<&Load> = Vec::new();
    for l in &record.loads {
        match fed_by(&rails, &l.supply, &l.ret).as_slice() {
            [] => unfed.push((l.supply.part.clone(), why_unfed(&l.supply, &l.ret))),
            [one] => {
                feeder.insert(l.supply.part.clone(), *one);
                fed_loads.push(l);
            }
            many => return Err(competing(&rails, &l.supply.part, many)),
        }
    }
    let live: Vec<&Converter> = rails
        .iter()
        .filter_map(|r| r.converter.as_deref())
        .filter_map(|part| record.converter(part))
        .collect();

    let reached: BTreeSet<At> = rails
        .iter()
        .flat_map(|r| [comp(&r.plus), comp(&r.minus)])
        .collect();
    let active: Vec<Wire> = wires
        .into_iter()
        .filter(|w| reached.contains(&comp(&w.a)))
        .collect();
    let missing: BTreeSet<String> = active
        .iter()
        .filter(|w| w.stated.is_none())
        .map(|w| w.what.clone())
        .collect();
    if !missing.is_empty() {
        return Err(refuse(format!(
            "no resistance is stated for {}: state each in the Inspector before power is \
             followed through them",
            missing.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }

    let mut nodes: BTreeMap<At, Node> = BTreeMap::new();
    nodes.insert(rails[0].minus.clone(), 0);
    let mut number = |at: &At| {
        let next = nodes.len() as Node;
        nodes.entry(at.clone()).or_insert(next);
    };
    for r in &rails {
        number(&r.plus);
        number(&r.minus);
    }
    for w in &active {
        number(&w.a);
        number(&w.b);
    }
    for l in &fed_loads {
        number(&device(&l.supply));
        number(&device(&l.ret));
    }
    for c in &live {
        number(&device(&c.input));
        number(&device(&c.input_return));
    }
    let internal: Option<Node> = (source_ohms > 0.0).then_some(nodes.len() as Node);
    let node = |at: &At| nodes[at];

    let mut joined: Sets<Node> = Sets::new();
    joined.join(&node(&rails[0].plus), &0);
    if let Some(inside) = internal {
        joined.join(&inside, &0);
    }
    for w in &active {
        joined.join(&node(&w.a), &node(&w.b));
    }
    for l in &fed_loads {
        joined.join(&node(&device(&l.supply)), &node(&device(&l.ret)));
    }
    for c in &live {
        joined.join(&node(&device(&c.input)), &node(&device(&c.input_return)));
        joined.join(&node(&device(&c.output)), &node(&device(&c.output_return)));
    }
    let mut references = vec![0];
    let mut grounded: BTreeSet<Node> = BTreeSet::from([joined.find(&0)]);
    for c in &live {
        let at = node(&device(&c.output_return));
        if grounded.insert(joined.find(&at)) {
            references.push(at);
        }
    }

    let ambient = ambient_c;
    let mut unknown: Vec<String> = boarded.assumed.clone();
    let mut efficiency: BTreeMap<String, f64> = BTreeMap::new();
    let mut converter_idle: BTreeMap<String, Option<f64>> = BTreeMap::new();
    for c in &live {
        if c.kind == ConverterKind::Switching {
            let what = format!("{}'s efficiency", c.part);
            let value = c
                .efficiency
                .as_ref()
                .ok_or_else(|| refuse(format!("switching converter {} states no efficiency", c.part)))?
                .at(ambient, &what)
                .map_err(refuse)?;
            unknown.extend(value.1);
            efficiency.insert(c.part.clone(), value.0);
        }
        let what = format!("{}'s idle draw", c.part);
        let idle = read(c.idle_amps.as_ref(), ambient, &what, &mut unknown);
        if idle.is_none() {
            unknown.push(format!(
                "{}'s idle draw is unknown and left out of its input current, which is at least \
                 what is shown",
                c.part
            ));
        }
        converter_idle.insert(c.part.clone(), idle);
    }

    let stacked: Vec<bool> = rails.iter().map(|r| {
        rails.iter().any(|other| comp(&r.plus) == comp(&other.minus))
    }).collect();

    let solve = |demand: &BTreeMap<String, f64>| -> Result<Operating, Error> {
        let mut input: BTreeMap<String, f64> = live.iter().map(|c| (c.part.clone(), 0.0)).collect();
        for _ in 0..MAX_ROUNDS {
            let mut elements = vec![Element {
                id: 1,
                a: internal.unwrap_or_else(|| node(&rails[0].plus)),
                b: 0,
                model: Model::Voltage {
                    volts: supply.volts,
                },
            }];
            for w in &active {
                let ohms = w.stated.as_ref().map_or(f64::NAN, |s| s.0);
                let id = elements.len() as ElementId + 1;
                elements.push(Element {
                    id,
                    a: node(&w.a),
                    b: node(&w.b),
                    model: Model::Resistor { ohms },
                });
            }
            for l in &fed_loads {
                let id = elements.len() as ElementId + 1;
                elements.push(Element {
                    id,
                    a: node(&device(&l.supply)),
                    b: node(&device(&l.ret)),
                    model: Model::Current {
                        amps: demand.get(&l.supply.part).copied().unwrap_or(0.0),
                    },
                });
            }
            let mut rail_demand = vec![0.0; rails.len()];
            for l in &fed_loads {
                let part = &l.supply.part;
                rail_demand[feeder[part]] += demand.get(part).copied().unwrap_or(0.0);
            }
            let mut converter_ids: Vec<(&Converter, ElementId)> = Vec::new();
            for c in &live {
                let id = elements.len() as ElementId + 1;
                elements.push(Element {
                    id,
                    a: node(&device(&c.input)),
                    b: node(&device(&c.input_return)),
                    model: Model::Current {
                        amps: input[&c.part],
                    },
                });
                rail_demand[feeder[&c.part]] += input[&c.part];
                elements.push(Element {
                    id: id + 1,
                    a: node(&device(&c.output)),
                    b: node(&device(&c.output_return)),
                    model: Model::Voltage { volts: c.volts },
                });
                converter_ids.push((*c, id + 1));
            }
            if let Some(inside) = internal {
                let id = elements.len() as ElementId + 1;
                elements.push(Element {
                    id,
                    a: inside,
                    b: node(&rails[0].plus),
                    model: Model::Resistor { ohms: source_ohms },
                });
            }
            let groups = lince_network_solver::groups(1, 1, &elements, &references)
                .map_err(|e| refuse(format!("the bench's supply network does not solve: {e:?}")))?;
            let volts = |n: Node| groups.iter().find_map(|g: &Group| g.volts(n).ok());
            let amps = |id: ElementId| groups.iter().find_map(|g: &Group| g.amps(id).ok());
            let watts = |id: ElementId| groups.iter().find_map(|g: &Group| g.watts(id).ok());
            let across = |a: Node, b: Node| Some(volts(a)? - volts(b)?);
            let unread = || refuse("the solved network does not answer a reading".to_owned());
            let mut next: BTreeMap<String, f64> = BTreeMap::new();
            let mut readings: BTreeMap<String, (f64, f64, f64)> = BTreeMap::new();
            let rail_amps = |rail: usize, id| {
                if stacked[rail] {
                    amps(id).map(|value| -value).ok_or_else(unread)
                } else {
                    Ok(rail_demand[rail])
                }
            };
            for (index, (c, output_id)) in converter_ids.iter().enumerate() {
                let in_volts = across(node(&device(&c.input)), node(&device(&c.input_return)))
                    .ok_or_else(unread)?;
                let out_amps = rail_amps(index + 1, *output_id)?;
                if !(in_volts > 0.0) {
                    return Err(refuse(format!(
                        "{}'s input sees {in_volts:.4} V: the supply cannot carry it through \
                         this path",
                        c.part
                    )));
                }
                if out_amps < -1e-12 {
                    return Err(refuse(format!(
                        "{}'s output takes in {:.4} A: something else drives its rail",
                        c.part, -out_amps
                    )));
                }
                let idle = converter_idle.get(&c.part).copied().flatten().unwrap_or(0.0);
                let wanted = match c.kind {
                    ConverterKind::Linear => out_amps + idle,
                    ConverterKind::Switching => {
                        c.volts * out_amps / (efficiency[&c.part] * in_volts) + idle
                    }
                };
                next.insert(c.part.clone(), wanted);
                readings.insert(c.part.clone(), (in_volts, input[&c.part], out_amps));
            }
            let settled = next
                .iter()
                .all(|(part, now)| (now - input[part]).abs() <= 1e-14 + 1e-13 * now.abs());
            if settled {
                let mut loads = BTreeMap::new();
                for l in &fed_loads {
                    let v = across(node(&device(&l.supply)), node(&device(&l.ret)))
                        .ok_or_else(unread)?;
                    loads.insert(l.supply.part.clone(), v);
                }
                let wires = (0..active.len())
                    .map(|index| {
                        let id = index as ElementId + 2;
                        Ok((amps(id).ok_or_else(unread)?, watts(id).ok_or_else(unread)?))
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                return Ok(Operating {
                    source_amps: rail_amps(0, 1)?,
                    wires,
                    loads,
                    converters: readings,
                });
            }
            input = next;
        }
        Err(refuse(format!(
            "the converters' input currents do not settle in {MAX_ROUNDS} solves: the supply \
             cannot carry them through this path"
        )))
    };

    let demand: BTreeMap<String, f64> = fed_loads
        .iter()
        .map(|l| (l.supply.part.clone(), l.amps))
        .collect();
    let on = solve(&demand)?;
    let chain = |part: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut at = feeder.get(part).copied();
        while let Some(index) = at {
            out.push(rails[index].name.clone());
            at = rails[index]
                .converter
                .as_ref()
                .and_then(|c| feeder.get(c).copied());
        }
        out
    };
    let via = |part: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut at = feeder.get(part).copied();
        while let Some(index) = at {
            let Some(converter) = rails[index].converter.as_ref() else {
                break;
            };
            out.push(converter.clone());
            at = feeder.get(converter).copied();
        }
        out
    };
    let pieces: Vec<Piece> = active
        .iter()
        .zip(&on.wires)
        .map(|(w, (amps, watts))| {
            let (ohms, basis, source, revision) = w.stated.clone().unwrap_or((
                f64::NAN,
                Stated::Estimated,
                String::new(),
                RevisionId(String::new()),
            ));
            Piece {
                at: w.at.clone(),
                what: w.what.clone(),
                ohms,
                basis,
                source,
                revision,
                amps: amps.abs(),
                watts: *watts,
                place: w.place.clone(),
                nodes: (w.a.text(), w.b.text()),
            }
        })
        .collect();
    let legs = |rail: usize, input: &Pin, ret: &Pin| {
        (
            run(&active, &rails[rail].plus, &device(input)),
            run(&active, &device(ret), &rails[rail].minus),
        )
    };
    let loads: Vec<LoadFlow> = fed_loads
        .iter()
        .map(|l| {
            let volts = on.loads[&l.supply.part];
            let (supply, returns) = legs(feeder[&l.supply.part], &l.supply, &l.ret);
            LoadFlow {
                part: l.supply.part.clone(),
                chain: chain(&l.supply.part),
                via: via(&l.supply.part),
                volts,
                amps: l.amps,
                watts: volts * l.amps,
                supply,
                returns,
            }
        })
        .collect();
    let converters: Vec<ConverterFlow> = live
        .iter()
        .map(|c| {
            let (in_volts, in_amps, out_amps) = on.converters[&c.part];
            let (supply, returns) = legs(feeder[&c.part], &c.input, &c.input_return);
            let in_watts = in_volts * in_amps;
            let out_watts = c.volts * out_amps;
            ConverterFlow {
                part: c.part.clone(),
                kind: c.kind,
                chain: chain(&c.part),
                in_volts,
                in_amps,
                in_watts,
                out_volts: c.volts,
                out_amps,
                out_watts,
                loss_w: in_watts - out_watts,
                idle_w: converter_idle
                    .get(&c.part)
                    .copied()
                    .flatten()
                    .map(|i| i * in_volts),
                supply,
                returns,
            }
        })
        .collect();
    let source_watts = supply.volts * on.source_amps;
    let conduction_w = pieces.iter().fold(0.0, |total, piece| total + piece.watts);

    let mut waits: Vec<String> = Vec::new();
    let mut idle_demand: BTreeMap<String, f64> = BTreeMap::new();
    for l in &fed_loads {
        let what = format!("{}'s idle draw", l.supply.part);
        match read(l.idle_amps.as_ref(), ambient, &what, &mut unknown) {
            Some(amps) => {
                idle_demand.insert(l.supply.part.clone(), amps);
            }
            None => waits.push(what),
        }
    }
    for c in &live {
        if converter_idle.get(&c.part).copied().flatten().is_none() {
            waits.push(format!("{}'s idle draw", c.part));
        }
    }
    let idle = if waits.is_empty() {
        let quiet = solve(&idle_demand)?;
        Ok((quiet.source_amps, supply.volts * quiet.source_amps))
    } else {
        Err(waits)
    };

    let mut peak: Vec<f64> = vec![0.0; rails.len()];
    let mut peak_waits: Vec<Vec<String>> = vec![Vec::new(); rails.len()];
    for index in (0..rails.len()).rev() {
        for l in fed_loads.iter().filter(|l| feeder[&l.supply.part] == index) {
            let what = format!("{}'s startup peak", l.supply.part);
            match read(l.startup_amps.as_ref(), ambient, &what, &mut unknown) {
                Some(amps) => peak[index] += amps,
                None => peak_waits[index].push(what),
            }
        }
        for c in live.iter().filter(|c| feeder[&c.part] == index) {
            let own_rail = rails
                .iter()
                .position(|r| r.converter.as_deref() == Some(c.part.as_str()))
                .ok_or_else(|| refuse(format!("{} has no rail", c.part)))?;
            let what = format!("{}'s startup peak", c.part);
            match read(c.startup_amps.as_ref(), ambient, &what, &mut unknown) {
                Some(amps) => peak[index] += amps,
                None => peak_waits[index].push(what),
            }
            let below = peak[own_rail];
            let reflected = match c.kind {
                ConverterKind::Linear => below,
                ConverterKind::Switching => {
                    let in_volts = on.converters[&c.part].0;
                    c.volts * below / (efficiency[&c.part] * in_volts)
                }
            };
            peak[index] += reflected;
            let more = peak_waits[own_rail].clone();
            peak_waits[index].extend(more);
        }
    }
    let startup_amps = if peak_waits[0].is_empty() {
        Ok(peak[0])
    } else {
        Err(peak_waits[0].clone())
    };

    let mut limits: Vec<Limit> = Vec::new();
    let evidence = |f: Option<&Figure>| f.map_or_else(String::new, |f| f.source.clone());
    let source_name = rails[0].name.clone();
    let max = read(
        supply.max_amps.as_ref(),
        ambient,
        &format!("{source_name}'s current limit"),
        &mut unknown,
    );
    limits.push(Limit {
        what: format!("{source_name} current"),
        bound: Bound::AtMost,
        limit: max,
        actual: on.source_amps,
        unit: "A",
        evidence: evidence(supply.max_amps.as_ref()),
    });
    if let Ok(amps) = &startup_amps {
        limits.push(Limit {
            what: format!("{source_name} startup peak"),
            bound: Bound::AtMost,
            limit: max,
            actual: *amps,
            unit: "A",
            evidence: evidence(supply.max_amps.as_ref()),
        });
    }
    let usable_j = match supply.kind {
        SourceKind::External => None,
        SourceKind::Battery => {
            let what = format!("{source_name}'s usable energy");
            let wh = read(supply.usable_wh.as_ref(), ambient, &what, &mut unknown);
            if wh.is_none() {
                unknown.push(format!("{what} is unknown, so its runtime is unknown"));
            }
            wh.map(|wh| wh * 3600.0)
        }
    };
    let runtime = |watts: f64| usable_j.filter(|_| watts > 0.0).map(|j| j / watts);
    let runtime_s = runtime(source_watts);
    let idle_runtime_s = idle.as_ref().ok().and_then(|(_, w)| runtime(*w));
    for c in &live {
        let flow = converters.iter().find(|f| f.part == c.part);
        let what = format!("{}'s output limit", c.part);
        let max = read(c.max_amps.as_ref(), ambient, &what, &mut unknown);
        if let Some(flow) = flow {
            limits.push(Limit {
                what: format!("{} output current", c.part),
                bound: Bound::AtMost,
                limit: max,
                actual: flow.out_amps,
                unit: "A",
                evidence: evidence(c.max_amps.as_ref()),
            });
            if c.kind == ConverterKind::Linear {
                limits.push(Limit {
                    what: format!("{} input, above its output", c.part),
                    bound: Bound::AtLeast,
                    limit: Some(c.volts),
                    actual: flow.in_volts,
                    unit: "V",
                    evidence: "a linear converter cannot hold more than its input".to_owned(),
                });
            }
        }
        let own_rail = rails
            .iter()
            .position(|r| r.converter.as_deref() == Some(c.part.as_str()));
        if let Some(own_rail) = own_rail
            && peak_waits[own_rail].is_empty()
        {
            limits.push(Limit {
                what: format!("{} output startup peak", c.part),
                bound: Bound::AtMost,
                limit: max,
                actual: peak[own_rail],
                unit: "A",
                evidence: evidence(c.max_amps.as_ref()),
            });
        }
    }
    for flow in &loads {
        let Some(l) = record.load_of(&flow.part) else {
            continue;
        };
        limits.push(Limit {
            what: format!("{} rail", flow.part),
            bound: Bound::AtLeast,
            limit: l.min_volts,
            actual: flow.volts,
            unit: "V",
            evidence: l.source.clone(),
        });
    }
    for limit in &limits {
        if limit.limit.is_none() {
            unknown.push(format!("{}: its limit is unknown", limit.what));
        }
    }
    for (part, why) in &unfed {
        unknown.push(format!("{part} is not reached and draws nothing here: {why}"));
    }
    Ok(Account {
        ambient_c,
        source_kind: supply.kind,
        source_name,
        source_volts: supply.volts,
        source_amps: on.source_amps,
        source_watts,
        loads,
        converters,
        unfed,
        pieces,
        conduction_w,
        idle,
        startup_amps,
        usable_j,
        runtime_s,
        idle_runtime_s,
        limits,
        unknown,
    })
}

fn hours(seconds: Option<f64>) -> String {
    seconds.map_or_else(|| "unknown".to_owned(), |s| format!("{:.4} h", s / 3600.0))
}

impl Account {
    pub fn tree_line(&self) -> String {
        let legs = |supply: &[usize], returns: &[usize]| {
            let side = |indices: &[usize]| {
                indices
                    .iter()
                    .map(|&i| {
                        let p = &self.pieces[i];
                        format!("{} {:.4} A", p.what, p.amps)
                    })
                    .collect::<Vec<_>>()
                    .join(" → ")
            };
            format!("supply {} · return {}", side(supply), side(returns))
        };
        let mut out: Vec<String> = self
            .converters
            .iter()
            .map(|c| {
                format!(
                    "{} ({} {} V) ← {} · in {:.4} A at {:.4} V · out {:.4} A · {}",
                    c.part,
                    c.kind.label(),
                    c.out_volts,
                    c.chain.join(" ← "),
                    c.in_amps,
                    c.in_volts,
                    c.out_amps,
                    legs(&c.supply, &c.returns)
                )
            })
            .collect();
        out.extend(self.loads.iter().map(|l| {
            format!(
                "{} ← {} · {:.4} A at {:.4} V, {:.4} W · {}",
                l.part,
                l.chain.join(" ← "),
                l.amps,
                l.volts,
                l.watts,
                legs(&l.supply, &l.returns)
            )
        }));
        out.extend(
            self.unfed
                .iter()
                .map(|(part, why)| format!("{part}: not reached, {why}")),
        );
        format!(
            "{} {} V{} | {}",
            self.source_name,
            self.source_volts,
            self.ambient_c
                .map_or_else(|| " · figures as stated".to_owned(), |t| format!(" · at {t} °C")),
            out.join(" | ")
        )
    }

    pub fn energy_line(&self) -> String {
        let loads = self.loads.iter().fold(0.0, |total, load| total + load.watts);
        let conversion = self.converters.iter().fold(0.0, |total, c| total + c.loss_w);
        let each: Vec<String> = self
            .converters
            .iter()
            .map(|c| {
                format!(
                    "{} {:.4} W{}",
                    c.part,
                    c.loss_w,
                    c.idle_w
                        .map_or_else(|| ", idle unknown".to_owned(), |w| format!(", idle {w:.4} W"))
                )
            })
            .collect();
        let idle = match &self.idle {
            Ok((amps, watts)) => format!("{amps:.4} A, {watts:.4} W"),
            Err(waits) => format!("unknown until {} are stated", waits.join(", ")),
        };
        let startup = match &self.startup_amps {
            Ok(amps) => format!("{amps:.4} A"),
            Err(waits) => format!("unknown until {} are stated", waits.join(", ")),
        };
        let energy = match (self.source_kind, self.usable_j) {
            (SourceKind::External, _) => {
                "an external supply stores no energy of its own, so nothing runs out".to_owned()
            }
            (SourceKind::Battery, None) => "usable energy unknown, runtime unknown".to_owned(),
            (SourceKind::Battery, Some(j)) => format!(
                "usable energy {j:.1} J ({:.4} Wh) · runtime {} active, {} idle",
                j / 3600.0,
                hours(self.runtime_s),
                hours(self.idle_runtime_s)
            ),
        };
        format!(
            "source {:.4} A, {:.4} W · loads {loads:.4} W · conversion {conversion:.4} W{} · \
             conduction {:.4} W · idle at the source {idle} · startup peak at the source \
             {startup} · {energy}",
            self.source_amps,
            self.source_watts,
            if each.is_empty() {
                String::new()
            } else {
                format!(" ({})", each.join("; "))
            },
            self.conduction_w
        )
    }

    pub fn limits_line(&self) -> String {
        self.limits
            .iter()
            .map(Limit::text)
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub fn unknown_line(&self) -> String {
        if self.unknown.is_empty() {
            return "nothing the account rests on is unknown".to_owned();
        }
        self.unknown.join(" · ")
    }

    pub fn covers(&self, index: usize) -> (Vec<String>, Vec<String>) {
        let mut supply = Vec::new();
        let mut returns = Vec::new();
        let flows = self
            .loads
            .iter()
            .map(|l| (&l.part, &l.supply, &l.returns))
            .chain(self.converters.iter().map(|c| (&c.part, &c.supply, &c.returns)));
        for (part, s, r) in flows {
            if s.contains(&index) {
                supply.push(part.clone());
            }
            if r.contains(&index) {
                returns.push(part.clone());
            }
        }
        (supply, returns)
    }

    pub fn elements_line(&self) -> String {
        self.pieces
            .iter()
            .enumerate()
            .map(|(index, p)| {
                let (supply, returns) = self.covers(index);
                let side = |what: &str, parts: &[String]| {
                    if parts.is_empty() {
                        String::new()
                    } else {
                        format!(" · {what} of {}", parts.join(", "))
                    }
                };
                format!(
                    "{} {:.6} Ω ({}) {:.4} A {:.6} W{}{} · {} · {}",
                    p.what,
                    p.ohms,
                    p.basis.estimate().label(),
                    p.amps,
                    p.watts,
                    side("supply", &supply),
                    side("return", &returns),
                    p.revision.0,
                    p.place
                        .as_ref()
                        .map_or_else(|| "off the bench and boards".to_owned(), Place::text)
                )
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }

    pub fn losses(&self) -> Vec<(Option<&Place>, &str, f64)> {
        self.pieces
            .iter()
            .map(|p| (p.place.as_ref(), p.what.as_str(), p.watts))
            .collect()
    }

    pub fn losses_line(&self) -> String {
        self.losses()
            .into_iter()
            .map(|(place, what, watts)| {
                format!(
                    "{watts:.6} W at {} ({what})",
                    place.map_or_else(|| "no place: off the bench and boards".to_owned(), Place::text)
                )
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::JumperDoc;
    use crate::power::record::{ConductorKind, parse_thermal};

    const CONTACTS: &str = "part,pin,socket\nJ1,1,A1\nJ1,2,A6\nW1,1,B1\nW1,2,B3\nW2,1,B5\n\
                            W2,2,B6\nU1,1,C3\nU1,2,C5\nU2,1,D3\nU2,2,D5\nU2,3,D4\nU3,1,E4\n\
                            U3,2,E5\n";
    const HOLES: [&str; 13] = [
        "A1", "B1", "B3", "C3", "D3", "C5", "D5", "B5", "B6", "A6", "D4", "E4", "E5",
    ];

    fn pin(label: &str) -> Pin {
        Pin::parse(label).unwrap()
    }

    fn bench() -> (LayoutDoc, Contacts) {
        let mut layout = LayoutDoc::strips("power", 6, "ABCDE", 2_540_000).unwrap();
        for (id, part) in [(1, "W1"), (2, "W2")] {
            let jumper = JumperDoc {
                part: part.to_owned(),
                bends: Vec::new(),
                rgb: [200, 0, 0],
            };
            layout.define_jumper(id, jumper).unwrap();
        }
        (layout, Contacts::read(CONTACTS.as_bytes()).unwrap())
    }

    fn figure(value: f64, source: &str) -> Figure {
        Figure::new(value, (Stated::Measured, source), None)
    }

    fn record() -> PowerRecord {
        let mut r = PowerRecord::default();
        r.set_source(SourceKind::Battery, pin("J1.1"), pin("J1.2"), 5.0, "pack label")
            .unwrap();
        let derating = parse_thermal("0 C 0.8, 25 C 1", "pack datasheet, capacity vs temperature")
            .unwrap();
        r.set_source_limits(
            Some(figure(1.0, "pack datasheet, continuous discharge")),
            Some(Figure::new(10.0, (Stated::Estimated, "pack datasheet"), Some(derating))),
        )
        .unwrap();
        for hole in HOLES {
            r.set_contact(hole, 0.01, Stated::Measured, "four-wire meter")
                .unwrap();
        }
        for part in ["W1", "W2"] {
            r.set_conductor(part, ConductorKind::Jumper, None, 0.01, (Stated::Measured, "meter"))
                .unwrap();
        }
        r.declare_load(pin("U1.1"), pin("U1.2"), 0.5, Some(4.9), "trial limit")
            .unwrap();
        r.declare_load(pin("U3.1"), pin("U3.2"), 0.2, None, "datasheet")
            .unwrap();
        r.declare_load(pin("U4.1"), pin("U4.2"), 0.1, None, "datasheet")
            .unwrap();
        r.set_converter(Converter {
            part: "U2".to_owned(),
            kind: ConverterKind::Linear,
            input: pin("U2.1"),
            input_return: pin("U2.2"),
            output: pin("U2.3"),
            output_return: pin("U2.2"),
            volts: 3.3,
            efficiency: None,
            idle_amps: Some(figure(0.005, "regulator datasheet, quiescent")),
            startup_amps: Some(figure(0.3, "scope, inrush")),
            max_amps: Some(figure(0.25, "regulator datasheet")),
            source: "regulator datasheet".to_owned(),
            revision: 0,
        })
        .unwrap();
        r.set_load_draws(
            "U1",
            Some(figure(0.01, "meter, idle")),
            Some(figure(1.2, "scope, start")),
        )
        .unwrap();
        r.set_load_draws("U3", None, Some(figure(0.5, "scope, start")))
            .unwrap();
        r
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn power_is_followed_from_a_battery_through_a_converter_to_each_load() {
        let project = ProjectId("power-account".to_owned());
        let (layout, contacts) = bench();
        let mut power = record();
        let a = account(&project, Some((&layout, &contacts)), &[], &power, Some(0.0)).unwrap();
        assert!(close(a.source_amps, 0.705));
        assert!(close(a.source_watts, 3.525));
        let u1 = a.loads.iter().find(|l| l.part == "U1").unwrap();
        assert!(close(u1.volts, 4.9336));
        assert_eq!(u1.chain, ["removable battery J1"]);
        let u3 = a.loads.iter().find(|l| l.part == "U3").unwrap();
        assert!(close(u3.volts, 3.29405));
        assert_eq!(u3.chain, ["U2 (linear 3.3 V)", "removable battery J1"]);
        let u2 = &a.converters[0];
        assert!(close(u2.in_amps, 0.205) && close(u2.in_volts, 4.9415));
        assert!(close(u2.loss_w, 4.9415 * 0.205 - 0.66));
        assert!(a.energy_line().contains(" · conversion 0.3530 W (U2 0.3530 W"));
        assert!(close(u2.idle_w.unwrap(), 4.9415 * 0.005));
        assert!(close(a.conduction_w, 0.0463825));
        let loads: f64 = a.loads.iter().map(|l| l.watts).sum();
        assert!(close(a.source_watts, loads + u2.loss_w + a.conduction_w));
        let names = |indices: &[usize]| -> Vec<String> {
            indices.iter().map(|&i| a.pieces[i].what.clone()).collect()
        };
        assert_eq!(
            names(&u3.supply),
            ["contact D4 (U2.3)", "contact E4 (U3.1)"]
        );
        assert_eq!(names(&u3.returns), ["contact E5 (U3.2)", "contact D5 (U2.2)"]);
        assert_eq!(names(&u1.supply).len(), 5, "A1, B1, W1, B3, C3");
        let d5 = a.pieces.iter().find(|p| p.what.starts_with("contact D5")).unwrap();
        assert!(close(d5.amps, 0.005));

        assert!(close(a.usable_j.unwrap(), 8.0 * 3600.0));
        assert!(close(a.runtime_s.unwrap(), 28_800.0 / 3.525));
        assert!(close(*a.startup_amps.as_ref().unwrap(), 2.0));
        let limit = |what: &str| a.limits.iter().find(|l| l.what == what).unwrap();
        assert!(close(limit("removable battery J1 startup peak").margin().unwrap(), -1.0));
        assert!(close(limit("removable battery J1 current").margin().unwrap(), 0.295));
        assert!(close(limit("U2 output current").margin().unwrap(), 0.05));
        assert!(close(limit("U2 output startup peak").margin().unwrap(), -0.25));
        assert!(close(limit("U1 rail").margin().unwrap(), 4.9336 - 4.9));
        assert_eq!(limit("U3 rail").margin(), None);
        let line = a.limits_line();
        assert!(line.contains("U3 rail: 3.29") && line.contains("V against an unknown limit · unknown"));
        assert_eq!(a.idle, Err(vec!["U3's idle draw".to_owned()]));
        assert!(a.energy_line().contains("idle at the source unknown until U3's idle draw"));
        assert!(a.unfed.iter().any(|(p, why)| p == "U4" && why.contains("U4.1 joins no live")));
        let unknown = a.unknown_line();
        for said in [
            "U3 rail: its limit is unknown",
            "removable battery J1's current limit: its temperature dependence is unknown",
            "U4 is not reached",
        ] {
            assert!(unknown.contains(said), "{said} in {unknown}");
        }

        power
            .set_load_draws("U3", Some(figure(0.002, "meter, idle")), None)
            .unwrap();
        let a = account(&project, Some((&layout, &contacts)), &[], &power, Some(0.0)).unwrap();
        let (amps, watts) = a.idle.clone().unwrap();
        assert!(close(amps, 0.017) && close(watts, 0.085));
        assert!(close(a.idle_runtime_s.unwrap(), 28_800.0 / 0.085));
        let hot = account(&project, Some((&layout, &contacts)), &[], &power, Some(60.0)).unwrap();
        assert_eq!(hot.usable_j, None);
        assert!(hot.unknown_line().contains("usable energy is unknown at 60 °C"));

        power.contacts.retain(|c| c.hole != "E4");
        let Err(Error::Refused(why)) = account(&project, Some((&layout, &contacts)), &[], &power, None) else {
            panic!("refused");
        };
        assert!(why.contains("contact E4 (U3.1)"), "{why}");
    }

    const TEE: &[u8] = include_bytes!("../../../ecad/tests/fixtures/power-tee.kicad_pcb");
    const TEE_BOARD: &str = "electronics/tee.kicad_pcb";

    fn tee_ohms(rho: f64, um: f64) -> [f64; 9] {
        let track = |mm: f64, w: f64| rho * mm * 1e-3 / (w * 1e-3 * um * 1e-6);
        let via = rho * 1.6e-3 / (std::f64::consts::PI * 25e-6 * (0.4e-3 - 25e-6));
        [
            track(20.0, 0.5),
            track(20.0, 0.5),
            track(10.0, 0.3),
            track(10.0, 0.5),
            track(20.0, 0.5),
            track(10.0, 0.5),
            track(4.0, 0.25),
            track(2.0, 0.25),
            via,
        ]
    }

    #[test]
    fn power_is_followed_through_a_boards_copper_branch_by_branch() {
        use lince_ecad::kicad::board::BoardFile;
        use super::super::network::Network;
        let file = BoardFile::parse("tee.kicad_pcb", TEE).unwrap();
        let input = BoardInput {
            path: TEE_BOARD,
            file: &file,
            revision: RevisionId("tee revision".to_owned()),
        };
        let boards = std::slice::from_ref(&input);
        let project = ProjectId("power-board".to_owned());
        let mut power = PowerRecord::default();
        power
            .set_supply(pin("J1.1"), pin("J1.2"), 5.0, "bench supply display")
            .unwrap();
        power
            .declare_load(pin("U1.1"), pin("U1.2"), 0.5, Some(4.95), "trial limit")
            .unwrap();
        power
            .declare_load(pin("U2.1"), pin("U2.2"), 1.0, Some(4.95), "trial limit")
            .unwrap();

        let a = account(&project, None, boards, &power, Some(20.0)).unwrap();
        let [t1a, t1b, t2, t3, t4a, t4b, t5, t6, via] = tee_ohms(1.724e-8, 70.0);
        let u1_volts = 5.0 - 1.5 * t1a - 0.5 * t2 - 0.5 * (t5 + via + t6) - 1.5 * t4a;
        let u2_volts = 5.0 - 1.5 * t1a - t1b - (t3 + via + t4b) - 1.5 * t4a;
        let conduction = 2.25 * (t1a + t4a) + 0.25 * (t2 + t5 + via + t6) + (t1b + t3 + via + t4b);
        assert!(close(a.source_amps, 1.5));
        let volts = |a: &Account, part: &str| a.loads.iter().find(|l| l.part == part).unwrap().volts;
        assert!(close(volts(&a, "U1"), u1_volts), "{} against {u1_volts}", volts(&a, "U1"));
        assert!(close(volts(&a, "U2"), u2_volts));
        assert!(close(a.conduction_w, conduction));
        assert!(a.converters.is_empty());
        assert!(a.energy_line().contains(" · conversion 0.0000 W · conduction "));
        assert_eq!(a.pieces.len(), 10, "three VIN branches, five GND track pieces, two barrels");

        let index = |from: [i64; 2], to: [i64; 2]| {
            a.pieces
                .iter()
                .position(|p| p.place.as_ref().is_some_and(|q| q.from == from && q.to == to))
                .unwrap()
        };
        let trunk = index([5_000_000, 5_000_000], [25_000_000, 5_000_000]);
        assert_eq!(a.covers(trunk), (vec!["U1".to_owned(), "U2".to_owned()], Vec::new()));
        assert!(close(a.pieces[trunk].amps, 1.5));
        assert!(a.pieces[trunk].what.contains("piece 1 of 2 (net VIN)"));
        assert_eq!(a.pieces[trunk].revision.0, "tee revision");
        let branch = index([25_000_000, 5_000_000], [25_000_000, 15_000_000]);
        assert_eq!(a.covers(branch), (vec!["U1".to_owned()], Vec::new()));
        let shared = index([25_000_000, 25_000_000], [5_000_000, 25_000_000]);
        assert_eq!(a.covers(shared), (Vec::new(), vec!["U1".to_owned(), "U2".to_owned()]));
        assert!(close(a.pieces[shared].watts, 2.25 * t4a));
        let line = a.elements_line();
        assert!(line.contains("supply of U1, U2") && line.contains("return of U1, U2"), "{line}");
        assert!(line.contains("B.Cu"), "{line}");
        let unknown = a.unknown_line();
        assert!(unknown.contains("plating is taken as 25 µm"), "{unknown}");
        assert!(unknown.contains("annealed copper (IEC 60028)"), "{unknown}");

        let kept = Network::read(&Network::of(&a).bytes().unwrap()).unwrap();
        let losses = kept.losses();
        assert_eq!(losses.len(), 10);
        let (place, _, watts) = losses
            .iter()
            .find(|(p, _, _)| p.from == [5_000_000, 5_000_000] && p.to == [25_000_000, 5_000_000])
            .unwrap();
        assert_eq!(place.layers, ("F.Cu".to_owned(), "F.Cu".to_owned()));
        assert!(close(*watts, 2.25 * t1a));
        let elements = kept.elements();
        assert!(elements.iter().all(|(a, b, ohms, _)| a != b && *ohms > 0.0));
        assert!(elements.iter().any(|(a, _, _, _)| a.starts_with("electronics/tee.kicad_pcb#VIN#")));

        let hot = account(&project, None, boards, &power, Some(70.0)).unwrap();
        let [t1a, t1b, _, t3, t4a, t4b, _, _, via] = tee_ohms(1.724e-8 * 1.1965, 70.0);
        let u2_hot = 5.0 - 1.5 * t1a - t1b - (t3 + via + t4b) - 1.5 * t4a;
        assert!(close(volts(&hot, "U2"), u2_hot));

        let mut thin = power.clone();
        thin.set_board_copper(super::super::record::BoardCopper {
            board: TEE_BOARD.to_owned(),
            copper_um: 35.0,
            plating_um: 25.0,
            material: "annealed copper".to_owned(),
            resistivity_ohm_m: 1.724e-8,
            reference_c: 20.0,
            alpha_per_k: 0.00393,
            basis: Stated::Measured,
            source: "cross-section".to_owned(),
            revision: 0,
        })
        .unwrap();
        let t = account(&project, None, boards, &thin, Some(20.0)).unwrap();
        let [t1a, t1b, _, t3, t4a, t4b, _, _, via] = tee_ohms(1.724e-8, 35.0);
        assert!(close(volts(&t, "U2"), 5.0 - 1.5 * t1a - t1b - (t3 + via + t4b) - 1.5 * t4a));
        assert!(t.pieces[0].revision.0.contains("board copper electronics/tee.kicad_pcb revision 1"));
        assert!(!t.unknown_line().contains("plating is taken"));

        let mut plugged = power.clone();
        plugged
            .set_pad_contact(TEE_BOARD, pin("J1.1"), 0.01, (Stated::Measured, "four-wire meter"))
            .unwrap();
        let p = account(&project, None, boards, &plugged, Some(20.0)).unwrap();
        assert!(close(volts(&p, "U1"), u1_volts_at(20.0) - 1.5 * 0.01));
        assert!(p.pieces.iter().any(|q| q.what == "contact on pad J1.1 of electronics/tee.kicad_pcb"));

        let mut estimated = power.clone();
        let stated = (Stated::Estimated, "50 mm of 0.5 mm track, typical");
        estimated
            .set_path((TEE_BOARD, "VIN"), pin("J1.1"), pin("U1.1"), 0.05, stated)
            .unwrap();
        estimated
            .set_path((TEE_BOARD, "VIN"), pin("J1.1"), pin("U2.1"), 0.03, stated)
            .unwrap();
        let e = account(&project, None, boards, &estimated, Some(20.0)).unwrap();
        let [_, _, _, t3, t4a, t4b, t5, t6, via] = tee_ohms(1.724e-8, 70.0);
        assert!(close(volts(&e, "U1"), 5.0 - 0.5 * 0.05 - 0.5 * (t5 + via + t6) - 1.5 * t4a));
        assert!(close(volts(&e, "U2"), 5.0 - 0.03 - (t3 + via + t4b) - 1.5 * t4a));
        assert_eq!(e.pieces.len(), 2 + 7);
        let mut gone: Vec<f64> = e
            .pieces
            .iter()
            .filter(|p| p.what.starts_with("estimated path"))
            .map(|p| p.ohms)
            .collect();
        gone.sort_by(f64::total_cmp);
        assert_eq!(gone, [0.03, 0.05]);
        let removed = estimated.replace_paths(TEE_BOARD, "VIN").unwrap();
        assert_eq!(removed.len(), 2);
        let r = account(&project, None, boards, &estimated, Some(20.0)).unwrap();
        assert!(r.pieces.iter().all(|p| !p.what.starts_with("estimated path")));
        assert!(close(volts(&r, "U1"), u1_volts) && close(volts(&r, "U2"), u2_volts));
        assert!(close(r.conduction_w, conduction));
        assert!(estimated.replace_paths(TEE_BOARD, "VIN").is_err(), "nothing left to replace");
    }

    fn u1_volts_at(celsius: f64) -> f64 {
        let rho = 1.724e-8 * (1.0 + 0.00393 * (celsius - 20.0));
        let [t1a, _, t2, _, t4a, _, t5, t6, via] = tee_ohms(rho, 70.0);
        5.0 - 1.5 * t1a - 0.5 * t2 - 0.5 * (t5 + via + t6) - 1.5 * t4a
    }
}
