//! A load's supply and return on a routed board (Ailuros 12, **compile measured jumper and cable
//! paths first, then use layer and via data from 11**).
//!
//! **The board decides the path.** The supply's positive lead and the load's supply pin must be
//! pads of one net, and so must the load's return pin and the supply's return lead; each net must
//! be routed as one series path from pad to pad ([`lince_ecad::routing::validate_series_path`]). A
//! net routed in pieces is **open**, so the round trip does not close and no fresh verdict is
//! given; a branched or looped net is refused by name, because summing its copper in series would
//! be wrong.
//!
//! **Measured first, then copper.** Each side goes to [`lince_ecad::routing::compile_paths`]: the
//! cables `bench/power.json` states for that supply lead first, each at its own revision, then
//! every track and via of the net from the board's layer and via data, each at the board's
//! revision and named by the identity the board stores for it. Every element supplies one
//! resistance to the solver.
//!
//! **Replacing an estimate.** A track or via whose resistance is stated in the record (measured,
//! or extracted) takes that value in place of its geometry's estimate through
//! [`lince_ecad::routing::replace_estimate`]: the path holds one element there, so the old value
//! is gone from both the voltage drop and the `I²R` heat sum.

use lince_ecad::kicad::board::{BoardFile, Placement};
use lince_ecad::kicad::layout::{self, Layout};
use lince_ecad::routing::{self, Measured, PathSegment, Stackup};

use super::record::{Pin, PowerRecord, Stated};
use super::route::{Compiled, Element, conductor};
use super::{Consumer, Estimate, PathGraph};
use crate::objects::{Discipline, ObjectKey, ObjectRef};
use crate::{Error, ProjectId, RevisionId};

/// The board a trace reads: its member path, its parsed file and the revision of its bytes.
pub struct BoardInput<'a> {
    pub path: &'a str,
    pub file: &'a BoardFile,
    pub revision: RevisionId,
}

/// The routed track or via `uuid` of `board`, as a path names it.
pub fn copper(project: &ProjectId, board: &str, uuid: &str) -> Result<ObjectRef, Error> {
    ObjectRef::new(
        project.clone(),
        Vec::new(),
        Discipline::Electronics,
        ObjectKey::Copper {
            board: board.to_owned(),
            uuid: uuid.to_owned(),
        },
    )
}

/// The revision a replaced track's or via's stated resistance is taken at.
fn copper_revision(uuid: &str, n: u32) -> RevisionId {
    RevisionId(format!("{} copper {uuid} revision {n}", super::record::PATH))
}

fn placement<'a>(file: &'a BoardFile, part: &str) -> Option<&'a Placement> {
    file.placements()
        .iter()
        .find(|p| p.reference() == Some(part))
}

/// Whether the board places `part`.
pub fn places(file: &BoardFile, part: &str) -> bool {
    placement(file, part).is_some()
}

/// The net `pin`'s pad is on, or why it has none.
fn net_of(file: &BoardFile, pin: &Pin) -> Result<String, String> {
    let placed = placement(file, &pin.part)
        .ok_or_else(|| format!("{} is not placed on the board", pin.part))?;
    placed
        .nets
        .get(&pin.pin)
        .cloned()
        .ok_or_else(|| format!("pad {} is on no net of the board", pin.label()))
}

