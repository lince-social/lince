//! The Sheet and Protoboard reading over one selected `lince_ecad::Document` (Workspace stage
//! 066; Ailuros 10, "Draw and revise a circuit").
//!
//! General selection and comparison have moved out of this file into [`graph`], which is free
//! functions over `lince_ecad` types with no `World` and no `ItemId` in any signature, so the
//! Ailuros Project Castle, this bench and the driver cases all call the same code. What is left
//! here is the **view**: it binds the three objects together, formats the two readings and
//! reports findings.
//!
//! Two things this view must not do, and does not:
//!
//! - **It never silently edits the circuit.** Every accessor in [`graph`] takes `&Document` and
//!   `&Prototype`. The only way to change wiring is an explicit
//!   [`lince_ecad::prototype::Command`] through [`lince_ecad::prototype::Prototype::accept`].
//! - **It never reports one partition as the other.** The intended net and the actual strip are
//!   two separately labelled readings, side by side, and are compared only by persistent pin
//!   identity.
//!
//! The bench keeps two regressions. **B43** — `crates/ecad/tests/fixtures/b43.json`, six
//! placements, twelve terminals, five nets — is saved, reopened and compared with a circuit
//! specified by hand apart from it, its displayed crossings are shown to join nothing, U1 pin 4
//! is followed through the reopen, then disconnected, a stale edit is refused and the
//! disconnection is undone as a new revision. The **divider** of Ailuros 10 is built twice, once
//! as a sheet and once as a prototype, their three groups compared by pin identity, and W2 is
//! moved to the wrong row so that the short and the missing connection both appear while the
//! sheet stays untouched.

pub mod fixture;
pub mod graph;

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::{vocab::ItemId, world::World};
use lince_controls::look;
use lince_ecad::wiring::Fault;
use lince_ecad::{Design, Document, Pin, Point};

use crate::driver::experiment::Which;
use graph::{Bound, pin_text, wire_crossings};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Named nets";

const B43: &[u8] = include_bytes!("../../../ecad/tests/fixtures/b43.json");

/// The independent circuit for B43: each net's name and its terminals as (instance label, symbol
/// pin). It is written out by hand here so that the saved graph is compared with a specification
/// that does not come from it.
const CIRCUIT: [(&str, &[(&str, &str)]); 5] = [
    ("VCC", &[("J1", "1"), ("U1", "1")]),
    ("GND", &[("J1", "2"), ("U1", "2"), ("D1", "2")]),
    ("STIM", &[("S1", "1"), ("U1", "3")]),
    ("TIMER", &[("U1", "4"), ("Q1", "1")]),
    ("DRIVE", &[("Q1", "2"), ("D1", "1"), ("J2", "1")]),
];

/// U1's pin 4, the terminal B43's selection test follows.
const U1_4: Pin = Pin {
    instance: 3,
    terminal: 4,
};

fn mm(p: Point) -> String {
    format!("({:.3}, {:.3}) mm", p[0] as f64 / 1e6, p[1] as f64 / 1e6)
}

/// The open session's own sheet and bench, bound for the Castle's reading: the sheet's projection
/// as the document, and the prototype the bench states over it
/// ([`crate::driver::ailuros_project::circuit::bound`], cached by project and session turn). A
/// project with no bench, or one that does not bind, still reads As drawn, and says why the other
/// two readings are unavailable. Nothing built in stands in for the builder's design: that
/// is [`divider_bound`], test and bench input only.
pub(crate) fn session_bound(
    project: &str,
    turn: u64,
    session: &lince_ailuros_project::session::Session,
) -> Result<Bound, String> {
    let circuit = crate::driver::ailuros_project::circuit::bound(project, turn, session);
    let circuit = match &*circuit {
        Ok(circuit) => circuit,
        Err(why) => return Err(format!("the project's sheet does not read: {why}")),
    };
    let projection = circuit
        .projection
        .as_ref()
        .map_err(|why| format!("the project's sheet does not project: {why}"))?;
    let document = projection.document.clone();
    Ok(match &circuit.prototype {
        Some(Ok((prototype, _))) => Bound::new(document, prototype.clone()),
        Some(Err(why)) => Bound::sheet_only(
            document,
            format!("the project's bench does not bind to its sheet: {why}"),
        ),
        None => Bound::sheet_only(document, "the project has no bench yet".to_owned()),
    })
}

