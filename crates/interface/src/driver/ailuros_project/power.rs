//! Stage 12 in the Inspector: **Trace supply and return** from a load (Ailuros 12, the first Rust
//! implementation checkbox).
//!
//! **The bench states what is traced.** `State supply`, `State load` and `Set contact resistance`
//! write `bench/power.json` ([`record`]): the supply's two leads and voltage, each load's pins,
//! demand and least rail voltage, and each contact's resistance with its basis and source. The
//! path itself comes from the layout and the contact table ([`route`]); nothing is read from the
//! sheet and nothing is assumed for a contact with no stated resistance.
//!
//! **A trace is a round trip.** `Trace supply and return`, with a load's pin or contact selected,
//! follows the supply out and the return back, solves the loop with every simultaneous consumer
//! drawing at once ([`lince_ailuros_project::power::trace`]) and shows the round trip, the
//! consumers, the worst margin and the verdict. The protoboard draws the same round trip over its
//! holes from [`overlay`]. A closed round trip is kept as a derived member for 13 to select as an
//! experiment's parasitics ([`saved`]); an open one keeps the prior prediction and gives no fresh
//! verdict.
//!
//! **A changed contact moves the losses, and the view says where.** `Set contact resistance` on a
//! selected contact retraces the round trip it is on and lists each contact's loss before and
//! after.
//!
//! **An experiment keeps its timing limits and source schedule** ([`schedule`]): beside its recipe,
//! with each link's rise against its limit and the schedule's energy.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::ProjectId;
use lince_ailuros_project::check::Status;
use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
use lince_ailuros_project::power::record::{self, Pin, PowerRecord, Stated};
use lince_ailuros_project::power::route::{self, Route};
use lince_ailuros_project::power::saved::{self, SavedPath};
use lince_ailuros_project::power::schedule::{self, ExperimentPower, TimingLimit};
use lince_ailuros_project::power::{Path, Round, Trip};
use lince_ailuros_project::session::{Edit, Session};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::circuit::ProjectSheet;

use super::circuit::{self, kicad_files};
use super::{Castle, Shared, caption};

/// One traced load of one project, with the prediction it keeps.
pub(crate) struct Traced {
    pub(crate) project: ProjectId,
    pub(crate) route: Route,
    pub(crate) path: Path,
    /// The traced load's consumer reference.
    pub(crate) load_at: ObjectRef,
    /// What the last retrace said when the round trip did not close.
    pub(crate) open: Option<String>,
    /// How the losses moved at the last change of a contact on the route: each contact, before
    /// and after, watts.
    pub(crate) moved: Vec<(ObjectRef, Option<f64>, Option<f64>)>,
}

/// The traces of this window, one per project.
#[derive(Default)]
struct Traces(RefCell<Vec<Traced>>);

fn traces(w: &mut World) -> Rc<Traces> {
    if let Some(t) = w.ext::<Traces>() {
        return t;
    }
    let t = Rc::new(Traces::default());
    w.set_ext(t.clone());
    t
}

/// Which side of a round trip a hole is on, for the protoboard's overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Supply,
    Return,
}

/// The holes of `project`'s traced round trip, with the side each is on and what the overlay
/// says there: the contact, its resistance and its loss. Empty when nothing is traced.
pub(crate) fn overlay(w: &mut World, project: &ProjectId) -> BTreeMap<String, (Side, String)> {
    let traces = traces(w);
    let all = traces.0.borrow();
    all.iter()
        .find(|t| &t.project == project)
        .map_or_else(BTreeMap::new, |t| overlay_of(project, t))
}

/// The overlay of the traced round trip `t` of `project`: each hole of its route, with its side
/// and the contact's loss when the prediction states one.
pub(crate) fn overlay_of(project: &ProjectId, t: &Traced) -> BTreeMap<String, (Side, String)> {
    let losses: BTreeMap<ObjectRef, f64> = t
        .path
        .prior()
        .map(route::losses)
        .unwrap_or_default()
        .into_iter()
        .collect();
    t.route
        .holes()
        .into_iter()
        .map(|(hole, supply, what)| {
            let loss = route::contact(project, &hole)
                .ok()
                .and_then(|at| losses.get(&at).copied())
                .map_or_else(String::new, |w| format!(" · {w:.4} W"));
            let side = if supply { Side::Supply } else { Side::Return };
            let words = match side {
                Side::Supply => "supply",
                Side::Return => "return",
            };
            (hole, (side, format!("{words} of {} · {what}{loss}", t.route.load)))
        })
        .collect()
}

