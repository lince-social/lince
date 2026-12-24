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
//! **Measured jumpers and cables first, then the board's copper** ([`compile_in`]). `Set …
//! conductor resistance` states a jumper's wire or a cable carrying a supply lead. On a bench the
//! contacts, jumpers and cables are compiled in the order the current meets them; when the board
//! places the load, its cables come first and then the routed copper of 11. `Elements` shows each
//! modelled segment with its location, resistance, basis, length and revision, and each supplies
//! one resistance to the solver. `Replace estimate with measurement` states the measured value of
//! one traced element and says what left the voltage drop and the heat sum.
//!
//! **An experiment keeps its timing limits and source schedule** ([`schedule`]): beside its recipe,
//! with each link's rise against its limit and the schedule's energy.
//!
//! **Every supply and return is accounted for** ([`account_in`]). `State removable battery`
//! makes the source a battery; `Set … source limits` states its current limit and usable energy;
//! `State … converter` states a regulator or switching module between the source and its loads;
//! `Set … load draws` states the selected load's idle draw and startup peak. Each figure carries
//! its basis and source, and the temperature factors typed beside it, with their own source.
//! `Account for every supply and return`, at the typed ambient, follows power from the source
//! through every converter, connector and conductor to each load; `Power tree`, `Energy and
//! losses`, `Limits` and `Unknown` show the result, an unknown limit said as unknown.
//!
//! **A board's copper is a path calculation** ([`paths`]). The account follows power through the
//! copper of every board that places a part, each net split at its junctions into one element
//! per track piece and via barrel, at the board's copper thickness and material and the typed
//! ambient; `Account elements` names each with the routes and returns it covers and its revision,
//! and `Losses by location` says where each loss is. The account is kept as a derived member for
//! 07 and 13 ([`lince_ailuros_project::power::network`]).
//!
//! **The designer's timeline** ([`timeline`]): `State phase`, `State load range`, `State capacity
//! range` and `State degraded pack` write the timeline into `bench/power.json`; `Report timeline`
//! solves it on the same network over every corner and shows `Timeline`, `Runtime` and `Dominant
//! assumptions`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::check::Status;
use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
use lince_ailuros_project::power::account::{self, Account};
use lince_ailuros_project::power::board::{self, BoardInput};
use lince_ailuros_project::power::network;
use lince_ailuros_project::power::record::{
    self, ConductorKind, Converter, ConverterKind, Figure, Pin, PowerRecord, SourceKind, Stated,
    Thermal,
};
use lince_ailuros_project::power::route::{self, Compiled};
use lince_ailuros_project::power::saved::{self, SavedPath};
use lince_ailuros_project::power::schedule::{self, ExperimentPower, TimingLimit};
use lince_ailuros_project::power::{Estimate, Path, Round, Segment, Trip};
use lince_ailuros_project::session::{Edit, Session};
use lince_ailuros_project::{ProjectId, RevisionId};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::board::BoardFile;
use lince_ecad::kicad::circuit::ProjectSheet;

use super::circuit::{self, kicad_files};
use super::{Castle, Shared, caption};

pub(in crate::driver::ailuros_project) mod drive;
mod energy;
pub(super) mod experiment;
pub(crate) use experiment::coupled_detail;
mod link;
mod paths;
pub(super) mod timeline;
mod wireless;

/// One traced load of one project, with the prediction it keeps.
pub(crate) struct Traced {
    pub(crate) project: ProjectId,
    /// The round trip as last compiled: its elements, consumers and, on a bench, its holes.
    pub(crate) compiled: Compiled,
    pub(crate) path: Path,
    /// What the last retrace said when the round trip did not close.
    pub(crate) open: Option<String>,
    /// How the losses moved at the last change of a contact on the route: each contact, before
    /// and after, watts.
    pub(crate) moved: Vec<(ObjectRef, Option<f64>, Option<f64>)>,
    /// The digest of each member the last compile read, by path: what makes the trace stale.
    pub(crate) read: BTreeMap<String, String>,
}

impl Traced {
    /// The members the trace read that `session` no longer holds as they were: while any has
    /// changed, the trace gives no fresh verdict until it is traced again.
    pub(crate) fn changed(&self, session: &Session) -> Vec<String> {
        self.read
            .iter()
            .filter(|(path, digest)| {
                session.sources().get(*path).map(|s| &s.digest) != Some(*digest)
            })
            .map(|(path, _)| path.clone())
            .collect()
    }
}

/// The digest of each of `compiled`'s inputs, as `session` holds them now.
fn digests(session: &Session, compiled: &Compiled) -> BTreeMap<String, String> {
    compiled
        .inputs
        .iter()
        .filter_map(|path| {
            let staged = session.sources().get(path)?;
            Some((path.clone(), staged.digest.clone()))
        })
        .collect()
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
    let Some(bench) = t.compiled.route.as_ref() else {
        return BTreeMap::new();
    };
    bench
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
            (hole, (side, format!("{words} of {} · {what}{loss}", t.compiled.load)))
        })
        .collect()
}

/// Writes `bytes` to `path` as one guarded, undoable edit.
pub(crate) fn stage(
    session: &mut Session,
    path: &str,
    bytes: Vec<u8>,
    what: &str,
) -> Result<(), String> {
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
            let id = lince_ecad::kicad::sheet::PinId {
                path: sheet_path.clone(),
                symbol: symbol.clone(),
                number: pin.clone(),
            };
            let part = sheet.placed_pin(&id).and_then(|at| sheet.reference(at))
                .ok_or_else(|| format!("No pin {pin} of {symbol} remains on sheet {sheet_path}."))?;
            sheet.terminal(&format!("{part}.{pin}"))?;
            Ok(Pin { part, pin: pin.clone() })
        }
        ObjectKey::BoardPad {
            board,
            footprint,
            pad,
        } => {
            let bytes = session
                .bytes_of(board)
                .ok_or_else(|| format!("the project holds no {board}"))?;
            let file = BoardFile::parse(board.rsplit('/').next().unwrap_or(board), bytes)?;
            let part = file
                .placements()
                .iter()
                .find(|p| p.uuid == *footprint)
                .and_then(|p| p.reference())
                .ok_or_else(|| format!("{board} places no footprint {footprint} with a reference"))?;
            if file.placements().iter().filter(|p| p.reference() == Some(part)).count() != 1 {
                return Err(format!("Annotate the two or more occurrences of {part} separately."));
            }
            if pad.is_empty() || !file.placement(footprint)
                .is_some_and(|p| p.footprint.pads.iter().any(|p| p.number == *pad))
            {
                return Err(format!("No electrical pad {pad} of {part} remains on {board}."));
            }
            Ok(Pin {
                part: part.to_owned(),
                pin: pad.clone(),
            })
        }
        _ => Err(
            "Select a load's pin on the sheet, its pad on the board, or the contact its lead is in."
                .to_owned(),
        ),
    }
}

/// States an external supply: its leads and voltage, with where the voltage was read.
pub(crate) fn state_supply(
    session: &mut Session,
    plus: &str,
    minus: &str,
    volts: f64,
    source: &str,
) -> Result<String, String> {
    state_source(session, SourceKind::External, plus, minus, volts, source)
}