/// The divider's sheet and bench bound together: the Named nets bench's input and the unit
/// tests', never a Castle reading.
pub fn divider_bound() -> Result<Bound, String> {
    let document = fixture::divider()?;
    let prototype = fixture::divider_bench(&document)?;
    Ok(Bound::new(document, prototype))
}

/// The divider's sheet with W2 moved to the wrong row on the bench alone.
pub fn divider_bound_wrong_row() -> Result<Bound, String> {
    let document = fixture::divider()?;
    let prototype = fixture::divider_bench_wrong_row(&document)?;
    Ok(Bound::new(document, prototype))
}

/// B43 saved, reopened and compared with the independent circuit, as lines.
fn b43_lines(out: &mut Vec<String>) -> Result<bool, String> {
    let mut doc = Document::reopen(B43).map_err(|e| format!("fixture B43 did not open: {e}"))?;
    let reopened = doc
        .save()
        .and_then(|bytes| Document::reopen(&bytes))
        .map_err(|e| format!("the saved design did not reopen: {e}"))?;
    let saved = reopened.design();
    out.push(format!(
        "Fixture B43 saved and reopened · revision {} · {} instances · {} named nets · {} wires",
        reopened.revision(),
        saved.instances.len(),
        saved.nets.len(),
        saved.wires.len()
    ));

    // Every net of the saved graph against the independent circuit, through the moved-out
    // partition builder.
    let partition = graph::sheet_partition(&reopened);
    let mut matching = 0;
    let mut terminals = 0;
    for (name, pins) in CIRCUIT {
        let expected: BTreeSet<(String, String)> = pins
            .iter()
            .map(|(i, p)| (i.to_string(), p.to_string()))
            .collect();
        let found: Option<BTreeSet<(String, String)>> = partition
            .names
            .iter()
            .find(|(_, n)| n.as_str() == name)
            .map(|(&i, _)| {
                partition.groups[i]
                    .iter()
                    .filter_map(|&p| split_name(saved, p))
                    .collect()
            });
        let same = found.as_ref() == Some(&expected);
        matching += usize::from(same);
        terminals += expected.len();
        let shown: Vec<String> = found
            .unwrap_or_default()
            .iter()
            .map(|(i, p)| format!("{i}.{p}"))
            .collect();
        out.push(format!(
            "{name} · {} · {}",
            shown.join(", "),
            if same {
                "as specified"
            } else {
                "differs from the specification"
            }
        ));
    }
    let graph_equals = matching == CIRCUIT.len() && partition.groups.len() == CIRCUIT.len();
    out.push(format!(
        "Saved net graph {} the independent circuit: {matching} of {} nets, {terminals} terminals",
        if graph_equals {
            "equals"
        } else {
            "differs from"
        },
        CIRCUIT.len()
    ));

    // Displayed wires that cross without a junction join nothing.
    let crossings = wire_crossings(saved);
    let apart = crossings.iter().filter(|c| !c.joined).count();
    for c in &crossings {
        let name = |net: lince_ecad::Id| {
            saved
                .nets
                .get(&net)
                .map_or("an unnamed net".to_string(), |n| n.name.clone())
        };
        let nets = [c.wires[0], c.wires[1]].map(|w| saved.wires.get(&w).map(|x| x.net));
        out.push(format!(
            "Wires {} ({}) and {} ({}) cross at {} without a junction: {}",
            c.wires[0],
            nets[0].map_or_else(|| "an unknown net".to_string(), name),
            c.wires[1],
            nets[1].map_or_else(|| "an unknown net".to_string(), name),
            mm(c.at),
            if c.joined {
                "the nets are joined"
            } else {
                "the nets stay apart"
            }
        ));
    }

    // A selected terminal followed through the reopen.
    let net_name = |d: &Design, net: Option<lince_ecad::Id>| {
        net.and_then(|n| d.nets.get(&n))
            .map_or("no net".to_string(), |n| n.name.clone())
    };
    let before = doc.design().select(U1_4);
    let after = saved.select(U1_4);
    let followed = before.is_some() && before == after;
    if let Some(s) = &after {
        out.push(format!(
            "Selected U1 pin {} · pad {} · model pin {} · net {} · schematic {} · board {} · {}",
            s.symbol_pin,
            s.footprint_pad,
            s.model_pin.unwrap_or("none"),
            net_name(saved, s.net),
            mm(s.schematic_at),
            mm(s.board_at),
            if followed {
                "the same after reopen"
            } else {
                "changed by the reopen"
            }
        ));
    }

    // Disconnected, a stale edit refused, the disconnection undone as a new revision.
    let revision = doc.revision();
    let mut undone = false;
    match doc.edit(revision, |d| {
        d.disconnect(U1_4);
        Ok(())
    }) {
        Ok(previous) => {
            let gone = net_name(doc.design(), doc.design().select(U1_4).and_then(|s| s.net));
            let stale = doc.edit(revision, |d| d.connect(U1_4, 4)).is_err();
            let next = doc.revision();
            let restored = doc
                .edit(next, |d| {
                    *d = previous;
                    Ok(())
                })
                .is_ok();
            let again = net_name(doc.design(), doc.design().select(U1_4).and_then(|s| s.net));
            undone = gone == "no net" && stale && restored && again == "TIMER";
            out.push(format!(
                "Disconnected U1 pin 4: {gone} · an edit on revision {revision} {} · undone: {again} (revision {})",
                if stale { "refused as stale" } else { "accepted" },
                doc.revision()
            ));
        }
        Err(e) => out.push(format!("Disconnecting U1 pin 4 was refused: {e}")),
    }

    Ok(graph_equals && apart > 0 && followed && undone)
}