/// Writes `bytes` to `path` as one guarded, undoable edit.
fn stage(session: &mut Session, path: &str, bytes: Vec<u8>, what: &str) -> Result<(), String> {
    if session.bytes_of(path) == Some(bytes.as_slice()) {
        return Ok(());
    }
    let edit = Edit::Source {
        path: path.to_owned(),
        bytes,
    };
    let preview = session
        .preview(&edit)
        .map_err(|e| super::refusal(what, &e))?;
    if let Some(conflict) = preview.conflicts.first() {
        return Err(format!("{what} was not applied: {conflict}"));
    }
    session
        .apply(preview)
        .map_err(|e| super::refusal(what, &e))?;
    Ok(())
}

fn power_of(session: &Session) -> Result<PowerRecord, String> {
    PowerRecord::read(session.bytes_of(record::PATH)).map_err(|e| e.to_string())
}

fn number(text: &str, name: &str) -> Result<f64, String> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("{name}: {text:?} is not a number"))
}

/// The terminal a selection names: a sheet pin by its label, or the lead a contact holds.
fn selected_pin(session: &Session, key: &ObjectKey) -> Result<Pin, String> {
    match key {
        ObjectKey::Contact { hole } => {
            let (_, contacts) = circuit::bench(session)?.ok_or("the project has no bench")?;
            let label = contacts
                .occupied()
                .get(hole.as_str())
                .cloned()
                .ok_or_else(|| format!("contact {hole} holds no lead"))?;
            Pin::parse(&label).map_err(|e| e.to_string())
        }
        ObjectKey::SheetPin { sheet_path, symbol, pin } => {
            let sheet = ProjectSheet::read(&kicad_files(session))?;
            let (wanted, number) = (symbol.as_str(), pin.as_str());
            let mut found: Vec<(String, String)> = sheet
                .parts()?
                .into_iter()
                .flat_map(move |part| {
                    let reference = part.reference;
                    part.pins
                        .into_values()
                        .filter(move |id| id.symbol == wanted && id.number == number)
                        .map(move |id| (id.path, reference.clone()))
                })
                .collect();
            if let Some(exact) = found.iter().position(|(path, _)| path == sheet_path) {
                found = vec![found.swap_remove(exact)];
            }
            match found.as_slice() {
                [(_, reference)] => Ok(Pin {
                    part: reference.clone(),
                    pin: pin.clone(),
                }),
                [] => Err(format!("the sheet has no pin {pin} on symbol {symbol}")),
                _ => Err(format!("symbol {symbol} is placed more than once")),
            }
        }
        _ => Err("Select a load's pin on the sheet, or the contact its lead is in.".to_owned()),
    }
}

/// States the supply: its leads and voltage, with where the voltage was read.
pub(crate) fn state_supply(
    session: &mut Session,
    plus: &str,
    minus: &str,
    volts: f64,
    source: &str,
) -> Result<String, String> {
    let mut power = power_of(session)?;
    let (plus, minus) = (
        Pin::parse(plus).map_err(|e| e.to_string())?,
        Pin::parse(minus).map_err(|e| e.to_string())?,
    );
    let said = {
        let s = power
            .set_supply(plus, minus, volts, source)
            .map_err(|e| e.to_string())?;
        format!(
            "Supply stated: {} V from {} back to {} ({}, revision {}).",
            s.volts,
            s.plus.label(),
            s.minus.label(),
            s.source,
            s.revision
        )
    };
    stage(session, record::PATH, power.bytes().map_err(|e| e.to_string())?, "State supply")?;
    Ok(said)
}

/// States a load: its supply and return pins, its demand and least rail voltage.
pub(crate) fn state_load(
    session: &mut Session,
    supply: Pin,
    ret: &str,
    amps: f64,
    min_volts: Option<f64>,
    source: &str,
) -> Result<String, String> {
    let mut power = power_of(session)?;
    let ret = Pin::parse(ret).map_err(|e| e.to_string())?;
    let said = {
        let l = power
            .declare_load(supply, ret, amps, min_volts, source)
            .map_err(|e| e.to_string())?;
        format!(
            "Load {} stated: {} A in at {}, out at {}, {} (revision {}).",
            l.supply.part,
            l.amps,
            l.supply.label(),
            l.ret.label(),
            l.min_volts
                .map_or_else(|| "no least rail voltage".to_owned(), |v| format!("at least {v} V")),
            l.revision
        )
    };
    stage(session, record::PATH, power.bytes().map_err(|e| e.to_string())?, "State load")?;
    Ok(said)
}

