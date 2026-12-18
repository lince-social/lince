//! The supply and return of one load on the bench, found from the layout and the contact table
//! alone (Ailuros 12, **Trace supply and return**).
//!
//! **The bench decides the path.** The supply leaves the supply's positive lead, crosses each
//! strip it is in and each jumper whose two ends join two strips, and arrives at the load's supply
//! pin; the return leaves the load's return pin and comes back to the supply's return lead the
//! same way ([`route`]). The sheet is never read: a path the board does not have is not traced.
//! A strip is a conductor and adds nothing; each **contact** the current passes through is one
//! segment, with the resistance [`PowerRecord`] states for its hole, and so is each **jumper's**
//! own wire and each **cable** carrying a supply lead, with the resistance stated for it.
//!
//! **The measured path is compiled by the routing crate** ([`compile`]): every contact, jumper
//! and cable, in the order the current meets them, goes to
//! [`lince_ecad::routing::compile_paths`] with its location on the bench, its own revision and
//! its resistance, and comes back as one [`Element`] per modelled segment, each supplying one
//! resistance to the solver. A board's routed copper is compiled the same way, after its cables
//! ([`super::board`]).
//!
//! **One route or none.** A supply that reaches the load by two routes divides its current
//! between them; that is a branched network, and it is refused by name rather than solved as one
//! of its routes. A side that does not reach is **open**: the round trip does not close, and
//! [`super::trace`] answers [`super::Round::Incomplete`], so the prior prediction is kept and no
//! fresh verdict is given.
//!
//! **Simultaneous consumers** are every stated load at the traced load's own two nodes: they draw
//! through the same round trip at once. A load elsewhere on the supply is named, and left out
//! until 12's path calculations place it along the path.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use lince_ecad::routing::{self, Measured, PathSegment, SEGMENT_UNITS, Stackup};

use super::record::{Load, Pin, PowerRecord, Stated};
use super::{Consumer, Estimate, PathGraph, Segment, Trip};
use crate::bench::{Contacts, LayoutDoc};
use crate::objects::{Discipline, ObjectKey, ObjectRef};
use crate::{Error, ProjectId, RevisionId};

/// One thing the current passes through on the bench.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hop {
    /// A contact, by its hole; `what` is `J1.1 lead`, `W1 end 2`.
    Contact { hole: String, what: String },
    /// A jumper's own wire or a cable carrying a supply lead, by its part.
    Conductor { part: String, what: String },
}

impl Hop {
    /// What sits there, in a builder's words.
    pub fn what(&self) -> &str {
        match self {
            Hop::Contact { what, .. } | Hop::Conductor { what, .. } => what,
        }
    }
}

/// The supply and return of one load, as the bench gives them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    /// The load's part.
    pub load: String,
    /// From the supply's positive lead to the load's supply pin, or why it is open.
    pub supply: Result<Vec<Hop>, String>,
    /// From the load's return pin back to the supply's return lead, or why it is open.
    pub returns: Result<Vec<Hop>, String>,
    /// Every stated load at the traced load's two nodes, the traced one included, by part.
    pub simultaneous: Vec<String>,
    /// Stated loads on the same supply at other nodes, left out of this round trip.
    pub elsewhere: Vec<String>,
}

impl Route {
    /// Every hole of the route, with the side it is on: `true` for the supply.
    pub fn holes(&self) -> Vec<(String, bool, String)> {
        let side = |hops: &Result<Vec<Hop>, String>, supply: bool| {
            hops.iter()
                .flatten()
                .filter_map(move |h| match h {
                    Hop::Contact { hole, what } => Some((hole.clone(), supply, what.clone())),
                    Hop::Conductor { .. } => None,
                })
                .collect::<Vec<_>>()
        };
        let mut all = side(&self.supply, true);
        all.extend(side(&self.returns, false));
        all
    }
}

/// The jumper or cable `part`, as a path names it.
pub fn conductor(project: &ProjectId, part: &str) -> Result<ObjectRef, Error> {
    ObjectRef::new(
        project.clone(),
        Vec::new(),
        Discipline::Bench,
        ObjectKey::Conductor {
            part: part.to_owned(),
        },
    )
}

/// The contact in `hole`, as a path names it.
pub fn contact(project: &ProjectId, hole: &str) -> Result<ObjectRef, Error> {
    ObjectRef::new(
        project.clone(),
        Vec::new(),
        Discipline::Bench,
        ObjectKey::Contact {
            hole: hole.to_owned(),
        },
    )
}

/// The bench as conductors: each hole's strip, and each jumper as its two ends.
struct Board<'a> {
    strip: BTreeMap<&'a str, &'a str>,
    /// Every jumper leaving a strip.
    joins: BTreeMap<&'a str, Vec<Join>>,
    contacts: &'a Contacts,
}

