//! The bench controls and shared working state this Castle keeps of its own.
//!
//! **The bench itself is mounted, not rebuilt.** `crate::driver::experiment::view` owns which
//! implementation runs (`As drawn`, `As wired`, `As routed`), the instruments (`Attach meter`,
//! `Detach meter`, `Attach scope`), `Run simulation`, the plan and the run, `Component value`,
//! `Probe load`, `Meter reading` and `Supply current`;
//! `crate::driver::named_nets::view` owns `Contact`, `Compare wiring`, `Selected object`,
//! `Terminal groups` and `Check findings`. Both are given **one** `Signal<Which>`, which is what
//! makes the three buttons switch the solve and the partition together, and both hold their own
//! background work. Nothing in this file exposes a name either of them exposes.
//!
//! What stays here is the Castle's own: the two views of the assembly ([`assembly`]), the clock (`Pause`,
//! `Single step`), `Place in Workspace`, the typed entries neither view owns (`Control position`,
//! `Track resistance`, `Shaft angle`) with their parsed quantities, `Active solvers`, `Edge count`,
//! and the bench-to-sheet proposal (`Propose sheet from bench`, `Accept sheet`).
//!
//! The board itself is [`protoboard`]'s: the board `Add → Protoboard` offers, a hole pattern,
//! pitch and conductive groups of the builder's own, and the joined holes and labelled breaks read
//! from `bench/layout.json`. [`assembly`] draws that board with the parts the contact table seats
//! on it, sized from the sheet's packages, in a flat overhead view and a 3D view at physical
//! scale.
//!
//! **Typed values show their parsed quantity before committing** ([`values`]). Each typed field
//! states its unit; Enter shows the quantity, and `Apply typed entry` commits only a quantity that
//! was shown for the text the field holds. `1 MΩ` in a Lince value field is one megohm; the
//! existing passive SPICE reader reads `1M` as one milliohm, so `Preview SPICE import` and a value
//! typed without its unit show both interpretations where they differ. Parsing is
//! [`lince_ailuros_project::bench::parse_quantity`], so every editor agrees about what a builder
//! typed, and only what parses is committed.
//!
//! **The contact comes from the one shared selection**, which the mounted named-nets view sets.
//! This file reads it; it exposes no `Contact` input of its own.
//!
//! [`Work`] is the state every view of one session shares — the snapshot inventory, the dependency
//! inventory, the last check, the bench clock, the detail policies, the library draft, the sheet
//! observations and the placed copies.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_package::Item;
use lince_ailuros_project::check::Report;
use lince_ailuros_project::jobs::{JobSpec, Plan};
use lince_ailuros_project::objects::Quantity;
use lince_ailuros_project::session::Preview;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::project::Content;
use super::{Castle, caption, group};

pub(super) mod assembly;
pub(super) mod cables;
mod libraries;
mod marks;
mod parts;
mod protoboard;
mod seat;
#[cfg(test)]
pub(crate) use seat::tests as samples;
pub(super) mod values;
pub(super) mod wires;