/// States the source, an external supply or a removable battery: its leads and voltage, with
/// where the voltage was read.
pub(crate) fn state_source(
    session: &mut Session,
    kind: SourceKind,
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
            .set_source(kind, plus, minus, volts, source)
            .map_err(|e| e.to_string())?;
        format!(
            "{} stated: {} V from {} back to {} ({}, revision {}).",
            match s.kind {
                SourceKind::External => "Supply",
                SourceKind::Battery => "Removable battery",
            },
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

/// States the source's current limit and a battery's usable energy; `None` keeps what is stated.
pub(crate) fn set_source_limits_in(
    session: &mut Session,
    max_amps: Option<Figure>,
    usable_wh: Option<Figure>,
) -> Result<String, String> {
    let mut power = power_of(session)?;
    let said = {
        let s = power
            .set_source_limits(max_amps, usable_wh)
            .map_err(|e| e.to_string())?;
        let or_unknown = |f: &Option<Figure>, unit: &str| {
            f.as_ref()
                .map_or_else(|| "unknown".to_owned(), |f| f.text(unit))
        };
        format!(
            "{} limits stated (revision {}): current at most {}; usable energy {}.",
            s.kind.label(),
            s.revision,
            or_unknown(&s.max_amps, "A"),
            match s.kind {
                SourceKind::External => "none, it stores no energy".to_owned(),
                SourceKind::Battery => or_unknown(&s.usable_wh, "Wh"),
            }
        )
    };
    let bytes = power.bytes().map_err(|e| e.to_string())?;
    stage(session, record::PATH, bytes, "Set source limits")?;
    Ok(said)
}

/// States a converter between the source and its loads.
pub(crate) fn state_converter_in(
    session: &mut Session,
    converter: Converter,
) -> Result<String, String> {
    let mut power = power_of(session)?;
    let said = {
        let c = power.set_converter(converter).map_err(|e| e.to_string())?;
        format!(
            "Converter {} stated ({} {} V, revision {}): in at {} back by {}, out at {} back by              {}; efficiency {}.",
            c.part,
            c.kind.label(),
            c.volts,
            c.revision,
            c.input.label(),
            c.input_return.label(),
            c.output.label(),
            c.output_return.label(),
            c.efficiency
                .as_ref()
                .map_or_else(|| "follows from its input voltage".to_owned(), |e| e.text(""))
        )
    };
    let bytes = power.bytes().map_err(|e| e.to_string())?;
    stage(session, record::PATH, bytes, "State converter")?;
    Ok(said)
}

/// States `part`'s idle draw and startup peak; `None` keeps what is stated.
pub(crate) fn set_load_draws_in(
    session: &mut Session,
    part: &str,
    idle_amps: Option<Figure>,
    startup_amps: Option<Figure>,
) -> Result<String, String> {
    let mut power = power_of(session)?;
    let said = {
        let l = power
            .set_load_draws(part, idle_amps, startup_amps)
            .map_err(|e| e.to_string())?;
        let or_unknown = |f: &Option<Figure>| {
            f.as_ref()
                .map_or_else(|| "unknown".to_owned(), |f| f.text("A"))
        };
        format!(
            "Load {part} (revision {}): idle {}; startup peak {}.",
            l.revision,
            or_unknown(&l.idle_amps),
            or_unknown(&l.startup_amps)
        )
    };
    let bytes = power.bytes().map_err(|e| e.to_string())?;
    stage(session, record::PATH, bytes, "Set load draws")?;
    Ok(said)
}

/// Every supply and return of `session`, followed from its source over its bench and through the
/// copper of each board placing a part, with each figure read at `ambient_c` °C when one is given.
pub(crate) fn account_in(session: &Session, ambient_c: Option<f64>) -> Result<Account, String> {
    let power = power_of(session)?;
    let bench = circuit::bench(session)?;
    let boards = paths::boards_of(session)?;
    let inputs = paths::inputs(&boards);
    account::account(
        session.project(),
        bench.as_ref().map(|(layout, contacts)| (layout, contacts)),
        &inputs,
        &power,
        ambient_c,
    )
    .map_err(|e| e.to_string())
}

/// [`account_in`], kept in `session` as the derived network 07 and 13 read
/// ([`lince_ailuros_project::power::network`]), made from the power record, the bench and the
/// boards it followed.
pub(crate) fn account_kept_in(
    session: &mut Session,
    ambient_c: Option<f64>,
) -> Result<Account, String> {
    let a = account_in(session, ambient_c)?;
    let mut inputs = vec![record::PATH.to_owned()];
    for path in ["bench/layout.json", "bench/contacts.csv"] {
        if session.bytes_of(path).is_some() {
            inputs.push(path.to_owned());
        }
    }
    inputs.extend(paths::boards_of(session)?.into_iter().map(|(path, _, _)| path));
    network::keep(session, &a, inputs)
        .map_err(|e| super::refusal("Account for every supply and return", &e))?;
    Ok(a)
}

/// A temperature table typed beside a figure, or none when its factors are left empty.
fn thermal_of(factors: &str, source: &str) -> Result<Option<Thermal>, String> {
    if factors.trim().is_empty() {
        return Ok(None);
    }
    record::parse_thermal(factors, source)
        .map(Some)
        .map_err(|e| e.to_string())
}

/// A typed figure times `scale`, with its evidence and temperature table; none when left empty.
fn figure_of(
    text: &str,
    name: &str,
    scale: f64,
    stated: (Stated, &str),
    thermal: &Option<Thermal>,
) -> Result<Option<Figure>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(Figure::new(
        number(text, name)? * scale,
        stated,
        thermal.clone(),
    )))
}

/// The ambient typed for the account, or none when left empty.
fn ambient_of(text: &str) -> Result<Option<f64>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    number(text, "Ambient (°C)").map(Some)
}

/// The board `session` holds, when it places `part`: its member path, parsed file and revision.
/// `None` when the project has no board or its board does not place `part`.
type Placing = Option<(String, BoardFile, RevisionId)>;

fn board_placing(session: &Session, part: &str) -> Result<Placing, String> {
    let mut boards = paths::boards_of(session)?.into_iter()
        .filter(|(_, file, _)| board::places(file, part));
    let found = boards.next();
    if boards.next().is_some() {
        return Err(format!("{part} is placed on multiple boards. Use distinct references to select a power path."));
    }
    Ok(found)
}

/// `part`'s round trip as `session` states it now: on the board when the board places it, its
/// cables first and then the board's routed copper; otherwise on the bench, its contacts,
/// jumpers and cables.
pub(crate) fn compile_in(session: &Session, part: &str) -> Result<Compiled, String> {
    let power = power_of(session)?;
    let project = session.project().clone();
    if let Some((path, file, revision)) = board_placing(session, part)? {
        let input = BoardInput {
            path: &path,
            file: &file,
            revision,
        };
        return board::compile(&project, &input, &power, part).map_err(|e| e.to_string());
    }
    let (layout, contacts) = circuit::bench(session)?
        .ok_or("the project has neither a board placing the load nor a bench to trace")?;
    route::compile(&project, &layout, &contacts, &power, part).map_err(|e| e.to_string())
}

/// Traces `part`'s supply and return in `session`: the round trip, solved, and kept as a derived
/// member when it closes.
pub(crate) fn trace_in(session: &mut Session, part: &str) -> Result<Traced, String> {
    let compiled = compile_in(session, part)?;
    let mut traced = Traced {
        project: session.project().clone(),
        path: Path::new(compiled.graph.clone()),
        read: digests(session, &compiled),
        compiled,
        open: None,
        moved: Vec::new(),
    };
    settle(session, &mut traced)?;
    Ok(traced)
}

/// Retraces `traced` from the bench or board as `session` states it now, keeping the prior
/// prediction when the round trip does not close and recording how the losses moved.
pub(crate) fn retrace_in(session: &mut Session, traced: &mut Traced) -> Result<(), String> {
    let compiled = compile_in(session, &traced.compiled.load)?;
    traced.path.graph = compiled.graph.clone();
    traced.read = digests(session, &compiled);
    traced.compiled = compiled;
    settle(session, traced)
}