/// A jumper as it leaves one strip: its part, the end (hole, pin) on this strip, the end on the
/// far strip, and the far strip.
#[derive(Clone)]
struct Join {
    jumper: String,
    near: (String, String),
    far: (String, String),
    to: String,
}

impl<'a> Board<'a> {
    fn new(layout: &'a LayoutDoc, contacts: &'a Contacts) -> Board<'a> {
        let strip: BTreeMap<&str, &str> = layout
            .holes
            .iter()
            .map(|(name, hole)| (name.as_str(), hole.group.as_str()))
            .collect();
        let mut joins: BTreeMap<&str, Vec<Join>> = BTreeMap::new();
        for part in layout.jumper_parts() {
            // A jumper with one end or three carries nothing the bench can state.
            let mut ends: Vec<_> = contacts.rows().iter().filter(|r| r.part == part).collect();
            ends.sort_by(|a, b| a.pin.cmp(&b.pin));
            let [a, b] = ends.as_slice() else { continue };
            let (a, b) = (*a, *b);
            let (Some(&sa), Some(&sb)) =
                (strip.get(a.socket.as_str()), strip.get(b.socket.as_str()))
            else {
                continue;
            };
            let end = |r: &crate::bench::Contact| (r.socket.clone(), r.pin.clone());
            joins.entry(sa).or_default().push(Join {
                jumper: part.to_owned(),
                near: end(a),
                far: end(b),
                to: sb.to_owned(),
            });
            joins.entry(sb).or_default().push(Join {
                jumper: part.to_owned(),
                near: end(b),
                far: end(a),
                to: sa.to_owned(),
            });
        }
        Board {
            strip,
            joins,
            contacts,
        }
    }

    /// The hole `pin`'s lead is in, and its strip.
    fn lead(&self, pin: &Pin) -> Result<(String, String), String> {
        let hole = self.contacts.socket_of(&pin.part, &pin.pin).ok_or_else(|| {
            format!(
                "{} is in no socket of the contact table, so the bench does not connect it",
                pin.label()
            )
        })?;
        let strip = self.strip.get(hole).ok_or_else(|| {
            format!(
                "{} is in hole {hole}, which the layout does not have",
                pin.label()
            )
        })?;
        Ok((hole.to_owned(), (*strip).to_owned()))
    }

    /// The jumpers from strip `from` to strip `to`, fewest first, skipping jumper `without`;
    /// `None` when `to` cannot be reached.
    fn path(&self, from: &str, to: &str, without: Option<&str>) -> Option<Vec<Join>> {
        // Each strip reached, with the strip it was reached from and the jumper crossed.
        let mut came: BTreeMap<String, Option<(String, Join)>> = BTreeMap::new();
        came.insert(from.to_owned(), None);
        let mut queue = VecDeque::from([from.to_owned()]);
        while let Some(at) = queue.pop_front() {
            if at == to {
                let mut out = Vec::new();
                let mut here = at;
                while let Some(Some((back, join))) = came.get(&here) {
                    out.push(join.clone());
                    here = back.clone();
                }
                out.reverse();
                return Some(out);
            }
            for join in self.joins.get(at.as_str()).into_iter().flatten() {
                if Some(join.jumper.as_str()) == without || came.contains_key(&join.to) {
                    continue;
                }
                came.insert(join.to.clone(), Some((at.clone(), join.clone())));
                queue.push_back(join.to.clone());
            }
        }
        None
    }

    /// The one route from `start` (a lead) to `end` (a lead): the contacts in order, or why it
    /// is open. Refused when a second route would share the current.
    fn hops(
        &self,
        start: (&Pin, &str),
        end: (&Pin, &str),
    ) -> Result<Result<Vec<Hop>, String>, Error> {
        let ((from_hole, from), (to_hole, to)) = match (self.lead(start.0), self.lead(end.0)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(why), _) | (_, Err(why)) => return Ok(Err(why)),
        };
        let Some(joins) = self.path(&from, &to, None) else {
            return Ok(Err(format!(
                "nothing on the bench joins {} to {}",
                start.0.label(),
                end.0.label()
            )));
        };
        // Without any one of its jumpers, the far strip must be out of reach: otherwise the
        // current divides between two routes.
        for join in &joins {
            if self.path(&from, &to, Some(&join.jumper)).is_some() {
                return Err(Error::Refused(format!(
                    "{} reaches {} by more than one route (around jumper {}); a branched path \
                     divides its current and is split into elements by 12's path calculations, \
                     not traced as one route",
                    start.0.label(),
                    end.0.label(),
                    join.jumper
                )));
            }
        }
        let mut hops = vec![Hop::Contact {
            hole: from_hole,
            what: format!("{} {}", start.0.label(), start.1),
        }];
        for join in joins {
            hops.push(Hop::Contact {
                hole: join.near.0,
                what: format!("{} end {}", join.jumper, join.near.1),
            });
            hops.push(Hop::Conductor {
                part: join.jumper.clone(),
                what: format!("{} wire", join.jumper),
            });
            hops.push(Hop::Contact {
                hole: join.far.0,
                what: format!("{} end {}", join.jumper, join.far.1),
            });
        }
        hops.push(Hop::Contact {
            hole: to_hole,
            what: format!("{} {}", end.0.label(), end.1),
        });
        Ok(Ok(hops))
    }

    /// The strips one load's two pins are in.
    fn nodes(&self, load: &Load) -> Option<(String, String)> {
        let (_, high) = self.lead(&load.supply).ok()?;
        let (_, low) = self.lead(&load.ret).ok()?;
        Some((high, low))
    }
}

