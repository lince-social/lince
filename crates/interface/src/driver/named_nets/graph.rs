use std::collections::{BTreeMap, BTreeSet};

use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ecad::prototype::Prototype;
use lince_ecad::wiring;
use lince_ecad::{Design, Document, Id, Pin, Point};

use crate::driver::experiment::Which;

pub type Group = BTreeSet<Pin>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Partition {
    pub source: &'static str,
    pub groups: Vec<Group>,
    pub names: BTreeMap<usize, String>,
    pub loose: Vec<Pin>,
}

impl Partition {
    pub fn group_of(&self, pin: Pin) -> Option<usize> {
        self.groups.iter().position(|g| g.contains(&pin))
    }

    #[cfg(test)]
    pub fn name_of(&self, pin: Pin) -> Option<&str> {
        self.names.get(&self.group_of(pin)?).map(String::as_str)
    }

    pub fn at(&self, pin: Pin) -> Option<Named<'_>> {
        let index = self.group_of(pin)?;
        Some(Named {
            index,
            name: self.names.get(&index).map(String::as_str),
            pins: &self.groups[index],
        })
    }

    #[cfg(test)]
    pub fn terminals(&self) -> usize {
        self.groups.iter().map(BTreeSet::len).sum()
    }

    pub fn text(&self, design: &Design) -> String {
        let mut out: Vec<String> = self
            .groups
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let pins: Vec<String> = g.iter().map(|&p| pin_text(design, p)).collect();
                match self.names.get(&i) {
                    Some(name) => format!("{name} {{{}}}", pins.join(", ")),
                    None => format!("{{{}}}", pins.join(", ")),
                }
            })
            .collect();
        for &p in &self.loose {
            out.push(format!("{} on nothing", pin_text(design, p)));
        }
        out.join(" · ")
    }

    fn from_named(
        source: &'static str,
        mut groups: Vec<(Group, Option<String>)>,
        loose: Vec<Pin>,
    ) -> Self {
        groups.retain(|(g, _)| !g.is_empty());
        groups.sort_by(|a, b| a.0.first().cmp(&b.0.first()));
        let names = groups
            .iter()
            .enumerate()
            .filter_map(|(i, (_, n))| n.clone().map(|n| (i, n)))
            .collect();
        let mut loose = loose;
        loose.sort_unstable();
        loose.dedup();
        Self {
            source,
            groups: groups.into_iter().map(|(g, _)| g).collect(),
            names,
            loose,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Named<'a> {
    pub index: usize,
    pub name: Option<&'a str>,
    pub pins: &'a Group,
}

pub fn pin_text(design: &Design, pin: Pin) -> String {
    match design
        .instances
        .get(&pin.instance)
        .and_then(|i| Some((i, design.parts.get(&i.part)?.terminals.get(&pin.terminal)?)))
    {
        Some((instance, terminal)) => format!("{}.{}", instance.label, terminal.pin),
        None => format!("instance {} terminal {}", pin.instance, pin.terminal),
    }
}

pub fn terminals(design: &Design) -> Vec<Pin> {
    let mut out = Vec::new();
    for (&instance, i) in &design.instances {
        let Some(part) = design.parts.get(&i.part) else {
            continue;
        };
        for &terminal in part.terminals.keys() {
            out.push(Pin { instance, terminal });
        }
    }
    out
}

pub fn sheet_partition(document: &Document) -> Partition {
    let design = document.design();
    let groups: Vec<(Group, Option<String>)> = design
        .nets
        .values()
        .map(|n| (n.pins.clone(), Some(n.name.clone())))
        .collect();
    let on_a_net: BTreeSet<Pin> = design
        .nets
        .values()
        .flat_map(|n| n.pins.iter().copied())
        .collect();
    let loose = terminals(design)
        .into_iter()
        .filter(|p| !on_a_net.contains(p))
        .collect();
    Partition::from_named("As drawn", groups, loose)
}

pub fn strip_partition(document: &Document, prototype: &Prototype) -> Result<Partition, String> {
    let groups = wiring::partitions(document, prototype)?.realized;
    let topology = prototype.topology(document)?;
    let conductor = |g: &Group| {
        let hole = topology.pin_hole.get(g.first()?)?;
        Some(
            topology
                .nets
                .get(topology.hole_net.get(hole)?)?
                .name
                .clone(),
        )
    };
    let named = groups.into_iter().map(|g| {
        let name = conductor(&g);
        (g, name)
    });
    let placed: BTreeSet<Pin> = topology.pin_hole.keys().copied().collect();
    let loose = terminals(document.design())
        .into_iter()
        .filter(|p| !placed.contains(p))
        .collect();
    Ok(Partition::from_named("As wired", named.collect(), loose))
}

pub fn routed_partition(document: &Document, prototype: &Prototype) -> Result<Partition, String> {
    let groups = wiring::partitions(document, prototype)?
        .routed
        .ok_or("no copper is authored on this design, so there is nothing to extract As routed")?;
    let named = groups
        .into_iter()
        .enumerate()
        .map(|(i, g)| (g, Some(format!("copper island {}", i + 1))))
        .collect();
    let on_copper: BTreeSet<Pin> = document
        .design()
        .board
        .copper
        .values()
        .flat_map(|c| document.design().nets.get(&c.net))
        .flat_map(|n| n.pins.iter().copied())
        .collect();
    let loose = terminals(document.design())
        .into_iter()
        .filter(|p| !on_copper.contains(p))
        .collect();
    Ok(Partition::from_named("As routed", named, loose))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crossing {
    pub wires: [Id; 2],
    pub at: Point,
    pub joined: bool,
}

fn intersection(a: [Point; 2], b: [Point; 2]) -> Option<Point> {
    let f = |p: Point| [p[0] as f64, p[1] as f64];
    let ([p, q], [r, s]) = ([f(a[0]), f(a[1])], [f(b[0]), f(b[1])]);
    let d = (q[0] - p[0]) * (s[1] - r[1]) - (q[1] - p[1]) * (s[0] - r[0]);
    if d == 0.0 {
        return None;
    }
    let t = ((r[0] - p[0]) * (s[1] - r[1]) - (r[1] - p[1]) * (s[0] - r[0])) / d;
    let u = ((r[0] - p[0]) * (q[1] - p[1]) - (r[1] - p[1]) * (q[0] - p[0])) / d;
    ((0.0..1.0).contains(&t) && t > 0.0 && (0.0..1.0).contains(&u) && u > 0.0).then(|| {
        [
            (p[0] + t * (q[0] - p[0])).round() as i64,
            (p[1] + t * (q[1] - p[1])).round() as i64,
        ]
    })
}

pub fn wire_crossings(design: &Design) -> Vec<Crossing> {
    let wires: Vec<_> = design.wires.iter().collect();
    let mut out = Vec::new();
    for (i, &(&ia, a)) in wires.iter().enumerate() {
        for &(&ib, b) in &wires[i + 1..] {
            for sa in a.path.windows(2) {
                for sb in b.path.windows(2) {
                    let Some(at) = intersection([sa[0], sa[1]], [sb[0], sb[1]]) else {
                        continue;
                    };
                    let shared = design
                        .nets
                        .get(&a.net)
                        .zip(design.nets.get(&b.net))
                        .is_some_and(|(x, y)| x.pins.intersection(&y.pins).next().is_some());
                    out.push(Crossing {
                        wires: [ia, ib],
                        at,
                        joined: a.net == b.net || shared,
                    });
                }
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Divergence {
    pub pin: Pin,
    pub intended: Option<usize>,
    pub realized: Option<usize>,
    pub joined: Group,
    pub missing: Group,
}

pub fn compare(intended: &Partition, realized: &Partition) -> Vec<Divergence> {
    let mut pins: Vec<Pin> = intended
        .groups
        .iter()
        .flatten()
        .chain(realized.groups.iter().flatten())
        .chain(intended.loose.iter())
        .chain(realized.loose.iter())
        .copied()
        .collect();
    pins.sort_unstable();
    pins.dedup();
    let empty = Group::new();
    let mut out = Vec::new();
    for pin in pins {
        let a = intended.at(pin);
        let b = realized.at(pin);
        let left = a.map_or(&empty, |n| n.pins);
        let right = b.map_or(&empty, |n| n.pins);
        if left == right {
            continue;
        }
        out.push(Divergence {
            pin,
            intended: a.map(|n| n.index),
            realized: b.map(|n| n.index),
            joined: right.difference(left).copied().collect(),
            missing: left.difference(right).copied().collect(),
        });
    }
    out
}

#[cfg(test)]
pub fn discrepancy_endpoints(finding: &wiring::Finding) -> Vec<Pin> {
    let mut pins: Vec<Pin> = finding.locations.iter().map(|l| l.pin).collect();
    pins.sort_unstable();
    pins.dedup();
    pins
}

pub fn traced_endpoints(comparison: &wiring::Comparison, finding: &wiring::Finding) -> Vec<Pin> {
    let mut pins: Vec<Pin> = comparison
        .trace(finding)
        .into_iter()
        .map(|l| l.pin)
        .collect();
    pins.sort_unstable();
    pins.dedup();
    pins
}

pub fn discrepancy_contacts(
    comparison: &wiring::Comparison,
    finding: &wiring::Finding,
) -> Vec<(Pin, Option<String>)> {
    let mut out: Vec<(Pin, Option<String>)> = comparison
        .trace(finding)
        .into_iter()
        .map(|l| (l.pin, l.contact))
        .collect();
    out.sort_by_key(|(p, _)| *p);
    out.dedup_by_key(|(p, _)| *p);
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub pin: Pin,
    pub intended: Option<(usize, Option<String>, Group)>,
    pub realized: Option<(usize, Option<String>, Group)>,
}

impl Reading {
    pub fn agree(&self) -> bool {
        let pins =
            |x: &Option<(usize, Option<String>, Group)>| x.as_ref().map(|(_, _, g)| g.clone());
        pins(&self.intended) == pins(&self.realized)
    }

    pub fn lines(&self, design: &Design) -> [String; 2] {
        let show = |which: &str, x: &Option<(usize, Option<String>, Group)>| match x {
            Some((_, name, pins)) => {
                let pins: Vec<String> = pins.iter().map(|&p| pin_text(design, p)).collect();
                format!(
                    "{which} {} · {}",
                    name.as_deref().unwrap_or("unnamed"),
                    pins.join(", ")
                )
            }
            None => format!("{which} none"),
        };
        [
            show("Intended net", &self.intended),
            show("Actual strip", &self.realized),
        ]
    }
}

pub fn read(intended: &Partition, realized: &Partition, pin: Pin) -> Reading {
    let take = |p: &Partition| {
        p.at(pin)
            .map(|n| (n.index, n.name.map(str::to_string), n.pins.clone()))
    };
    Reading {
        pin,
        intended: take(intended),
        realized: take(realized),
    }
}

#[derive(Debug)]
pub struct Bound {
    pub document: Document,
    pub prototype: Result<Prototype, String>,
}

impl Bound {
    pub fn new(document: Document, prototype: Prototype) -> Bound {
        Bound {
            document,
            prototype: Ok(prototype),
        }
    }

    pub fn sheet_only(document: Document, why: String) -> Bound {
        Bound {
            document,
            prototype: Err(why),
        }
    }

    fn assembly(&self) -> Result<&Prototype, String> {
        self.prototype.as_ref().map_err(Clone::clone)
    }

    #[cfg(test)]
    pub fn partitions(&self) -> Result<wiring::Partitions, String> {
        wiring::partitions(&self.document, self.assembly()?)
    }

    pub fn intended(&self) -> Partition {
        sheet_partition(&self.document)
    }

    pub fn realized(&self) -> Result<Partition, String> {
        strip_partition(&self.document, self.assembly()?)
    }

    pub fn routed(&self) -> Result<Partition, String> {
        routed_partition(&self.document, self.assembly()?)
    }

    pub fn partition(&self, which: Which) -> Result<Partition, String> {
        match which {
            Which::AsDrawn => Ok(self.intended()),
            Which::AsWired => self.realized(),
            Which::AsRouted => self.routed(),
        }
    }

    pub fn comparison(&self) -> Result<wiring::Comparison, String> {
        wiring::Comparison::inspect(&self.document, self.assembly()?, true)
    }

    pub fn at_contact(&self, hole: &str) -> Result<Pin, String> {
        let topology = self.assembly()?.topology(&self.document)?;
        topology
            .pin_hole
            .iter()
            .find_map(|(&pin, h)| (h == hole).then_some(pin))
            .ok_or_else(|| format!("no lead is seated at {hole}"))
    }

    pub fn read(&self, which: Which, pin: Pin) -> Result<Reading, String> {
        Ok(read(&self.intended(), &self.partition(which)?, pin))
    }
}

pub fn object_ref(project: &ProjectId, design: &Design, pin: Pin) -> ObjectRef {
    let (occurrence, port) = match design
        .instances
        .get(&pin.instance)
        .and_then(|i| Some((i, design.parts.get(&i.part)?.terminals.get(&pin.terminal)?)))
    {
        Some((instance, terminal)) => (instance.label.clone(), terminal.pin.clone()),
        None => (
            format!("instance-{}", pin.instance),
            format!("terminal-{}", pin.terminal),
        ),
    };
    ObjectRef {
        project: project.clone(),
        occurrence: Vec::new(),
        discipline: Discipline::Electronics,
        key: ObjectKey::Port { occurrence, port },
    }
}

pub fn contact_ref(project: &ProjectId, hole: &str) -> ObjectRef {
    ObjectRef {
        project: project.clone(),
        occurrence: Vec::new(),
        discipline: Discipline::Bench,
        key: ObjectKey::Contact {
            hole: hole.to_string(),
        },
    }
}