/// Solves `traced`'s path again, records how the losses moved, and keeps a closed round trip.
fn settle(session: &mut Session, traced: &mut Traced) -> Result<(), String> {
    let before = traced.path.prior().cloned();
    let load = traced.compiled.load.clone();
    let load_at = traced.compiled.load_at.clone();
    match traced.path.retrace(&load_at) {
        Round::Complete(trip) => {
            traced.open = None;
            traced.moved = before
                .as_ref()
                .map(|b| route::moved(b, &trip))
                .unwrap_or_default();
            let kept = SavedPath::of(&load, &load_at, &traced.path.graph)
                .and_then(|s| s.bytes())
                .map_err(|e| e.to_string())?;
            let path = saved::path(&load).map_err(|e| e.to_string())?;
            session
                .stage_derived(
                    &path,
                    kept,
                    traced.compiled.inputs.clone(),
                    saved::PRODUCER.to_owned(),
                )
                .map_err(|e| super::refusal("Trace supply and return", &e))?;
        }
        Round::Incomplete { .. } => {
            let why = traced.compiled.open.join("; ");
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

/// States the resistance of the jumper or cable `part`: a cable when it carries `lead`, a
/// jumper between two contacts otherwise. Answers what it replaced.
pub(crate) fn set_conductor_in(
    session: &mut Session,
    part: &str,
    lead: Option<Pin>,
    ohms: f64,
    stated: (Stated, &str),
) -> Result<Option<f64>, String> {
    let mut power = power_of(session)?;
    let kind = if lead.is_some() {
        ConductorKind::Cable
    } else {
        ConductorKind::Jumper
    };
    let before = power
        .set_conductor(part, kind, lead, ohms, stated)
        .map_err(|e| e.to_string())?;
    let bytes = power.bytes().map_err(|e| e.to_string())?;
    stage(session, record::PATH, bytes, "Set conductor resistance")?;
    Ok(before)
}

/// Replaces the estimate of the traced element named `element` (a hole, a jumper or cable, or a
/// track's or via's identity) with a measured `ohms`: the measurement is stated in
/// `bench/power.json`, the round trip is compiled again, and the answer says what left the
/// voltage drop and the heat sum and what took its place.
pub(crate) fn replace_estimate_in(
    session: &mut Session,
    traced: &mut Traced,
    element: &str,
    ohms: f64,
    source: &str,
) -> Result<String, String> {
    let wanted = element.trim();
    let found = traced
        .compiled
        .elements
        .iter()
        .find(|e| e.at.key.components().last().is_some_and(|(_, v)| v == wanted))
        .cloned()
        .ok_or_else(|| format!("the traced round trip has no element {wanted:?}"))?;
    // What the replacement takes out of the path, before anything is written.
    let mut replacing = traced.path.graph.clone();
    let replaced = replacing
        .replace(
            &found.at,
            Segment {
                at: found.at.clone(),
                revision: RevisionId("the measurement".to_owned()),
                ohms,
                source: Estimate::Measured,
            },
        )
        .map_err(|e| e.to_string())?;
    let stated = (Stated::Measured, source);
    match &found.at.key {
        ObjectKey::Contact { hole } => {
            set_contact(session, hole, ohms, Stated::Measured, source)?;
        }
        ObjectKey::Conductor { part } => {
            let lead = power_of(session)?
                .conductor(part)
                .and_then(|c| c.lead.clone());
            set_conductor_in(session, part, lead, ohms, stated)?;
        }
        ObjectKey::Copper { board, uuid } => {
            let mut power = power_of(session)?;
            power
                .set_copper(board, uuid, ohms, stated)
                .map_err(|e| e.to_string())?;
            let bytes = power.bytes().map_err(|e| e.to_string())?;
            stage(session, record::PATH, bytes, "Replace estimate")?;
        }
        other => return Err(format!("{other} carries no resistance of its own")),
    }
    retrace_in(session, traced)?;
    let now = traced
        .compiled
        .elements
        .iter()
        .find(|e| e.at == found.at)
        .ok_or_else(|| format!("{} left the round trip", found.at.key))?;
    if now.compiled.ohms != ohms || now.source != Estimate::Measured {
        return Err(format!("{} was not replaced: {}", found.at.key, now.text()));
    }
    let gone = |r: &lince_ailuros_project::power::Removal| {
        format!("{} Ω ({}, {})", r.ohms, r.source.label(), r.revision.0)
    };
    Ok(format!(
        "{}: {} left the voltage drop and {} left the I²R heat; {ohms} Ω measured stands in \
         their place at {}. Losses: {}",
        found.at.key,
        gone(&replaced.removed_from_voltage),
        gone(&replaced.removed_from_heat),
        now.revision.0,
        moved_line(traced)
    ))
}

/// The `Elements` line of `traced`: every modelled segment with its location, resistance,
/// basis, length and revision, supply side first.
pub(crate) fn elements_line(traced: &Traced) -> String {
    if traced.compiled.elements.is_empty() {
        return "no elements: the round trip does not close".to_owned();
    }
    traced
        .compiled
        .elements
        .iter()
        .map(|e| {
            let side = if e.supply { "supply" } else { "return" };
            format!("{side}: {}", e.text())
        })
        .collect::<Vec<_>>()
        .join(" | ")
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
    let side = |segments: &[Segment]| {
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

/// `line` of `traced`, said as stale while a member it read has changed: no fresh verdict is
/// given until it is traced again.
pub(crate) fn stale_or(session: &Session, traced: &Traced, line: fn(&Traced) -> String) -> String {
    let mut changed = traced.changed(session);
    for path in traced.read.keys().filter(|p| p.ends_with(".kicad_pcb")) {
        if let Some(bytes) = session.bytes_of(path)
            && let Err(reason) = lince_ecad::kicad::board::BoardFile::parse(path, bytes)
                .and_then(|f| lince_ecad::kicad::finished::current(&f))
        {
            changed.push(reason);
        }
    }
    if changed.is_empty() {
        return line(traced);
    }
    format!(
        "stale: {} changed since the trace, so no fresh verdict is given until Trace supply and \
         return runs again · as last traced: {}",
        changed.join(", "),
        line(traced)
    )
}

/// The `Round trip` line of `traced`.
pub(crate) fn round_line(traced: &Traced) -> String {
    let prior = traced.path.prior().map(ohms_of);
    match (&traced.open, prior) {
        (None, Some(trip)) => format!("{} · {trip}", traced.compiled.load),
        (Some(why), Some(trip)) => format!(
            "{} · open: {why} · the prior prediction is kept and no fresh verdict is given: {trip}",
            traced.compiled.load
        ),
        (Some(why), None) => {
            format!("{} · open: {why} · nothing predicted yet", traced.compiled.load)
        }
        (None, None) => format!("{} · not traced", traced.compiled.load),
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
        traced.compiled.simultaneous.len(),
        traced.compiled.simultaneous.join(", ")
    );
    if !at_node.is_empty() {
        line.push_str(&format!(" · {}", at_node.join(", ")));
    }
    if !traced.compiled.elsewhere.is_empty() {
        line.push_str(&format!(
            " · on the same supply at other nodes, not in this round trip: {}",
            traced.compiled.elsewhere.join(", ")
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

    // The drive on its stand, fed through the traced loop.
    {
        let row = look::wrap_row(w, section);
        let speed = field(w, row, "Imposed speed (rad/s)", "50", 70.);
        let ohms = field(w, row, "Drive loop (Ω)", "", 60.);
        let v = view.clone();
        look::button(w, row, "Drive stand", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, ohms);
            let said = number(&look::field_text(w, speed), "Imposed speed (rad/s)").and_then(
                |speed| {
                    let typed = if typed.trim().is_empty() {
                        None
                    } else {
                        Some(number(&typed, "Drive loop (Ω)")?)
                    };
                    drive_stand_text(speed, typed, traced_loop(w, &shared))
                },
            );
            match said {
                Ok(said) | Err(said) => v.say(w, said),
            }
        });
        let v = view.clone();
        look::button(w, row, "Reduced drive", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, ohms);
            let said = number(&look::field_text(w, speed), "Imposed speed (rad/s)").and_then(
                |speed| {
                    let typed = if typed.trim().is_empty() {
                        None
                    } else {
                        Some(number(&typed, "Drive loop (Ω)")?)
                    };
                    reduced_drive_text(speed, typed, traced_loop(w, &shared))
                },
            );
            match said {
                Ok(said) | Err(said) => v.say(w, said),
            }
        });
    }

    // The selected assembly as one coupled experiment (17): its keyed devices and mated contacts,
    // compiled into solver nodes, with an open return or a signal cycle refused by name.
    {
        let row = look::wrap_row(w, section);
        let v = view.clone();
        look::button(w, row, "Assembly experiment", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let built = shared.session.borrow().assembly_experiment();
            match built {
                Ok(experiment) => v.say(w, format!("Assembly experiment: {}", experiment.text())),
                Err(why) => v.say(w, format!("Assembly experiment not built: {why}")),
            }
        });
    }

    experiment::controls(w, section, view);
    drive::controls(w,section,view);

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
    {
        let v = view.clone();
        look::button(w, row, "State removable battery", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let said = number(&look::field_text(w, volts), "Supply (V)").and_then(|volts| {
                state_source(
                    &mut shared.session.borrow_mut(),
                    SourceKind::Battery,
                    &look::field_text(w, plus),
                    &look::field_text(w, minus),
                    volts,
                    &look::field_text(w, supply_source),
                )
            });
            done(w, &v, &shared, said);
        });
    }

    // The source's limits. The temperature factors apply to each figure typed in this press;
    // a figure left empty keeps what is stated.
    let row = look::wrap_row(w, section);
    let max_amps = field(w, row, "Source current limit (A)", "", 70.);
    let usable = field(w, row, "Usable energy (Wh)", "", 70.);
    let limits_source = field(w, row, "Limits source", "", 160.);
    let limits_factors = field(w, row, "Temperature factors", "", 160.);
    let limits_thermal = field(w, row, "Temperature source", "", 160.);
    for (label, basis) in [
        ("Set measured source limits", Stated::Measured),
        ("Set estimated source limits", Stated::Estimated),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = [max_amps, usable, limits_source, limits_factors, limits_thermal]
                .map(|f| look::field_text(w, f));
            let said = limits_here(&shared, basis, &typed);
            done(w, &v, &shared, said);
        });
    }

    // A converter between the source and its loads.
    let row = look::wrap_row(w, section);
    let converter_fields = [
        ("Converter", 60.),
        ("Converter input", 60.),
        ("Input return", 60.),
        ("Converter output", 60.),
        ("Output return", 60.),
        ("Output (V)", 50.),
        ("Efficiency (%) (empty: linear)", 60.),
        ("Converter idle draw (A)", 60.),
        ("Converter startup peak (A)", 60.),
        ("Output limit (A)", 60.),
        ("Converter source", 160.),
        ("Converter temperature factors", 160.),
        ("Converter temperature source", 160.),
    ]
    .map(|(name, width)| field(w, row, name, "", width));
    for (label, basis) in [
        ("State measured converter", Stated::Measured),
        ("State estimated converter", Stated::Estimated),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = converter_fields.map(|f| look::field_text(w, f));
            let said = converter_here(&shared, basis, &typed);
            done(w, &v, &shared, said);
        });
    }

    // The selected load's idle draw and startup peak.
    let row = look::wrap_row(w, section);
    let draw_fields = [
        ("Idle draw (A)", 60.),
        ("Startup peak (A)", 60.),
        ("Draw source", 160.),
        ("Draw temperature factors", 160.),
        ("Draw temperature source", 160.),
    ]
    .map(|(name, width)| field(w, row, name, "", width));
    for (label, basis) in [
        ("Set measured load draws", Stated::Measured),
        ("Set estimated load draws", Stated::Estimated),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = draw_fields.map(|f| look::field_text(w, f));
            let said = draws_here(&shared, basis, &typed);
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
                Some(t) => Arc::from(stale_or(&shared.session.borrow(), t, line)),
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
    answer(w, "Elements", elements_line);

    // A jumper's or cable's resistance.
    let row = look::wrap_row(w, section);
    let part = field(w, row, "Jumper or cable", "", 80.);
    let carries = field(w, row, "Supply lead it carries (cables)", "", 80.);
    let wire = field(w, row, "Conductor resistance (Ω)", "", 80.);
    let wire_source = field(w, row, "Conductor source", "", 160.);
    for (label, basis) in [
        ("Set measured conductor resistance", Stated::Measured),
        ("Set estimated conductor resistance", Stated::Estimated),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = [part, carries, wire, wire_source].map(|f| look::field_text(w, f));
            let traces = traces(w);
            let said = conductor_here(&shared, &traces, basis, &typed);
            done(w, &v, &shared, said);
        });
    }

    // Replacing an estimate on the traced round trip with a measurement.
    let row = look::wrap_row(w, section);
    let element = field(w, row, "Element (hole, jumper, cable or copper id)", "", 160.);
    let measured = field(w, row, "Measured (Ω)", "", 70.);
    let measured_source = field(w, row, "Resistance measurement source", "", 160.);
    {
        let v = view.clone();
        look::button(w, row, "Replace estimate with measurement", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = [element, measured, measured_source].map(|f| look::field_text(w, f));
            let traces = traces(w);
            let said = replace_here(&shared, &traces, &typed);
            done(w, &v, &shared, said);
        });
    }

    // The saved experiment's timing limits and source schedule.
    link::controls(w, section, view);
    wireless::controls(w, section, view);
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
            let typed = super::studies::forms::text(w, experiment);
            let id = typed.trim();
            if id.is_empty() {
                return Arc::from("name the experiment whose limits and schedule to state");
            }
            Arc::from(experiment_line(&shared.session.borrow(), id))
        });
    }
    energy::controls(w, section, view, experiment);

    // Every supply and return, followed from the source.
    let row = look::wrap_row(w, section);
    let ambient = field(w, row, "Ambient (°C)", "", 50.);
    {
        let v = view.clone();
        look::button(w, row, "Account for every supply and return", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let said = ambient_of(&look::field_text(w, ambient))
                .and_then(|t| account_kept_in(&mut shared.session.borrow_mut(), t))
                .map(|a| format!("Accounted and kept for 07 and 13: {}", a.energy_line()));
            done(w, &v, &shared, said);
        });
    }
    // All six lines describe one solve at the selected temperature. Editing
    // the ambient alone changes the preview, never the retained evidence.
    let v = view.clone();
    let account = w.memo(move |w| -> Result<Rc<Account>, Arc<str>> {
        let Some(shared) = v.shared(w) else {
            return Err(Arc::from("no project opened"));
        };
        let _ = w.get(shared.turn);
        let text = super::studies::forms::text(w, ambient);
        ambient_of(&text)
            .and_then(|t| account_in(&shared.session.borrow(), t))
            .map(Rc::new)
            .map_err(|why| Arc::from(format!("not accounted: {why}")))
    });
    let accounted = |w: &mut World, name: &str, line: fn(&Account) -> String| {
        look::status(w, section, name, move |w| match w.read(account) {
            Ok(a) => Arc::from(line(&a)),
            Err(why) => why,
        });
    };
    accounted(w, "Power tree", Account::tree_line);
    accounted(w, "Energy and losses", Account::energy_line);
    accounted(w, "Limits", Account::limits_line);
    accounted(w, "Unknown", Account::unknown_line);
    accounted(w, "Account elements", Account::elements_line);
    accounted(w, "Losses by location", Account::losses_line);

    // A board's copper: its thickness and material, an estimated path and its replacement, a
    // pad's contact, and a path between two pads calculated.
    paths::controls(w, section, view, ambient);

    // The designer's timeline over its declared ranges, at the same ambient.
    timeline::controls(w, section, view, ambient);
}