/// The supply and return of the load `part`, as the bench joins it to the stated supply.
pub fn route(
    layout: &LayoutDoc,
    contacts: &Contacts,
    record: &PowerRecord,
    part: &str,
) -> Result<Route, Error> {
    let supply = record.supply.as_ref().ok_or_else(|| {
        Error::Refused(
            "no supply is stated: say which two leads the supply is connected at and its voltage"
                .to_owned(),
        )
    })?;
    let load = record.load_of(part).ok_or_else(|| {
        Error::Refused(format!(
            "{part} is no stated load: state the pins its current enters and leaves by and what \
             it draws"
        ))
    })?;
    let board = Board::new(layout, contacts);
    // A cable carrying a supply lead is met before the bench on the way out and after it on the
    // way back.
    let cables = |lead: &Pin| -> Vec<Hop> {
        record
            .cables_of(lead)
            .into_iter()
            .map(|c| Hop::Conductor {
                part: c.part.clone(),
                what: format!("cable {} on {}", c.part, lead.label()),
            })
            .collect()
    };
    let out = board
        .hops((&supply.plus, "supply lead"), (&load.supply, "load supply pin"))?
        .map(|hops| [cables(&supply.plus), hops].concat());
    let back = board
        .hops((&load.ret, "load return pin"), (&supply.minus, "supply return lead"))?
        .map(|hops| [hops, cables(&supply.minus)].concat());
    let nodes = board.nodes(load);
    let rail = board.lead(&supply.plus).ok().map(|(_, strip)| strip);
    let mut simultaneous = Vec::new();
    let mut elsewhere = Vec::new();
    for other in &record.loads {
        let at = board.nodes(other);
        if at.is_some() && at == nodes {
            simultaneous.push(other.supply.part.clone());
        } else if let (Some((high, _)), Some(rail)) = (&at, &rail)
            && board.path(rail, high, None).is_some()
        {
            elsewhere.push(other.supply.part.clone());
        }
    }
    Ok(Route {
        load: part.to_owned(),
        supply: out,
        returns: back,
        simultaneous,
        elsewhere,
    })
}

/// The revision a contact's stated resistance is taken at.
pub(crate) fn revision(hole: &str, n: u32) -> RevisionId {
    RevisionId(format!("{} contact {hole} revision {n}", super::record::PATH))
}

/// The revision a jumper's or cable's stated resistance is taken at.
pub(crate) fn conductor_revision(part: &str, n: u32) -> RevisionId {
    RevisionId(format!("{} conductor {part} revision {n}", super::record::PATH))
}

/// One modelled segment of a traced path, as the routing crate compiled it.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    /// What it is: a contact, a jumper or cable, a routed track or via.
    pub at: ObjectRef,
    /// On the supply side; `false` on the return.
    pub supply: bool,
    /// How its resistance was obtained.
    pub source: Estimate,
    /// The exact value it rests on: a stated resistance's own revision, or the board's.
    pub revision: RevisionId,
    /// Its location (nm), resistance (Ω) and length (m), from
    /// [`lince_ecad::routing::compile_paths`].
    pub compiled: PathSegment,
}

impl Element {
    /// The one resistance it supplies to the solver.
    pub fn segment(&self) -> Segment {
        Segment {
            at: self.at.clone(),
            revision: self.revision.clone(),
            ohms: self.compiled.ohms,
            source: self.source,
        }
    }

    /// The element in a builder's words, every number with its unit.
    pub fn text(&self) -> String {
        let unit = |field: &str| {
            SEGMENT_UNITS
                .iter()
                .find(|(name, _)| *name == field)
                .map_or("", |(_, unit)| *unit)
        };
        let c = &self.compiled;
        format!(
            "{} · {} {} ({}) · {} {} · at ({}, {}) {} · {}",
            self.at.key,
            c.ohms,
            unit("ohms"),
            self.source.label(),
            c.length_m,
            unit("length_m"),
            c.at[0],
            c.at[1],
            unit("at"),
            self.revision.0
        )
    }
}

