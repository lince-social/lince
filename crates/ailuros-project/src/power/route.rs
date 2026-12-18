//! The supply and return of one load on the bench, found from the layout and the contact table
//! alone (Ailuros 12, **Trace supply and return**).
//!
//! **The bench decides the path.** The supply leaves the supply's positive lead, crosses each
//! strip it is in and each jumper whose two ends join two strips, and arrives at the load's supply
//! pin; the return leaves the load's return pin and comes back to the supply's return lead the
//! same way ([`route`]). The sheet is never read: a path the board does not have is not traced.
//! A strip is a conductor and adds nothing; each **contact** the current passes through is one
//! segment, with the resistance [`PowerRecord`] states for its hole. A jumper's own wire stays
//! ideal until its measured resistance is compiled from 12's jumper and cable paths.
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

use super::record::{Load, Pin, PowerRecord};
use super::{Consumer, PathGraph, Segment, Trip};
use crate::bench::{Contacts, LayoutDoc};
use crate::objects::{Discipline, ObjectKey, ObjectRef};
use crate::{Error, ProjectId, RevisionId};

/// One contact the current passes through: its hole and what sits there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hop {
    pub hole: String,
    /// `J1.1 lead`, `W1 end 2`.
    pub what: String,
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
                .map(move |h| (h.hole.clone(), supply, h.what.clone()))
                .collect::<Vec<_>>()
        };
        let mut all = side(&self.supply, true);
        all.extend(side(&self.returns, false));
        all
    }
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
        let mut hops = vec![Hop {
            hole: from_hole,
            what: format!("{} {}", start.0.label(), start.1),
        }];
        for join in joins {
            hops.push(Hop {
                hole: join.near.0,
                what: format!("{} end {}", join.jumper, join.near.1),
            });
            hops.push(Hop {
                hole: join.far.0,
                what: format!("{} end {}", join.jumper, join.far.1),
            });
        }
        hops.push(Hop {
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
    let out = board.hops((&supply.plus, "supply lead"), (&load.supply, "load supply pin"))?;
    let back = board.hops((&load.ret, "load return pin"), (&supply.minus, "supply return lead"))?;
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
fn revision(hole: &str, n: u32) -> RevisionId {
    RevisionId(format!("{} contact {hole} revision {n}", super::record::PATH))
}

/// The round trip `route` is, as a path the solver takes: one segment per contact with its
/// stated resistance, and every simultaneous consumer at the load's node, standing at the contact
/// of its own supply pin. An open side leaves the path without a return, so its trace is
/// incomplete. Refused, naming every hole, when a contact on the route has no stated resistance.
pub fn graph(
    project: &ProjectId,
    contacts: &Contacts,
    route: &Route,
    record: &PowerRecord,
) -> Result<PathGraph, Error> {
    let supply = record
        .supply
        .as_ref()
        .ok_or_else(|| Error::Refused("no supply is stated".to_owned()))?;
    let missing: BTreeSet<&str> = route
        .supply
        .iter()
        .chain(route.returns.iter())
        .flatten()
        .filter(|hop| record.contact(&hop.hole).is_none())
        .map(|hop| hop.hole.as_str())
        .collect();
    if !missing.is_empty() {
        return Err(Error::Refused(format!(
            "no contact resistance is stated for {}: select each contact and state its \
             resistance in the Inspector",
            missing.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
    let segment = |hop: &Hop| -> Result<Segment, Error> {
        let stated = record
            .contact(&hop.hole)
            .ok_or_else(|| Error::Refused(format!("contact {} has no resistance", hop.hole)))?;
        Ok(Segment {
            at: contact(project, &hop.hole)?,
            revision: revision(&hop.hole, stated.revision),
            ohms: stated.ohms,
            source: stated.basis.estimate(),
        })
    };
    let mut graph = PathGraph::new(supply.volts);
    if let (Ok(out), Ok(back)) = (&route.supply, &route.returns) {
        for hop in out {
            graph.push_supply(segment(hop)?);
        }
        for hop in back {
            graph.push_return(segment(hop)?);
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
    Ok(graph)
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

/// The traced load's own consumer reference in its graph: what [`super::trace`] follows.
pub fn load_at(
    project: &ProjectId,
    contacts: &Contacts,
    route: &Route,
    record: &PowerRecord,
) -> Result<ObjectRef, Error> {
    let load = record
        .load_of(&route.load)
        .ok_or_else(|| Error::Refused(format!("{} is no stated load", route.load)))?;
    consumer(project, contacts, load)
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
    use crate::power::record::Stated;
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

    /// 0.20 Ω round trip: seven contacts of 12.5 mΩ and A1 at 112.5 mΩ.
    fn record() -> PowerRecord {
        let mut r = PowerRecord::default();
        r.set_supply(pin("J1.1"), pin("J1.2"), 5.0, "bench supply display")
            .unwrap();
        for hole in SUPPLY.iter().chain(&RETURN) {
            let ohms = if *hole == "A1" { 0.1125 } else { 0.0125 };
            r.set_contact(hole, ohms, Stated::Measured, "four-wire meter")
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
            .map(|h| h.hole.as_str())
            .collect()
    }

    /// 12, "choose **Trace supply and return** from a load. Overlay the round trip, simultaneous
    /// consumers and worst margin. Change a contact resistance … and show where the predicted
    /// losses move." The page's synthetic values: a 0.20 Ω round trip at 5 V and 2 A leaves
    /// 4.60 V and 0.80 W, below a trial 4.70 V limit; at 0.10 Ω, 4.80 V and 0.40 W. The answer
    /// is computed here by hand (V − I·R, I²·R), not by the solver the trace uses.
    #[test]
    fn a_traced_round_trip_moves_its_loss_with_one_contact() {
        let project = ProjectId("power-test".to_owned());
        let (layout, contacts) = bench(CONTACTS);
        let mut power = record();
        let route = route(&layout, &contacts, &power, "U1").unwrap();
        assert_eq!(holes(&route.supply), SUPPLY);
        assert_eq!(holes(&route.returns), RETURN);
        assert_eq!(route.simultaneous, ["U1"]);
        assert_eq!(route.holes().len(), 8);

        let graph = graph(&project, &contacts, &route, &power).unwrap();
        let at = load_at(&project, &contacts, &route, &power).unwrap();
        let mut path = Path::new(graph);
        let Round::Complete(before) = path.retrace(&at) else {
            panic!("the round trip closes");
        };
        assert!(close(before.loop_ohms, 0.20));
        assert!(close(before.load_volts, 5.0 - 2.0 * 0.20));
        assert!(close(before.loop_watts, 2.0 * 2.0 * 0.20));
        let margin = before.worst_margin.as_ref().unwrap();
        assert!(close(margin.margin_v, 4.60 - 4.70));
        assert_eq!(path.verdict(), crate::check::Status::Failed);

        // A1 is cleaned: 112.5 mΩ to 12.5 mΩ, so the loop is 0.10 Ω.
        assert_eq!(
            power
                .set_contact("A1", 0.0125, Stated::Measured, "after cleaning")
                .unwrap(),
            Some(0.1125)
        );
        assert_eq!(power.contact("A1").unwrap().revision, 2);
        path.graph = graph_of(&project, &layout, &contacts, &power);
        let Round::Complete(after) = path.retrace(&at) else {
            panic!("the round trip still closes");
        };
        assert!(close(after.load_volts, 4.80));
        assert!(close(after.loop_watts, 0.40));
        assert_eq!(path.verdict(), crate::check::Status::Passed);
        let a1 = contact(&project, "A1").unwrap();
        let shifted = moved(&before, &after);
        assert_eq!(shifted.len(), 8);
        for (at, was, now) in shifted {
            let (was, now) = (was.unwrap(), now.unwrap());
            if at == a1 {
                assert!(close(was, 4.0 * 0.1125) && close(now, 4.0 * 0.0125));
            } else {
                assert!(close(was, now), "only A1's loss moves");
            }
        }
        assert!(after.revisions.contains(&revision("A1", 2)));
    }

    fn graph_of(
        project: &ProjectId,
        layout: &LayoutDoc,
        contacts: &Contacts,
        power: &PowerRecord,
    ) -> PathGraph {
        let route = route(layout, contacts, power, "U1").unwrap();
        graph(project, contacts, &route, power).unwrap()
    }

    /// A second load across the same two strips draws at once; one elsewhere on the rail does
    /// not join the round trip.
    #[test]
    fn simultaneous_consumers_share_the_round_trip() {
        let table = format!("{CONTACTS}U2,1,D3\nU2,2,D5\nU3,1,D1\nU3,2,D2\n");
        let (layout, contacts) = bench(&table);
        let mut power = record();
        for hole in ["D3", "D1"] {
            power
                .set_contact(hole, 0.0125, Stated::Estimated, "datasheet typical")
                .unwrap();
        }
        power
            .declare_load(pin("U2.1"), pin("U2.2"), 0.5, None, "datasheet")
            .unwrap();
        power
            .declare_load(pin("U3.1"), pin("U3.2"), 0.1, None, "datasheet")
            .unwrap();
        let project = ProjectId("power-test".to_owned());
        let route = route(&layout, &contacts, &power, "U1").unwrap();
        assert_eq!(route.simultaneous, ["U1", "U2"]);
        assert_eq!(route.elsewhere, ["U3"]);
        let graph = graph(&project, &contacts, &route, &power).unwrap();
        let at = load_at(&project, &contacts, &route, &power).unwrap();
        let Round::Complete(trip) = trace(&at, &graph) else {
            panic!("closes");
        };
        assert!(close(trip.current_a, 2.5));
        assert!(close(trip.load_volts, 5.0 - 2.5 * 0.20));
        assert_eq!(trip.simultaneous.len(), 2);
    }

    /// An open return gives no fresh verdict and keeps the last prediction; a contact with no
    /// stated resistance is named, never assumed.
    #[test]
    fn an_open_return_keeps_the_prior_and_a_missing_resistance_is_named() {
        let project = ProjectId("power-test".to_owned());
        let (layout, contacts) = bench(CONTACTS);
        let power = record();
        let route_now = route(&layout, &contacts, &power, "U1").unwrap();
        let at = load_at(&project, &contacts, &route_now, &power).unwrap();
        let mut path = Path::new(graph(&project, &contacts, &route_now, &power).unwrap());
        assert!(matches!(path.retrace(&at), Round::Complete(_)));
        let prior = path.prior().cloned();

        let open = CONTACTS.replace("W2,2,B6\n", "");
        let (layout_open, contacts_open) = bench(&open);
        let broken = route(&layout_open, &contacts_open, &power, "U1").unwrap();
        assert!(broken.supply.is_ok());
        assert!(broken.returns.as_ref().unwrap_err().contains("J1.2"));
        path.graph = graph(&project, &contacts_open, &broken, &power).unwrap();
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
        let r = route(&layout, &contacts, &unstated, "U1").unwrap();
        let Err(Error::Refused(why)) = graph(&project, &contacts, &r, &unstated) else {
            panic!("refused");
        };
        assert!(why.contains("A6, B1, B3, B5, B6, C3, C5"), "{why}");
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
}