/// What the views of one project share besides the session: the opened snapshot's inventory, the
/// last check and plan, and the state of the bench, sheet, library and detail editors.
///
/// Every signal here is made in the root scope, so it outlives any one view and two views of a
/// project read exactly the same values.
pub(crate) struct Work {
    /// Every member of the opened snapshot.
    pub(crate) contents: RefCell<Vec<Content>>,
    pub(crate) member_panels: super::project::MemberPanels,
    /// The dependency inventory of the opened snapshot.
    pub(crate) dependencies: RefCell<Vec<Item>>,
    /// What the last save said.
    pub(crate) receipt: RefCell<Option<String>>,
    /// Responses from the destination, including refusals. Saving the same
    /// bytes twice may yield identical receipts.
    pub(crate) save_replies: Cell<u64>,
    /// The board proposal waiting to be accepted, left editable until it is.
    pub(crate) board: RefCell<Option<Preview>>,
    /// The last check over a frozen read set.
    pub(crate) report: RefCell<Option<Report>>,
    /// The plan last described for this project, for the Inspector's own answers.
    pub(crate) plan: RefCell<Option<(JobSpec, Plan)>>,
    /// Whether the bench clock is paused.
    pub(crate) paused: Signal<bool>,
    /// The lamps of the room's copies, solved or timed ([`super::lamps`]).
    pub(crate) lamps: RefCell<super::lamps::Lamps>,
    /// The one wake-up the lamps asked for: their next due edge, or the solver's next tick.
    pub(crate) wake: Cell<Option<lince_content::world::TimerId>>,
    /// Signed so a stepped or reopened room can be ahead of this process's clock.
    pub(crate) behind_ns: Cell<i128>,
    /// The lamps' instant at which the clock was paused.
    pub(crate) paused_at: Cell<Option<u64>>,
    /// The reading adopted from the last landed result, with its unit.
    pub(crate) reading: RefCell<Option<Quantity>>,
    /// The reading attached to a terminal with what it read ([`super::operating`]).
    pub(crate) attached: RefCell<Option<super::operating::Attached>>,
    /// How many electrical groups are solving: one per lamp in detail, written from
    /// [`super::lamps::Lamps::solvers`] each time the lamps advance. A second view of a meter adds
    /// none.
    pub(crate) solvers: Signal<u32>,
    /// Light changes the lamps emitted, written from [`super::lamps::Lamps::total_edges`] each
    /// time they advance.
    pub(crate) edges: Signal<u64>,
    /// Last edge count sent to the views. The clock can process multiple
    /// overdue batches before the next frame. Observers still receive each
    /// batch via `edges`, even when the panel cannot draw that fast.
    pub(crate) view_edges: Signal<u64>,
    /// Time of the most recent intermediate update during a burst.
    pub(crate) backlog_update: Cell<Option<u64>>,
    /// Agenda events plus integration steps at the most recent view update.
    pub(crate) progress: Signal<u64>,
    /// The selected hole of the prototype layout.
    pub(crate) hole: RefCell<String>,
    /// The sheet proposal inferred from the bench, before any explicit acceptance.
    pub(crate) proposal: RefCell<Option<String>>,
    /// The board point, nm, the last press on the overhead view fell on: a pointer bend.
    pub(crate) pointer_nm: Cell<Option<[i64; 2]>>,
    /// The wire being drawn, or the wire end being moved, until it is placed or cancelled.
    pub(crate) wire: RefCell<Option<wires::Stage>>,
    /// The five independent simulation-detail controls of this session.
    pub(crate) detail: super::detail::Detail,
    /// The library editor's draft and its published revisions.
    pub(crate) library: super::library::Library,
    /// What the sheet editor has observed and what it has proposed.
    pub(crate) sheet: super::sheet::Sheet,
    /// The copies placed in the Workspace: one shared definition, private state per copy.
    pub(crate) room: RefCell<super::Room>,
    /// The session's one bench: its experiment, its one solve and the run in flight with its
    /// owner. Every view of the session mounts its controls over this; none makes its own.
    pub(crate) experiment: Rc<crate::driver::experiment::view::Bench>,
    /// The typed values a run is staged with, parsed and committed by `Apply typed entry`.
    ///
    /// Nothing reaches a solve that has not parsed: an unparsable field never silently becomes a
    /// default, and the parsed quantity is shown before it is committed.
    pub(crate) values: RefCell<BTreeMap<String, f64>>,
}

impl Work {
    /// The work of a session whose continuing work is owned by `owner`, the cell the session's
    /// own `Shared::owner` is.
    pub(crate) fn new(
        w: &mut World,
        root: ScopeId,
        owner: Rc<Cell<Option<lince_content::vocab::ItemId>>>,
    ) -> Work {
        let (paused, solvers, edges, view_edges, progress) = w.within(root, |w| {
            (
                w.signal(false),
                w.signal(0u32),
                w.signal(0u64),
                w.signal(0u64),
                w.signal(0u64),
            )
        });
        Work {
            contents: RefCell::default(),
            member_panels: super::project::MemberPanels::default(),
            dependencies: RefCell::default(),
            receipt: RefCell::default(),
            save_replies: Cell::new(0),
            board: RefCell::default(),
            report: RefCell::default(),
            plan: RefCell::default(),
            paused,
            lamps: RefCell::new(super::lamps::Lamps::new(super::lamps::Circuit::BLINK)),
            wake: Cell::new(None),
            behind_ns: Cell::new(0),
            paused_at: Cell::new(None),
            reading: RefCell::default(),
            attached: RefCell::default(),
            solvers,
            edges,
            view_edges,
            backlog_update: Cell::new(None),
            progress,
            hole: RefCell::default(),
            proposal: RefCell::default(),
            pointer_nm: Cell::new(None),
            wire: RefCell::default(),
            detail: super::detail::Detail::new(),
            library: super::library::Library::new(),
            sheet: super::sheet::Sheet::new(),
            room: RefCell::default(),
            experiment: crate::driver::experiment::view::Bench::new(w, root, owner),
            values: RefCell::new(
                DEFAULTS
                    .iter()
                    .map(|(k, v)| ((*k).to_owned(), *v))
                    .collect(),
            ),
        }
    }
}