/// A terminal as (instance label, symbol pin).
fn split_name(d: &Design, pin: Pin) -> Option<(String, String)> {
    let inst = d.instances.get(&pin.instance)?;
    let terminal = d.parts.get(&inst.part)?.terminals.get(&pin.terminal)?;
    Some((inst.label.clone(), terminal.pin.clone()))
}

/// The divider built twice and compared by pin identity, as lines.
fn divider_lines(out: &mut Vec<String>) -> Result<bool, String> {
    let bound = divider_bound()?;
    let design = bound.document.design();
    let intended = bound.intended();
    let realized = bound.realized()?;
    out.push(format!(
        "Divider · {} · {}",
        intended.source,
        intended.text(design)
    ));
    out.push(format!(
        "Divider · {} · {}",
        realized.source,
        realized.text(design)
    ));
    let as_built = graph::compare(&intended, &realized);
    out.push(format!(
        "Three groups compared by pin identity: {}",
        if as_built.is_empty() {
            "every terminal keeps its neighbours".to_string()
        } else {
            format!("{} terminals differ", as_built.len())
        }
    ));

    // The deliberate wrong row, on the bench alone.
    let wrong = divider_bound_wrong_row()?;
    let moved = wrong.realized()?;
    let differences = graph::compare(&intended, &moved);
    let pins: Vec<String> = differences
        .iter()
        .map(|d| pin_text(design, d.pin))
        .collect();
    out.push(format!(
        "W2 moved to {} · {} · differs at {}",
        fixture::WRONG_ROW,
        moved.text(design),
        if pins.is_empty() {
            "nothing".to_string()
        } else {
            pins.join(", ")
        }
    ));
    let comparison = wrong.comparison()?;
    let mut short = 0;
    let mut open = 0;
    for finding in &comparison.findings {
        let ends: Vec<String> = graph::traced_endpoints(&comparison, finding)
            .into_iter()
            .map(|p| pin_text(design, p))
            .collect();
        let contacts: Vec<String> = graph::discrepancy_contacts(&comparison, finding)
            .into_iter()
            .map(|(p, hole)| {
                format!(
                    "{} at {}",
                    pin_text(design, p),
                    hole.unwrap_or_else(|| "no contact".to_string())
                )
            })
            .collect();
        match finding.kind {
            Fault::Short => short += 1,
            Fault::Open => open += 1,
            Fault::UnassignedContact => (),
        }
        out.push(format!(
            "{:?} · terminals {} · sockets {}",
            finding.kind,
            ends.join(", "),
            contacts.join(", ")
        ));
    }
    out.push(format!(
        "The sheet is unchanged by the observation: revision {} before and after",
        wrong.document.revision()
    ));
    let stranded = differences
        .iter()
        .any(|d| d.pin == fixture::R1_2 && d.joined.is_empty() && d.missing.len() == 2);
    let vin_untouched = !differences
        .iter()
        .any(|d| d.pin == fixture::J1_1 || d.pin == fixture::R1_1);
    Ok(as_built.is_empty()
        && differences.len() == 5
        && stranded
        && vin_untouched
        && short > 0
        && open > 0
        && wrong.document.revision() == bound.document.revision())
}