/// Traces `part`'s supply and return in `session`: the round trip, solved, and kept as a derived
/// member when it closes.
pub(crate) fn trace_in(session: &mut Session, part: &str) -> Result<Traced, String> {
    let (layout, contacts) = circuit::bench(session)?.ok_or("the project has no bench to trace")?;
    let power = power_of(session)?;
    let project = session.project().clone();
    let route = route::route(&layout, &contacts, &power, part).map_err(|e| e.to_string())?;
    let graph = route::graph(&project, &contacts, &route, &power).map_err(|e| e.to_string())?;
    let load_at =
        route::load_at(&project, &contacts, &route, &power).map_err(|e| e.to_string())?;
    let mut traced = Traced {
        project,
        route,
        path: Path::new(graph),
        load_at,
        open: None,
        moved: Vec::new(),
    };
    settle(session, &mut traced)?;
    Ok(traced)
}

/// Retraces `traced` from the bench as `session` states it now, keeping the prior prediction when
/// the round trip does not close and recording how the losses moved.
pub(crate) fn retrace_in(session: &mut Session, traced: &mut Traced) -> Result<(), String> {
    let (layout, contacts) = circuit::bench(session)?.ok_or("the project has no bench to trace")?;
    let power = power_of(session)?;
    let route = route::route(&layout, &contacts, &power, &traced.route.load)
        .map_err(|e| e.to_string())?;
    let graph =
        route::graph(&traced.project, &contacts, &route, &power).map_err(|e| e.to_string())?;
    traced.route = route;
    traced.path.graph = graph;
    settle(session, traced)
}

/// Solves `traced`'s path again, records how the losses moved, and keeps a closed round trip.
fn settle(session: &mut Session, traced: &mut Traced) -> Result<(), String> {
    let before = traced.path.prior().cloned();
    match traced.path.retrace(&traced.load_at) {
        Round::Complete(trip) => {
            traced.open = None;
            traced.moved = before
                .as_ref()
                .map(|b| route::moved(b, &trip))
                .unwrap_or_default();
            let kept = SavedPath::of(&traced.route.load, &traced.load_at, &traced.path.graph)
                .and_then(|s| s.bytes())
                .map_err(|e| e.to_string())?;
            let path = saved::path(&traced.route.load).map_err(|e| e.to_string())?;
            session
                .stage_derived(
                    &path,
                    kept,
                    saved::INPUTS.iter().map(|p| (*p).to_owned()).collect(),
                    saved::PRODUCER.to_owned(),
                )
                .map_err(|e| super::refusal("Trace supply and return", &e))?;
        }
        Round::Incomplete { .. } => {
            let why = [&traced.route.supply, &traced.route.returns]
                .into_iter()
                .filter_map(|side| side.as_ref().err().cloned())
                .collect::<Vec<_>>()
                .join("; ");
            traced.open = Some(if why.is_empty() {
                "the round trip does not close".to_owned()
            } else {
                why
            });
            traced.moved = Vec::new();
        }
    }
    Ok(())
}

/// States the resistance of the contact in `hole`. Answers what it replaced.
pub(crate) fn set_contact(
    session: &mut Session,
    hole: &str,
    ohms: f64,
    basis: Stated,
    source: &str,
) -> Result<Option<f64>, String> {
    let mut power = power_of(session)?;
    let before = power
        .set_contact(hole, ohms, basis, source)
        .map_err(|e| e.to_string())?;
    stage(
        session,
        record::PATH,
        power.bytes().map_err(|e| e.to_string())?,
        "Set contact resistance",
    )?;
    Ok(before)
}

fn ohms_of(trip: &Trip) -> String {
    let side = |segments: &[lince_ailuros_project::power::Segment]| {
        segments
            .iter()
            .map(|s| format!("{} {} Ω ({})", hole_of(&s.at), s.ohms, s.source.label()))
            .collect::<Vec<_>>()
            .join(" → ")
    };
    format!(
        "supply {} · return {} · loop {:.4} Ω · {:.4} A · {:.4} V at the load · {:.4} W in the \
         loop",
        side(&trip.supply),
        side(&trip.returns),
        trip.loop_ohms,
        trip.current_a,
        trip.load_volts,
        trip.loop_watts
    )
}