/// A typed value with its unit, parsed by the session crate so every editor agrees.
///
/// This is the one call site of [`lince_ailuros_project::bench::parse_quantity`]: the bench, the
/// sheet, the library and the import preview all read a builder's text through here.
pub(crate) fn parse(text: &str) -> Result<Quantity, String> {
    lince_ailuros_project::bench::parse_quantity(text).map_err(|e| e.to_string())
}

/// What a run is staged with before a builder has typed anything: the divider of the Record's own
/// case, 5 V across two 1 kΩ legs with an ideal probe.
pub(crate) const DEFAULTS: [(&str, f64); 6] = [
    ("supply_v", 5.0),
    ("upper_ohm", 1000.0),
    ("lower_ohm", 1000.0),
    ("track_ohm", 10_000.0),
    ("position", 0.5),
    ("wiper_ohm", 0.0),
];

/// `bench/layout.json` and `bench/contacts.csv`, the project's own board sources.
const LAYOUT: &str = "bench/layout.json";
const CONTACTS: &str = "bench/contacts.csv";
/// The hole-to-hole spacing of the board this Castle draws: 2.54 mm in nanometres.
pub(crate) const PITCH_NM: i64 = 2_540_000;

/// How the bench discipline turns its own typed command into new source bytes: the session's
/// own bench writer ([`lince_ailuros_project::bench::writer`]).
///
/// Installed on every session this Castle opens ([`Session::install_writer`]), so an
/// `Edit::Bench` really restages the contact table and the layout. Occupy, Vacate, DefineHole and
/// DefineJumper edit the two files directly; Seat, Attach, Reconnect, Reshape and Solder are
/// accepted on the ECAD prototype the two files state over the sheet, which is the guard, and
/// written back in the same edit or not at all.
pub(crate) fn writer(
    edit: &lince_ailuros_project::session::Edit,
    staged: &BTreeMap<String, lince_ailuros_project::session::Staged>,
) -> Result<BTreeMap<String, Vec<u8>>, lince_ailuros_project::Error> {
    lince_ailuros_project::bench::writer(edit, staged)
}

/// The Protoboard group, the Parts group that stages a part on it, then the Bench group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    // What the Parts group draws over the Protoboard view's holes, and the holes a drag drops on.
    let overlay = parts::Overlay::new(w);
    protoboard::controls(w, body, view, &overlay);
    parts::controls(w, body, view, &overlay);
    wires::controls(w, body, view);
    cables::controls(w, body, view);
    let section = group(w, body, "Bench controls");
    assembly::controls(w, section, view);
    typed(w, section, view);
    import_preview(w, section, view);
    instruments(w, section, view);
    super::lamps::sheet::controls(w, section, view);
    readings(w, section, view);
    to_sheet(w, section, view);
}

/// The contact the session's one selection names, if it names one.
pub(crate) fn selected_contact(shared: &super::Shared) -> Option<String> {
    match shared.selected().map(|object| object.key) {
        Some(lince_ailuros_project::objects::ObjectKey::Contact { hole }) => Some(hole),
        _ => None,
    }
}

/// The contact a lead, a jumper or a probe acts on: the selected one, else the last a typed entry
/// committed. `work.hole` follows the selection whenever the selection is a contact.
pub(crate) fn contact(shared: &super::Shared) -> String {
    match selected_contact(shared) {
        Some(hole) => {
            *shared.work.hole.borrow_mut() = hole.clone();
            hole
        }
        None => shared.work.hole.borrow().clone(),
    }
}