/// "Named nets": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let mut out = Vec::new();
    let b43 = match b43_lines(&mut out) {
        Ok(ok) => ok,
        Err(why) => return (format!("Named nets: {why}"), out),
    };
    let divider = match divider_lines(&mut out) {
        Ok(ok) => ok,
        Err(why) => return (format!("Named nets: the divider did not build: {why}"), out),
    };
    let status = if b43 && divider {
        "Named nets: the saved graph equals the independent circuit, a crossing without a junction joins nothing, U1 pin 4 is followed through the reopen and its disconnection undone; the divider's three groups match by pin identity and the wrong row shows the short and the missing connection without editing the sheet"
            .to_string()
    } else {
        "Named nets: outside its checks (see the lines)".to_string()
    };
    (status, out)
}

/// `Terminal groups` of the session's own design, as the selected implementation reads it.
fn groups_text(
    project: &str,
    turn: u64,
    session: &lince_ailuros_project::session::Session,
    which: Which,
) -> String {
    match session_bound(project, turn, session) {
        Ok(bound) => match bound.partition(which) {
            Ok(p) => format!("{} · {} group(s) · {}", p.source, p.groups.len(), p.text(bound.document.design())),
            Err(why) => format!("{which} is unavailable: {why}"),
        },
        Err(why) => format!("unavailable: {why}"),
    }
}

