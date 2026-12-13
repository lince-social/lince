//! Synchronous two-layer checks. The R-tree only identifies candidate pairs.
//! Land contact and clearance use round-ended segments in board nanometres.
use crate::{
    Design, Document, Id, MAX_COORD, Pin, Point, Result, Role, Shape, Side,
    geometry::{Indexed, Land, Sets},
    pad_at,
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
    Open,
    Clearance,
    Width,
    Drill,
    AnnularRing,
    Edge,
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
            waiver: None,
        });
        Ok(())
    }
}
pub fn check(doc: &Document, limits: Limits, waivers: &[Waiver]) -> Result<Report> {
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
    let lands = electrical(design, &mut report)?;
    physical(design, &lands, &mut report)?;
    report
        .findings
        .sort_by(|a, b| (a.rule, &a.objects).cmp(&(b.rule, &b.objects)));
    let mut active = BTreeMap::new();
    for w in waivers {
        if w.document == doc.id
            && w.revision == doc.revision()
            && w.limits == limits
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
    Ok(report)
}
fn electrical(design: &Design, report: &mut Report) -> Result<Vec<Land>> {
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
            let at = pad_at(inst, t).ok_or("invalid pad position")?;
            lands.push(Land {
                id: object,
                net,
                side: t.side.clone(),
                start: at,
                end: at,
                diameter: t.diameter,
                drill: t.drill,
            });
        }
    }
    for (&id, c) in &design.board.copper {
        let (side, end, diameter, drill) = match &c.shape {
            Shape::Track { end, width, side } => (side.clone(), *end, *width, 0),
            Shape::Via { diameter, drill } => (Side::Both, c.at, *diameter, *drill),
        };
        lands.push(Land {
            id: Object::Copper(id),
            net: Some(c.net),
            side,
            start: c.at,
            end,
            diameter,
            drill,
        });
    }
    Ok(lands)
}
fn physical(design: &Design, lands: &[Land], report: &mut Report) -> Result<()> {
    let limits = report.limits;
    let tree = RTree::bulk_load(
        lands
            .iter()
            .enumerate()
            .map(|(i, l)| Indexed(i, l.bounds(0)))
            .collect(),
    );
    let mut sets = Sets::new(lands.len());
    let mut candidates = 0;
    for (i, l) in lands.iter().enumerate() {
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
                matches!(l.id, Object::Copper(_)) && l.drill == 0,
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
        for p in tree.locate_in_envelope_intersecting(&l.bounds(limits.clearance)) {
            if p.0 <= i {
                continue;
            }
            candidates += 1;
            if candidates > 4_000_000 {
                return Err("copper pair budget exhausted; check incomplete".into());
            }
            let r = &lands[p.0];
            if l.side != Side::Both && r.side != Side::Both && l.side != r.side {
                continue;
            }
            let (distance, location) = l.spacing(r);
            if l.net.is_some() && l.net == r.net {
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
    for (i, l) in lands.iter().enumerate() {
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