/// One side of the round trip, from `from` to `to`, with the cables carrying `lead` first: its
/// elements, or why it is open.
fn side(
    project: &ProjectId,
    input: &BoardInput<'_>,
    copper_of: &Layout,
    record: &PowerRecord,
    (from, to, lead, supply): (&Pin, &Pin, &Pin, bool),
) -> Result<Result<Vec<Element>, String>, Error> {
    let (name, other) = match (net_of(input.file, from), net_of(input.file, to)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(why), _) | (_, Err(why)) => return Ok(Err(why)),
    };
    if name != other {
        return Ok(Err(format!(
            "the board does not join {} to {}: they are on nets {name} and {other}",
            from.label(),
            to.label()
        )));
    }
    let design = &copper_of.design;
    let Some(net) = design
        .nets
        .iter()
        .find(|(_, n)| n.name == name)
        .map(|(id, _)| *id)
    else {
        return Ok(Err(format!("net {name} has no copper on the board")));
    };
    let joined = routing::connectivity_on(design, net, &copper_of.layers)
        .map_err(|why| Error::Refused(format!("net {name}: {why}")))?;
    if !joined.connected() {
        return Ok(Err(format!(
            "net {name} is open in {} pieces between {} and {}",
            joined.pins_by_island().len(),
            from.label(),
            to.label()
        )));
    }
    routing::validate_series_path(design, net).map_err(|why| {
        Error::Refused(format!(
            "net {name}: {why}; a branched or looped net divides its current and is split into \
             elements by 12's path calculations, not traced as one route"
        ))
    })?;
    let cables = record.cables_of(lead);
    let anchor = placement(input.file, &lead.part).map_or([0, 0], |p| p.at);
    let measured: Vec<Measured> = cables
        .iter()
        .map(|c| Measured {
            at: anchor,
            ohms: c.ohms,
            what: match c.basis {
                Stated::Measured => routing::Estimate::MeasuredCable,
                Stated::Estimated => routing::Estimate::Stated,
            },
            revision: u64::from(c.revision),
        })
        .collect();
    let mut compiled = routing::compile_paths(Some((design, net)), &Stackup::FR4, &measured)
        .map_err(|why| Error::Refused(format!("net {name}: {why}")))?;
    let mut elements = Vec::new();
    for (index, cable) in cables.iter().enumerate() {
        elements.push(Element {
            at: conductor(project, &cable.part)?,
            supply,
            source: cable.basis.estimate(),
            revision: RevisionId(format!(
                "{} conductor {} revision {}",
                super::record::PATH,
                cable.part,
                cable.revision
            )),
            compiled: compiled[index].clone(),
        });
    }
    let routed_copper: Vec<PathSegment> = compiled[cables.len()..].to_vec();
    for routed in routed_copper {
        let uuid = routed.uuid.clone().ok_or_else(|| {
            Error::Refused(format!(
                "copper item {} of net {name} has no stored identity: save the board first",
                routed.id
            ))
        })?;
        let (source, revision) = match record.copper_of(input.path, &uuid) {
            Some(stated) => {
                let with = PathSegment {
                    ohms: stated.ohms,
                    source: routing::Estimate::Extracted,
                    revision: u64::from(stated.revision),
                    ..routed.clone()
                };
                let removed = routing::replace_estimate(&mut compiled, routed.id, with);
                if removed.from_voltage != routed.ohms || removed.from_heat != routed.ohms {
                    return Err(Error::Refused(format!(
                        "copper {uuid}: its estimate was not removed from both calculations"
                    )));
                }
                (stated.basis.estimate(), copper_revision(&uuid, stated.revision))
            }
            None => (Estimate::Routed, input.revision.clone()),
        };
        let now = compiled
            .iter()
            .find(|s| s.id == routed.id)
            .cloned()
            .ok_or_else(|| Error::Refused(format!("copper {uuid} left the path")))?;
        elements.push(Element {
            at: copper(project, input.path, &uuid)?,
            supply,
            source,
            revision,
            compiled: now,
        });
    }
    Ok(Ok(elements))
}