/// The Sheet/Protoboard reading, mountable in the Ailuros Project Castle.
///
/// It exposes the control names of the Castle contract that belong to selection and comparison:
/// the input `Contact`, the button `Compare wiring`, and the labels `Selected object`,
/// `Terminal groups` and `Check findings`. Which implementation `Terminal groups` reports is read
/// from `which`, the signal the `As drawn` / `As wired` / `As routed` buttons set, so that only
/// one component owns those three buttons.
///
/// **The builder's design.** Both read the open session's own sheet and bench as they stand at
/// its current turn ([`session_bound`]): an edit of either changes them at the next turn. The
/// built-in divider is never shown here.
///
/// **One selection.** `Compare wiring` selects the compared contact for the whole session
/// (`Shared::select`), so the bench drawings ring it and the sheet's tools act on it; a contact
/// selected anywhere else (a finding, the Inspector, another view) is compared and shown here.
pub(crate) fn view(
    w: &mut World,
    item: ItemId,
    parent: NodeIdx,
    shared: Rc<crate::driver::ailuros_project::Shared>,
    which: Signal<Which>,
) -> NodeIdx {
    let project = shared.project.clone();
    let body = look::column(w, parent, look::CASTLE_GAP);
    let selected = w.signal(Arc::<str>::from("no terminal selected"));
    let groups = w.signal(Arc::<str>::from("no implementation resolved"));
    let findings = w.signal(Arc::<str>::from("not compared"));

    // The groups of the selected implementation of the session's own design, recomputed when the
    // implementation changes or the session moves.
    let sh = shared.clone();
    w.effect(move |w| {
        let which = w.get(which);
        let turn = w.get(sh.turn);
        let text = groups_text(&sh.project.0, turn, &sh.session.borrow(), which);
        w.set(groups, Arc::from(text));
    });

    // The comparison at one contact of the session's own design: what `Selected object` and
    // `Check findings` say of it.
    let sh = shared.clone();
    let compare = Rc::new(move |w: &mut World, hole: &str| {
        let hole = hole.to_owned();
        {
            let turn = w.peek(sh.turn).unwrap_or_default();
            let built = session_bound(&sh.project.0, turn, &sh.session.borrow());
            let bound = match &built {
                Ok(bound) => bound,
                Err(why) => {
                    w.set(selected, Arc::from(format!("contact {hole} · unavailable: {why}")));
                    w.set(findings, Arc::from(format!("unavailable: {why}")));
                    return;
                }
            };
            let design = bound.document.design();
            match bound.at_contact(&hole) {
                Ok(pin) => {
                    let object = graph::object_ref(&project, design, pin);
                    let at = graph::contact_ref(&project, &hole);
                    w.set(selected, Arc::from(format!("{object} · seated at {at}")));
                    match bound.read(w.get(which), pin) {
                        Ok(reading) => {
                            let [a, b] = reading.lines(design);
                            w.set(
                                findings,
                                Arc::from(format!(
                                    "{a} | {b} | {}",
                                    if reading.agree() {
                                        "the two agree".to_string()
                                    } else {
                                        "the two differ; observing it changes nothing".to_string()
                                    }
                                )),
                            );
                        }
                        Err(why) => w.set(findings, Arc::from(why)),
                    }
                }
                Err(why) => {
                    w.set(selected, Arc::from(format!("contact {hole} · {why}")));
                    w.set(findings, Arc::from("no terminal at that contact"));
                }
            }
        }
    });

    // A contact selected anywhere in the session is compared here, once per contact and session
    // turn: an edit of the sheet or the bench compares it again.
    {
        let (follow, sh) = (compare.clone(), shared.clone());
        let last = Rc::new(std::cell::RefCell::new((String::new(), u64::MAX)));
        w.effect(move |w| {
            let turn = w.get(sh.turn);
            let hole = match sh.selected().map(|object| object.key) {
                Some(lince_ailuros_project::objects::ObjectKey::Contact { hole }) => hole,
                _ => return,
            };
            let now = (hole, turn);
            if *last.borrow() == now {
                return;
            }
            last.borrow_mut().clone_from(&now);
            w.untrack(|w| follow(w, &now.0));
        });
    }

    if !w.is_inert(item) {
        let row = look::row(w, body, 4.);
        let contact = look::input(
            w,
            row,
            LayoutStyle::default().w(Sizing::Fixed(90.)),
            "Contact",
            "A2",
            32,
        );
        let (go, sh) = (compare.clone(), shared.clone());
        look::button(w, row, "Compare wiring", move |w| {
            let hole = look::field_text(w, contact);
            go(w, &hole);
            // The compared contact is the session's one selection.
            sh.select(w, Some(graph::contact_ref(&sh.project, &hole)));
        });
    }
    // Selectable text: each takes the focus and copies with Ctrl+C, readable without the drawing.
    use crate::driver::ailuros_project::value;
    value(w, body, "Selected object", move |w| w.get(selected));
    value(w, body, "Terminal groups", move |w| w.get(groups));
    value(w, body, "Check findings", move |w| w.get(findings));
    body
}

#[cfg(test)]
mod tests {
    use super::graph::{compare, discrepancy_endpoints, read};
    use super::*;

    #[test]
    fn the_bench_passes_its_checks() {
        let (status, lines) = bench();
        assert!(
            status.starts_with("Named nets: the saved graph equals"),
            "{status}\n{}",
            lines.join("\n")
        );
    }

    #[test]
    fn b43_stays_the_regression_with_five_nets_and_twelve_terminals() {
        let document = Document::reopen(B43).expect("fixture B43 opens");
        let partition = graph::sheet_partition(&document);
        assert_eq!(partition.groups.len(), 5);
        assert_eq!(partition.terminals(), 12);
        assert_eq!(document.design().instances.len(), 6);
        assert_eq!(partition.name_of(U1_4), Some("TIMER"));
    }