/// `Set … source limits` from the typed current limit, usable energy, source and temperature
/// table.
fn limits_here(
    shared: &Shared,
    basis: Stated,
    [max_amps, usable, source, factors, thermal]: &[String; 5],
) -> Result<String, String> {
    let thermal = thermal_of(factors, thermal)?;
    let stated = (basis, source.as_str());
    let max_amps = figure_of(max_amps, "Source current limit (A)", 1.0, stated, &thermal)?;
    let usable = figure_of(usable, "Usable energy (Wh)", 1.0, stated, &thermal)?;
    if max_amps.is_none() && usable.is_none() {
        return Err("Type a current limit or a usable energy to state.".to_owned());
    }
    set_source_limits_in(&mut shared.session.borrow_mut(), max_amps, usable)
}

/// `State … converter` from the typed part, pins, voltage, efficiency, figures and evidence.
fn converter_here(shared: &Shared, basis: Stated, typed: &[String; 13]) -> Result<String, String> {
    let [part, input, input_return, output, output_return, volts, efficiency, idle, startup, max, source, factors, thermal] =
        typed;
    let thermal = thermal_of(factors, thermal)?;
    let stated = (basis, source.as_str());
    let pin = |text: &str| Pin::parse(text).map_err(|e| e.to_string());
    let efficiency = figure_of(efficiency, "Efficiency (%)", 0.01, stated, &thermal)?;
    let converter = Converter {
        part: part.trim().to_owned(),
        kind: if efficiency.is_some() {
            ConverterKind::Switching
        } else {
            ConverterKind::Linear
        },
        input: pin(input)?,
        input_return: pin(input_return)?,
        output: pin(output)?,
        output_return: pin(output_return)?,
        volts: number(volts, "Output (V)")?,
        efficiency,
        idle_amps: figure_of(idle, "Converter idle draw (A)", 1.0, stated, &thermal)?,
        startup_amps: figure_of(startup, "Converter startup peak (A)", 1.0, stated, &thermal)?,
        max_amps: figure_of(max, "Output limit (A)", 1.0, stated, &thermal)?,
        source: source.clone(),
        revision: 0,
    };
    state_converter_in(&mut shared.session.borrow_mut(), converter)
}