/// A load's round trip, compiled: what the solver takes and what the views show.
#[derive(Clone, Debug, PartialEq)]
pub struct Compiled {
    /// The load's part.
    pub load: String,
    /// The bench route, holes and all, when the path is on the bench; `None` on a board.
    pub route: Option<Route>,
    /// Why a side does not reach, when the round trip does not close.
    pub open: Vec<String>,
    /// Every stated load drawing through this round trip at once, by part.
    pub simultaneous: Vec<String>,
    /// Stated loads on the same supply elsewhere, left out of this round trip.
    pub elsewhere: Vec<String>,
    /// The traced load's own consumer: what [`super::trace`] follows.
    pub load_at: ObjectRef,
    /// The path the solver takes: one resistance per element.
    pub graph: PathGraph,
    /// Every element, supply side first, in the order the current meets them.
    pub elements: Vec<Element>,
    /// The members it was made from.
    pub inputs: Vec<String>,
}

/// What `hops` are as the routing crate's measured segments, compiled in order, each with its
/// own location on the bench and the revision of its stated resistance. Refused by name for a
/// contact, jumper or cable with no stated resistance.
fn bench_side(
    project: &ProjectId,
    layout: &LayoutDoc,
    contacts: &Contacts,
    record: &PowerRecord,
    (hops, supply): (&[Hop], bool),
) -> Result<Vec<Element>, Error> {
    let at = |hole: Option<&str>| hole.and_then(|h| layout.holes.get(h)).map_or([0, 0], |h| h.at);
    let mut measured = Vec::new();
    let mut named = Vec::new();
    for hop in hops {
        match hop {
            Hop::Contact { hole, .. } => {
                let c = record.contact(hole).ok_or_else(|| {
                    Error::Refused(format!("contact {hole} has no stated resistance"))
                })?;
                measured.push(Measured {
                    at: at(Some(hole)),
                    ohms: c.ohms,
                    what: match c.basis {
                        Stated::Measured => routing::Estimate::MeasuredContact,
                        Stated::Estimated => routing::Estimate::Stated,
                    },
                    revision: u64::from(c.revision),
                });
                named.push((
                    contact(project, hole)?,
                    c.basis.estimate(),
                    revision(hole, c.revision),
                ));
            }
            Hop::Conductor { part, .. } => {
                let c = record.conductor(part).ok_or_else(|| {
                    Error::Refused(format!("{part} has no stated resistance"))
                })?;
                // A jumper stands at its first end, a cable at the lead it carries.
                let hole = match &c.lead {
                    Some(lead) => contacts.socket_of(&lead.part, &lead.pin).map(str::to_owned),
                    None => contacts.ends_of(part).ok().map(|[first, _]| first),
                };
                measured.push(Measured {
                    at: at(hole.as_deref()),
                    ohms: c.ohms,
                    what: match c.basis {
                        Stated::Measured => routing::Estimate::MeasuredCable,
                        Stated::Estimated => routing::Estimate::Stated,
                    },
                    revision: u64::from(c.revision),
                });
                named.push((
                    conductor(project, part)?,
                    c.basis.estimate(),
                    conductor_revision(part, c.revision),
                ));
            }
        }
    }
    let compiled =
        routing::compile_paths(None, &Stackup::FR4, &measured).map_err(Error::Refused)?;
    if compiled.len() != named.len() {
        return Err(Error::Refused(format!(
            "the routing crate compiled {} segments from {} measured ones",
            compiled.len(),
            named.len()
        )));
    }
    Ok(compiled
        .into_iter()
        .zip(named)
        .map(|(compiled, (at, source, revision))| Element {
            at,
            supply,
            source,
            revision,
            compiled,
        })
        .collect())
}