fn hole_of(at: &ObjectRef) -> String {
    match &at.key {
        ObjectKey::Contact { hole } => format!("contact {hole}"),
        other => other.to_string(),
    }
}

/// The `Round trip` line of `traced`.
pub(crate) fn round_line(traced: &Traced) -> String {
    let prior = traced.path.prior().map(ohms_of);
    match (&traced.open, prior) {
        (None, Some(trip)) => format!("{} · {trip}", traced.route.load),
        (Some(why), Some(trip)) => format!(
            "{} · open: {why} · the prior prediction is kept and no fresh verdict is given: {trip}",
            traced.route.load
        ),
        (Some(why), None) => format!("{} · open: {why} · nothing predicted yet", traced.route.load),
        (None, None) => format!("{} · not traced", traced.route.load),
    }
}

/// The `Simultaneous consumers` line of `traced`.
pub(crate) fn consumers_line(traced: &Traced) -> String {
    let at_node = traced
        .path
        .graph
        .consumers
        .values()
        .map(|c| format!("{} A at {}", c.amps, hole_of(&c.at)))
        .collect::<Vec<_>>();
    let mut line = format!(
        "{} drawing at once through this round trip: {}",
        traced.route.simultaneous.len(),
        traced.route.simultaneous.join(", ")
    );
    if !at_node.is_empty() {
        line.push_str(&format!(" · {}", at_node.join(", ")));
    }
    if !traced.route.elsewhere.is_empty() {
        line.push_str(&format!(
            " · on the same supply at other nodes, not in this round trip: {}",
            traced.route.elsewhere.join(", ")
        ));
    }
    line
}

/// The `Worst margin` line of `traced`.
pub(crate) fn margin_line(traced: &Traced) -> String {
    let verdict = match traced.path.verdict() {
        Status::Passed => "pass",
        Status::Failed => "fail",
        Status::Inconclusive => "no fresh verdict: the round trip is open",
        Status::Blocked => "blocked",
        Status::Unrun => "unknown",
    };
    match traced.path.prior().and_then(|t| t.worst_margin.as_ref()) {
        Some(m) => format!(
            "{} · {:.4} V at the load against at least {} V · margin {:+.4} V · {verdict}",
            hole_of(&m.at),
            m.actual_v,
            m.limit_v,
            m.margin_v
        ),
        None => format!("unknown · no consumer states its least rail voltage · {verdict}"),
    }
}