/// The typed equivalents of this Castle's own drags.
///
/// `Component value` and `Probe load` are the mounted experiment view's, and `Contact` the mounted
/// named-nets view's; these three are the Castle's own. Each states its unit ([`values::reading`]).
/// **A value is shown before it is committed:** Enter in a field shows its parsed quantity, and
/// `Apply typed entry` commits a field only when the quantity shown is the one its text gives now;
/// a field changed since it was shown is shown, not committed, until Apply is pressed again.
fn typed(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    const FIELDS: [(&str, &str, usize); 3] = [
        ("Control position", "0.50", 16),
        ("Track resistance", "10 kΩ", 32),
        ("Shaft angle", "180°", 16),
    ];
    let row = look::wrap_row(w, section);
    let fields = FIELDS.map(|(name, initial, max)| {
        let column = look::column(w, row, 2.);
        caption(w, column, name);
        look::input(
            w,
            column,
            LayoutStyle::default().w(Sizing::Fixed(110.)),
            name,
            initial,
            max,
        )
    });
    let parsed = w.signal(Arc::<str>::from(
        "Type a value with its unit and press Enter to see its parsed quantity; Apply typed entry \
         commits what is shown.",
    ));
    // The text each field's quantity was last shown for: only that text is ever committed.
    let shown: Rc<RefCell<BTreeMap<&'static str, String>>> = Rc::default();
    for ((name, _, _), field) in FIELDS.into_iter().zip(fields) {
        let shown = shown.clone();
        look::on_submit(w, field, move |w| {
            let text = look::field_text(w, field);
            let line = match values::reading(name, &text) {
                Ok((_, _, line)) => {
                    format!("{line} · shown, not committed: press Apply typed entry")
                }
                Err(why) => why,
            };
            shown.borrow_mut().insert(name, text);
            w.set(parsed, Arc::from(line));
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Apply typed entry", move |w| {
            let mut lines: Vec<String> = Vec::new();
            let mut committed: BTreeMap<String, f64> = BTreeMap::new();
            let mut held = false;
            for ((name, _, _), field) in FIELDS.into_iter().zip(fields) {
                let text = look::field_text(w, field);
                let seen = shown.borrow().get(name) == Some(&text);
                match values::reading(name, &text) {
                    Ok((key, value, line)) if seen => {
                        lines.push(format!("{line} · committed"));
                        committed.insert(key.to_owned(), value);
                    }
                    Ok((_, _, line)) => {
                        held = true;
                        lines.push(format!(
                            "{line} · shown, not committed: press Apply typed entry again to \
                             commit it"
                        ));
                    }
                    Err(why) => lines.push(format!("{why} · nothing committed")),
                }
                shown.borrow_mut().insert(name, text);
            }
            if let Some(shared) = v.shared(w) {
                if let Some(&position)=committed.get("position") {
                    lines.push(shared.work.experiment.position(w,position));
                }
                // The knob body's angle reaches the circuit only through a bound shaft.
                if let Some(degrees) = committed.get("angle_deg").copied() {
                    lines.push(format!(
                        "Shaft angle: {}",
                        shared.work.experiment.knob_body(w, degrees)
                    ));
                }
                // Only what parsed and was shown is committed. A field that did not parse leaves
                // its previous value in place rather than becoming a default.
                shared.work.values.borrow_mut().extend(committed);
                // The contact a lead or a probe acts on is the one selection this session shares,
                // set by the mounted named-nets view; this Castle exposes no second `Contact`.
                let hole = match shared.selected().map(|object| object.key) {
                    Some(lince_ailuros_project::objects::ObjectKey::Contact { hole }) => hole,
                    _ => String::new(),
                };
                if hole.is_empty() {
                    lines.push(
                        "Contact: none selected · choose a terminal in the sheet view before \
                         connecting or jumpering"
                            .to_owned(),
                    );
                } else {
                    // The project's own board answers, never a drawn grid: a hole is joined to
                    // what its authored conductive group says.
                    lines.push(format!(
                        "Contact {hole}: {}",
                        protoboard::conductor_of(&shared.session.borrow(), &hole)
                    ));
                }
                *shared.work.hole.borrow_mut() = hole;
                shared.changed(w);
            }
            w.set(parsed, Arc::from(lines.join("\n")));
            v.say(
                w,
                if held {
                    "Typed entry shown. A value is committed once its parsed quantity has been \
                     shown: press Apply typed entry again."
                } else {
                    "Typed entry applied: only what parsed and was shown is committed."
                },
            );
        });
    }
    let v = view.clone();
    super::value(w, section, "Parsed quantity", move |w| {
        let shown = w.get(parsed);
        let Some(shared) = v.shared(w) else {
            return shown;
        };
        let _ = w.get(shared.turn);
        let values = shared.work.values.borrow();
        let committed = values
            .iter()
            .map(|(key, value)| format!("{key}={value}{}", unit_of(key)))
            .collect::<Vec<_>>()
            .join(", ");
        Arc::from(format!("{shown}\ncommitted: {committed}"))
    });
}