/// The round trip of the load `part` on the bench, compiled: the measured contacts, jumpers and
/// cables of each side as elements, and every simultaneous consumer at the load's node, standing
/// at the contact of its own supply pin. An open side leaves the path without a return, so its
/// trace is incomplete. Refused, naming every one, when a contact, jumper or cable on the route
/// has no stated resistance.
pub fn compile(
    project: &ProjectId,
    layout: &LayoutDoc,
    contacts: &Contacts,
    record: &PowerRecord,
    part: &str,
) -> Result<Compiled, Error> {
    let route = route(layout, contacts, record, part)?;
    let supply = record
        .supply
        .as_ref()
        .ok_or_else(|| Error::Refused("no supply is stated".to_owned()))?;
    let missing: BTreeSet<String> = route
        .supply
        .iter()
        .chain(route.returns.iter())
        .flatten()
        .filter_map(|hop| match hop {
            Hop::Contact { hole, .. } if record.contact(hole).is_none() => {
                Some(format!("contact {hole}"))
            }
            Hop::Conductor { part, .. } if record.conductor(part).is_none() => {
                Some(format!("jumper {part}"))
            }
            _ => None,
        })
        .collect();
    if !missing.is_empty() {
        return Err(Error::Refused(format!(
            "no resistance is stated for {}: select each contact and state its resistance, and \
             state each jumper's, in the Inspector",
            missing.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
    let mut graph = PathGraph::new(supply.volts);
    let mut elements = Vec::new();
    let mut open = Vec::new();
    match (&route.supply, &route.returns) {
        (Ok(out), Ok(back)) => {
            for side in [(out.as_slice(), true), (back.as_slice(), false)] {
                for element in bench_side(project, layout, contacts, record, side)? {
                    if element.supply {
                        graph.push_supply(element.segment());
                    } else {
                        graph.push_return(element.segment());
                    }
                    elements.push(element);
                }
            }
        }
        (out, back) => {
            open.extend(out.as_ref().err().cloned());
            open.extend(back.as_ref().err().cloned());
        }
    }
    for part in &route.simultaneous {
        let Some(load) = record.load_of(part) else {
            continue;
        };
        graph.push_consumer(Consumer {
            at: consumer(project, contacts, load)?,
            amps: load.amps,
            min_volts: load.min_volts,
        });
    }
    let load = record
        .load_of(part)
        .ok_or_else(|| Error::Refused(format!("{part} is no stated load")))?;
    Ok(Compiled {
        load: part.to_owned(),
        load_at: consumer(project, contacts, load)?,
        open,
        simultaneous: route.simultaneous.clone(),
        elsewhere: route.elsewhere.clone(),
        route: Some(route),
        graph,
        elements,
        inputs: vec![
            super::record::PATH.to_owned(),
            "bench/layout.json".to_owned(),
            "bench/contacts.csv".to_owned(),
        ],
    })
}

/// Where a consumer stands in a path: the contact its supply pin's lead is in.
fn consumer(project: &ProjectId, contacts: &Contacts, load: &Load) -> Result<ObjectRef, Error> {
    let hole = contacts
        .socket_of(&load.supply.part, &load.supply.pin)
        .ok_or_else(|| {
            Error::Refused(format!(
                "{} is in no socket of the contact table",
                load.supply.label()
            ))
        })?;
    contact(project, hole)
}

/// Where the loss of a round trip is, segment by segment: `I²R` at the trip's current, watts.
pub fn losses(trip: &Trip) -> Vec<(ObjectRef, f64)> {
    trip.supply
        .iter()
        .chain(&trip.returns)
        .map(|s| (s.at.clone(), trip.current_a * trip.current_a * s.ohms))
        .collect()
}

/// How the losses moved from `before` to `after`, segment by segment, in the order `after`
/// passes them, with a segment only one of them has at the end. Watts, `None` where a trip has
/// no such segment.
pub fn moved(before: &Trip, after: &Trip) -> Vec<(ObjectRef, Option<f64>, Option<f64>)> {
    let was: BTreeMap<ObjectRef, f64> = losses(before).into_iter().collect();
    let now = losses(after);
    let mut out: Vec<(ObjectRef, Option<f64>, Option<f64>)> = now
        .iter()
        .map(|(at, w)| (at.clone(), was.get(at).copied(), Some(*w)))
        .collect();
    let seen: BTreeSet<&ObjectRef> = now.iter().map(|(at, _)| at).collect();
    out.extend(
        losses(before)
            .into_iter()
            .filter(|(at, _)| !seen.contains(at))
            .map(|(at, w)| (at, Some(w), None)),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::JumperDoc;
    use crate::power::record::ConductorKind;
    use crate::power::{Path, Round, trace};

    /// A six-strip board. J1 is the supply, its positive lead in A1 and its return in A6; W1
    /// joins strip 1 to strip 3, W2 strip 5 to strip 6; U1 sits across strips 3 and 5.
    const CONTACTS: &str = "part,pin,socket\nJ1,1,A1\nJ1,2,A6\nW1,1,B1\nW1,2,B3\nU1,1,C3\n\
                            U1,2,C5\nW2,1,B5\nW2,2,B6\n";
    const SUPPLY: [&str; 4] = ["A1", "B1", "B3", "C3"];
    const RETURN: [&str; 4] = ["C5", "B5", "B6", "A6"];

    fn bench(contacts: &str) -> (LayoutDoc, Contacts) {
        let mut layout = LayoutDoc::strips("power", 6, "ABCDE", 2_540_000).unwrap();
        for (id, part) in [(1, "W1"), (2, "W2")] {
            let jumper = JumperDoc {
                part: part.to_owned(),
                bends: Vec::new(),
                rgb: [200, 0, 0],
            };
            layout.define_jumper(id, jumper).unwrap();
        }
        (layout, Contacts::read(contacts.as_bytes()).unwrap())
    }

    fn pin(label: &str) -> Pin {
        Pin::parse(label).unwrap()
    }

    fn project() -> ProjectId {
        ProjectId("power-test".to_owned())
    }

    /// A 0.20 Ω round trip: seven contacts of 10 mΩ, A1 at 110 mΩ, and the two jumpers' wires at
    /// 10 mΩ each.
    fn record() -> PowerRecord {
        let mut r = PowerRecord::default();
        r.set_supply(pin("J1.1"), pin("J1.2"), 5.0, "bench supply display")
            .unwrap();
        for hole in SUPPLY.iter().chain(&RETURN) {
            let ohms = if *hole == "A1" { 0.11 } else { 0.01 };
            r.set_contact(hole, ohms, Stated::Measured, "four-wire meter")
                .unwrap();
        }
        for part in ["W1", "W2"] {
            let stated = (Stated::Measured, "four-wire meter");
            r.set_conductor(part, ConductorKind::Jumper, None, 0.01, stated)
                .unwrap();
        }
        r.declare_load(pin("U1.1"), pin("U1.2"), 2.0, Some(4.70), "trial limit")
            .unwrap();
        r
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn holes(side: &Result<Vec<Hop>, String>) -> Vec<&str> {
        side.as_ref()
            .unwrap()
            .iter()
            .filter_map(|h| match h {
                Hop::Contact { hole, .. } => Some(hole.as_str()),
                Hop::Conductor { .. } => None,
            })
            .collect()
    }

    fn compiled(layout: &LayoutDoc, contacts: &Contacts, power: &PowerRecord) -> Compiled {
        compile(&project(), layout, contacts, power, "U1").unwrap()
    }

    /// 12, "choose **Trace supply and return** from a load. Overlay the round trip, simultaneous
    /// consumers and worst margin. Change a contact resistance … and show where the predicted
    /// losses move." The page's synthetic values: a 0.20 Ω round trip at 5 V and 2 A leaves
    /// 4.60 V and 0.80 W, below a trial 4.70 V limit; at 0.10 Ω, 4.80 V and 0.40 W. The answer
    /// is computed here by hand (V − I·R, I²·R), not by the solver the trace uses.
    #[test]
    fn a_traced_round_trip_moves_its_loss_with_one_contact() {
        let project = project();
        let (layout, contacts) = bench(CONTACTS);
        let mut power = record();
        let route = route(&layout, &contacts, &power, "U1").unwrap();
        assert_eq!(holes(&route.supply), SUPPLY);
        assert_eq!(holes(&route.returns), RETURN);
        assert_eq!(route.simultaneous, ["U1"]);
        assert_eq!(route.holes().len(), 8);

        let first = compiled(&layout, &contacts, &power);
        let at = first.load_at.clone();
        let mut path = Path::new(first.graph);
        let Round::Complete(before) = path.retrace(&at) else {
            panic!("the round trip closes");
        };
        assert!(close(before.loop_ohms, 0.20));
        assert!(close(before.load_volts, 5.0 - 2.0 * 0.20));
        assert!(close(before.loop_watts, 2.0 * 2.0 * 0.20));
        let margin = before.worst_margin.as_ref().unwrap();
        assert!(close(margin.margin_v, 4.60 - 4.70));
        assert_eq!(path.verdict(), crate::check::Status::Failed);

        // A1 is cleaned: 110 mΩ to 10 mΩ, so the loop is 0.10 Ω.
        assert_eq!(
            power
                .set_contact("A1", 0.01, Stated::Measured, "after cleaning")
                .unwrap(),
            Some(0.11)
        );
        assert_eq!(power.contact("A1").unwrap().revision, 2);
        path.graph = compiled(&layout, &contacts, &power).graph;
        let Round::Complete(after) = path.retrace(&at) else {
            panic!("the round trip still closes");
        };
        assert!(close(after.load_volts, 4.80));
        assert!(close(after.loop_watts, 0.40));
        assert_eq!(path.verdict(), crate::check::Status::Passed);
        let a1 = contact(&project, "A1").unwrap();
        let shifted = moved(&before, &after);
        assert_eq!(shifted.len(), 10, "eight contacts and two jumper wires");
        for (at, was, now) in shifted {
            let (was, now) = (was.unwrap(), now.unwrap());
            if at == a1 {
                assert!(close(was, 4.0 * 0.11) && close(now, 4.0 * 0.01));
            } else {
                assert!(close(was, now), "only A1's loss moves");
            }
        }
        assert!(after.revisions.contains(&revision("A1", 2)));
    }

    /// A second load across the same two strips draws at once; one elsewhere on the rail does
    /// not join the round trip.
    #[test]
    fn simultaneous_consumers_share_the_round_trip() {
        let table = format!("{CONTACTS}U2,1,D3\nU2,2,D5\nU3,1,D1\nU3,2,D2\n");
        let (layout, contacts) = bench(&table);
        let mut power = record();
        power
            .declare_load(pin("U2.1"), pin("U2.2"), 0.5, None, "datasheet")
            .unwrap();
        power
            .declare_load(pin("U3.1"), pin("U3.2"), 0.1, None, "datasheet")
            .unwrap();
        let route = route(&layout, &contacts, &power, "U1").unwrap();
        assert_eq!(route.simultaneous, ["U1", "U2"]);
        assert_eq!(route.elsewhere, ["U3"]);
        let both = compiled(&layout, &contacts, &power);
        let Round::Complete(trip) = trace(&both.load_at, &both.graph) else {
            panic!("closes");
        };
        assert!(close(trip.current_a, 2.5));
        assert!(close(trip.load_volts, 5.0 - 2.5 * 0.20));
        assert_eq!(trip.simultaneous.len(), 2);
    }

    /// An open return gives no fresh verdict and keeps the last prediction; a contact or jumper
    /// with no stated resistance is named, never assumed.
    #[test]
    fn an_open_return_keeps_the_prior_and_a_missing_resistance_is_named() {
        let (layout, contacts) = bench(CONTACTS);
        let power = record();
        let closed = compiled(&layout, &contacts, &power);
        let at = closed.load_at.clone();
        let mut path = Path::new(closed.graph);
        assert!(matches!(path.retrace(&at), Round::Complete(_)));
        let prior = path.prior().cloned();

        let open = CONTACTS.replace("W2,2,B6\n", "");
        let (layout_open, contacts_open) = bench(&open);
        let broken = compiled(&layout_open, &contacts_open, &power);
        let route = broken.route.as_ref().unwrap();
        assert!(route.supply.is_ok());
        assert!(route.returns.as_ref().unwrap_err().contains("J1.2"));
        assert_eq!(broken.open.len(), 1);
        assert!(broken.elements.is_empty());
        path.graph = broken.graph;
        assert!(matches!(path.retrace(&at), Round::Incomplete { .. }));
        assert_eq!(path.prior().cloned(), prior);
        assert_eq!(path.verdict(), crate::check::Status::Inconclusive);

        let mut unstated = PowerRecord::default();
        unstated
            .set_supply(pin("J1.1"), pin("J1.2"), 5.0, "bench supply display")
            .unwrap();
        unstated
            .declare_load(pin("U1.1"), pin("U1.2"), 2.0, None, "datasheet")
            .unwrap();
        unstated
            .set_contact("A1", 0.05, Stated::Measured, "meter")
            .unwrap();
        let Err(Error::Refused(why)) = compile(&project(), &layout, &contacts, &unstated, "U1")
        else {
            panic!("refused");
        };
        assert!(
            why.contains(
                "contact A6, contact B1, contact B3, contact B5, contact B6, contact C3, \
                 contact C5, jumper W1, jumper W2"
            ),
            "{why}"
        );
    }

    /// Two jumpers between the same strips divide the current: refused, not traced as one.
    #[test]
    fn a_branched_route_is_refused() {
        let mut layout = bench(CONTACTS).0;
        let jumper = JumperDoc {
            part: "W3".to_owned(),
            bends: Vec::new(),
            rgb: [0, 0, 200],
        };
        layout.define_jumper(3, jumper).unwrap();
        let table = format!("{CONTACTS}W3,1,D1\nW3,2,D3\n");
        let contacts = Contacts::read(table.as_bytes()).unwrap();
        let Err(Error::Refused(why)) = route(&layout, &contacts, &record(), "U1") else {
            panic!("refused");
        };
        assert!(why.contains("more than one route"), "{why}");
    }

    /// 12, "Extend `crates/ecad/src/routing.rs` so the project can compile measured jumper and
    /// cable paths first … Give every element a location, source revision and units. Supply a
    /// single resistance per modeled segment to `lince-network-solver`. Replacing an estimate must
    /// remove it from both the voltage and heat calculations."
    ///
    /// The bench gains a measured cable on each supply lead (CBL+ and CBL−, 30 mΩ each) and W1's
    /// wire is restated as an estimate of 90 mΩ, so the loop is 7 × 10 + 110 + 90 + 10 + 2 × 30
    /// mΩ = 0.34 Ω. Replacing W1's estimate with a measured 10 mΩ leaves 0.26 Ω: at 2 A the load
    /// sees 5 − 2 × 0.26 = 4.48 V and the loop dissipates 2² × 0.26 = 1.04 W, worked by hand.
    #[test]
    fn measured_jumpers_and_cables_compile_first_with_location_revision_and_units() {
        let (layout, contacts) = bench(CONTACTS);
        let mut power = record();
        for (part, lead) in [("CBL+", "J1.1"), ("CBL-", "J1.2")] {
            let stated = (Stated::Measured, "four-wire meter");
            power
                .set_conductor(part, ConductorKind::Cable, Some(pin(lead)), 0.03, stated)
                .unwrap();
        }
        let estimate = (Stated::Estimated, "22 AWG, 150 mm, typical");
        power
            .set_conductor("W1", ConductorKind::Jumper, None, 0.09, estimate)
            .unwrap();
        let first = compiled(&layout, &contacts, &power);

        // The cables first on the way out and last on the way back; every jumper's wire between
        // its two ends.
        let order: Vec<String> = first.elements.iter().map(|e| e.at.key.to_string()).collect();
        assert_eq!(
            order,
            [
                "conductor(CBL+)",
                "contact(A1)",
                "contact(B1)",
                "conductor(W1)",
                "contact(B3)",
                "contact(C3)",
                "contact(C5)",
                "contact(B5)",
                "conductor(W2)",
                "contact(B6)",
                "contact(A6)",
                "conductor(CBL-)",
            ]
        );
        assert_eq!(first.elements.iter().filter(|e| e.supply).count(), 6);
        // Each element: its location on the bench in nm (B3 is column 1, row 3 at 2.54 mm
        // pitch), its own revision, its basis and its units.
        let b3 = &first.elements[4];
        assert_eq!(b3.compiled.at, [2_540_000, 5_080_000]);
        assert_eq!(b3.compiled.source, routing::Estimate::MeasuredContact);
        assert_eq!(b3.revision, revision("B3", 1));
        let w1 = &first.elements[3];
        assert_eq!(w1.compiled.at, [2_540_000, 0], "a jumper stands at its first end, B1");
        assert_eq!(w1.compiled.source, routing::Estimate::Stated);
        assert_eq!(w1.source, Estimate::Estimated);
        assert_eq!(w1.compiled.revision, 2, "W1's second statement");
        assert_eq!(w1.revision, conductor_revision("W1", 2));
        let cable = &first.elements[0];
        assert_eq!(cable.compiled.at, [0, 0], "CBL+ stands at J1.1's hole, A1");
        assert_eq!(cable.compiled.source, routing::Estimate::MeasuredCable);
        let text = w1.text();
        for said in ["conductor(W1)", "0.09 Ω (estimated)", "0 m", "(2540000, 0) nm", "W1"] {
            assert!(text.contains(said), "{text}");
        }

        // One resistance per element, and nothing else but the source and the load.
        let parts = first.graph.elements().unwrap();
        let resistors = parts
            .iter()
            .filter(|e| matches!(e.model, lince_network_solver::Model::Resistor { .. }))
            .count();
        assert_eq!(resistors, first.elements.len());
        assert_eq!(parts.len(), first.elements.len() + 2);
        let at = first.load_at.clone();
        let mut path = Path::new(first.graph.clone());
        let Round::Complete(before) = path.retrace(&at) else {
            panic!("closes");
        };
        assert!(close(before.loop_ohms, 0.34));
        assert!(close(before.load_volts, 5.0 - 2.0 * 0.34));

        // W1's estimate is replaced by a measured 10 mΩ: 90 mΩ leaves both the voltage drop and
        // the heat sum, and only W1's loss moves.
        let w1_at = conductor(&project(), "W1").unwrap();
        let mut replacing = first.graph.clone();
        let replaced = replacing
            .replace(
                &w1_at,
                Segment {
                    at: w1_at.clone(),
                    revision: conductor_revision("W1", 3),
                    ohms: 0.01,
                    source: Estimate::Measured,
                },
            )
            .unwrap();
        assert!(close(replaced.removed_from_voltage.ohms, 0.09));
        assert!(close(replaced.removed_from_heat.ohms, 0.09));
        let stated = (Stated::Measured, "four-wire meter");
        power
            .set_conductor("W1", ConductorKind::Jumper, None, 0.01, stated)
            .unwrap();
        let again = compiled(&layout, &contacts, &power);
        assert_eq!(again.graph, replacing, "the record compiles to the replaced path");
        path.graph = again.graph;
        let Round::Complete(after) = path.retrace(&at) else {
            panic!("closes");
        };
        assert!(close(after.loop_ohms, 0.34 - 0.09 + 0.01));
        assert!(close(after.load_volts, 5.0 - 2.0 * 0.26), "out of the voltage drop");
        assert!(close(after.loop_watts, 4.0 * 0.26), "and out of the heat");
        assert!(!after.revisions.contains(&conductor_revision("W1", 2)));
        for (at, was, now) in moved(&before, &after) {
            let (was, now) = (was.unwrap(), now.unwrap());
            if at == w1_at {
                assert!(close(was, 4.0 * 0.09) && close(now, 4.0 * 0.01));
            } else {
                assert!(close(was, now), "{at}");
            }
        }
    }
}
