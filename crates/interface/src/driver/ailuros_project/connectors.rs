//! **Define connector** and **Try replacement** at the selected occurrence (02).
//!
//! `Define connector` writes the selected placement's design connector: its mating frame, its
//! numbered contacts with their roles, every contact's limits and the evidence that states them,
//! and, when a host is named, the host connector it plugs into: all of it one guarded edit of
//! `assembly/connectors.json` through [`apply_edit`](super::apply_edit). Contacts are typed as
//! `1 V5 supply order=2 current=2.00 A range=0..2.00; 2 GND return order=1`: `order` is when the
//! contact makes on mating, and every limit states its unit and the range its source gives.
//!
//! The same edit describes the connector's boundary in its mating frame, metres and degrees:
//! `Fastening points` (`M2 screw at 0.004 0 0 along 0 0 1`), `Occupied volume` and
//! `Removal volume` (`-0.005 -0.002 0 to 0.005 0.002 0.008`), `Load directions`
//! (`0 0 -1 force=20 N range=0..20`) and `Permitted motion` (`slide 0 0 1 0..0.006`). Every
//! limit, of a contact or a load, is stated by the evidence source and revision typed beside it.
//!
//! A contact may state the protocol it speaks, `protocol=i2c/3..6`. `Connector limits` states the
//! whole connector's conditions (`temperature=40 °C range=0..40`: on a host the temperature at the
//! slot, on a candidate the temperature it allows), and `Offers` and `Requires` the capabilities a
//! host provides and a candidate needs, separated by `,`.
//!
//! `Set budget` shares a budget of the selected placement's design among every occupant plugged
//! into it: `Budget port` names the host port (`V5`) and `Budget limit` what it can share
//! (`current=2.00 A range=0..2.00`), stated by the evidence beside it. `Remove budget` removes the
//! budget of that port and quantity. `Shared budgets` adds up, at the selected host, what every
//! occupant draws on each budget: met, violated by how much, or unknown when one draw is not rated.
//!
//! `Describe envelope` gives the selected placement's design the box it fits in, as measured
//! (`Envelope (m)`, the evidence beside it) and whether its `Interior` is `unknown` or
//! `modelled`; a purchased module keeps its inside unknown. `Clear envelope` removes it.
//!
//! `Define adapter` makes the selected placement's design an adapter: a part of its own between a
//! host and a candidate. `Adapter host side` and `Adapter candidate side` name its two connectors,
//! `Adapter mass` its mass (`mass=12 g range=11..13`), `Adapter losses` the drop on every supply it
//! carries, the current it draws itself and the power it dissipates (`drop=0.05 V range=0..0.05
//! current=0.02 A range=0..0.02`), `Adapter delay` the delay it adds to every timing
//! (`delay=1 µs range=0..1`) and `Failure modes` how it can fail, separated by `,`. Its space is
//! its design's envelope, which must be described first. `Remove adapter` undoes it, and
//! `Adapter` shows what the selected design states as one.
//!
//! `Mates with`, `Candidate` and `Through adapter` name a placement by its number, or by the name
//! of a design placed once.
//!
//! `Try replacement` compares the design of the `Candidate` placement with the host connector the
//! selected occurrence is plugged into, and lists every condition met, violated and unverified
//! with both endpoints, counted apart for physical connections and for the messages they carry,
//! and adds up again every budget the host shares with the candidate in place. Every occupant
//! plugged into the selected occurrence is compared with the candidate as its new host, and the
//! functions the unmet conditions take away are listed: a contact that carries messages, or all
//! of a connector. With `Through adapter`, the candidate is tried through that adapter placement:
//! its drop, own current and delay carried to the host, its mating with the candidate, its draw
//! on every shared budget and its failure modes, unverified.
//! `Select failed endpoints` selects the host's end of the first failed
//! condition and pins the candidate's beside it, so every view of the session shows both.
//! `Save proposal` keeps the trial in the project without fitting it: no placement, unit or
//! mating changes.
//!
//! `Preview replacement`, `Adopt replacement` and `Restore previous configuration` replace the
//! selected occurrence by the `Candidate` for real, as a design change ([`replacement`]): every
//! change to the assembly, wiring, software, calibration and service steps shown together first,
//! a split or reassigned contact mapped explicitly in `Contact mapping`, and the previous
//! configuration kept to restore.
//!
//! `Place new design` adds a design alternative of its own, placed once and selected, so a host
//! and the parts tried on it can be told apart.
//!
//! Placements are numbered from 1 in the order of their identities, as `Select placement` counts
//! them.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::Error;
use lince_ailuros_project::connectors::{
    self, Adapter, Budget, Change, Connector, Connectors, Envelope, Evidence, Exact, Frame, Gender,
    Interior, Layer, Mating, Mechanics, Terms, Trial, Verdict,
};
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::scene::parse_decimal;
use lince_ailuros_project::session::{Edit, Session};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_scene::doc::{Decimal, Document};
use lince_scene::ids::SlotId;

