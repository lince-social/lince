//! Read-only comparison of a revisioned physical prototype with the source design.
//!
//! Three independent graphs are compared **by persistent pin identity**, never by net name: the
//! intended one from the sheet, the realized one from the occupied holes and conductive paths,
//! and, in Custom, a third extracted from copper ([`partitions`]). A selected discrepancy traces
//! back to both of its sockets ([`Comparison::trace`]).
use crate::routing::{Layers, islands};
use crate::rules::Object;
use crate::{Document, Id, Pin, Point, Result, prototype::Prototype};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub pin: Pin,
    pub expected: Option<Id>,
    pub contact: Option<String>,
    pub realized: Option<Id>,
    pub pad: String,
    pub board: Point,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Open,
    Short,
    UnassignedContact,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub kind: Fault,
    pub locations: Vec<Location>,
}
pub struct Comparison {
    pub source_revision: u64,
    pub prototype_revision: u64,
    pub findings: Vec<Finding>,
    pub pins: BTreeMap<Pin, Location>,
}
impl Comparison {
    pub fn inspect(d: &Document, p: &Prototype, can_read: bool) -> Result<Self> {
        if !can_read {
            return Err("Schematic and contact graph permission required".into());
        }
        let t = p.topology(d)?;
        let mut pins = BTreeMap::new();
        let mut intended: BTreeMap<Id, Vec<Pin>> = BTreeMap::new();
        let mut realized: BTreeMap<Id, Vec<Pin>> = BTreeMap::new();
        for (&instance, i) in &d.design().instances {
            for &terminal in d.design().parts[&i.part].terminals.keys() {
                let pin = Pin { instance, terminal };
                let source = d.design().select(pin).ok_or("unknown schematic pin")?;
                let hole = t.pin_hole.get(&pin);
                let actual = hole.map(|h| t.hole_net[h]);
                if let Some(n) = source.net {
                    intended.entry(n).or_default().push(pin);
                }
                if let Some(n) = actual {
                    realized.entry(n).or_default().push(pin);
                }
                pins.insert(
                    pin,
                    Location {
                        pin,
                        expected: source.net,
                        contact: hole.cloned(),
                        realized: actual,
                        pad: source.footprint_pad.into(),
                        board: source.board_at,
                    },
                );
            }
        }
        let mut findings = Vec::new();
        let mut report = |kind, list: &[Pin]| {
            findings.push(Finding {
                kind,
                locations: list.iter().map(|p| pins[p].clone()).collect(),
            })
        };
        for intended in intended.values() {
            let fragments: BTreeSet<_> = intended.iter().filter_map(|p| pins[p].realized).collect();
            if fragments.len() > 1 || intended.iter().any(|p| pins[p].contact.is_none()) {
                report(Fault::Open, intended);
            }
        }
        for joined in realized.values() {
            let names: BTreeSet<_> = joined.iter().filter_map(|p| pins[p].expected).collect();
            if names.len() > 1 {
                report(Fault::Short, joined);
            }
            if joined.len() > 1 && joined.iter().any(|p| pins[p].expected.is_none()) {
                report(Fault::UnassignedContact, joined);
            }
        }
        Ok(Self {
            source_revision: d.revision(),
            prototype_revision: p.revision(),
            findings,
            pins,
        })
    }
    /// The sockets a finding reaches: one [`Location`] per pin it names, taken from this
    /// comparison, so a short or an open traces to **both** ends.
    pub fn trace(&self, finding: &Finding) -> Vec<Location> {
        finding
            .locations
            .iter()
            .filter_map(|l| self.pins.get(&l.pin).cloned())
            .collect()
    }
    pub fn probe(&self, pin: Pin, d: &Document, p: &Prototype) -> Result<&Location> {
        if d.revision() != self.source_revision || p.revision() != self.prototype_revision {
            return Err("Wiring comparison is stale".into());
        }
        self.pins.get(&pin).ok_or_else(|| "unknown terminal".into())
    }
}

/// The three partitions of the same terminals: as drawn, as wired and, where copper exists,
/// as routed. Membership is by [`Pin`], so a rename changes nothing here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Partitions {
    pub intended: Vec<BTreeSet<Pin>>,
    pub realized: Vec<BTreeSet<Pin>>,
    pub routed: Option<Vec<BTreeSet<Pin>>>,
}

fn ordered(groups: impl IntoIterator<Item = BTreeSet<Pin>>) -> Vec<BTreeSet<Pin>> {
    let mut out: Vec<BTreeSet<Pin>> = groups.into_iter().filter(|g| !g.is_empty()).collect();
    out.sort();
    out
}

/// The intended, realized and extracted partitions of `d` and `p`. Jumper ends are not
/// component terminals and never appear; a hole with no lead in it contributes nothing.
pub fn partitions(d: &Document, p: &Prototype) -> Result<Partitions> {
    let t = p.topology(d)?;
    let design = d.design();
    let mut intended: BTreeMap<Id, BTreeSet<Pin>> = BTreeMap::new();
    for (&net, n) in &design.nets {
        for &pin in &n.pins {
            intended.entry(net).or_default().insert(pin);
        }
    }
    let mut realized: BTreeMap<Id, BTreeSet<Pin>> = BTreeMap::new();
    for (&pin, hole) in &t.pin_hole {
        realized
            .entry(t.hole_net[hole])
            .or_default()
            .insert(pin);
    }
    let routed = if design.board.copper.is_empty() {
        None
    } else {
        let mut groups = Vec::new();
        for island in islands(design, &Layers::two_sided()) {
            let pins: BTreeSet<Pin> = island
                .objects
                .iter()
                .filter_map(|o| match o {
                    Object::Pin(pin) => Some(*pin),
                    Object::Copper(_) => None,
                })
                .collect();
            groups.push(pins);
        }
        Some(ordered(groups))
    };
    Ok(Partitions {
        intended: ordered(intended.into_values()),
        realized: ordered(realized.into_values()),
        routed,
    })
}