    #[test]
    fn the_divider_realizes_its_three_intended_groups_by_pin_identity() {
        let bound = divider_bound().expect("the divider builds");
        let intended = bound.intended();
        let realized = bound.realized().expect("the bench resolves");
        for (name, pins) in fixture::INTENDED {
            let group: graph::Group = pins.iter().copied().collect();
            assert!(
                intended.groups.contains(&group),
                "{name} is not an intended group"
            );
            assert!(
                realized.groups.contains(&group),
                "{name} is not realized: {:?}",
                realized.groups
            );
        }
        assert_eq!(intended.groups.len(), 3);
        assert_eq!(realized.groups.len(), 3);
        assert!(compare(&intended, &realized).is_empty());
    }

    #[test]
    fn the_wrong_row_shorts_sense_to_ret_strands_r1_2_and_traces_to_both_sockets() {
        let right = divider_bound().expect("the divider builds");
        let wrong = divider_bound_wrong_row().expect("the wrong row builds");
        let intended = right.intended();
        let moved = wrong.realized().expect("the moved bench resolves");
        let differences = compare(&intended, &moved);

        // W1's C6 end on E3 joins row 2 to row 3, so SENSE and RET share one conductor and R1.2
        // is left alone on row 6. VIN is a row away and is untouched.
        assert_eq!(differences.len(), 5);
        let at = |pin| {
            differences
                .iter()
                .find(|d| d.pin == pin)
                .unwrap_or_else(|| panic!("{pin:?} is not reported"))
        };
        let stranded = at(fixture::R1_2);
        assert!(stranded.joined.is_empty());
        assert_eq!(
            stranded.missing,
            graph::Group::from([fixture::J1_2, fixture::R2_1])
        );
        assert_eq!(
            at(fixture::J1_2).joined,
            graph::Group::from([fixture::J1_3, fixture::R2_2])
        );
        assert_eq!(
            at(fixture::J1_3).joined,
            graph::Group::from([fixture::J1_2, fixture::R2_1])
        );
        assert!(
            !differences
                .iter()
                .any(|d| d.pin == fixture::J1_1 || d.pin == fixture::R1_1)
        );

        let comparison = wrong.comparison().expect("the comparison reads");
        // The short and the missing connection are both reported, and never merged.
        let short = comparison
            .findings
            .iter()
            .find(|f| f.kind == Fault::Short)
            .expect("a short is found");
        let open = comparison
            .findings
            .iter()
            .find(|f| f.kind == Fault::Open)
            .expect("a missing connection is found");

        // Both sockets of the short: the SENSE terminals and the RET terminals on one conductor.
        let ends = graph::traced_endpoints(&comparison, short);
        assert_eq!(
            ends,
            vec![fixture::J1_2, fixture::J1_3, fixture::R2_1, fixture::R2_2]
        );
        assert_eq!(ends, discrepancy_endpoints(short));
        let contacts = graph::discrepancy_contacts(&comparison, short);
        assert!(
            contacts.iter().all(|(_, hole)| hole.is_some()),
            "every end of this short sits in a named hole"
        );

        // The missing connection traces to the stranded lead and the terminals it left.
        assert!(graph::traced_endpoints(&comparison, open).contains(&fixture::R1_2));
    }

    #[test]
    fn observing_the_wrong_row_never_edits_the_sheet() {
        let wrong = divider_bound_wrong_row().expect("the wrong row builds");
        let before = wrong.document.revision();
        let _ = wrong.intended();
        let _ = wrong.realized().expect("the bench resolves");
        let _ = wrong.comparison().expect("the comparison reads");
        let _ = wrong
            .read(Which::AsWired, fixture::R1_2)
            .expect("the terminal reads");
        assert_eq!(wrong.document.revision(), before);
    }

    #[test]
    fn a_selected_terminal_reports_its_intended_net_and_actual_strip_separately() {
        let wrong = divider_bound_wrong_row().expect("the wrong row builds");
        let intended = wrong.intended();
        let realized = wrong.realized().expect("the bench resolves");
        let reading = read(&intended, &realized, fixture::R1_2);
        let [a, b] = reading.lines(wrong.document.design());
        assert!(a.starts_with("Intended net SENSE · "), "{a}");
        assert!(b.starts_with("Actual strip "), "{b}");
        assert_ne!(a, b);
        assert!(!reading.agree());
    }