/// The `Losses moved` line of `traced`.
pub(crate) fn moved_line(traced: &Traced) -> String {
    if traced.moved.is_empty() {
        return "nothing changed since the trace".to_owned();
    }
    let watts = |w: Option<f64>| w.map_or_else(|| "none".to_owned(), |w| format!("{w:.4} W"));
    traced
        .moved
        .iter()
        .map(|(at, before, after)| {
            let mark = match (before, after) {
                (Some(b), Some(a)) if (a - b).abs() > 1e-12 => " ← moved",
                _ => "",
            };
            format!("{} {} → {}{mark}", hole_of(at), watts(*before), watts(*after))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// States `limit` for `experiment`, beside its recipe.
pub(crate) fn set_timing_in(
    session: &mut Session,
    experiment: &str,
    limit: TimingLimit,
) -> Result<String, String> {
    let mut kept = kept_of(session, experiment)?;
    let line = limit.line();
    kept.set_timing(limit).map_err(|e| e.to_string())?;
    keep(session, &kept, "Set timing limit")?;
    Ok(line)
}

/// Removes the rise limit of `link` in `experiment`: its margin becomes unknown.
pub(crate) fn remove_timing_in(
    session: &mut Session,
    experiment: &str,
    link: &str,
) -> Result<(), String> {
    let mut kept = kept_of(session, experiment)?;
    kept.remove_limit(link).map_err(|e| e.to_string())?;
    keep(session, &kept, "Remove timing limit")
}

/// States `experiment`'s source schedule, typed as `2 W 15 min, 6 W 45 min`.
pub(crate) fn set_schedule_in(
    session: &mut Session,
    experiment: &str,
    text: &str,
) -> Result<String, String> {
    let mut kept = kept_of(session, experiment)?;
    kept.set_schedule(schedule::parse_schedule(text)?)
        .map_err(|e| e.to_string())?;
    keep(session, &kept, "Set source schedule")?;
    Ok(kept
        .energy()
        .map_or_else(|| "no schedule".to_owned(), |q| q.text))
}

fn kept_of(session: &Session, experiment: &str) -> Result<ExperimentPower, String> {
    let experiment = experiment.trim();
    if session
        .bytes_of(&format!("experiments/{experiment}.json"))
        .is_none()
    {
        return Err(format!(
            "the project has no experiment {experiment:?}: start one, then state its limits"
        ));
    }
    ExperimentPower::read(experiment, session.bytes_of(&schedule::path(experiment)))
        .map_err(|e| e.to_string())
}

fn keep(session: &mut Session, kept: &ExperimentPower, what: &str) -> Result<(), String> {
    let bytes = kept.bytes().map_err(|e| e.to_string())?;
    stage(session, &schedule::path(&kept.experiment), bytes, what)
}

/// The `Experiment timing and schedule` line of `experiment`.
pub(crate) fn experiment_line(session: &Session, experiment: &str) -> String {
    match kept_of(session, experiment) {
        Ok(kept) => {
            let mut parts: Vec<String> = kept.timing.iter().map(TimingLimit::line).collect();
            parts.push(kept.energy().map_or_else(
                || "no source schedule".to_owned(),
                |q| format!("source schedule: {} interval(s), {}", kept.schedule.len(), q.text),
            ));
            format!("{} · {}", schedule::path(experiment.trim()), parts.join(" · "))
        }
        Err(why) => why,
    }
}

/// A captioned one-line field.
fn field(w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32) -> NodeIdx {
    let column = look::column(w, row, 2.);
    caption(w, column, name);
    look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        initial,
        200,
    )
}

/// The Power controls and answers, mounted in the Inspector group.
pub(crate) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    caption(w, section, "Power");

    // The supply.
    let row = look::wrap_row(w, section);
    let plus = field(w, row, "Supply lead", "J1.1", 70.);
    let minus = field(w, row, "Supply return lead", "J1.2", 70.);
    let volts = field(w, row, "Supply (V)", "5", 60.);
    let supply_source = field(w, row, "Supply source", "", 160.);
    {
        let v = view.clone();
        look::button(w, row, "State supply", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let said = number(&look::field_text(w, volts), "Supply (V)").and_then(|volts| {
                state_supply(
                    &mut shared.session.borrow_mut(),
                    &look::field_text(w, plus),
                    &look::field_text(w, minus),
                    volts,
                    &look::field_text(w, supply_source),
                )
            });
            done(w, &v, &shared, said);
        });
    }

    // A load, at the selected pin.
    let row = look::wrap_row(w, section);
    let ret = field(w, row, "Load return pin", "", 70.);
    let amps = field(w, row, "Demand (A)", "", 60.);
    let least = field(w, row, "Least rail (V)", "", 60.);
    let load_source = field(w, row, "Load source", "", 160.);
    {
        let v = view.clone();
        look::button(w, row, "State load", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = [ret, amps, least, load_source].map(|f| look::field_text(w, f));
            let said = load_here(&shared, &typed);
            done(w, &v, &shared, said);
        });
    }

    // A contact's resistance, at the selected contact.
    let row = look::wrap_row(w, section);
    let ohms = field(w, row, "Contact resistance (Ω)", "", 80.);
    let contact_source = field(w, row, "Contact source", "", 160.);
    for (label, basis) in [
        ("Set measured contact resistance", Stated::Measured),
        ("Set estimated contact resistance", Stated::Estimated),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = [ohms, contact_source].map(|f| look::field_text(w, f));
            let traces = traces(w);
            let said = contact_here(&shared, &traces, basis, &typed);
            done(w, &v, &shared, said);
        });
    }

    // The trace.
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Trace supply and return", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let traces = traces(w);
            let said = trace_here(&shared, &traces);
            done(w, &v, &shared, said);
        });
    }
    let answer = |w: &mut World, name: &str, line: fn(&Traced) -> String| {
        let v = view.clone();
        look::status(w, section, name, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("nothing traced · no project opened");
            };
            let _ = w.get(shared.turn);
            let traces = traces(w);
            let all = traces.0.borrow();
            match all.iter().find(|t| t.project == shared.project) {
                Some(t) => Arc::from(line(t)),
                None => Arc::from(
                    "nothing traced · select a load's pin and press Trace supply and return",
                ),
            }
        });
    };
    answer(w, "Round trip", round_line);
    answer(w, "Simultaneous consumers", consumers_line);
    answer(w, "Worst margin", margin_line);
    answer(w, "Losses moved", moved_line);

    // The saved experiment's timing limits and source schedule.
    let row = look::wrap_row(w, section);
    let experiment = field(w, row, "Experiment", "", 120.);
    let link = field(w, row, "Link", "", 90.);
    let pull_up = field(w, row, "Pull-up (Ω)", "", 70.);
    let farads = field(w, row, "Line capacitance (pF)", "", 70.);
    let limit = field(w, row, "Rise limit (ns)", "", 70.);
    {
        let v = view.clone();
        look::button(w, row, "Set timing limit", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed =
                [experiment, link, pull_up, farads, limit].map(|f| look::field_text(w, f));
            let said = timing_here(&shared, &typed);
            done(w, &v, &shared, said);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Remove timing limit", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (id, l) = (look::field_text(w, experiment), look::field_text(w, link));
            let said = remove_timing_in(&mut shared.session.borrow_mut(), &id, &l)
                .map(|()| format!("{l}: the rise limit is removed; its margin is unknown."));
            done(w, &v, &shared, said);
        });
    }
    let row = look::wrap_row(w, section);
    let plan = field(w, row, "Source schedule", "2 W 15 min, 6 W 45 min", 220.);
    {
        let v = view.clone();
        look::button(w, row, "Set source schedule", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (id, text) = (look::field_text(w, experiment), look::field_text(w, plan));
            let said = set_schedule_in(&mut shared.session.borrow_mut(), &id, &text)
                .map(|energy| format!("Source schedule of {id} stated: {energy} at the source."));
            done(w, &v, &shared, said);
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Experiment timing and schedule", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let id = look::field_text(w, experiment);
            if id.is_empty() {
                return Arc::from("name the experiment whose limits and schedule to state");
            }
            Arc::from(experiment_line(&shared.session.borrow(), &id))
        });
    }
}

