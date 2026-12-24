use std::collections::{BTreeMap, BTreeSet, VecDeque};

use lince_ecad::routing::{self, Measured, PathSegment, SEGMENT_UNITS, Stackup};

use super::record::{Load, Pin, PowerRecord, Stated};
use super::{Consumer, Estimate, PathGraph, Segment, Trip};
use crate::bench::{Contacts, LayoutDoc};
use crate::objects::{Discipline, ObjectKey, ObjectRef};
use crate::{Error, ProjectId, RevisionId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hop {
    Contact { hole: String, what: String },
    Conductor { part: String, what: String },
}

impl Hop {
    pub fn what(&self) -> &str {
        match self {
            Hop::Contact { what, .. } | Hop::Conductor { what, .. } => what,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub load: String,
    pub supply: Result<Vec<Hop>, String>,
    pub returns: Result<Vec<Hop>, String>,
    pub simultaneous: Vec<String>,
    pub elsewhere: Vec<String>,
}

impl Route {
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

struct Board<'a> {
    strip: BTreeMap<&'a str, &'a str>,
    joins: BTreeMap<&'a str, Vec<Join>>,
    contacts: &'a Contacts,
}

#[derive(Clone)]
struct Join {
    jumper: String,
    near: (String, String),
    far: (String, String),
    to: String,
}

impl<'a> Board<'a> {
    fn new(layout: &'a LayoutDoc, contacts: &'a Contacts) -> Board<'a> {
        let strip = layout.conductors(None);
        let mut joins: BTreeMap<&str, Vec<Join>> = BTreeMap::new();
        for part in layout.jumper_parts() {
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

    fn path(&self, from: &str, to: &str, without: Option<&str>) -> Option<Vec<Join>> {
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

    fn nodes(&self, load: &Load) -> Option<(String, String)> {
        let (_, high) = self.lead(&load.supply).ok()?;
        let (_, low) = self.lead(&load.ret).ok()?;
        Some((high, low))
    }
}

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

pub(crate) fn revision(hole: &str, n: u32) -> RevisionId {
    RevisionId(format!("{} contact {hole} revision {n}", super::record::PATH))
}

pub(crate) fn conductor_revision(part: &str, n: u32) -> RevisionId {
    RevisionId(format!("{} conductor {part} revision {n}", super::record::PATH))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub at: ObjectRef,
    pub supply: bool,
    pub source: Estimate,
    pub revision: RevisionId,
    pub compiled: PathSegment,
}

impl Element {
    pub fn segment(&self) -> Segment {
        Segment {
            at: self.at.clone(),
            revision: self.revision.clone(),
            ohms: self.compiled.ohms,
            source: self.source,
        }
    }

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

#[derive(Clone, Debug, PartialEq)]
pub struct Compiled {
    pub load: String,
    pub route: Option<Route>,
    pub open: Vec<String>,
    pub simultaneous: Vec<String>,
    pub elsewhere: Vec<String>,
    pub load_at: ObjectRef,
    pub graph: PathGraph,
    pub elements: Vec<Element>,
    pub inputs: Vec<String>,
}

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

pub fn losses(trip: &Trip) -> Vec<(ObjectRef, f64)> {
    trip.supply
        .iter()
        .chain(&trip.returns)
        .map(|s| (s.at.clone(), trip.current_a * trip.current_a * s.ohms))
        .collect()
}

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