    #[test]
    fn a_crossing_without_a_junction_joins_nothing() {
        let document = Document::reopen(B43).expect("fixture B43 opens");
        let crossings = wire_crossings(document.design());
        assert!(!crossings.is_empty(), "B43 draws crossing wires");
        assert!(crossings.iter().any(|c| !c.joined));
    }

    #[test]
    fn the_routed_partition_comes_from_copper_alone_and_is_refused_without_it() {
        // The Commodity sheet has no board: there is nothing to extract, and that is said rather
        // than shown as an empty partition beside the other two.
        let bench = divider_bound().expect("the divider builds");
        let why = bench.routed().expect_err("there is no copper");
        assert!(why.contains("no copper is authored"), "{why}");
        assert!(
            bench
                .partitions()
                .expect("the reader runs")
                .routed
                .is_none(),
            "the reader itself says there is no routed graph"
        );

        // The Custom card is routed, so the third graph exists and comes from copper alone.
        let document = fixture::divider_board().expect("the card builds");
        let prototype = fixture::unseated(&document);
        let board = Bound::new(document, prototype);
        let routed = board.routed().expect("the routed partition resolves");
        assert!(!routed.groups.is_empty());
        assert!(routed.groups.iter().all(|g| !g.is_empty()));
        assert_eq!(routed.source, "As routed");
        // It is a third, independent graph: it is not the sheet's partition wearing a new label.
        assert_ne!(routed.names, board.intended().names);
    }

    #[test]
    fn one_reader_builds_the_realized_graph_the_driver_shows() {
        // `strip_partition` presents what `wiring::partitions` built; it must not drift from it.
        let bound = divider_bound().expect("the divider builds");
        let from_reader = bound.partitions().expect("the reader runs").realized;
        let shown = bound.realized().expect("the bench resolves");
        assert_eq!(shown.groups, from_reader);
        // The intended graph the document-only path builds agrees with the reader's.
        assert_eq!(
            bound.intended().groups,
            bound.partitions().expect("the reader runs").intended
        );
    }

    /// The Castle reads the session's own design, not the built-in divider: the published
    /// divider opened as a builder opens it reads its sheet's groups, and a wire removed from that
    /// sheet by a guarded edit changes them at the next turn.
    #[test]
    fn an_edited_session_design_changes_the_groups() {
        use lince_ailuros_package::Limits;
        use lince_ailuros_package::read::Archive;
        use lince_ailuros_project::session::{Edit, Session};
        use lince_ecad::kicad::edit::{Change, Edit as Kicad, Target};
        use lince_ecad::kicad::sexpr::Source;

        const ARCHIVE: &str = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
        );
        let mut archive = Archive::open_path(std::path::Path::new(ARCHIVE)).expect("opens");
        let mut session = Session::open(&mut archive, Limits::DEFAULT)
            .expect("the archive opens as a project")
            .0;
        let project = "an-edited-session-design";
        let before = groups_text(project, 1, &session, Which::AsDrawn);
        assert!(!before.starts_with("unavailable"), "{before}");

        let (path, bytes) = session
            .sources()
            .iter()
            .find(|(p, _)| p.starts_with("electronics/") && p.ends_with(".kicad_sch"))
            .map(|(p, staged)| (p.clone(), staged.bytes.clone()))
            .expect("the divider has a sheet");
        let name = path.trim_start_matches("electronics/").to_owned();
        let source = Source::parse(&name, &bytes).expect("the sheet parses");
        let wire = source
            .find(&["kicad_sch", "wire"])
            .into_iter()
            .find_map(|index| source.uuid(index).map(str::to_owned))
            .expect("the sheet has a wire");
        let edit = Edit::Sheet(Kicad {
            file: name,
            target: Target::Wire { uuid: wire },
            change: Change::RemoveWire,
        });
        let preview = session.preview(&edit).expect("it previews");
        session.apply(preview).expect("it applies");

        let after = groups_text(project, 2, &session, Which::AsDrawn);
        assert!(!after.starts_with("unavailable"), "{after}");
        assert_ne!(before, after, "the removed wire splits a group");
    }
}