/// `State load` at the selected pin, from the typed return pin, demand, least rail voltage and
/// source.
fn load_here(shared: &Shared, [ret, amps, least, source]: &[String; 4]) -> Result<String, String> {
    let selected = shared
        .selected()
        .ok_or("Select the pin a load's current enters by, on the sheet or on the bench.")?;
    let supply = selected_pin(&shared.session.borrow(), &selected.key)?;
    let amps = number(amps, "Demand (A)")?;
    let least = if least.is_empty() {
        None
    } else {
        Some(number(least, "Least rail (V)")?)
    };
    state_load(&mut shared.session.borrow_mut(), supply, ret, amps, least, source)
}

/// `Set … contact resistance` at the selected contact, then the round trip it is on traced again
/// with the losses that moved.
fn contact_here(
    shared: &Shared,
    traces: &Traces,
    basis: Stated,
    [ohms, source]: &[String; 2],
) -> Result<String, String> {
    let Some(ObjectRef {
        key: ObjectKey::Contact { hole },
        ..
    }) = shared.selected()
    else {
        return Err("Select the contact on the bench whose resistance this is.".to_owned());
    };
    let ohms = number(ohms, "Contact resistance (Ω)")?;
    let before = set_contact(&mut shared.session.borrow_mut(), &hole, ohms, basis, source)?;
    let mut said = format!(
        "Contact {hole}: {} → {ohms} Ω ({}).",
        before.map_or_else(|| "none stated".to_owned(), |b| format!("{b} Ω")),
        match basis {
            Stated::Measured => "measured",
            Stated::Estimated => "estimated",
        }
    );
    let mut all = traces.0.borrow_mut();
    if let Some(t) = all.iter_mut().find(|t| t.project == shared.project) {
        match retrace_in(&mut shared.session.borrow_mut(), t) {
            Ok(()) => said.push_str(&format!(" Losses: {}", moved_line(t))),
            Err(why) => said.push_str(&format!(" The trace was not renewed: {why}")),
        }
    }
    Ok(said)
}

/// `Trace supply and return` from the load whose pin or contact is selected.
fn trace_here(shared: &Shared, traces: &Traces) -> Result<String, String> {
    let selected = shared
        .selected()
        .ok_or("Select a load's pin on the sheet, or the contact its lead is in.")?;
    let pin = selected_pin(&shared.session.borrow(), &selected.key)?;
    let traced = trace_in(&mut shared.session.borrow_mut(), &pin.part)?;
    let said = format!("Traced {}: {}", pin.part, round_line(&traced));
    let mut all = traces.0.borrow_mut();
    all.retain(|t| t.project != shared.project);
    all.push(traced);
    Ok(said)
}