/// The round trip of the load `part` on the board, compiled: each side's cables, then its
/// routed copper, as elements; and every stated load whose two pads are on the traced load's two
/// nets, standing at the pad its current enters by.
pub fn compile(
    project: &ProjectId,
    input: &BoardInput<'_>,
    record: &PowerRecord,
    part: &str,
) -> Result<Compiled, Error> {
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
    let copper_of = layout::copper(input.file)
        .map_err(|why| Error::Refused(format!("{}: {why}", input.path)))?;
    let out = side(
        project,
        input,
        &copper_of,
        record,
        (&supply.plus, &load.supply, &supply.plus, true),
    )?;
    let back = side(
        project,
        input,
        &copper_of,
        record,
        (&load.ret, &supply.minus, &supply.minus, false),
    )?;
    let mut graph = PathGraph::new(supply.volts);
    let mut elements = Vec::new();
    let mut open = Vec::new();
    match (out, back) {
        (Ok(out), Ok(back)) => {
            for element in out.into_iter().chain(back) {
                if element.supply {
                    graph.push_supply(element.segment());
                } else {
                    graph.push_return(element.segment());
                }
                elements.push(element);
            }
        }
        (out, back) => {
            open.extend(out.err());
            open.extend(back.err());
        }
    }
    let pad = |pin: &Pin| -> Result<ObjectRef, Error> {
        let placed = placement(input.file, &pin.part).ok_or_else(|| {
            Error::Refused(format!("{} is not placed on the board", pin.part))
        })?;
        ObjectRef::new(
            project.clone(),
            Vec::new(),
            Discipline::Electronics,
            ObjectKey::BoardPad {
                board: input.path.to_owned(),
                footprint: placed.uuid.clone(),
                pad: pin.pin.clone(),
            },
        )
    };
    let nets = |l: &super::record::Load| {
        (
            net_of(input.file, &l.supply).ok(),
            net_of(input.file, &l.ret).ok(),
        )
    };
    let here = nets(load);
    let mut simultaneous = Vec::new();
    let mut elsewhere = Vec::new();
    for other in &record.loads {
        let at = nets(other);
        if at.0.is_some() && at.1.is_some() && at == here {
            simultaneous.push(other.supply.part.clone());
            graph.push_consumer(Consumer {
                at: pad(&other.supply)?,
                amps: other.amps,
                min_volts: other.min_volts,
            });
        } else if at.0.is_some() && at.0 == net_of(input.file, &supply.plus).ok() {
            elsewhere.push(other.supply.part.clone());
        }
    }
    Ok(Compiled {
        load: part.to_owned(),
        route: None,
        open,
        simultaneous,
        elsewhere,
        load_at: pad(&load.supply)?,
        graph,
        elements,
        inputs: vec![super::record::PATH.to_owned(), input.path.to_owned()],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::record::ConductorKind;
    use crate::power::{Path, Round};
    use crate::session::Session;

    const CARD: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails/ailuros/examples/Divider.ailuros"
    );
    const BOARD: &str = "electronics/divider.kicad_pcb";
    const RET_TRACK: &str = "9a510d2b-744a-40a6-aaeb-000000000151";

    fn pin(label: &str) -> Pin {
        Pin::parse(label).unwrap()
    }

    /// `ρ L / (w t)` of a 0.25 mm track of one-ounce copper, worked here from the board file's
    /// own numbers rather than read back from the routing crate.
    fn track(length_mm: f64) -> f64 {
        1.724e-8 * (length_mm * 1e-3) / (0.25e-3 * 35e-6)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// 12, "compile measured jumper and cable paths first, then use layer and via data from 11.
    /// Give every element a location, source revision and units. … Replacing an estimate must
    /// remove it from both the voltage and heat calculations."
    ///
    /// The published divider card's board: the supply at J1.1 (VIN) and J1.3 (RET), the divider
    /// drawing 0.1 A in at R1.1 and out at R2.2. VIN is one 11 mm B.Cu track and RET one 20 mm
    /// B.Cu track, both 0.25 mm wide; a measured 30 mΩ cable carries J1.1. The loop is
    /// 30 mΩ + ρ·11 mm/(w·t) + ρ·20 mm/(w·t). Replacing the RET track's estimate with a measured
    /// 10 mΩ takes its geometry's value out of both the drop and the heat.
    #[test]
    fn the_cable_compiles_first_then_the_cards_routed_copper() {
        let mut archive =
            lince_ailuros_package::read::Archive::open_path(std::path::Path::new(CARD)).unwrap();
        let (session, _) =
            Session::open(&mut archive, lince_ailuros_package::Limits::DEFAULT).unwrap();
        let file = BoardFile::parse("divider.kicad_pcb", session.bytes_of(BOARD).unwrap()).unwrap();
        let input = BoardInput {
            path: BOARD,
            file: &file,
            revision: RevisionId(format!("{BOARD} test")),
        };
        assert!(places(&file, "R1"));
        let project = session.project().clone();
        let mut power = PowerRecord::default();
        power
            .set_supply(pin("J1.1"), pin("J1.3"), 5.0, "bench supply display")
            .unwrap();
        power
            .declare_load(pin("R1.1"), pin("R2.2"), 0.1, Some(4.9), "the divider's design")
            .unwrap();
        let stated = (Stated::Measured, "four-wire meter");
        power
            .set_conductor("CBL+", ConductorKind::Cable, Some(pin("J1.1")), 0.03, stated)
            .unwrap();

        let first = compile(&project, &input, &power, "R1").unwrap();
        assert!(first.open.is_empty(), "{:?}", first.open);
        let kinds: Vec<&str> = first.elements.iter().map(|e| e.at.key.kind()).collect();
        assert_eq!(kinds, ["conductor", "copper", "copper"], "the cable first");
        let vin = &first.elements[1];
        assert!(vin.supply);
        assert_eq!(vin.source, Estimate::Routed);
        assert_eq!(vin.revision, input.revision, "a routed element names the board's revision");
        assert_eq!(vin.compiled.at, [10_000_000, 5_000_000], "where the VIN track starts");
        assert!(close(vin.compiled.length_m, 0.011));
        assert!(close(vin.compiled.ohms, track(11.0)));
        let ret = &first.elements[2];
        assert!(!ret.supply);
        assert_eq!(ret.at, copper(&project, BOARD, RET_TRACK).unwrap());
        assert!(close(ret.compiled.ohms, track(20.0)));
        assert!(ret.text().contains(" Ω (routed) · "), "{}", ret.text());

        let loop_ohms = 0.03 + track(11.0) + track(20.0);
        let mut path = Path::new(first.graph.clone());
        let Round::Complete(before) = path.retrace(&first.load_at) else {
            panic!("the card's round trip closes");
        };
        assert!(close(before.loop_ohms, loop_ohms));
        assert!(close(before.load_volts, 5.0 - 0.1 * loop_ohms));
        assert!(close(before.loop_watts, 0.01 * loop_ohms));
        assert_eq!(first.graph.elements().unwrap().len(), 3 + 2, "one resistor per element");

        // The RET track's estimate replaced by a measured 10 mΩ.
        let stated = (Stated::Measured, "four-wire meter across the track");
        assert_eq!(power.set_copper(BOARD, RET_TRACK, 0.01, stated).unwrap(), None);
        let again = compile(&project, &input, &power, "R1").unwrap();
        let ret = &again.elements[2];
        assert_eq!(ret.compiled.source, routing::Estimate::Extracted);
        assert_eq!(ret.source, Estimate::Measured);
        assert_eq!(ret.revision, copper_revision(RET_TRACK, 1));
        assert!(close(ret.compiled.ohms, 0.01));
        path.graph = again.graph;
        let Round::Complete(after) = path.retrace(&again.load_at) else {
            panic!("still closes");
        };
        let replaced = 0.03 + track(11.0) + 0.01;
        assert!(close(after.loop_ohms, replaced), "out of the loop resistance");
        assert!(close(after.load_volts, 5.0 - 0.1 * replaced), "out of the voltage drop");
        assert!(close(after.loop_watts, 0.01 * replaced), "out of the heat");
        assert!(after.revisions.contains(&copper_revision(RET_TRACK, 1)));
        assert_eq!(after.returns.len(), 1, "one element where the estimate was");
    }

    /// A load the board does not join to the supply leaves its side open: no fresh verdict.
    #[test]
    fn a_side_on_another_net_is_open() {
        let mut archive =
            lince_ailuros_package::read::Archive::open_path(std::path::Path::new(CARD)).unwrap();
        let (session, _) =
            Session::open(&mut archive, lince_ailuros_package::Limits::DEFAULT).unwrap();
        let file = BoardFile::parse("divider.kicad_pcb", session.bytes_of(BOARD).unwrap()).unwrap();
        let input = BoardInput {
            path: BOARD,
            file: &file,
            revision: RevisionId("test".to_owned()),
        };
        let mut power = PowerRecord::default();
        power
            .set_supply(pin("J1.1"), pin("J1.3"), 5.0, "bench supply display")
            .unwrap();
        power
            .declare_load(pin("R1.1"), pin("R1.2"), 0.1, None, "the divider's design")
            .unwrap();
        let open = compile(session.project(), &input, &power, "R1").unwrap();
        assert!(open.elements.is_empty());
        assert_eq!(open.open.len(), 1);
        assert!(open.open[0].contains("nets SENSE and RET"), "{:?}", open.open);
    }
}