/// `Set … load draws` at the selected pin, from the typed idle draw, startup peak and evidence.
fn draws_here(
    shared: &Shared,
    basis: Stated,
    [idle, startup, source, factors, thermal]: &[String; 5],
) -> Result<String, String> {
    let selected = shared
        .selected()
        .ok_or("Select a load's pin on the sheet, or the contact its lead is in.")?;
    let part = selected_pin(&shared.session.borrow(), &selected.key)?.part;
    let thermal = thermal_of(factors, thermal)?;
    let stated = (basis, source.as_str());
    let idle = figure_of(idle, "Idle draw (A)", 1.0, stated, &thermal)?;
    let startup = figure_of(startup, "Startup peak (A)", 1.0, stated, &thermal)?;
    if idle.is_none() && startup.is_none() {
        return Err("Type an idle draw or a startup peak to state.".to_owned());
    }
    set_load_draws_in(&mut shared.session.borrow_mut(), &part, idle, startup)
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

/// `Set … conductor resistance` from the typed part, carried lead, resistance and source, then
/// the traced round trip compiled again with the losses that moved.
fn conductor_here(
    shared: &Shared,
    traces: &Traces,
    basis: Stated,
    [part, carries, ohms, source]: &[String; 4],
) -> Result<String, String> {
    let ohms = number(ohms, "Conductor resistance (Ω)")?;
    let lead = if carries.trim().is_empty() {
        None
    } else {
        Some(Pin::parse(carries).map_err(|e| e.to_string())?)
    };
    let kind = if lead.is_some() { "cable" } else { "jumper" };
    let before = set_conductor_in(
        &mut shared.session.borrow_mut(),
        part,
        lead,
        ohms,
        (basis, source),
    )?;
    let mut said = format!(
        "{kind} {}: {} → {ohms} Ω ({}).",
        part.trim(),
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

/// `Replace estimate with measurement` on the traced round trip of this project.
fn replace_here(
    shared: &Shared,
    traces: &Traces,
    [element, ohms, source]: &[String; 3],
) -> Result<String, String> {
    let ohms = number(ohms, "Measured (Ω)")?;
    let mut all = traces.0.borrow_mut();
    let traced = all
        .iter_mut()
        .find(|t| t.project == shared.project)
        .ok_or("Trace supply and return first: an estimate is replaced on a traced round trip.")?;
    replace_estimate_in(
        &mut shared.session.borrow_mut(),
        traced,
        element,
        ohms,
        source,
    )
}

/// `Trace supply and return` from the load whose pin or contact is selected.
fn trace_here(shared: &Shared, traces: &Traces) -> Result<String, String> {
    let selected = shared
        .selected()
        .ok_or("Select a load's pin on the sheet, or the contact its lead is in.")?;
    let pin = selected_pin(&shared.session.borrow(), &selected.key)?;
    let mut all = traces.0.borrow_mut();
    // The same load traced again keeps its prior prediction, so an open return withholds a
    // fresh verdict instead of starting from nothing.
    if let Some(traced) = all
        .iter_mut()
        .find(|t| t.project == shared.project && t.compiled.load == pin.part)
    {
        retrace_in(&mut shared.session.borrow_mut(), traced)?;
        return Ok(format!("Traced {} again: {}", pin.part, round_line(traced)));
    }
    let traced = trace_in(&mut shared.session.borrow_mut(), &pin.part)?;
    let said = format!("Traced {}: {}", pin.part, round_line(&traced));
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

/// The synthetic availability threshold of the drive's ideal terminal observer (17).
const DRIVE_THRESHOLD_V: f64 = 4.65;

/// `Drive stand` (17, "Repeat the slower case with the replacement conductor of 0.10 Ω"): the
/// Record's synthetic DC motor held at `radians_per_s` on a speed-controlled stand, its winding
/// solved in the same electrical group as the supply and return loop. The loop is `typed` when
/// given, else the traced round trip's loop when it is closed and fresh — so a replaced conductor
/// reaches the motor — else the Record's 0.20 Ω. The current is solved again from the whole loop,
/// never reused from a constant-load prediction.
pub(crate) fn drive_stand_text(
    radians_per_s: f64,
    typed: Option<f64>,
    traced: Option<f64>,
) -> Result<String, String> {
    use lince_network_solver::motor::{Availability, Boundary, Drive, Wiring};
    let record = Drive::default();
    let (loop_ohms, basis) = match (typed, traced) {
        (Some(ohms), _) => (ohms, "typed"),
        (None, Some(ohms)) => (ohms, "the traced round trip"),
        (None, None) => (record.loop_ohms, "the Record's loop"),
    };
    let drive = Drive {
        loop_ohms,
        ..record
    };
    let stand = drive
        .on_stand(Wiring::bench(), Boundary::ImposedSpeed { radians_per_s })
        .map_err(|e| format!("Drive stand refused: {e:?}"))?;
    let r = stand.reading().map_err(|e| format!("Drive stand refused: {e:?}"))?;
    let (availability, warning) = stand
        .observe(DRIVE_THRESHOLD_V)
        .map_err(|e| format!("Drive stand refused: {e:?}"))?;
    let observer = match (availability, warning) {
        (Availability::Available, _) => format!("available at or above {DRIVE_THRESHOLD_V} V"),
        (Availability::Unavailable, Some(w)) => format!(
            "unavailable: rail {:.5} V below {} V at {:.4} A through a {} Ω loop, shaft held at \
             {radians_per_s} rad/s",
            w.rail_volts, w.threshold_volts, w.amps, w.loop_ohms
        ),
        (Availability::Unavailable, None) => "unavailable".to_owned(),
    };
    // One second of the steady stand over the drive, its loop and the stand (17): nothing is
    // stored, the shaft's work is absorbed by the stand, and the loop and winding are losses.
    let energy = {
        use lince_ailuros_project::coupled::{Budget, Term};
        Budget {
            boundary: "the drive, its supply loop and the stand".to_owned(),
            interval_s: (0., 1.),
            supplied: vec![Term::new("source", r.source_watts, 0.)],
            stored_change: Vec::new(),
            work: vec![Term::new("shaft, absorbed by the stand", r.mechanical_watts, 0.)],
            losses: vec![
                Term::new("loop", r.loop_watts, 0.),
                Term::new("winding", r.winding_watts, 0.),
            ],
            into_thermal: Vec::new(),
            thermal_inputs: Vec::new(),
            numerical_tolerance_j: 1e-6,
        }
        .check()
        .map_or_else(|why| format!("not balanced: {why}"), |checked| checked.text())
    };
    Ok(format!(
        "{radians_per_s} rad/s · back EMF {:.4} V · {:.5} A · rail {:.5} V · loop {loop_ohms} Ω \
         ({basis}) {:.4} W · winding {:.4} W · shaft {:.4} W · source {:.4} W · residual {:.6} W \
         · energy over 1 s, steady: {energy} · observer {observer}",
        r.back_emf_v,
        r.amps,
        r.rail_volts,
        r.loop_watts,
        r.winding_watts,
        r.mechanical_watts,
        r.source_watts,
        r.residual_watts
    ))
}

/// `Reduced drive` (17, "Test `drive_detail`"): the same drive replaced by its algebraic current,
/// torque and loss relations, with no winding solver at all, on the same loop as
/// [`drive_stand_text`]. It must reproduce the resolved stand's rail, current and observer within
/// 1 mV, 1 mA and the same verdict, and it refuses a startup transient by name.
pub(crate) fn reduced_drive_text(
    radians_per_s: f64,
    typed: Option<f64>,
    traced: Option<f64>,
) -> Result<String, String> {
    use lince_network_solver::motor::{Availability, Boundary, Drive, Question, Wiring};
    let refused = |e| format!("Reduced drive refused: {e:?}");
    let record = Drive::default();
    let loop_ohms = typed.or(traced).unwrap_or(record.loop_ohms);
    let drive = Drive {
        loop_ohms,
        ..record
    };
    let reduced = drive.reduced(radians_per_s).map_err(refused)?;
    let r = reduced
        .on_supply(drive.supply_volts, loop_ohms)
        .map_err(refused)?;
    let observer = reduced
        .observe(drive.supply_volts, loop_ohms, DRIVE_THRESHOLD_V)
        .map_err(refused)?;
    let draw = reduced.at_terminal(r.rail_volts).map_err(refused)?;
    // The resolved stand, built only to compare and dropped before anything is said.
    let reference = {
        let stand = drive
            .on_stand(Wiring::bench(), Boundary::ImposedSpeed { radians_per_s })
            .map_err(refused)?;
        let reading = stand.reading().map_err(refused)?;
        let (available, _) = stand.observe(DRIVE_THRESHOLD_V).map_err(refused)?;
        (reading, available)
    };
    let agrees = (r.rail_volts - reference.0.rail_volts).abs() <= 1e-3
        && (r.amps - reference.0.amps).abs() <= 1e-3
        && observer == reference.1
        && r.residual_watts.abs() <= 1e-3;
    let startup = match reduced.admits(Question::Startup) {
        Ok(()) => "startup transient admitted".to_owned(),
        Err(why) => format!("startup transient refused: {why}"),
    };
    Ok(format!(
        "reduced, {} solver unknowns · {:.5} A · torque {:.5} N·m · rail {:.5} V · loop {:.4} W \
         · winding {:.4} W · shaft {:.4} W · residual {:.6} W · observer {} · {} the resolved \
         stand · {startup}",
        reduced.solver_unknowns(),
        draw.amps,
        draw.torque_nm,
        r.rail_volts,
        r.loop_watts,
        draw.winding_watts,
        draw.mechanical_watts,
        r.residual_watts,
        if observer == Availability::Available {
            "available"
        } else {
            "unavailable"
        },
        if agrees { "agrees with" } else { "DISAGREES with" },
    ))
}

/// The loop resistance of `project`'s traced round trip, when it is closed and nothing it read
/// has changed since.
fn traced_loop(w: &mut World, shared: &Shared) -> Option<f64> {
    let traces = traces(w);
    let all = traces.0.borrow();
    let traced = all.iter().find(|t| t.project == shared.project)?;
    if traced.open.is_some() || !traced.changed(&shared.session.borrow()).is_empty() {
        return None;
    }
    traced.path.prior().map(|trip| trip.loop_ohms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::bench::{JumperDoc, LayoutDoc};
    use lince_ailuros_project::session::Seed;

    /// 17 line 52: at 50 rad/s the Record's 0.20 Ω loop leaves the observer unavailable at
    /// 4.60 V; the 0.10 Ω replacement, from the trace or typed, gives `4 / 1.90` A, about
    /// 4.78947 V and restored availability — not the 4.80 V a constant 2 A load would predict.
    #[test]
    fn the_replacement_conductor_reaches_the_drive_and_restores_availability() {
        let before = drive_stand_text(50., None, None).unwrap();
        assert!(before.contains("2.00000 A") && before.contains("rail 4.60000 V"), "{before}");
        assert!(before.contains("observer unavailable"), "{before}");
        // 17 line 16: the steady second balances over the drive, its loop and the stand.
        assert!(before.contains("closes within the numerical tolerance"), "{before}");
        let after = drive_stand_text(50., None, Some(0.10)).unwrap();
        assert!(after.contains(&format!("{:.5} A", 4. / 1.90)), "{after}");
        assert!(after.contains("rail 4.78947 V"), "{after}");
        assert!(after.contains("(the traced round trip)"), "{after}");
        assert!(after.contains("observer available"), "{after}");
        assert!(!after.contains("rail 4.80000 V"));
        let typed = drive_stand_text(50., Some(0.10), Some(0.30)).unwrap();
        assert!(typed.contains("(typed)") && typed.contains("rail 4.78947 V"), "{typed}");
        assert!(drive_stand_text(50., Some(-1.), None).is_err());
    }

    /// 17 line 59: the reduced drive owns no solver, agrees with the resolved stand at both
    /// steady speeds and after the 0.10 Ω change, and refuses a startup transient.
    #[test]
    fn the_reduced_drive_agrees_with_the_stand_and_refuses_a_startup() {
        for (speed, rail) in [(100., "rail 4.70000 V"), (50., "rail 4.60000 V")] {
            let said = reduced_drive_text(speed, None, None).unwrap();
            assert!(said.starts_with("reduced, 0 solver unknowns"), "{said}");
            assert!(said.contains(rail) && said.contains("agrees with the resolved"), "{said}");
            assert!(said.contains("startup transient refused"), "{said}");
        }
        let changed = reduced_drive_text(50., Some(0.10), None).unwrap();
        assert!(changed.contains("rail 4.78947 V") && changed.contains("observer available"));
    }

    /// J1 supplies 5 V from A1 and takes its return at A6; W1 joins strip 1 to strip 3 and W2
    /// strip 5 to strip 6; the load U1 sits across strips 3 and 5.
    const CONTACTS: &str = "part,pin,socket\nJ1,1,A1\nJ1,2,A6\nW1,1,B1\nW1,2,B3\nU1,1,C3\n\
                            U1,2,C5\nW2,1,B5\nW2,2,B6\n";

    fn contact(hole: &str) -> ObjectKey {
        ObjectKey::Contact {
            hole: hole.to_owned(),
        }
    }

    const MEASURED: (Stated, &str) = (Stated::Measured, "four-wire meter");

    /// A project of the builder's own with the six-strip bench of [`CONTACTS`] staged, and the
    /// supply stated at J1.1 and J1.2.
    fn bench_project() -> Session {
        bench_project_with(CONTACTS)
    }

    /// As [`bench_project`], with the contact table `table`.
    fn bench_project_with(table: &str) -> Session {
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
            .stage_source("bench/contacts.csv", table.as_bytes().to_vec(), source)
            .unwrap();
        state_supply(&mut session, "J1.1", "J1.2", 5.0, "bench supply display").unwrap();
        session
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
    /// The answers are the page's synthetic values, worked by hand: a 0.20 Ω round trip (seven
    /// contacts and two jumper wires of 10 mΩ, A1 at 110 mΩ) at 5 V and 2 A leaves
    /// 5 − 2·0.20 = 4.60 V and 2²·0.20 = 0.80 W, below the trial 4.70 V; A1 from 110 mΩ to 10 mΩ
    /// makes it 0.10 Ω, 4.80 V and 0.40 W, and A1's own loss is the one that moves,
    /// 2²·0.11 = 0.44 W to 2²·0.01 = 0.04 W. 1 kΩ·100 pF·ln(7/3) = 84.73 ns passes a
    /// 120 ns limit, 200 pF's 169.46 ns fails it, no limit is unknown; 2 W·900 s + 6 W·2700 s =
    /// 18 000 J = 5 Wh.
    #[test]
    fn trace_supply_and_return_from_a_load_and_keep_the_experiment_limits() {
        let mut session = bench_project();
        for hole in ["A1", "B1", "B3", "C3", "C5", "B5", "B6", "A6"] {
            let ohms = if hole == "A1" { 0.11 } else { 0.01 };
            set_contact(&mut session, hole, ohms, Stated::Measured, "four-wire meter").unwrap();
        }
        for part in ["W1", "W2"] {
            set_conductor_in(&mut session, part, None, 0.01, MEASURED).unwrap();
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
        assert!(round.contains("contact A1 0.11 Ω (measured) → contact B1"), "{round}");
        let consumers = consumers_line(&traced);
        assert!(consumers.starts_with("1 drawing at once"), "{consumers}");
        assert!(consumers.contains("2 A at contact C3"), "{consumers}");
        let margin = margin_line(&traced);
        assert!(margin.contains("margin -0.1000 V · fail"), "{margin}");
        let holes = traced.compiled.route.as_ref().map(|r| r.holes().len());
        assert_eq!(holes, Some(8), "the overlay marks every contact");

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
        let before = set_contact(&mut session, "A1", 0.01, Stated::Measured, "after cleaning");
        assert_eq!(before.unwrap(), Some(0.11));
        retrace_in(&mut session, &mut traced).unwrap();
        let round = round_line(&traced);
        for said in ["loop 0.1000 Ω", "4.8000 V at the load", "0.4000 W in the loop"] {
            assert!(round.contains(said), "{round}");
        }
        assert!(margin_line(&traced).ends_with("pass"));
        let moved = moved_line(&traced);
        assert!(moved.contains("contact A1 0.4400 W → 0.0400 W ← moved"), "{moved}");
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

    /// 12, "Extend `crates/ecad/src/routing.rs` so the project can compile measured jumper and
    /// cable paths first, then use layer and via data from 11. Give every element a location,
    /// source revision and units. Supply a single resistance per modeled segment to
    /// `lince-network-solver`. Replacing an estimate must remove it from both the voltage and heat
    /// calculations."
    ///
    /// The builder's route twice. On their own bench: Set measured conductor resistance for a
    /// 30 mΩ cable carrying J1.1 and for W2's wire, Set estimated conductor resistance of 90 mΩ
    /// for W1's, Trace supply and return, then Replace estimate with measurement at W1 with
    /// 10 mΩ. On the published divider card, whose board places the load: a 30 mΩ cable carrying
    /// J1.1, Trace supply and return from R1 (in at R1.1, out at R2.2), then Replace estimate with
    /// measurement at the RET track with 10 mΩ.
    ///
    /// Worked by hand. The bench loop is 8 × 10 + 90 + 10 + 30 mΩ = 0.21 Ω; replacing W1's 90 mΩ
    /// with 10 mΩ leaves 0.13 Ω, so at 2 A the load sees 5 − 2·0.13 = 4.74 V and the loop takes
    /// 2²·0.13 = 0.52 W. The card's VIN and RET are single 0.25 mm tracks of one-ounce copper,
    /// 11 mm and 20 mm long (the board file), so each is ρ·L/(w·t) with ρ = 1.724e-8 Ω·m.
    #[test]
    fn measured_jumpers_and_cables_compile_first_then_the_cards_copper_and_an_estimate_is_replaced()
    {
        let mut session = bench_project();
        for hole in ["A1", "B1", "B3", "C3", "C5", "B5", "B6", "A6"] {
            set_contact(&mut session, hole, 0.01, Stated::Measured, "four-wire meter").unwrap();
        }
        let estimate = (Stated::Estimated, "22 AWG, 150 mm, typical");
        set_conductor_in(&mut session, "W1", None, 0.09, estimate).unwrap();
        set_conductor_in(&mut session, "W2", None, 0.01, MEASURED).unwrap();
        let lead = Some(Pin::parse("J1.1").unwrap());
        set_conductor_in(&mut session, "CBL+", lead, 0.03, MEASURED).unwrap();
        let supply = selected_pin(&session, &contact("C3")).unwrap();
        state_load(&mut session, supply, "U1.2", 2.0, Some(4.70), "trial limit").unwrap();

        let mut traced = trace_in(&mut session, "U1").unwrap();
        let elements = elements_line(&traced);
        assert!(elements.starts_with("supply: conductor(CBL+) · 0.03 Ω (measured)"), "{elements}");
        let w1 = "supply: conductor(W1) · 0.09 Ω (estimated) · 0 m · at (2540000, 0) nm · \
                  bench/power.json conductor W1 revision 1";
        assert!(elements.contains(w1), "{elements}");
        assert_eq!(elements.matches(" | ").count(), 10, "eleven elements: {elements}");
        // One resistor per element, beside the source and the load.
        assert_eq!(traced.path.graph.elements().unwrap().len(), 11 + 2);
        assert!(round_line(&traced).contains("loop 0.2100 Ω"), "{}", round_line(&traced));

        let said = replace_estimate_in(&mut session, &mut traced, "W1", 0.01, "four-wire meter");
        let said = said.unwrap();
        let gone = "0.09 Ω (estimated, bench/power.json conductor W1 revision 1)";
        assert!(said.contains(&format!("{gone} left the voltage drop")), "{said}");
        assert!(said.contains(&format!("{gone} left the I²R heat")), "{said}");
        assert!(said.contains("0.01 Ω measured stands in their place at bench/power.json \
                               conductor W1 revision 2"), "{said}");
        let round = round_line(&traced);
        for said in ["loop 0.1300 Ω", "4.7400 V at the load", "0.5200 W in the loop"] {
            assert!(round.contains(said), "{round}");
        }
        assert!(!elements_line(&traced).contains("0.09 Ω"));
        let moved = moved_line(&traced);
        assert!(moved.contains("conductor(W1) 0.3600 W → 0.0400 W ← moved"), "{moved}");
        assert_eq!(moved.matches("← moved").count(), 1, "{moved}");

        // The published card: its board places the load, so the board's copper is compiled.
        const BOARD: &str = "electronics/divider.kicad_pcb";
        const RET_TRACK: &str = "9a510d2b-744a-40a6-aaeb-000000000151";
        let card = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
        );
        let mut archive =
            lince_ailuros_package::read::Archive::open_path(std::path::Path::new(card)).unwrap();
        let (mut card, _) =
            Session::open(&mut archive, lince_ailuros_package::Limits::DEFAULT).unwrap();
        state_supply(&mut card, "J1.1", "J1.3", 5.0, "bench supply display").unwrap();
        let r1 = Pin::parse("R1.1").unwrap();
        state_load(&mut card, r1, "R2.2", 0.1, Some(4.9), "the divider's design").unwrap();
        let lead = Some(Pin::parse("J1.1").unwrap());
        set_conductor_in(&mut card, "CBL+", lead, 0.03, MEASURED).unwrap();
        let mut traced = trace_in(&mut card, "R1").unwrap();
        let track = |mm: f64| 1.724e-8 * (mm * 1e-3) / (0.25e-3 * 35e-6);
        let elements = elements_line(&traced);
        let digest = card.sources()[BOARD].digest.clone();
        for said in [
            "supply: conductor(CBL+) · 0.03 Ω (measured)".to_owned(),
            format!("supply: copper({BOARD}, 9a510d2b-744a-40a6-aaeb-000000000150) · "),
            "(routed) · ".to_owned(),
            "m · at (10000000, 5000000) nm · ".to_owned(),
            format!("return: copper({BOARD}, {RET_TRACK}) · "),
            format!("{BOARD} sha256 {digest}"),
        ] {
            assert!(elements.contains(&said), "{said} in {elements}");
        }
        let loop_ohms = 0.03 + track(11.0) + track(20.0);
        let round = round_line(&traced);
        assert!(round.contains(&format!("loop {loop_ohms:.4} Ω")), "{round}");

        let said = replace_estimate_in(&mut card, &mut traced, RET_TRACK, 0.01, "meter").unwrap();
        assert!(said.contains(&format!("(routed, {BOARD} sha256 {digest}) left the voltage drop")));
        let replaced = 0.03 + track(11.0) + 0.01;
        let round = round_line(&traced);
        assert!(round.contains(&format!("loop {replaced:.4} Ω")), "{round}");
        let volts = 5.0 - 0.1 * replaced;
        assert!(round.contains(&format!("{volts:.4} V at the load")), "{round}");
        assert!(round.contains(&format!("{:.4} W in the loop", 0.01 * replaced)), "{round}");
        let kept = saved::traced(&card);
        assert!(kept.iter().any(|(path, _)| path == "bench/paths/R1.trace.json"));
    }

    /// 12, "Test `power_path` with the two loop resistances below. Verify 4.60 V becomes 4.80 V
    /// and 0.80 W becomes 0.40 W. Remove the return and require an incomplete circuit. Preserve
    /// the prior prediction and withhold a fresh verdict until repaired."
    ///
    /// The builder's route on their own bench: Trace supply and return from U1 with a 0.20 Ω
    /// round trip (seven contacts and two jumper wires of 10 mΩ, A1 at 110 mΩ), Set measured
    /// contact resistance at A1 to 10 mΩ for the 0.10 Ω row, then the Workbench's Lift lead at
    /// A6 takes the supply's return lead off the board, Trace supply and return runs again, and
    /// Undo puts the lead back before a last trace.
    ///
    /// Worked by hand from the table: 5 − 2·0.20 = 4.60 V and 2²·0.20 = 0.80 W, below the trial
    /// 4.70 V; 5 − 2·0.10 = 4.80 V and 2²·0.10 = 0.40 W, above it.
    #[test]
    fn power_path() {
        use lince_ailuros_project::check::Status;
        use lince_ailuros_project::objects::Discipline;

        let mut session = bench_project();
        session.install_writer(Discipline::Bench, super::super::bench::writer);
        for hole in ["A1", "B1", "B3", "C3", "C5", "B5", "B6", "A6"] {
            let ohms = if hole == "A1" { 0.11 } else { 0.01 };
            set_contact(&mut session, hole, ohms, Stated::Measured, "four-wire meter").unwrap();
        }
        for part in ["W1", "W2"] {
            set_conductor_in(&mut session, part, None, 0.01, MEASURED).unwrap();
        }
        let supply = selected_pin(&session, &contact("C3")).unwrap();
        state_load(&mut session, supply, "U1.2", 2.0, Some(4.70), "trial limit").unwrap();

        // The 0.20 Ω row.
        let mut traced = trace_in(&mut session, "U1").unwrap();
        let round = round_line(&traced);
        for said in ["loop 0.2000 Ω", "4.6000 V at the load", "0.8000 W in the loop"] {
            assert!(round.contains(said), "{round}");
        }
        assert_eq!(traced.path.verdict(), Status::Failed, "4.60 V is below 4.70 V");

        // The 0.10 Ω row: 4.60 V becomes 4.80 V and 0.80 W becomes 0.40 W.
        set_contact(&mut session, "A1", 0.01, Stated::Measured, "after cleaning").unwrap();
        retrace_in(&mut session, &mut traced).unwrap();
        let round = round_line(&traced);
        for said in ["loop 0.1000 Ω", "4.8000 V at the load", "0.4000 W in the loop"] {
            assert!(round.contains(said), "{round}");
        }
        assert_eq!(traced.path.verdict(), Status::Passed, "4.80 V is above 4.70 V");
        let prior = traced.path.prior().cloned().expect("a prediction");

        // Lift lead at A6: the supply's return lead leaves the board.
        let (layout, contacts) = circuit::bench(&session).unwrap().unwrap();
        let lifted = super::super::bench::wires::plan_lift(&layout, &contacts, "A6").unwrap();
        let preview = session.preview(&lifted.edit).unwrap();
        session.apply(preview).unwrap();
        // Until it is traced again, the trace says it is stale and gives no fresh verdict.
        assert_eq!(traced.changed(&session), ["bench/contacts.csv"]);
        let stale = stale_or(&session, &traced, margin_line);
        assert!(stale.starts_with("stale: bench/contacts.csv changed"), "{stale}");

        // Traced again: an incomplete circuit, the prior prediction kept, the verdict withheld.
        retrace_in(&mut session, &mut traced).unwrap();
        assert!(traced.changed(&session).is_empty());
        assert!(matches!(
            traced.path.retrace(&traced.compiled.load_at),
            Round::Incomplete { .. }
        ));
        assert_eq!(traced.path.prior(), Some(&prior), "the prior prediction is kept exactly");
        assert_eq!(traced.path.verdict(), Status::Inconclusive, "no fresh verdict");
        assert!(traced.compiled.elements.is_empty(), "nothing is handed to the solver");
        let open = traced.open.clone().expect("the round trip is open");
        assert!(open.contains("J1.2"), "{open}");
        let round = round_line(&traced);
        assert!(round.contains("the prior prediction is kept and no fresh verdict"), "{round}");
        assert!(round.contains("4.8000 V at the load"), "{round}");
        let margin = margin_line(&traced);
        assert!(margin.ends_with("no fresh verdict: the round trip is open"), "{margin}");
        // The kept path is still the last closed one.
        let kept = saved::traced(&session);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].0, "bench/paths/U1.trace.json");
        assert_eq!(kept[0].1.returns.len(), 5, "its return still closes");

        // Undo repairs the return: a fresh solve, a fresh verdict.
        session.undo().unwrap();
        assert_eq!(traced.changed(&session), ["bench/contacts.csv"]);
        retrace_in(&mut session, &mut traced).unwrap();
        assert!(traced.open.is_none());
        assert_eq!(traced.path.verdict(), Status::Passed);
        assert!(round_line(&traced).contains("4.8000 V at the load"));
    }

    /// 12, "Follow power from an external supply or removable battery through converters,
    /// connectors, conductors and return paths to each load. Capture usable energy, conversion
    /// losses, idle draw, startup peaks, temperature dependence and source limits with their
    /// evidence. Keep unknown limits visible."
    ///
    /// The builder's route on their own bench: State supply, then State removable battery at the
    /// same leads; Set measured source limits with a temperature table; a measured resistance
    /// for each contact and jumper; State load at U1 and U3; State measured converter U2, a
    /// switching module of 90 % efficiency and 2 mA idle draw; Set measured load draws at U1;
    /// then Account for every supply and return at 25 °C.
    ///
    /// Worked by hand with Kirchhoff's laws (every contact and jumper 10 mΩ, the battery 5 V, U1
    /// 0.5 A, U3 0.2 A at U2's 3.3 V). U2's input current x and voltage meet where
    /// `V = 4.962 − 0.1·x` (the shared supply A1, B1, W1, B3 and return B5, W2, B6, A6 carry
    /// 0.5 + x; D3 carries x; D5 carries x − 0.2) and `x = 3.3·0.2 / (0.9·V) + 0.002`: the
    /// smaller root of `0.1·x² − 4.9622·x + (0.009924 + 0.66/0.9) = 0`.
    #[test]
    fn follow_power_from_a_battery_through_a_converter_to_each_load() {
        let table = format!("{CONTACTS}U2,1,D3\nU2,2,D5\nU2,3,D4\nU3,1,E4\nU3,2,E5\n");
        let mut session = bench_project_with(&table);
        for hole in [
            "A1", "B1", "B3", "C3", "D3", "C5", "D5", "B5", "B6", "A6", "D4", "E4", "E5",
        ] {
            set_contact(&mut session, hole, 0.01, Stated::Measured, "four-wire meter").unwrap();
        }
        for part in ["W1", "W2"] {
            set_conductor_in(&mut session, part, None, 0.01, MEASURED).unwrap();
        }
        let u1 = selected_pin(&session, &contact("C3")).unwrap();
        state_load(&mut session, u1, "U1.2", 0.5, None, "datasheet").unwrap();
        let u3 = selected_pin(&session, &contact("E4")).unwrap();
        state_load(&mut session, u3, "U3.2", 0.2, Some(3.2), "datasheet").unwrap();

        // An external supply stores nothing that runs out.
        let a = account_in(&session, None).unwrap();
        assert!(a.energy_line().contains("an external supply stores no energy"));
        // U3's supply pin is on strip 4, which no source reaches until U2 is stated.
        assert!(close(a.source_amps, 0.5));
        assert!(a.unfed.iter().any(|(part, _)| part == "U3"));

        let said = state_source(
            &mut session,
            SourceKind::Battery,
            "J1.1",
            "J1.2",
            5.0,
            "pack label",
        );
        assert!(said.unwrap().starts_with("Removable battery stated: 5 V"));
        let thermal = thermal_of("0 C 0.8, 25 C 1", "pack datasheet, fig. 3").unwrap();
        let stated = (Stated::Measured, "pack datasheet");
        let max = figure_of("1.5", "Source current limit (A)", 1.0, stated, &None).unwrap();
        let usable = figure_of("10", "Usable energy (Wh)", 1.0, stated, &thermal).unwrap();
        set_source_limits_in(&mut session, max, usable).unwrap();
        let stated = (Stated::Measured, "module datasheet");
        let pin = |label: &str| Pin::parse(label).unwrap();
        let converter = Converter {
            part: "U2".to_owned(),
            kind: ConverterKind::Switching,
            input: pin("U2.1"),
            input_return: pin("U2.2"),
            output: pin("U2.3"),
            output_return: pin("U2.2"),
            volts: 3.3,
            efficiency: figure_of("90", "Efficiency (%)", 0.01, stated, &None).unwrap(),
            idle_amps: figure_of("0.002", "idle", 1.0, stated, &None).unwrap(),
            startup_amps: None,
            max_amps: None,
            source: "module datasheet".to_owned(),
            revision: 0,
        };
        let said = state_converter_in(&mut session, converter).unwrap();
        assert!(said.contains("switching 3.3 V"), "{said}");
        let idle = figure_of("0.01", "Idle draw (A)", 1.0, stated, &None).unwrap();
        let start = figure_of("1.2", "Startup peak (A)", 1.0, stated, &None).unwrap();
        set_load_draws_in(&mut session, "U1", idle, start).unwrap();

        let a = account_in(&session, Some(25.0)).unwrap();
        let p = 3.3 * 0.2 / 0.9;
        let b = 4.9622_f64;
        let x = (b - (b * b - 0.4 * (0.009924 + p)).sqrt()) / 0.2;
        let v_in = 4.962 - 0.1 * x;
        let u2 = &a.converters[0];
        assert!(close(u2.in_amps, x) && close(u2.in_volts, v_in), "{x} {v_in} {u2:?}");
        assert!(close(u2.loss_w, v_in * x - 0.66));
        assert!(close(u2.idle_w.unwrap(), v_in * 0.002));
        assert!(close(a.source_amps, 0.5 + x));
        assert!(close(a.source_watts, 5.0 * (0.5 + x)));
        let load = |part: &str| a.loads.iter().find(|l| l.part == part).unwrap();
        assert!(close(load("U1").volts, 5.0 - 0.08 * (0.5 + x) - 0.02 * 0.5));
        assert!(close(load("U3").volts, 3.294 + 0.01 * (x - 0.2)));
        assert_eq!(load("U3").chain, ["U2 (switching 3.3 V)", "removable battery J1"]);
        // At 25 °C the pack's table gives all of its 10 Wh.
        assert!(close(a.usable_j.unwrap(), 36_000.0));
        assert!(close(a.runtime_s.unwrap(), 36_000.0 / (5.0 * (0.5 + x))));
        // What is not stated stays visible: U3's draws, U2's peak and limit, U1's least rail.
        let energy = a.energy_line();
        assert!(energy.contains("idle at the source unknown until U3's idle draw"), "{energy}");
        assert!(energy.contains("startup peak at the source unknown until U2's startup peak, \
                                 U3's startup peak"), "{energy}");
        let limits = a.limits_line();
        assert!(limits.contains("U1 rail: 4.9") && limits.contains("U2 output current"), "{limits}");
        assert!(limits.contains("against at most 1.5 A (pack datasheet)"), "{limits}");
        assert!(limits.contains("U3 rail: 3.2") && limits.contains("against at least 3.2 V"));
        let unknown = a.unknown_line();
        for said in [
            "U1 rail: its limit is unknown",
            "U2 output current: its limit is unknown",
            "removable battery J1's current limit: its temperature dependence is unknown",
        ] {
            assert!(unknown.contains(said), "{said} in {unknown}");
        }
        assert!(a.tree_line().contains("U3 ← U2 (switching 3.3 V) ← removable battery J1"));

        // Saved with the project: the record reads back with every figure and its evidence.
        let kept = PowerRecord::read(session.bytes_of(record::PATH)).unwrap();
        let supply = kept.supply.as_ref().unwrap();
        assert_eq!(supply.kind, SourceKind::Battery);
        assert_eq!(supply.usable_wh.as_ref().unwrap().temperature, thermal);
        assert!(close(kept.converter("U2").unwrap().efficiency.as_ref().unwrap().value, 0.9));
        assert_eq!(kept.load_of("U1").unwrap().startup_amps.as_ref().unwrap().value, 1.2);
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }
}