/// The import preview of a passive SPICE subcircuit the project holds ([`values::spice_preview`]):
/// whether the existing reader admits it, the value it takes for each element, and both readings
/// where a Lince value field would read the same text otherwise. It reads the member and writes
/// nothing.
fn import_preview(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let column = look::column(w, row, 2.);
    caption(w, column, "SPICE source");
    let source = look::input(
        w,
        column,
        LayoutStyle::default().w(Sizing::Fixed(260.)),
        "SPICE source",
        "",
        256,
    );
    let previewed = w.signal(Arc::<str>::from(
        "Name a SPICE file the project holds, or a kept part's fork.json for the SPICE model it \
         packs, and press Preview SPICE import.",
    ));
    let preview: Rc<dyn Fn(&mut World)> = {
        let v = view.clone();
        Rc::new(move |w: &mut World| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let path = look::field_text(w, source);
            let said = match shared.session.borrow().bytes_of(&path) {
                None => format!("The project holds no {path:?}."),
                Some(bytes) => values::member_preview(&path, bytes),
            };
            w.set(previewed, Arc::from(said));
        })
    };
    {
        let preview = preview.clone();
        look::on_submit(w, source, move |w| preview(w));
    }
    look::button(w, row, "Preview SPICE import", move |w| preview(w));
    super::value(w, section, "Import preview", move |w| w.get(previewed));
}

/// The unit a committed bench value is read in, by its key, so every committed number shows one.
fn unit_of(key: &str) -> &'static str {
    match key {
        "supply_v" => " V",
        "upper_ohm" | "lower_ohm" | "track_ohm" | "wiper_ohm" => " Ω",
        "position" => " of travel",
        "angle_deg" => "°",
        _ => "",
    }
}