/// `Set timing limit` from the typed experiment, link, pull-up, capacitance and rise limit.
fn timing_here(
    shared: &Shared,
    [experiment, link, pull_up, farads, limit]: &[String; 5],
) -> Result<String, String> {
    let t = TimingLimit {
        link: link.clone(),
        pull_up_ohms: number(pull_up, "Pull-up (Ω)")?,
        load_farads: number(farads, "Line capacitance (pF)")? * 1e-12,
        max_rise_s: if limit.is_empty() {
            None
        } else {
            Some(number(limit, "Rise limit (ns)")? * 1e-9)
        },
    };
    set_timing_in(&mut shared.session.borrow_mut(), experiment, t)
}

/// Says `said` and, when it is an answer, has every view read the project again.
fn done(w: &mut World, view: &Castle, shared: &Shared, said: Result<String, String>) {
    match said {
        Ok(said) => {
            *shared.work.contents.borrow_mut() =
                super::project::staged_contents(&shared.session.borrow());
            shared.changed(w);
            view.say(w, said);
        }
        Err(why) => view.say(w, why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::bench::{JumperDoc, LayoutDoc};
    use lince_ailuros_project::session::Seed;

    /// J1 supplies 5 V from A1 and takes its return at A6; W1 joins strip 1 to strip 3 and W2
    /// strip 5 to strip 6; the load U1 sits across strips 3 and 5.
    const CONTACTS: &str = "part,pin,socket\nJ1,1,A1\nJ1,2,A6\nW1,1,B1\nW1,2,B3\nU1,1,C3\n\
                            U1,2,C5\nW2,1,B5\nW2,2,B6\n";

    fn contact(hole: &str) -> ObjectKey {
        ObjectKey::Contact {
            hole: hole.to_owned(),
        }
    }

    /// 12, "After 02 and 10, choose **Trace supply and return** from a load. Overlay the round
    /// trip, simultaneous consumers and worst margin. Change a contact resistance in the Inspector
    /// and show where the predicted losses move. Add timing limits and a source schedule to the
    /// saved experiment."
    ///
    /// The builder's route, control by control, on a project of their own: State supply, a
    /// measured resistance for each contact, State load at the selected contact C3, Trace supply
    /// and return from the selected contact C5, then Set measured contact resistance at A1, then
    /// Set timing limit, Remove timing limit and Set source schedule on the saved experiment.
    ///
    /// The answers are the page's synthetic values, worked by hand: a 0.20 Ω round trip at 5 V
    /// and 2 A leaves 5 − 2·0.20 = 4.60 V and 2²·0.20 = 0.80 W, below the trial 4.70 V; A1 from
    /// 112.5 mΩ to 12.5 mΩ makes it 0.10 Ω, 4.80 V and 0.40 W, and A1's own loss is the one that
    /// moves, 2²·0.1125 = 0.45 W to 2²·0.0125 = 0.05 W. 1 kΩ·100 pF·ln(7/3) = 84.73 ns passes a
    /// 120 ns limit, 200 pF's 169.46 ns fails it, no limit is unknown; 2 W·900 s + 6 W·2700 s =
    /// 18 000 J = 5 Wh.
    #[test]
    fn trace_supply_and_return_from_a_load_and_keep_the_experiment_limits() {
        let (mut session, _) =
            Session::new_project("Divider", Seed::Experiment).expect("a project");
        let mut layout = LayoutDoc::strips("power", 6, "ABCDE", 2_540_000).unwrap();
        for (id, part) in [(1, "W1"), (2, "W2")] {
            let jumper = JumperDoc {
                part: part.to_owned(),
                bends: Vec::new(),
                rgb: [200, 0, 0],
            };
            layout.define_jumper(id, jumper).unwrap();
        }
        let source = lince_ailuros_package::Role::Source;
        session
            .stage_source("bench/layout.json", layout.write().unwrap(), source)
            .unwrap();
        session
            .stage_source("bench/contacts.csv", CONTACTS.as_bytes().to_vec(), source)
            .unwrap();

        state_supply(&mut session, "J1.1", "J1.2", 5.0, "bench supply display").unwrap();
        for hole in ["A1", "B1", "B3", "C3", "C5", "B5", "B6", "A6"] {
            let ohms = if hole == "A1" { 0.1125 } else { 0.0125 };
            set_contact(&mut session, hole, ohms, Stated::Measured, "four-wire meter").unwrap();
        }
        let supply = selected_pin(&session, &contact("C3")).unwrap();
        assert_eq!(supply.label(), "U1.1");
        state_load(&mut session, supply, "U1.2", 2.0, Some(4.70), "trial limit").unwrap();
        assert!(session.bytes_of(record::PATH).is_some());

        // Trace supply and return, from the load's other lead.
        let pin = selected_pin(&session, &contact("C5")).unwrap();
        let mut traced = trace_in(&mut session, &pin.part).unwrap();
        let round = round_line(&traced);
        for said in ["loop 0.2000 Ω", "2.0000 A", "4.6000 V at the load", "0.8000 W in the loop"] {
            assert!(round.contains(said), "{round}");
        }
        assert!(round.contains("contact A1 0.1125 Ω (measured) → contact B1"), "{round}");
        let consumers = consumers_line(&traced);
        assert!(consumers.starts_with("1 drawing at once"), "{consumers}");
        assert!(consumers.contains("2 A at contact C3"), "{consumers}");
        let margin = margin_line(&traced);
        assert!(margin.contains("margin -0.1000 V · fail"), "{margin}");
        assert_eq!(traced.route.holes().len(), 8, "the overlay marks every contact");

        // The traced path is kept for 13, each segment at its own revision.
        let kept = saved::traced(&session);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].0, "bench/paths/U1.trace.json");
        let a1 = route::contact(session.project(), "A1").unwrap();
        let revision = |kept: &[(String, lince_ailuros_project::power::PathGraph)]| {
            kept[0].1.segments[&a1].revision.0.clone()
        };
        assert_eq!(revision(&kept), "bench/power.json contact A1 revision 1");

        // Set measured contact resistance at the selected A1: the loss moves there only.
        let before = set_contact(&mut session, "A1", 0.0125, Stated::Measured, "after cleaning");
        assert_eq!(before.unwrap(), Some(0.1125));
        retrace_in(&mut session, &mut traced).unwrap();
        let round = round_line(&traced);
        for said in ["loop 0.1000 Ω", "4.8000 V at the load", "0.4000 W in the loop"] {
            assert!(round.contains(said), "{round}");
        }
        assert!(margin_line(&traced).ends_with("pass"));
        let moved = moved_line(&traced);
        assert!(moved.contains("contact A1 0.4500 W → 0.0500 W ← moved"), "{moved}");
        assert_eq!(moved.matches("← moved").count(), 1, "{moved}");
        let kept = saved::traced(&session);
        assert_eq!(revision(&kept), "bench/power.json contact A1 revision 2");

        // The saved experiment's timing limits and source schedule.
        let limit = |farads: f64, max: Option<f64>| TimingLimit {
            link: "SDA".to_owned(),
            pull_up_ohms: 1_000.0,
            load_farads: farads,
            max_rise_s: max,
        };
        let said = set_timing_in(&mut session, "Divider", limit(100e-12, Some(120e-9))).unwrap();
        assert!(said.contains("84.73 ns · at most 120.00 ns · pass"), "{said}");
        let said = set_timing_in(&mut session, "Divider", limit(200e-12, Some(120e-9))).unwrap();
        assert!(said.contains("169.46 ns · at most 120.00 ns · fail"), "{said}");
        remove_timing_in(&mut session, "Divider", "SDA").unwrap();
        let energy = set_schedule_in(&mut session, "Divider", "2 W 15 min, 6 W 45 min").unwrap();
        assert_eq!(energy, "18000 J (5 Wh)");
        let line = experiment_line(&session, "Divider");
        assert!(line.starts_with("experiments/Divider.power.json"), "{line}");
        assert!(line.contains("169.46 ns · no limit stated · margin unknown"), "{line}");
        assert!(line.contains("2 interval(s), 18000 J (5 Wh)"), "{line}");
        let bytes = session.bytes_of(&schedule::path("Divider")).unwrap();
        let again = ExperimentPower::read("Divider", Some(bytes)).unwrap();
        assert_eq!(again.timing[0].max_rise_s, None);
        assert_eq!(again.schedule.len(), 2);
    }
}