use super::{Castle, NO_PROJECT, Shared, apply_edit, caption, group, placements};

mod replacement;

/// One labelled input in a column of its own.
fn field(w: &mut World, row: NodeIdx, name: &str, width: f32, max: usize) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, name);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        "",
        max,
    )
}

/// What `Define connector` reads.
#[derive(Clone, Copy)]
struct Form {
    name: NodeIdx,
    gender: NodeIdx,
    keyed: NodeIdx,
    origin: [NodeIdx; 3],
    turn: [NodeIdx; 3],
    contacts: NodeIdx,
    fastenings: NodeIdx,
    occupied: NodeIdx,
    removal: NodeIdx,
    loads: NodeIdx,
    motion: NodeIdx,
    conditions: NodeIdx,
    offers: NodeIdx,
    requires: NodeIdx,
    source: NodeIdx,
    revision: NodeIdx,
    host: NodeIdx,
    host_connector: NodeIdx,
}

/// The editor.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Connectors");
    {
        let v = view.clone();
        look::status(w, section, "Occurrence connectors", move |w| {
            connectors_text(w, &v)
        });
    }
    // A design alternative to define a connector on: its own design, placed once.
    let row = look::wrap_row(w, section);
    let design_name = field(w, row, "Design name", 140., 64);
    {
        let v = view.clone();
        look::button(w, row, "Place new design", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, design_name).trim().to_owned();
            match placements::place_design(&shared, &typed) {
                Ok(slot) => {
                    let named = placements::name_of(shared.session.borrow().scene(), slot);
                    if let Ok(object) = ObjectRef::new(
                        shared.project.clone(),
                        Vec::new(),
                        Discipline::Assembly,
                        ObjectKey::Placement(slot),
                    ) {
                        shared.select(w, Some(object));
                    }
                    v.say(w, format!("Placed {named}, a design of its own, and selected it."));
                }
                Err(why) => v.say(w, why),
            }
        });
    }
    let row = look::wrap_row(w, section);
    let name = field(w, row, "Connector name", 80., 32);
    let gender = field(w, row, "Connector gender", 80., 8);
    let keyed = field(w, row, "Keyed", 60., 4);
    let row = look::wrap_row(w, section);
    let origin = ["Frame x (m)", "Frame y (m)", "Frame z (m)"].map(|n| field(w, row, n, 80., 24));
    let turn = ["Frame turn x (°)", "Frame turn y (°)", "Frame turn z (°)"]
        .map(|n| field(w, row, n, 80., 24));
    let row = look::wrap_row(w, section);
    let contacts = field(w, row, "Contacts", 420., 2048);
    caption(
        w,
        section,
        "For a powered-down swap, state a contact’s own drive with source=200 mV range=-100..300. On the host, give unpowered and isolation limits in volts with both signed bounds.",
    );
    // The boundary in the mating frame: fastening, volumes, loads and motion.
    let row = look::wrap_row(w, section);
    let fastenings = field(w, row, "Fastening points", 420., 1024);
    let row = look::wrap_row(w, section);
    let occupied = field(w, row, "Occupied volume (m)", 260., 1024);
    let removal = field(w, row, "Removal volume (m)", 260., 1024);
    let row = look::wrap_row(w, section);
    let loads = field(w, row, "Load directions", 420., 1024);
    let row = look::wrap_row(w, section);
    let motion = field(w, row, "Permitted motion", 420., 1024);
    // The whole connector's conditions and the capabilities it offers or requires.
    let row = look::wrap_row(w, section);
    let conditions = field(w, row, "Connector limits", 260., 1024);
    let offers = field(w, row, "Offers", 180., 1024);
    let requires = field(w, row, "Requires", 180., 1024);
    let row = look::wrap_row(w, section);
    let source = field(w, row, "Evidence source", 200., 128);
    let revision = field(w, row, "Evidence revision", 60., 6);
    let host = field(w, row, "Mates with", 140., 64);
    let host_connector = field(w, row, "Mates with connector", 80., 32);
    let form = Form {
        name,
        gender,
        keyed,
        origin,
        turn,
        contacts,
        fastenings,
        occupied,
        removal,
        loads,
        motion,
        conditions,
        offers,
        requires,
        source,
        revision,
        host,
        host_connector,
    };
    {
        let v = view.clone();
        look::button(w, row, "Define connector", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = read_form(w, &form);
            let built = define(&shared.session.borrow(), selected(&shared), &typed);
            match built {
                Ok(edit) => apply_edit(w, &v, &shared, "Define connector", edit),
                Err(why) => v.say(w, format!("Define connector was refused: {why}")),
            }
        });
    }
    // The design's envelope, stated by the same evidence.
    let row = look::wrap_row(w, section);
    let envelope = field(w, row, "Envelope (m)", 260., 256);
    let interior = field(w, row, "Interior", 80., 16);
    {
        let v = view.clone();
        look::button(w, row, "Describe envelope", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = |n: NodeIdx| look::field_text(w, n).trim().to_owned();
            let typed = (
                text(envelope),
                text(interior),
                text(form.source),
                text(form.revision),
            );
            let built = describe_envelope(&shared.session.borrow(), selected(&shared), &typed);
            match built {
                Ok(edit) => apply_edit(w, &v, &shared, "Describe envelope", edit),
                Err(why) => v.say(w, format!("Describe envelope was refused: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Clear envelope", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let design = {
                let session = shared.session.borrow();
                selected(&shared)
                    .and_then(|slot| session.scene().placements.get(&slot).map(|p| p.definition))
            };
            match design {
                Some(design) => apply_edit(
                    w,
                    &v,
                    &shared,
                    "Clear envelope",
                    Edit::Connector(Change::ClearEnvelope { design }),
                ),
                None => v.say(
                    w,
                    "Clear envelope was refused: select the placement whose design has it",
                ),
            }
        });
    }
    // A budget the selected placement's design shares among its occupants.
    let row = look::wrap_row(w, section);
    let budget_port = field(w, row, "Budget port", 80., 128);
    let budget_limit = field(w, row, "Budget limit", 260., 256);
    {
        let v = view.clone();
        look::button(w, row, "Set budget", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = |n: NodeIdx| look::field_text(w, n).trim().to_owned();
            let typed = (
                text(budget_port),
                text(budget_limit),
                text(form.source),
                text(form.revision),
            );
            let built = set_budget(&shared.session.borrow(), selected(&shared), &typed);
            match built {
                Ok(edit) => apply_edit(w, &v, &shared, "Set budget", edit),
                Err(why) => v.say(w, format!("Set budget was refused: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Remove budget", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let port = look::field_text(w, budget_port).trim().to_owned();
            let limit = look::field_text(w, budget_limit);
            let quantity = limit
                .trim()
                .split_once('=')
                .map_or_else(|| limit.trim().to_owned(), |(q, _)| q.to_owned());
            let design = {
                let session = shared.session.borrow();
                selected(&shared)
                    .and_then(|slot| session.scene().placements.get(&slot).map(|p| p.definition))
            };
            match design {
                Some(design) => apply_edit(
                    w,
                    &v,
                    &shared,
                    "Remove budget",
                    Edit::Connector(Change::RemoveBudget {
                        design,
                        port,
                        quantity,
                    }),
                ),
                None => v.say(
                    w,
                    "Remove budget was refused: select the placement whose design shares it",
                ),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Shared budgets", move |w| budgets_text(w, &v));
    }
    adapter_controls(w, section, view, form);
    let chosen: Signal<Option<Tried>> = w.signal(None);
    let row = look::wrap_row(w, section);
    let candidate = field(w, row, "Candidate", 140., 64);
    let through = field(w, row, "Through adapter", 140., 64);
    {
        let v = view.clone();
        look::button(w, row, "Try replacement", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, candidate);
            let typed_through = look::field_text(w, through).trim().to_owned();
            let tried = {
                let session = shared.session.borrow();
                let doc = session.scene();
                let adapter = if typed_through.is_empty() {
                    Ok(None)
                } else {
                    placements::find(doc, &typed_through).map(Some)
                };
                adapter.and_then(|adapter| {
                    placements::find(doc, &typed)
                        .map(|slot| (slot, adapter))
                        .and_then(|tried| {
                            run_trial(&session, selected(&shared), tried).map(|_| tried)
                        })
                })
            };
            match tried {
                Ok(tried) => {
                    w.set(chosen, Some(tried));
                    v.say(w, "Try replacement: nothing was fitted; the conditions are listed.");
                }
                Err(why) => {
                    w.set(chosen, None);
                    v.say(w, format!("Try replacement was refused: {why}"));
                }
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Save proposal", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(tried) = w.get(chosen) else {
                return v.say(w, "Save proposal: try a replacement first.");
            };
            let tried = run_trial(&shared.session.borrow(), selected(&shared), tried);
            match tried {
                Ok(trial) => apply_edit(
                    w,
                    &v,
                    &shared,
                    "Save proposal (nothing fitted)",
                    Edit::Connector(Change::Propose(trial.proposal())),
                ),
                Err(why) => v.say(w, format!("Save proposal was refused: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Select failed endpoints", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(tried) = w.get(chosen) else {
                return v.say(w, "Select failed endpoints: try a replacement first.");
            };
            let tried = run_trial(&shared.session.borrow(), selected(&shared), tried);
            let trial = match tried {
                Ok(trial) => trial,
                Err(why) => return v.say(w, format!("Select failed endpoints: {why}")),
            };
            let Some(failed) = trial.violated().next().cloned() else {
                return v.say(w, "No condition failed, so there is no endpoint to select.");
            };
            let host = endpoint(&shared, &failed.host);
            let candidate = endpoint(&shared, &failed.candidate);
            match (host, candidate) {
                (Ok(host), Ok(candidate)) => {
                    *shared.pinned.borrow_mut() = Some(candidate);
                    shared.select(w, Some(host));
                    v.say(
                        w,
                        format!(
                            "Selected the host's end of {} and pinned the candidate's beside it.",
                            failed.what
                        ),
                    );
                }
                (Err(e), _) | (_, Err(e)) => v.say(w, words(e)),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Replacement conditions", move |w| {
            trial_text(w, &v, chosen, false)
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Failed endpoints", move |w| {
            trial_text(w, &v, chosen, true)
        });
    }
    replacement::controls(w, section, view, candidate, through);
}

/// The form's text, field by field.
struct Typed {
    name: String,
    gender: String,
    keyed: String,
    origin: [String; 3],
    turn: [String; 3],
    contacts: String,
    fastenings: String,
    occupied: String,
    removal: String,
    loads: String,
    motion: String,
    conditions: String,
    offers: String,
    requires: String,
    source: String,
    revision: String,
    host: String,
    host_connector: String,
}

fn read_form(w: &World, form: &Form) -> Typed {
    let text = |n: NodeIdx| look::field_text(w, n).trim().to_owned();
    Typed {
        name: text(form.name),
        gender: text(form.gender),
        keyed: text(form.keyed),
        origin: form.origin.map(text),
        turn: form.turn.map(text),
        contacts: text(form.contacts),
        fastenings: text(form.fastenings),
        occupied: text(form.occupied),
        removal: text(form.removal),
        loads: text(form.loads),
        motion: text(form.motion),
        conditions: text(form.conditions),
        offers: text(form.offers),
        requires: text(form.requires),
        source: text(form.source),
        revision: text(form.revision),
        host: text(form.host),
        host_connector: text(form.host_connector),
    }
}

/// The selected placement, if the selection names one.
fn selected(shared: &Shared) -> Option<SlotId> {
    match shared.selected()?.key {
        ObjectKey::Placement(slot) => Some(slot),
        _ => None,
    }
}

/// The edit `Define connector` sends: the connector of the selected placement's design and,
/// when a host is named, its mating, together.
fn define(session: &Session, at: Option<SlotId>, typed: &Typed) -> Result<Edit, String> {
    let doc = session.scene();
    let slot = at.ok_or("select the placement whose design carries the connector")?;
    let design = doc
        .placements
        .get(&slot)
        .map(|p| p.definition)
        .ok_or("the selected placement is not in the design")?;
    let gender = Gender::parse(&typed.gender)
        .ok_or_else(|| format!("gender {:?} is neither plug nor socket", typed.gender))?;
    let keyed = match typed.keyed.as_str() {
        "yes" => true,
        "no" => false,
        other => return Err(format!("Keyed is {other:?}; write yes or no")),
    };
    let exact = |what: &str, text: &str| -> Result<Exact, String> {
        parse_decimal(text)
            .map(Exact)
            .ok_or_else(|| format!("{what} {text:?} is not an exact number"))
    };
    let mut origin = [Exact(Decimal {
        mantissa: 0,
        scale: 0,
    }); 3];
    let mut turn = origin;
    for axis in 0..3 {
        origin[axis] = exact("the frame origin", &typed.origin[axis])?;
        turn[axis] = exact("the frame turn", &typed.turn[axis])?;
    }
    // Evidence is stated, never defaulted: with no source, a typed limit is refused by name.
    let evidence = if typed.source.is_empty() {
        Evidence {
            source: String::new(),
            revision: 0,
        }
    } else {
        Evidence {
            source: typed.source.clone(),
            revision: typed
                .revision
                .parse::<u32>()
                .ok()
                .filter(|r| *r >= 1)
                .ok_or_else(|| format!("evidence revision {:?} is not from 1", typed.revision))?,
        }
    };
    let contacts = connectors::parse_contacts(&typed.contacts, &evidence).map_err(words)?;
    let mechanics = Mechanics {
        fastenings: connectors::parse_fastenings(&typed.fastenings).map_err(words)?,
        occupied: connectors::parse_blocks(&typed.occupied).map_err(words)?,
        removal: connectors::parse_blocks(&typed.removal).map_err(words)?,
        loads: connectors::parse_loads(&typed.loads, &evidence).map_err(words)?,
        motion: connectors::parse_motion(&typed.motion).map_err(words)?,
    };
    let mut edits = vec![Edit::Connector(Change::Define(Connector {
        design,
        name: typed.name.clone(),
        gender,
        keyed,
        frame: Frame { origin, turn },
        contacts,
        mechanics,
        terms: Terms {
            limits: connectors::parse_limits(&typed.conditions, &evidence).map_err(words)?,
            offers: connectors::parse_capabilities(&typed.offers),
            requires: connectors::parse_capabilities(&typed.requires),
        },
    }))];
    if !typed.host.is_empty() {
        let host = placements::find(doc, &typed.host)?;
        edits.push(Edit::Connector(Change::Mate(Mating {
            occurrence: slot,
            connector: typed.name.clone(),
            host,
            host_connector: typed.host_connector.clone(),
        })));
    }
    Ok(if edits.len() == 1 {
        edits.remove(0)
    } else {
        Edit::Batch(edits)
    })
}

/// The edit `Describe envelope` sends for the selected placement's design, from the typed box,
/// interior, evidence source and revision.
fn describe_envelope(
    session: &Session,
    at: Option<SlotId>,
    (envelope, interior, source, revision): &(String, String, String, String),
) -> Result<Edit, String> {
    let slot = at.ok_or("select the placement whose design the envelope bounds")?;
    let design = session
        .scene()
        .placements
        .get(&slot)
        .map(|p| p.definition)
        .ok_or("the selected placement is not in the design")?;
    let mut blocks = connectors::parse_blocks(envelope).map_err(words)?;
    if blocks.len() != 1 {
        return Err("type one box, x y z to x y z, in metres".to_owned());
    }
    let block = blocks.remove(0);
    let interior = Interior::parse(interior)
        .ok_or_else(|| format!("Interior is {interior:?}; write unknown or modelled"))?;
    if source.is_empty() {
        return Err("name the measurement or drawing that gives it as the evidence source".into());
    }
    let revision = revision
        .parse::<u32>()
        .ok()
        .filter(|r| *r >= 1)
        .ok_or_else(|| format!("evidence revision {revision:?} is not from 1"))?;
    Ok(Edit::Connector(Change::Envelope(Envelope {
        design,
        min: block.min,
        max: block.max,
        interior,
        evidence: Evidence {
            source: source.clone(),
            revision,
        },
    })))
}

/// The edit `Set budget` sends for the selected placement's design, from the typed port, limit,
/// evidence source and revision.
fn set_budget(
    session: &Session,
    at: Option<SlotId>,
    (port, limit, source, revision): &(String, String, String, String),
) -> Result<Edit, String> {
    let slot = at.ok_or("select the host placement whose design shares the budget")?;
    let design = session
        .scene()
        .placements
        .get(&slot)
        .map(|p| p.definition)
        .ok_or("the selected placement is not in the design")?;
    if port.is_empty() {
        return Err("name the host port the budget is on".to_owned());
    }
    if source.is_empty() {
        return Err("name the evidence source that states the budget".to_owned());
    }
    let revision = revision
        .parse::<u32>()
        .ok()
        .filter(|r| *r >= 1)
        .ok_or_else(|| format!("evidence revision {revision:?} is not from 1"))?;
    let evidence = Evidence {
        source: source.clone(),
        revision,
    };
    let mut limits = connectors::parse_limits(limit, &evidence).map_err(words)?;
    if limits.len() != 1 {
        return Err("type one limit, as current=2.00 A range=0..2.00".to_owned());
    }
    Ok(Edit::Connector(Change::Budget(Budget {
        design,
        port: port.clone(),
        limit: limits.remove(0),
    })))
}

/// Every budget the selected placement shares, added up over its occupants.
fn budgets_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let Some(slot) = selected(&shared) else {
        return Arc::from("no placement selected");
    };
    let session = shared.session.borrow();
    let doc = session.scene();
    let set = match Connectors::read_or_empty(session.bytes_of(connectors::PATH)) {
        Ok(set) => set,
        Err(e) => return Arc::from(words(e)),
    };
    let checks = match connectors::shared_budgets(doc, &set, slot) {
        Ok(checks) => checks,
        Err(e) => return Arc::from(words(e)),
    };
    let name = |slot: SlotId| placements::name_of(doc, slot);
    Arc::from(if checks.is_empty() {
        format!("{} shares no budget", name(slot))
    } else {
        checks
            .iter()
            .map(|check| check.describe(&name))
            .collect::<Vec<_>>()
            .join(" · ")
    })
}

/// The trial of `candidate` in place of the selected placement, against the session as it is.
/// A tried candidate placement, and the adapter placement it was tried through.
type Tried = (SlotId, Option<SlotId>);

fn run_trial(
    session: &Session,
    at: Option<SlotId>,
    (candidate, through): Tried,
) -> Result<Trial, String> {
    let replaces = at.ok_or("select the occurrence to replace")?;
    let set = Connectors::read_or_empty(session.bytes_of(connectors::PATH)).map_err(words)?;
    match through {
        None => connectors::trial(session.scene(), &set, replaces, candidate),
        Some(adapter) => {
            connectors::trial_through(session.scene(), &set, replaces, candidate, adapter)
        }
    }
    .map_err(words)
}

/// An endpoint as an object every view can select: its contact's port, or its placement.
fn endpoint(shared: &Shared, end: &connectors::End) -> Result<ObjectRef, Error> {
    let key = match &end.port {
        Some(port) => ObjectKey::Port {
            occurrence: end.occurrence.to_string(),
            port: port.clone(),
        },
        None => ObjectKey::Placement(end.occurrence),
    };
    ObjectRef::new(shared.project.clone(), Vec::new(), Discipline::Assembly, key)
}

/// The selected placement's connectors and what they are plugged into.
fn connectors_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let Some(slot) = selected(&shared) else {
        return Arc::from("no placement selected");
    };
    let session = shared.session.borrow();
    let doc = session.scene();
    let Some(placement) = doc.placements.get(&slot) else {
        return Arc::from("the selection is not in the design");
    };
    let set = match Connectors::read_or_empty(session.bytes_of(connectors::PATH)) {
        Ok(set) => set,
        Err(e) => return Arc::from(words(e)),
    };
    let mut lines: Vec<String> = set
        .of(placement.definition)
        .iter()
        .map(|c| c.describe())
        .collect();
    lines.extend(set.envelope(placement.definition).map(|e| e.describe()));
    lines.extend(set.matings_of(slot).iter().map(|m| {
        format!(
            "{} plugged into {} {}",
            m.connector,
            placements::name_of(doc, m.host),
            m.host_connector
        )
    }));
    Arc::from(if lines.is_empty() {
        format!("{} has no connector", placements::name_of(doc, slot))
    } else {
        lines.join(" · ")
    })
}

/// Every condition of the trial in view, or only the failed ones with both endpoints.
fn trial_text(
    w: &mut World,
    view: &Rc<Castle>,
    chosen: Signal<Option<Tried>>,
    failed: bool,
) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let Some(candidate) = w.get(chosen) else {
        return Arc::from("no replacement tried");
    };
    let session = shared.session.borrow();
    let trial = match run_trial(&session, selected(&shared), candidate) {
        Ok(trial) => trial,
        Err(why) => return Arc::from(why),
    };
    let doc: &Document = session.scene();
    let name = |slot: SlotId| placements::name_of(doc, slot);
    if failed {
        let lines: Vec<String> = trial
            .violated()
            .map(|c| {
                format!(
                    "{}: host {} ✕ candidate {}",
                    c.what,
                    c.host.describe(&name),
                    c.candidate.describe(&name)
                )
            })
            .collect();
        return Arc::from(if lines.is_empty() {
            "none".to_owned()
        } else {
            lines.join("; ")
        });
    }
    let (met, violated, unverified) = trial.counts();
    // Physical connections and the messages they carry, counted apart.
    let layer = |layer: Layer| {
        let count = |v: Verdict| {
            trial
                .conditions
                .iter()
                .filter(|c| c.layer == Some(layer) && c.verdict == v)
                .count()
        };
        format!(
            "{}: {} met, {} violated, {} unverified",
            if layer == Layer::Physical {
                "physical connections"
            } else {
                "messages"
            },
            count(Verdict::Met),
            count(Verdict::Violated),
            count(Verdict::Unverified)
        )
    };
    let each: Vec<String> = trial.conditions.iter().map(|c| c.describe(&name)).collect();
    let lost: Vec<String> = trial.lost.iter().map(|l| l.describe(&name)).collect();
    let lost = if lost.is_empty() {
        "no function lost".to_owned()
    } else {
        format!("functions lost: {}", lost.join("; "))
    };
    // The adapter, as the part it is: its connectors, mass, losses, delay, failure modes and
    // space.
    let through = trial.through.map_or_else(String::new, |slot| {
        let set = Connectors::read_or_empty(session.bytes_of(connectors::PATH)).ok();
        let design = doc.placements.get(&slot).map(|p| p.definition);
        let stated = set.as_ref().zip(design).and_then(|(set, design)| {
            Some(format!(
                "through {} · {} · {}",
                name(slot),
                set.adapter_of(design)?.describe(),
                set.envelope(design)?.describe()
            ))
        });
        format!(" · {}", stated.unwrap_or_else(|| format!("through {}", name(slot))))
    });
    Arc::from(format!(
        "{} in place of {}: {met} met · {violated} violated · {unverified} unverified · {} · {} · \
         {lost}{through} · {}",
        name(trial.candidate),
        name(trial.replaces),
        layer(Layer::Physical),
        layer(Layer::Message),
        each.join("; ")
    ))
}

/// `Define adapter`, `Remove adapter` and what the selected design states as an adapter.
fn adapter_controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, form: Form) {
    let row = look::wrap_row(w, section);
    let host_side = field(w, row, "Adapter host side", 80., 128);
    let candidate_side = field(w, row, "Adapter candidate side", 80., 128);
    let mass = field(w, row, "Adapter mass", 200., 256);
    let losses = field(w, row, "Adapter losses", 320., 1024);
    let delay = field(w, row, "Adapter delay", 200., 256);
    let failure_modes = field(w, row, "Failure modes", 260., 1024);
    {
        let v = view.clone();
        look::button(w, row, "Define adapter", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = |n: NodeIdx| look::field_text(w, n).trim().to_owned();
            let typed = AdapterTyped {
                host_side: text(host_side),
                candidate_side: text(candidate_side),
                mass: text(mass),
                losses: text(losses),
                delay: text(delay),
                failure_modes: text(failure_modes),
                source: text(form.source),
                revision: text(form.revision),
            };
            let built = define_adapter(&shared.session.borrow(), selected(&shared), &typed);
            match built {
                Ok(edit) => apply_edit(w, &v, &shared, "Define adapter", edit),
                Err(why) => v.say(w, format!("Define adapter was refused: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Remove adapter", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let design = {
                let session = shared.session.borrow();
                selected(&shared)
                    .and_then(|slot| session.scene().placements.get(&slot).map(|p| p.definition))
            };
            match design {
                Some(design) => apply_edit(
                    w,
                    &v,
                    &shared,
                    "Remove adapter",
                    Edit::Connector(Change::RemoveAdapter { design }),
                ),
                None => v.say(w, "Remove adapter was refused: select a placement of the adapter"),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Adapter", move |w| adapter_text(w, &v));
    }
}

/// The adapter fields as typed, with the evidence beside the connector form.
struct AdapterTyped {
    host_side: String,
    candidate_side: String,
    mass: String,
    losses: String,
    delay: String,
    failure_modes: String,
    source: String,
    revision: String,
}

/// The edit that makes the selected placement's design the adapter typed.
fn define_adapter(
    session: &Session,
    at: Option<SlotId>,
    typed: &AdapterTyped,
) -> Result<Edit, String> {
    let slot = at.ok_or("select a placement of the design that is the adapter")?;
    let design = session
        .scene()
        .placements
        .get(&slot)
        .map(|p| p.definition)
        .ok_or("the selected placement is not in the design")?;
    if typed.source.is_empty() {
        return Err("name the evidence source that states the adapter".to_owned());
    }
    let revision = typed
        .revision
        .parse::<u32>()
        .ok()
        .filter(|r| *r >= 1)
        .ok_or_else(|| format!("evidence revision {:?} is not from 1", typed.revision))?;
    let evidence = Evidence {
        source: typed.source.clone(),
        revision,
    };
    let mut mass = connectors::parse_limits(&typed.mass, &evidence).map_err(words)?;
    if mass.len() != 1 {
        return Err("type its mass as one limit, as mass=12 g range=11..13".to_owned());
    }
    let mut delay = connectors::parse_limits(&typed.delay, &evidence).map_err(words)?;
    if delay.len() > 1 {
        return Err("type its delay as one limit, as delay=1 µs range=0..1".to_owned());
    }
    Ok(Edit::Connector(Change::Adapter(Adapter {
        design,
        host_side: typed.host_side.clone(),
        candidate_side: typed.candidate_side.clone(),
        mass: mass.remove(0),
        losses: connectors::parse_limits(&typed.losses, &evidence).map_err(words)?,
        delay: delay.pop(),
        failure_modes: connectors::parse_capabilities(&typed.failure_modes),
    })))
}

/// What the selected placement's design states as an adapter, with its space.
fn adapter_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from(NO_PROJECT);
    };
    let _ = w.get(shared.turn);
    let Some(slot) = selected(&shared) else {
        return Arc::from("no placement selected");
    };
    let session = shared.session.borrow();
    let doc = session.scene();
    let set = match Connectors::read_or_empty(session.bytes_of(connectors::PATH)) {
        Ok(set) => set,
        Err(e) => return Arc::from(words(e)),
    };
    let Some(design) = doc.placements.get(&slot).map(|p| p.definition) else {
        return Arc::from("the selected placement is not in the design");
    };
    let name = placements::name_of(doc, slot);
    Arc::from(match (set.adapter_of(design), set.envelope(design)) {
        (Some(adapter), Some(envelope)) => {
            format!("{name}: {} · {}", adapter.describe(), envelope.describe())
        }
        (Some(adapter), None) => format!("{name}: {}", adapter.describe()),
        (None, _) => format!("{name} is not an adapter"),
    })
}

/// A refusal in the builder's words, without the error's own prefix.
fn words(e: Error) -> String {
    match e {
        Error::Refused(why) => why,
        Error::Unsupported { what, reason } => format!("{what}: {reason}"),
        other => other.to_string(),
    }
}