/// The bench controls the mounted experiment view does not own: the clock, and the Workspace.
///
/// Which implementation runs, the meter, the scope and starting a simulation all belong to
/// `experiment::view`, mounted above. Nothing here exposes a name that view exposes.
fn instruments(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Pause", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            super::lamps::pause(w, &shared);
            v.say(
                w,
                "Paused the lamps' clock. An observation already recorded on real hardware is \
                 unchanged.",
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Resume", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            match super::lamps::resume(w, &shared) {
                Ok(()) => v.say(w, "Resumed the lamps' clock from where it was paused."),
                Err(why) => v.say(w, why),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Single step", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let said = super::lamps::step(w, &shared, 1_000_000);
            v.say(
                w,
                format!(
                    "{said} Resetting simulation state, replacing a simulated part, power \
                     cycling and undoing a design edit stay separate commands."
                ),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Step to next light", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(index) = super::lamps::acted_on(&shared) else {
                return v.say(w, "Select a timed copy first.");
            };
            let said = super::lamps::step_to_light(w, &shared, index)
                .unwrap_or_else(|why| format!("Step refused · {why}"));
            v.say(w, said);
        });
    }
    // Isolation (Blink): the acted-on copy loses its supply, or has it back; no other copy moves.
    for (label, on) in [("Cut power", false), ("Restore power", true)] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(index) = super::lamps::acted_on(&shared) else {
                return v.say(w, "Select or enter a copy first.");
            };
            match super::lamps::power(w, &shared, index, on) {
                Ok(()) if on => v.say(w, format!("Copy {} has its supply again.", index + 1)),
                Ok(()) => v.say(
                    w,
                    format!("Copy {} lost its supply: dark, nothing pending.", index + 1),
                ),
                Err(why) => v.say(w, format!("{label} refused: {why}")),
            }
        });
    }
    // The separate controls (Fidelity): stop and start, freeze and release, replay and stop
    // replay, each on the acted-on copy alone; Pause and Use simpler behavior are elsewhere.
    for label in [
        "Stop copy",
        "Start copy",
        "Start in detail",
        "Freeze light",
        "Release light",
        "Replay trace",
        "Stop replay",
        "Use terminal equivalent",
        "Use timed light",
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(index) = super::lamps::acted_on(&shared) else {
                return v.say(w, "Select or enter a copy first.");
            };
            match super::lamps::control(w, &shared, index, label) {
                Ok(said) => v.say(w, said),
                Err(why) => v.say(w, format!("{label} refused: {why}")),
            }
        });
    }
    // Cost (Blink): detailed against timed on lamps apart from the room, on this machine.
    {
        let v = view.clone();
        look::button(w, row, "Measure cost", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            match super::lamps::measure_cost(&shared) {
                Ok(report) => v.say(w, format!("Cost: {report}")),
                Err(why) => v.say(w, format!("Measure cost refused: {why}")),
            }
        });
    }
    // Reopen (Package, `detail_reopen`): the room saved mid-run in the project, nothing started
    // on opening; Resume brings each copy back at its phase, or Reset starts them again.
    use super::lamps::Restore;
    for label in ["Save room", "Review saved circuit revision", "Restore paused", "Resume room", "Resume without solver", "Reset room"] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let said = match label {
                "Save room" => super::lamps::save_room(w, &shared),
                "Review saved circuit revision" => super::lamps::resume_room(w, &shared, Restore::Review),
                "Restore paused" => super::lamps::resume_room(w, &shared, Restore::Paused),
                "Resume room" => super::lamps::resume_room(w, &shared, Restore::Run),
                "Resume without solver" => super::lamps::resume_room(w, &shared, Restore::TimedOnly),
                _ => super::lamps::reset_room(w, &shared),
            };
            match said {
                Ok(said) => v.say(w, said),
                Err(why) => v.say(w, format!("{label} refused: {why}")),
            }
        });
    }
    // Change the design (Blink): one copy forks its timing part — R1 typed in Commodity, or
    // obtained in Custom from a strip's material — while every other copy keeps its revision and
    // schedule; its estimate is rechecked, and its two alternatives compared, before acceptance.
    caption(w, row, "Fork R1");
    let fork_r1 = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(130.)),
        "Fork R1",
        "144269.504 Ω",
        24,
    );
    caption(w, row, "Strip material");
    let strip_material = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(130.)),
        "Strip material",
        "",
        48,
    );
    caption(w, row, "Strip");
    let strip = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(200.)),
        "Strip",
        "10 mm, 1 mm, 10 µm, 20 °C",
        48,
    );
    // Behavior: a timed light fitted to measured light changes, half of them held out.
    caption(w, row, "Measured edges");
    let measured = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(240.)),
        "Measured edges",
        "",
        400,
    );
    {
        let v = view.clone();
        look::button(w, row, "Fit from trace", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(index) = super::lamps::acted_on(&shared) else {
                return v.say(w, "Select or enter a copy first.");
            };
            let typed = look::field_text(w, measured);
            match super::lamps::fit_trace(w, &shared, index, &typed) {
                Ok(said) => v.say(w, said),
                Err(why) => v.say(w, format!("Fit from trace refused: {why}")),
            }
        });
    }
    caption(w, row, "Assumed half-period");
    let assumed_half = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(90.)),
        "Assumed half-period",
        "1000",
        12,
    );
    for label in [
        "Fork timing part",
        "Fork from material",
        "Recheck estimate",
        "Keep old revision",
        "Continue with assumption",
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(index) = super::lamps::acted_on(&shared) else {
                return v.say(w, "Select or enter a copy first.");
            };
            let base = shared.work.lamps.borrow().circuit_of(index);
            let fork = match label {
                "Fork timing part" => {
                    super::lamps::typed_fork(&look::field_text(w, fork_r1), base).map(Some)
                }
                "Fork from material" => {
                    let material = look::field_text(w, strip_material);
                    super::lamps::strip_dimensions(&look::field_text(w, strip)).and_then(|dims| {
                        let session = shared.session.borrow();
                        let library = lince_specimen::properties::library::Library::read_or_empty(
                            session.bytes_of(lince_specimen::properties::library::PATH),
                        )?;
                        super::lamps::strip_fork(&library, &material, dims, base).map(Some)
                    })
                }
                _ => Ok(None),
            };
            let half_ms = look::field_text(w, assumed_half)
                .trim()
                .trim_end_matches("ms")
                .trim()
                .parse::<f64>()
                .ok();
            match fork
                .and_then(|fork| super::lamps::design(w, &shared, index, label, fork, half_ms))
            {
                Ok(said) => v.say(w, said),
                Err(why) => v.say(w, format!("{label} refused: {why}")),
            }
        });
    }
    caption(w, row, "Copy number");
    let copy = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(70.)),
        "Copy number",
        "",
        6,
    );
    {
        let v = view.clone();
        look::button(w, row, "Select copy", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let text = look::field_text(w, copy);
            let said = match text.trim().parse::<usize>() {
                Ok(n) if n >= 1 => {
                    let placement = shared.work.room.borrow().placements.get(n - 1).cloned();
                    match placement {
                        Some(object) => {
                            shared.select(w, Some(object));
                            format!("Selected copy {n} of the room.")
                        }
                        None => format!(
                            "The room has {} copy(ies); there is no copy {n}.",
                            shared.work.room.borrow().placements.len()
                        ),
                    }
                }
                _ => format!("Copy number: {text} is not a copy's number, counted from 1."),
            };
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Place in Workspace", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            // One code path for a builder's copy and for a case's room: a placement of the one
            // shared definition, with private state. Nothing bypasses it.
            let said = super::duplicate(w, &shared, 1);
            v.say(w, said);
        });
    }
}

