use std::collections::{BTreeMap, BTreeSet, VecDeque};

use lince_network_solver::{ElementId, Error, Model, Node};

use crate::capture::Capture;
use crate::probe::ProbeId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum End {
    A,
    B,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Terminal {
    pub part: ElementId,
    pub end: End,
    pub net: Node,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PartModel {
    Native(Model),
    Other { kind: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rated {
    Current,
    Voltage,
    Power,
}

impl Rated {
    pub fn unit(self) -> &'static str {
        match self {
            Rated::Current => "A",
            Rated::Voltage => "V",
            Rated::Power => "W",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Rated::Current => "current",
            Rated::Voltage => "voltage",
            Rated::Power => "power",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Damage {
    pub name: String,
    pub model: Model,
    pub imposed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rating {
    pub rated: Rated,
    pub limit: f64,
    pub dwell_ns: u64,
    pub damage: Option<Damage>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub id: ElementId,
    pub name: String,
    pub a: Node,
    pub b: Node,
    pub model: PartModel,
    pub ratings: Vec<Rating>,
}

impl Part {
    pub fn native(id: ElementId, name: &str, a: Node, b: Node, model: Model) -> Part {
        Part {
            id,
            name: name.to_string(),
            a,
            b,
            model: PartModel::Native(model),
            ratings: Vec::new(),
        }
    }

    pub fn other(id: ElementId, name: &str, a: Node, b: Node, kind: &str) -> Part {
        Part {
            id,
            name: name.to_string(),
            a,
            b,
            model: PartModel::Other {
                kind: kind.to_string(),
            },
            ratings: Vec::new(),
        }
    }

    pub fn rated(mut self, rating: Rating) -> Part {
        self.ratings.push(rating);
        self
    }

    pub fn terminals(&self) -> [Terminal; 2] {
        [
            Terminal {
                part: self.id,
                end: End::A,
                net: self.a,
            },
            Terminal {
                part: self.id,
                end: End::B,
                net: self.b,
            },
        ]
    }

    fn native_model(&self) -> Option<Model> {
        match self.model {
            PartModel::Native(m) => Some(m),
            PartModel::Other { .. } => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Circuit {
    pub authority: u64,
    pub parts: Vec<Part>,
    pub references: Vec<Node>,
}

impl Circuit {
    pub fn part(&self, id: ElementId) -> Option<&Part> {
        self.parts.iter().find(|p| p.id == id)
    }

    pub fn name(&self, id: ElementId) -> String {
        self.part(id)
            .map_or_else(|| format!("part {id}"), |p| p.name.clone())
    }

    pub fn terminal_text(&self, t: Terminal) -> String {
        let end = match t.end {
            End::A => "a",
            End::B => "b",
        };
        format!("{}.{end} at net {}", self.name(t.part), t.net)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Wiring,
    Model,
    Solver,
    Rating,
    Damage,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Class::Wiring => "Wiring",
            Class::Model => "Model",
            Class::Solver => "Solver",
            Class::Rating => "Rating",
            Class::Damage => "Damage",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Singular,
    NotConverged,
    StepTooSmall,
    TooLarge,
    Refused(Error),
}

impl Reason {
    pub fn of(e: Error) -> Reason {
        match e {
            Error::Singular => Reason::Singular,
            Error::NonConverged => Reason::NotConverged,
            Error::TimeResolution => Reason::StepTooSmall,
            Error::ResourceLimit => Reason::TooLarge,
            other => Reason::Refused(other),
        }
    }

    pub fn explain(self) -> String {
        match self {
            Reason::Singular => {
                "singular matrix: a node voltage or a source current is not determined".to_string()
            }
            Reason::NotConverged => {
                "Newton's iteration did not converge, even with source and conductance stepping"
                    .to_string()
            }
            Reason::StepTooSmall => "the error control asked for a step below 1 ns".to_string(),
            Reason::TooLarge => "the group exceeds 512 unknowns or 4096 elements".to_string(),
            Reason::Refused(e) => format!("the solver refused the circuit ({e:?})"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    DuplicateId,
    UnknownReference(Node),
    MissingReference,
    MultipleReferences,
    DanglingNet(Node),
    FloatingNet(Node),
    OpenLoop,
    ShortedSource,
    CapacitorLoop,
    CurrentCutset,
    UnsupportedModel,
    OutOfDomain,
    SolverFailure(Reason),
    RatingExceeded {
        rated: Rated,
        onset_ns: u64,
        cleared_ns: Option<u64>,
        fault_ns: Option<u64>,
    },
    Damaged,
    Unobserved { rated: Rated },
}

impl Kind {
    pub fn class(&self) -> Class {
        match self {
            Kind::DuplicateId
            | Kind::UnknownReference(_)
            | Kind::MissingReference
            | Kind::MultipleReferences
            | Kind::DanglingNet(_)
            | Kind::FloatingNet(_)
            | Kind::OpenLoop
            | Kind::ShortedSource
            | Kind::CapacitorLoop
            | Kind::CurrentCutset => Class::Wiring,
            Kind::UnsupportedModel | Kind::OutOfDomain => Class::Model,
            Kind::SolverFailure(_) => Class::Solver,
            Kind::RatingExceeded { .. } | Kind::Unobserved { .. } => Class::Rating,
            Kind::Damaged => Class::Damage,
        }
    }

    pub fn severity(&self) -> Severity {
        match self {
            Kind::DanglingNet(_) | Kind::FloatingNet(_) | Kind::OpenLoop => Severity::Warning,
            Kind::RatingExceeded { fault_ns: None, .. } | Kind::Unobserved { .. } => {
                Severity::Warning
            }
            _ => Severity::Error,
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Kind::DuplicateId => "duplicate id",
            Kind::UnknownReference(_) => "unknown reference",
            Kind::MissingReference => "missing reference",
            Kind::MultipleReferences => "more than one reference",
            Kind::DanglingNet(_) => "dangling net",
            Kind::FloatingNet(_) => "floating net",
            Kind::OpenLoop => "open loop",
            Kind::ShortedSource => "shorted source",
            Kind::CapacitorLoop => "capacitor loop",
            Kind::CurrentCutset => "current cut set",
            Kind::UnsupportedModel => "unsupported model",
            Kind::OutOfDomain => "parameter out of its domain",
            Kind::SolverFailure(_) => "solver failure",
            Kind::RatingExceeded { .. } => "rating exceeded",
            Kind::Damaged => "damage state",
            Kind::Unobserved { .. } => "rating not observed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bound {
    Above(f64),
    AtLeast(f64),
    Finite,
    AtMost(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    pub part: ElementId,
    pub quantity: &'static str,
    pub unit: &'static str,
    pub bound: Bound,
    pub dwell_ns: Option<u64>,
    pub observed: Option<f64>,
}

impl Limit {
    pub fn text(&self) -> String {
        let bound = match self.bound {
            Bound::Above(v) => format!("> {}", si(v, self.unit)),
            Bound::AtLeast(v) => format!("≥ {}", si(v, self.unit)),
            Bound::Finite => "finite".to_string(),
            Bound::AtMost(v) => format!("≤ {}", si(v, self.unit)),
        };
        let mut out = format!("{} {bound}", self.quantity);
        if let Some(d) = self.dwell_ns {
            out.push_str(&format!(" for {}", duration(d)));
        }
        if let Some(v) = self.observed {
            out.push_str(&format!(" (seen {})", si(v, self.unit)));
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub kind: Kind,
    pub at_ns: Option<u64>,
    pub parts: Vec<ElementId>,
    pub terminals: Vec<Terminal>,
    pub nets: Vec<Node>,
    pub limits: Vec<Limit>,
    pub damage: Option<Damage>,
    pub text: String,
}

impl Finding {
    pub fn class(&self) -> Class {
        self.kind.class()
    }

    pub fn severity(&self) -> Severity {
        self.kind.severity()
    }

    pub(crate) fn new(kind: Kind, parts: Vec<ElementId>, terminals: Vec<Terminal>) -> Finding {
        let mut nets: Vec<Node> = terminals.iter().map(|t| t.net).collect();
        nets.sort_unstable();
        nets.dedup();
        Finding {
            kind,
            at_ns: None,
            parts,
            terminals,
            nets,
            limits: Vec::new(),
            damage: None,
            text: String::new(),
        }
    }

    fn says(mut self, text: String) -> Finding {
        self.text = text;
        self
    }

    pub fn links(&self, circuit: &Circuit) -> String {
        let mut out = Vec::new();
        if !self.terminals.is_empty() {
            let ts: Vec<String> = self
                .terminals
                .iter()
                .map(|&t| circuit.terminal_text(t))
                .collect();
            out.push(format!("terminals {}", ts.join(", ")));
        }
        for l in &self.limits {
            out.push(format!("limit {}", l.text()));
        }
        if let Some(d) = &self.damage {
            out.push(format!(
                "damage state \"{}\"{}",
                d.name,
                if d.imposed {
                    " (an imposed failure rule)"
                } else {
                    ""
                }
            ));
        }
        out.join(" · ")
    }
}

pub fn si(value: f64, unit: &str) -> String {
    let a = value.abs();
    let (scale, prefix) = if !a.is_finite() || a == 0. {
        (1., "")
    } else if a >= 1e9 {
        (1e-9, "G")
    } else if a >= 1e6 {
        (1e-6, "M")
    } else if a >= 1e3 {
        (1e-3, "k")
    } else if a >= 1. {
        (1., "")
    } else if a >= 1e-3 {
        (1e3, "m")
    } else if a >= 1e-6 {
        (1e6, "µ")
    } else if a >= 1e-9 {
        (1e9, "n")
    } else {
        (1e12, "p")
    };
    format!("{:.3} {prefix}{unit}", value * scale)
}

pub fn duration(ns: u64) -> String {
    if ns >= 1_000_000 {
        format!("{:.3} ms", ns as f64 / 1e6)
    } else if ns >= 1_000 {
        format!("{:.3} µs", ns as f64 / 1e3)
    } else {
        format!("{ns} ns")
    }
}

pub fn out_of_domain(m: Model) -> Option<(&'static str, &'static str, Bound, f64)> {
    let positive = |v: f64| v.is_finite() && v > 0.;
    match m {
        Model::Resistor { ohms } if !positive(ohms) => {
            Some(("resistance", "Ω", Bound::Above(0.), ohms))
        }
        Model::Voltage { volts } if !volts.is_finite() => {
            Some(("voltage", "V", Bound::Finite, volts))
        }
        Model::Current { amps } if !amps.is_finite() => Some(("current", "A", Bound::Finite, amps)),
        Model::Capacitor { farads, .. } if !positive(farads) => {
            Some(("capacitance", "F", Bound::Above(0.), farads))
        }
        Model::Capacitor { initial_volts, .. } if !initial_volts.is_finite() => {
            Some(("initial voltage", "V", Bound::Finite, initial_volts))
        }
        Model::Inductor { henries, .. } if !positive(henries) => {
            Some(("inductance", "H", Bound::Above(0.), henries))
        }
        Model::Inductor { initial_amps, .. } if !initial_amps.is_finite() => {
            Some(("initial current", "A", Bound::Finite, initial_amps))
        }
        Model::Diode {
            saturation_amps, ..
        } if !positive(saturation_amps) => {
            Some(("saturation current", "A", Bound::Above(0.), saturation_amps))
        }
        Model::Diode { thermal_volts, .. } if !positive(thermal_volts) => {
            Some(("thermal voltage", "V", Bound::Above(0.), thermal_volts))
        }
        Model::Switch { on_ohms, .. } if !positive(on_ohms) => {
            Some(("on resistance", "Ω", Bound::Above(0.), on_ohms))
        }
        Model::Switch { off_ohms, .. } if !positive(off_ohms) => {
            Some(("off resistance", "Ω", Bound::Above(0.), off_ohms))
        }
        Model::Switch {
            on_ohms, off_ohms, ..
        } if off_ohms < on_ohms => Some(("off resistance", "Ω", Bound::AtLeast(on_ohms), off_ohms)),
        _ => None,
    }
}

struct Sets(Vec<usize>);

impl Sets {
    fn new(n: usize) -> Sets {
        Sets((0..n).collect())
    }

    fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.find(a), self.find(b));
        if a == b {
            return false;
        }
        self.0[a.max(b)] = a.min(b);
        true
    }
}

pub(crate) struct Component {
    pub parts: Vec<usize>,
    pub nets: Vec<Node>,
    pub references: Vec<Node>,
}

fn nets(parts: &[Part]) -> BTreeMap<Node, Vec<Terminal>> {
    let mut nets = BTreeMap::<Node, Vec<Terminal>>::new();
    for p in parts {
        for t in p.terminals() {
            nets.entry(t.net).or_default().push(t);
        }
    }
    nets
}

pub(crate) fn components(circuit: &Circuit) -> Vec<Component> {
    let nets = nets(&circuit.parts);
    let index: BTreeMap<Node, usize> = nets.keys().enumerate().map(|(i, &n)| (n, i)).collect();
    let mut sets = Sets::new(index.len());
    for p in &circuit.parts {
        sets.join(index[&p.a], index[&p.b]);
    }
    let mut number = BTreeMap::<usize, usize>::new();
    let mut out: Vec<Component> = Vec::new();
    for (&net, &i) in &index {
        let root = sets.find(i);
        let k = *number.entry(root).or_insert_with(|| {
            out.push(Component {
                parts: Vec::new(),
                nets: Vec::new(),
                references: Vec::new(),
            });
            out.len() - 1
        });
        out[k].nets.push(net);
        if circuit.references.contains(&net) {
            out[k].references.push(net);
        }
    }
    for (i, p) in circuit.parts.iter().enumerate() {
        let root = sets.find(index[&p.a]);
        out[number[&root]].parts.push(i);
    }
    out
}

fn route(edges: &[(usize, Node, Node)], from: Node, to: Node) -> Option<Vec<usize>> {
    if from == to {
        return Some(Vec::new());
    }
    let mut adjacent = BTreeMap::<Node, Vec<(usize, Node)>>::new();
    for &(i, a, b) in edges {
        adjacent.entry(a).or_default().push((i, b));
        adjacent.entry(b).or_default().push((i, a));
    }
    let mut back = BTreeMap::<Node, (usize, Node)>::new();
    let mut seen = BTreeSet::from([from]);
    let mut queue = VecDeque::from([from]);
    while let Some(n) = queue.pop_front() {
        if n == to {
            let mut path = Vec::new();
            let mut at = to;
            while at != from {
                let (i, previous) = back[&at];
                path.push(i);
                at = previous;
            }
            path.reverse();
            return Some(path);
        }
        for &(i, m) in adjacent.get(&n).into_iter().flatten() {
            if seen.insert(m) {
                back.insert(m, (i, n));
                queue.push_back(m);
            }
        }
    }
    None
}

fn imposes_voltage(p: &Part) -> bool {
    matches!(
        p.native_model(),
        Some(Model::Voltage { .. } | Model::Capacitor { .. })
    )
}

fn imposes_current(p: &Part) -> bool {
    matches!(
        p.native_model(),
        Some(Model::Current { .. } | Model::Inductor { .. })
    )
}

fn open_switch(p: &Part) -> bool {
    matches!(p.native_model(), Some(Model::Switch { closed: false, .. }))
}

fn conducts_dc(p: &Part) -> bool {
    !matches!(
        p.native_model(),
        Some(Model::Capacitor { .. } | Model::Current { .. } | Model::Switch { closed: false, .. })
    )
}

pub fn check(circuit: &Circuit) -> Vec<Finding> {
    let parts = &circuit.parts;
    let mut out = Vec::new();

    let mut seen = BTreeSet::new();
    for p in parts {
        if !seen.insert(p.id) {
            out.push(
                Finding::new(Kind::DuplicateId, vec![p.id], p.terminals().to_vec()).says(format!(
                    "{} reuses the id {} of another part; every part needs its own.",
                    p.name, p.id
                )),
            );
        }
    }

    for p in parts {
        match &p.model {
            PartModel::Other { kind } => out.push(
                Finding::new(Kind::UnsupportedModel, vec![p.id], p.terminals().to_vec()).says(
                    format!(
                        "{}: the native solver has no {kind} model, so its group is not solved; \
                         it is not replaced by an ideal element.",
                        p.name
                    ),
                ),
            ),
            PartModel::Native(m) => {
                if let Some(f) = domain_finding(p, *m, None) {
                    out.push(f);
                }
            }
        }
        for r in &p.ratings {
            if !(r.limit.is_finite() && r.limit > 0.) {
                let mut f = Finding::new(Kind::OutOfDomain, vec![p.id], p.terminals().to_vec())
                    .says(format!(
                        "{}: a {} rating needs a positive, finite limit.",
                        p.name,
                        r.rated.name()
                    ));
                f.limits.push(Limit {
                    part: p.id,
                    quantity: r.rated.name(),
                    unit: r.rated.unit(),
                    bound: Bound::Above(0.),
                    dwell_ns: Some(r.dwell_ns),
                    observed: Some(r.limit),
                });
                out.push(f);
            }
            if let Some(d) = &r.damage
                && let Some(f) = domain_finding(p, d.model, Some(d.name.as_str()))
            {
                out.push(f);
            }
        }
    }

    let nets = nets(parts);
    for (i, &r) in circuit.references.iter().enumerate() {
        if !nets.contains_key(&r) || circuit.references[..i].contains(&r) {
            let mut f = Finding::new(Kind::UnknownReference(r), Vec::new(), Vec::new()).says(
                format!("The reference net {r} is named twice or is no net of the circuit."),
            );
            f.nets.push(r);
            out.push(f);
        }
    }

    let index: BTreeMap<Node, usize> = nets.keys().enumerate().map(|(i, &n)| (n, i)).collect();
    let mut dc = Sets::new(index.len());
    for p in parts.iter().filter(|p| conducts_dc(p)) {
        dc.join(index[&p.a], index[&p.b]);
    }
    for c in components(circuit) {
        let ids: Vec<ElementId> = c.parts.iter().map(|&i| parts[i].id).collect();
        match c.references.len() {
            0 => {
                let terminals = nets.get(&c.nets[0]).cloned().unwrap_or_default();
                let mut f = Finding::new(Kind::MissingReference, ids, terminals).says(format!(
                    "The group of nets {} has no reference: no net of it is named as the one its \
                     voltages are measured against, so no return is defined.",
                    list(&c.nets)
                ));
                f.nets = c.nets.clone();
                out.push(f);
            }
            1 => {
                let r = dc.find(index[&c.references[0]]);
                for &net in &c.nets {
                    if dc.find(index[&net]) != r {
                        let terminals = nets.get(&net).cloned().unwrap_or_default();
                        let touching: Vec<ElementId> = terminals.iter().map(|t| t.part).collect();
                        out.push(
                            Finding::new(Kind::FloatingNet(net), touching, terminals).says(
                                format!(
                                    "Net {net} has no DC path to the reference net {}: only \
                                 capacitors, current sources or open switches lead to it.",
                                    c.references[0]
                                ),
                            ),
                        );
                    }
                }
            }
            _ => {
                let mut f = Finding::new(Kind::MultipleReferences, ids, Vec::new()).says(format!(
                    "The group of nets {} has more than one reference ({}); a group has one.",
                    list(&c.nets),
                    list(&c.references)
                ));
                f.nets = c.references.clone();
                out.push(f);
            }
        }
    }

    for (&net, terminals) in &nets {
        if let [t] = terminals.as_slice() {
            out.push(
                Finding::new(Kind::DanglingNet(net), vec![t.part], vec![*t]).says(format!(
                    "Net {net} is an open end: only {} touches it.",
                    circuit.terminal_text(*t)
                )),
            );
        }
    }

    for (i, p) in parts.iter().enumerate() {
        if !matches!(p.native_model(), Some(Model::Voltage { .. })) || p.a == p.b {
            continue;
        }
        let edges: Vec<(usize, Node, Node)> = parts
            .iter()
            .enumerate()
            .filter(|&(j, q)| j != i && !open_switch(q))
            .map(|(j, q)| (j, q.a, q.b))
            .collect();
        if route(&edges, p.a, p.b).is_none() {
            out.push(
                Finding::new(Kind::OpenLoop, vec![p.id], p.terminals().to_vec()).says(format!(
                    "{} has no return: nothing but open switches joins net {} to net {}, so no \
                     current flows from it.",
                    p.name, p.a, p.b
                )),
            );
        }
    }

    let mut sets = Sets::new(index.len());
    let mut accepted: Vec<(usize, Node, Node)> = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        if !imposes_voltage(p) {
            continue;
        }
        if p.a != p.b && sets.join(index[&p.a], index[&p.b]) {
            accepted.push((i, p.a, p.b));
            continue;
        }
        let mut chain = route(&accepted, p.a, p.b).unwrap_or_default();
        chain.push(i);
        let source = chain
            .iter()
            .any(|&j| matches!(parts[j].native_model(), Some(Model::Voltage { .. })));
        let names: Vec<String> = chain.iter().map(|&j| parts[j].name.clone()).collect();
        let ids: Vec<ElementId> = chain.iter().map(|&j| parts[j].id).collect();
        let terminals: Vec<Terminal> = chain.iter().flat_map(|&j| parts[j].terminals()).collect();
        let (kind, text) = if source {
            (
                Kind::ShortedSource,
                format!(
                    "{} closes a loop of ideal voltages ({}): the source is shorted, its current \
                     is not determined.",
                    p.name,
                    names.join(", ")
                ),
            )
        } else {
            (
                Kind::CapacitorLoop,
                format!(
                    "{} closes a loop of capacitors ({}): their initial voltages over-determine \
                     the loop.",
                    p.name,
                    names.join(", ")
                ),
            )
        };
        out.push(Finding::new(kind, ids, terminals).says(text));
    }

    let mut sets = Sets::new(index.len());
    for p in parts.iter().filter(|p| !imposes_current(p)) {
        sets.join(index[&p.a], index[&p.b]);
    }
    for p in parts.iter().filter(|p| imposes_current(p) && p.a != p.b) {
        if sets.find(index[&p.a]) != sets.find(index[&p.b]) {
            out.push(
                Finding::new(Kind::CurrentCutset, vec![p.id], p.terminals().to_vec()).says(
                    format!(
                        "{} is joined from net {} to net {} only through current sources or \
                         inductors: its current has no other path, so the node voltages are not \
                         determined.",
                        p.name, p.a, p.b
                    ),
                ),
            );
        }
    }
    out
}

fn domain_finding(p: &Part, m: Model, damage: Option<&str>) -> Option<Finding> {
    let (quantity, unit, bound, value) = out_of_domain(m)?;
    let whose = match damage {
        Some(name) => format!("{}'s damage state \"{name}\"", p.name),
        None => p.name.clone(),
    };
    let mut f = Finding::new(Kind::OutOfDomain, vec![p.id], p.terminals().to_vec()).says(format!(
        "{whose}: its {quantity} of {} is outside its model's domain.",
        si(value, unit)
    ));
    f.limits.push(Limit {
        part: p.id,
        quantity,
        unit,
        bound,
        dwell_ns: None,
        observed: Some(value),
    });
    Some(f)
}

fn list(nets: &[Node]) -> String {
    nets.iter()
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn failure(
    circuit: &Circuit,
    parts: &[ElementId],
    design: &[Finding],
    e: Error,
    at_ns: Option<u64>,
) -> Finding {
    let reason = Reason::of(e);
    let causes: Vec<&Finding> = design
        .iter()
        .filter(|f| f.class() == Class::Wiring && f.severity() == Severity::Error)
        .filter(|f| f.parts.iter().any(|id| parts.contains(id)))
        .collect();
    let (ids, terminals, why) = if causes.is_empty() {
        let terminals: Vec<Terminal> = parts
            .iter()
            .filter_map(|&id| circuit.part(id))
            .flat_map(Part::terminals)
            .collect();
        (
            parts.to_vec(),
            terminals,
            "No design check explains it.".to_string(),
        )
    } else {
        let mut ids: Vec<ElementId> = Vec::new();
        let mut terminals: Vec<Terminal> = Vec::new();
        for f in &causes {
            for &id in &f.parts {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            for &t in &f.terminals {
                if !terminals.contains(&t) {
                    terminals.push(t);
                }
            }
        }
        let titles: Vec<&str> = causes.iter().map(|f| f.kind.title()).collect();
        (
            ids,
            terminals,
            format!("The design checks point at: {}.", titles.join(", ")),
        )
    };
    let names: Vec<String> = parts.iter().map(|&id| circuit.name(id)).collect();
    let mut f = Finding::new(Kind::SolverFailure(reason), ids, terminals).says(format!(
        "The solver failed on the group of {}: {}. {why}",
        names.join(", "),
        reason.explain()
    ));
    f.at_ns = at_ns;
    f
}

pub fn diagnose(circuit: &Circuit) -> Vec<Finding> {
    let watch = crate::watch::Watch::new("diagnosis", circuit.clone(), Default::default());
    watch.design().to_vec()
}

fn rated_at(model: Model, rated: Rated, volts: f64) -> Option<f64> {
    let amps = match model {
        Model::Resistor { ohms } => Some(volts / ohms),
        Model::Switch {
            closed,
            on_ohms,
            off_ohms,
        } => Some(volts / if closed { on_ohms } else { off_ohms }),
        Model::Diode {
            saturation_amps,
            thermal_volts,
        } => Some(saturation_amps * (volts / thermal_volts).exp_m1()),
        _ => None,
    };
    match rated {
        Rated::Voltage => Some(volts),
        Rated::Current => amps,
        Rated::Power => amps.map(|a| volts * a),
    }
}

struct Episode {
    onset_ns: u64,
    cleared_ns: Option<u64>,
    fault_ns: Option<u64>,
    peak: f64,
}

fn episodes(
    model: Model,
    rating: &Rating,
    samples: &[&crate::capture::Sample],
    slot: usize,
) -> Vec<Episode> {
    let mut out: Vec<Episode> = Vec::new();
    let mut open: Option<Episode> = None;
    for s in samples {
        let Some(&volts) = s.values.get(slot) else {
            continue;
        };
        let Some(value) = rated_at(model, rating.rated, volts) else {
            continue;
        };
        let magnitude = value.abs();
        let above = magnitude > rating.limit;
        match (open.as_mut(), above) {
            (None, true) => {
                open = Some(Episode {
                    onset_ns: s.time_ns,
                    cleared_ns: None,
                    fault_ns: (rating.dwell_ns == 0).then_some(s.time_ns),
                    peak: magnitude,
                });
            }
            (Some(episode), true) => {
                episode.peak = episode.peak.max(magnitude);
                if episode.onset_ns.saturating_add(rating.dwell_ns) <= s.time_ns {
                    episode.fault_ns = Some(episode.onset_ns.saturating_add(rating.dwell_ns));
                }
            }
            (Some(episode), false) => {
                episode.cleared_ns = Some(s.time_ns);
            }
            (None, false) => {}
        }
        let done = open
            .as_ref()
            .is_some_and(|e| e.cleared_ns.is_some() || e.fault_ns.is_some());
        if done {
            let episode = open.take().expect("an open excursion");
            let latched = episode.fault_ns.is_some();
            out.push(episode);
            if latched {
                break;
            }
        }
    }
    out.extend(open);
    out
}

pub fn evaluate(
    capture: &Capture,
    circuit: &Circuit,
    channel_of: &dyn Fn(ElementId) -> Option<ProbeId>,
) -> Vec<Finding> {
    let samples = capture.samples();
    let mut out = Vec::new();
    for part in &circuit.parts {
        if part.ratings.is_empty() {
            continue;
        }
        let model = match &part.model {
            PartModel::Native(model) => *model,
            PartModel::Other { kind } => {
                out.push(
                    Finding::new(
                        Kind::UnsupportedModel,
                        vec![part.id],
                        part.terminals().to_vec(),
                    )
                    .says(format!(
                        "{}: the native solver has no {kind} model, so this record cannot say \
                         whether its ratings are met; an unsupported model is not a failing one.",
                        part.name
                    )),
                );
                continue;
            }
        };
        let channel = channel_of(part.id)
            .and_then(|id| capture.setup().channels.iter().position(|&c| c == id));
        for rating in &part.ratings {
            let limit = Limit {
                part: part.id,
                quantity: rating.rated.name(),
                unit: rating.rated.unit(),
                bound: Bound::AtMost(rating.limit),
                dwell_ns: Some(rating.dwell_ns),
                observed: None,
            };
            let readable = channel.filter(|_| rated_at(model, rating.rated, 1.).is_some());
            let Some(slot) = readable else {
                let mut f = Finding::new(
                    Kind::Unobserved {
                        rated: rating.rated,
                    },
                    vec![part.id],
                    part.terminals().to_vec(),
                )
                .says(format!(
                    "{}: this record says nothing about its {} rating of {}; no channel carries \
                     the voltage across it, or its model cannot give that quantity from one.",
                    part.name,
                    rating.rated.name(),
                    si(rating.limit, rating.rated.unit())
                ));
                f.limits.push(limit);
                f.damage = rating.damage.clone();
                out.push(f);
                continue;
            };
            for episode in episodes(model, rating, &samples, slot) {
                out.extend(reported(part, rating, &episode, limit));
            }
        }
    }
    out
}

fn reported(part: &Part, rating: &Rating, episode: &Episode, limit: Limit) -> Vec<Finding> {
    let seen = Limit {
        observed: Some(episode.peak),
        ..limit
    };
    let mut told = format!(
        "{}: {} {} is above its rating of {} from {}.",
        part.name,
        rating.rated.name(),
        si(episode.peak, rating.rated.unit()),
        si(rating.limit, rating.rated.unit()),
        duration(episode.onset_ns)
    );
    match (episode.cleared_ns, episode.fault_ns) {
        (Some(t), _) => told.push_str(&format!(
            " Back within it at {} after {}, shorter than its dwell of {}: no fault.",
            duration(t),
            duration(t.saturating_sub(episode.onset_ns)),
            duration(rating.dwell_ns)
        )),
        (None, Some(t)) => told.push_str(&format!(
            " It stayed above for its dwell of {}: the rating is exceeded from {}.",
            duration(rating.dwell_ns),
            duration(t)
        )),
        (None, None) => told.push_str(&format!(
            " The record ends before its dwell of {} is out: no fault is established here.",
            duration(rating.dwell_ns)
        )),
    }
    let mut breach = Finding::new(
        Kind::RatingExceeded {
            rated: rating.rated,
            onset_ns: episode.onset_ns,
            cleared_ns: episode.cleared_ns,
            fault_ns: episode.fault_ns,
        },
        vec![part.id],
        part.terminals().to_vec(),
    );
    breach.at_ns = Some(episode.onset_ns);
    breach.limits.push(seen);
    breach.damage = rating.damage.clone();
    breach.text = told;
    let mut out = vec![breach];
    if let (Some(t), Some(d)) = (episode.fault_ns, rating.damage.clone()) {
        let mut damage = Finding::new(Kind::Damaged, vec![part.id], part.terminals().to_vec());
        damage.at_ns = Some(t);
        damage.text = format!(
            "{} would be in its damage state \"{}\" from {}{}. This is a prediction read off a \
             record: nothing here changed the circuit's conduction.",
            part.name,
            d.name,
            duration(t),
            if d.imposed {
                ", by an imposed failure rule, not by modeled damage physics"
            } else {
                ""
            }
        );
        damage.limits.push(seen);
        damage.damage = Some(d);
        out.push(damage);
    }
    out
}