/// The readings this Castle keeps of its own, as selectable text.
///
/// The meter, the supply current and the terminal groups are reported by the mounted views; these
/// two are the Castle's own and name nothing those views name. Both stay readable when the drawing
/// is unloaded.
fn readings(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    {
        let v = view.clone();
        super::value(w, section, "Active solvers", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("0 · no project opened");
            };
            let _ = w.get(shared.turn);
            let _ = w.get(shared.work.progress);
            let lamps = shared.work.lamps.borrow();
            Arc::from(format!(
                "{} electrical group(s) solving · one per lamp in detail · {} integration step(s) \
                 taken · {} live timer(s) for timed lamps; a second view or a second meter display \
                 adds none · {} timer event(s) behind, taken in the next batch",
                w.get(shared.work.solvers),
                lamps.steps(),
                lamps.live_timers(),
                lamps.backlog()
            ))
        });
    }
    {
        let v = view.clone();
        super::value(w, section, "Light scheduler", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("No project opened");
            };
            let _ = w.get(shared.turn);
            let _ = w.get(shared.work.progress);
            let paused = w.get(shared.work.paused);
            let armed = shared.work.wake.get().is_some();
            let solving = w.get(shared.work.solvers) > 0;
            Arc::from(format!(
                "{} pending solver job(s) · {} scheduled wake(s) · {} timer(s) · {}",
                u8::from(armed && solving),
                u8::from(armed),
                shared.work.lamps.borrow().live_timers(),
                if paused { "paused" } else { "running" }
            ))
        });
    }
    {
        let v = view.clone();
        super::value(w, section, "Edge count", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("0 transitions · no project opened");
            };
            let _ = w.get(shared.turn);
            let total = w.get(shared.work.view_edges);
            let _ = w.get(shared.work.progress);
            let paused = w.get(shared.work.paused);
            let lamps = shared.work.lamps.borrow();
            let copies = lamps.len();
            let tail = format!(
                "{} agenda event(s) processed · {:.3} s since the first copy started{}",
                lamps.events(),
                lamps.elapsed_ns() as f64 / 1e9,
                if paused { " · paused" } else { "" }
            );
            Arc::from(match super::lamps::selected_copy(&shared) {
                // One copy on its own: its own changes first, then the room's.
                Some(index) => format!(
                    "{} light change(s) emitted by copy {} · {total} across {copies} copy(ies) · \
                     {tail}",
                    lamps.edges(index).unwrap_or(0),
                    index + 1
                ),
                None => format!(
                    "{total} light change(s) emitted across {copies} copy(ies), counted as they \
                     happen, not as frames drawn · {tail}"
                ),
            })
        });
    }
    {
        let v = view.clone();
        super::value(w, section, "Lamp phase", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let _ = w.get(shared.work.view_edges);
            super::lamps::phase_text(&shared)
        });
    }
    {
        // Package: the room checkpoint the project holds, and whether the room runs.
        let v = view.clone();
        super::value(w, section, "Room checkpoint", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let running = shared.work.lamps.borrow().len();
            let saved = match super::lamps::saved_room(&shared) {
                None => "no room saved".to_owned(),
                Some(Ok(c)) => c.text(),
                Some(Err(why)) => format!("{why}; Reset room starts it again"),
            };
            Arc::from(format!("{saved} · {running} copy(ies) running now").as_str())
        });
    }
    {
        // Fidelity: the typed interface of each alternative the acted-on copy can run.
        let v = view.clone();
        super::value(w, section, "Alternatives", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let _ = w.get(shared.work.view_edges);
            let lamps = shared.work.lamps.borrow();
            Arc::from(match super::lamps::acted_on(&shared).filter(|i| *i < lamps.len()) {
                Some(index) => match lamps.interfaces(index) {
                    Ok(all) => all
                        .iter()
                        .map(|i| i.text())
                        .collect::<Vec<_>>()
                        .join(" | "),
                    Err(why) => why,
                },
                None => "no copy entered or selected".to_owned(),
            })
        });
    }
    {
        // Blink: the acted-on copy's timing part, its inputs and what its comparison covers.
        let v = view.clone();
        super::value(w, section, "Copy circuit", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let _ = w.get(shared.work.view_edges);
            let lamps = shared.work.lamps.borrow();
            Arc::from(match super::lamps::acted_on(&shared).filter(|i| *i < lamps.len()) {
                Some(index) => lamps.fork_text(index),
                None => "no copy entered or selected".to_owned(),
            })
        });
    }
    {
        // Workbench: the acted-on copy's scope, interval by interval with its model.
        let v = view.clone();
        super::value(w, section, "Lamp scope", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let _ = w.get(shared.work.view_edges);
            let lamps = shared.work.lamps.borrow();
            Arc::from(match super::lamps::acted_on(&shared).filter(|i| *i < lamps.len()) {
                Some(index) => lamps.scope_text(index),
                None => "no copy entered or selected".to_owned(),
            })
        });
    }
    {
        // 12: what the room's power accounting can say, counted once per lamp.
        let v = view.clone();
        super::value(w, section, "Lamp power", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("no project opened");
            };
            let _ = w.get(shared.turn);
            let _ = w.get(shared.work.view_edges);
            let lamps = shared.work.lamps.borrow();
            let room = format!(
                "{} electrical load(s) · {} interval estimate(s), each counted once",
                lamps.accounting().electrical_loads().len(),
                lamps.accounting().counted().len()
            );
            Arc::from(match super::lamps::acted_on(&shared).filter(|i| *i < lamps.len()) {
                Some(index) => format!("{} · {room}", lamps.power_text(index)),
                None => room,
            })
        });
    }
}

/// Bench to sheet: a proposal previewed, accepted only explicitly, and a wiring comparison that
/// never repairs anything.
fn to_sheet(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Propose sheet from bench", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            // The groups are inferred from the board's own conductive groups and the contact
            // table, exactly as Accept sheet infers them; nothing is assumed about the board.
            let previewed = {
                let session = shared.session.borrow();
                protoboard::board_of(&session).and_then(|board| {
                    let board = board.ok_or_else(|| {
                        "This project has no protoboard yet; choose Add → Add protoboard."
                            .to_owned()
                    })?;
                    Ok((board, protoboard::contacts_of(&session)?))
                })
            };
            let (board, contacts) = match previewed {
                Ok(both) => both,
                Err(why) => return v.say(w, format!("Propose sheet from bench: {why}")),
            };
            let proposal = lince_ailuros_project::bench::propose_sheet(&board, &contacts);
            if proposal.symbols.is_empty() {
                *shared.work.proposal.borrow_mut() = None;
                return v.say(
                    w,
                    format!(
                        "Propose sheet from bench: no part is seated on board {} yet, so there \
                         is no terminal group to infer.",
                        board.board
                    ),
                );
            }
            let open = if proposal.open.is_empty() {
                String::new()
            } else {
                format!(", left open: {}", proposal.open.join(", "))
            };
            // What Accept sheet would write, from scratch identities: nothing is minted or
            // written here.
            let accepting = super::sheet::accept(
                &shared.session.borrow(),
                &mut lince_ecad::kicad::Identities::seeded("proposal preview"),
            )
            .map(|a| a.text())
            .unwrap_or_else(|why| format!("Accept sheet would write nothing: {why}"));
            let text = format!(
                "{} inferred terminal group(s) and an initial layout of {} symbol(s){open} · \
                 {accepting}",
                proposal.groups.len(),
                proposal.symbols.len()
            );
            *shared.work.proposal.borrow_mut() = Some(text.clone());
            shared.changed(w);
            v.say(
                w,
                format!("Previewed {text}. Nothing is written to the sheet until Accept sheet."),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Accept sheet", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            if shared.work.proposal.borrow().is_none() {
                return v.say(
                    w,
                    "Press Propose sheet from bench first: there is nothing accepted blindly.",
                );
            }
            // Only explicit acceptance writes. The proposal is rebuilt from the board and the
            // contact table as they stand now, as one guarded change set that Undo takes back
            // whole; the placements, the jumper endpoints and the physical discrepancy live in the
            // board and the contact table and survive it.
            let accepted =
                super::sheet::accept(&shared.session.borrow(), &mut super::identities(&shared));
            match accepted {
                Ok(a) if a.wires == 0 => v.say(w, a.text()),
                Ok(a) => {
                    let what = format!("Accept sheet · {}", a.text());
                    super::apply_edit(w, &v, &shared, &what, a.edit);
                }
                Err(why) => v.say(w, format!("Accept sheet wrote nothing: {why}")),
            }
        });
    }
}
