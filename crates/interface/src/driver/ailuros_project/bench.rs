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
//! **Typed values show their parsed quantity before committing.** `1 MΩ` in a Lince value field is
//! one megohm; the existing passive SPICE reader reads `1M` as one milliohm, so the import preview
//! shows both interpretations where that matters. Parsing is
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
use lince_ailuros_project::objects::{Link, Quantity};
use lince_ailuros_project::session::Preview;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use super::project::Content;
use super::{Castle, caption, group};

pub(super) mod assembly;
mod libraries;
mod marks;
mod parts;
mod protoboard;
mod seat;

/// What the views of one project share besides the session: the opened snapshot's inventory, the
/// last check and plan, and the state of the bench, sheet, library and detail editors.
///
/// Every signal here is made in the root scope, so it outlives any one view and two views of a
/// project read exactly the same values.
pub(crate) struct Work {
    /// Every member of the opened snapshot.
    pub(crate) contents: RefCell<Vec<Content>>,
    /// The dependency inventory of the opened snapshot.
    pub(crate) dependencies: RefCell<Vec<Item>>,
    /// What the last save said.
    pub(crate) receipt: RefCell<Option<String>>,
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
    /// How far the lamps' clock is behind the program's, ns: what pausing took out of it.
    pub(crate) behind_ns: Cell<u64>,
    /// The lamps' instant at which the clock was paused.
    pub(crate) paused_at: Cell<Option<u64>>,
    /// The reading adopted from the last landed result, with its unit.
    pub(crate) reading: RefCell<Option<Quantity>>,
    /// How many electrical groups are solving: one per lamp in detail, written from
    /// [`super::lamps::Lamps::solvers`] each time the lamps advance. A second view of a meter adds
    /// none.
    pub(crate) solvers: Signal<u32>,
    /// Light changes the lamps emitted, written from [`super::lamps::Lamps::total_edges`] each
    /// time they advance.
    pub(crate) edges: Signal<u64>,
    /// The work the lamps have done — agenda events processed plus integration steps taken —
    /// written each time they advance. It moves only when work is done, so a label that reads it
    /// stays as it was between deadlines.
    pub(crate) progress: Signal<u64>,
    /// The selected hole of the prototype layout.
    pub(crate) hole: RefCell<String>,
    /// The sheet proposal inferred from the bench, before any explicit acceptance.
    pub(crate) proposal: RefCell<Option<String>>,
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
        let (paused, solvers, edges, progress) = w.within(root, |w| {
            (
                w.signal(false),
                w.signal(0u32),
                w.signal(0u64),
                w.signal(0u64),
            )
        });
        Work {
            contents: RefCell::default(),
            dependencies: RefCell::default(),
            receipt: RefCell::default(),
            board: RefCell::default(),
            report: RefCell::default(),
            plan: RefCell::default(),
            paused,
            lamps: RefCell::new(super::lamps::Lamps::new(super::lamps::Circuit::BLINK)),
            wake: Cell::new(None),
            behind_ns: Cell::new(0),
            paused_at: Cell::new(None),
            reading: RefCell::default(),
            solvers,
            edges,
            progress,
            hole: RefCell::default(),
            proposal: RefCell::default(),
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

/// Both readings of a value whose two dialects disagree, for the import preview.
///
/// `1M` is one milliohm to the existing passive SPICE reader and one megohm to a builder writing
/// SI, so an import that carries such a value shows both rather than choosing one silently.
pub(crate) fn interpretations(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let bare = trimmed.strip_suffix('M')?;
    let value: f64 = bare.trim().parse().ok()?;
    Some(format!(
        "{trimmed} reads as {value} MΩ in a Lince value field and as {value} mΩ in the passive \
         SPICE reader. Choose which before committing."
    ))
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

/// How the bench discipline turns its own typed command into new source bytes.
///
/// Installed on every session this Castle opens ([`Session::install_writer`]), so an
/// `Edit::Bench` really restages the contact table and the layout rather than publishing an edit
/// that changes no byte. The geometry-only commands belong to the ECAD prototype editor, which
/// holds the state they act on; they are refused here **by name**, so an edit this view cannot
/// write is reported and never written as something else.
pub(crate) fn writer(
    edit: &lince_ailuros_project::session::Edit,
    staged: &BTreeMap<String, lince_ailuros_project::session::Staged>,
) -> Result<BTreeMap<String, Vec<u8>>, lince_ailuros_project::Error> {
    use lince_ailuros_project::Error;
    use lince_ailuros_project::bench::{Command, Contacts, LayoutDoc};
    use lince_ailuros_project::session::Edit;

    fn collect<'a>(edit: &'a Edit, out: &mut Vec<&'a Command>) {
        match edit {
            Edit::Bench(command) => out.push(command),
            Edit::Batch(each) => {
                for one in each {
                    collect(one, out);
                }
            }
            _ => {}
        }
    }
    let mut commands: Vec<&Command> = Vec::new();
    collect(edit, &mut commands);
    if commands.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut layout = match staged.get(LAYOUT) {
        Some(staged) => serde_json::from_slice::<LayoutDoc>(&staged.bytes)
            .map_err(|e| Error::Package(format!("{LAYOUT} could not be typed: {e}")))?,
        None => LayoutDoc::new("bench board", PITCH_NM),
    };
    let mut contacts = match staged.get(CONTACTS) {
        Some(staged) => Contacts::read(&staged.bytes).unwrap_or_default(),
        None => Contacts::new(),
    };
    for command in commands {
        match command {
            Command::Occupy { part, pin, socket } => contacts.occupy(part, pin, socket)?,
            Command::Vacate { part, pin } => {
                contacts.vacate(part, pin)?;
            }
            Command::DefineHole {
                name,
                group,
                at,
                surface,
            } => layout.define_hole(name, group, *at, *surface)?,
            Command::DefineJumper { id, jumper } => layout.define_jumper(*id, jumper.clone())?,
            other => {
                return Err(Error::Unsupported {
                    what: format!("{other:?}"),
                    reason: "a seating, jumper geometry or solder command is written by the ECAD \
                             prototype editor, which holds the placement state it acts on; this \
                             view writes the contact table and the layout document"
                        .to_owned(),
                });
            }
        }
    }
    let mut out = BTreeMap::new();
    out.insert(
        LAYOUT.to_owned(),
        layout
            .write()
            .map_err(|e| Error::Package(format!("{LAYOUT} could not be written: {e}")))?,
    );
    out.insert(
        CONTACTS.to_owned(),
        contacts.write(&|object| object.key.to_string()),
    );
    Ok(out)
}

/// The board and the contact table as the session holds them now.
fn documents(
    shared: &Rc<super::Shared>,
) -> Result<
    (
        lince_ailuros_project::bench::LayoutDoc,
        lince_ailuros_project::bench::Contacts,
    ),
    String,
> {
    use lince_ailuros_project::bench::{Contacts, LayoutDoc};
    let session = shared.session.borrow();
    let layout = match session.bytes_of(LAYOUT) {
        Some(bytes) => serde_json::from_slice::<LayoutDoc>(bytes)
            .map_err(|e| format!("{LAYOUT} could not be typed: {e}"))?,
        None => {
            return Err(format!(
                "This project has no {LAYOUT} yet. Press Add protoboard to seed an empty board."
            ));
        }
    };
    let contacts = match session.bytes_of(CONTACTS) {
        Some(bytes) => Contacts::read(bytes).map_err(|e| e.to_string())?,
        None => Contacts::new(),
    };
    Ok((layout, contacts))
}

/// What the session's library resolver can say about the parts a proposal stages: the instance
/// each part already has on the sheet, and the library symbol that instance was placed from.
///
/// **The sheet is the resolver.** A placement it already carries states its own `lib_id`, `Value`
/// and unit, so those are read off the file rather than decided here. A part the sheet has never
/// carried is left out of both maps: a reference designator, a designator prefix and a typed value
/// are not a library symbol, and placing a guessed one would give the part pins the circuit does
/// not have. `Accept sheet` reports each of those by name instead.
fn library_resolver(
    shared: &Rc<super::Shared>,
    sheet: &str,
) -> Result<
    (
        BTreeMap<String, String>,
        BTreeMap<String, lince_ailuros_project::bench::SymbolChoice>,
    ),
    String,
> {
    use lince_ailuros_project::bench::SymbolChoice;
    let mut bound: BTreeMap<String, String> = BTreeMap::new();
    let mut chosen: BTreeMap<String, SymbolChoice> = BTreeMap::new();
    let bytes = match shared.session.borrow().bytes_of(sheet) {
        Some(bytes) => bytes.to_vec(),
        // A sheet with no staged bytes answers nothing, and that is not a failure: the proposal
        // then reports every part as unresolved rather than inventing a symbol for it.
        None => return Ok((bound, chosen)),
    };
    let parsed = lince_ecad::kicad::sheet::SheetFile::parse(sheet, &bytes)
        .map_err(|e| format!("{sheet} could not be read as a sheet: {e}"))?;
    for instance in parsed.symbols() {
        if instance.reference.trim().is_empty() {
            continue;
        }
        bound.insert(instance.reference.clone(), instance.uuid.clone());
        // The codec writes a unit as one byte. A sheet stating a larger one is left unanswered
        // rather than placed as unit 1, which would be a different symbol unit.
        if let Ok(unit) = u8::try_from(instance.unit)
            && unit >= 1
        {
            chosen.insert(
                instance.reference.clone(),
                SymbolChoice {
                    lib_id: instance.lib_id.clone(),
                    value: instance.value.clone(),
                    unit,
                },
            );
        }
    }
    Ok((bound, chosen))
}

/// The project-relative root sheet a proposal or a label writes to.
pub(crate) fn sheet_file(shared: &Rc<super::Shared>) -> Option<String> {
    shared
        .session
        .borrow()
        .sources()
        .keys()
        .find(|path| path.ends_with(".kicad_sch"))
        .cloned()
}

/// The Protoboard group, the Parts group that stages a part on it, then the Bench group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    // What the Parts group draws over the Protoboard view's holes, and the holes a drag drops on.
    let overlay = parts::Overlay::new(w);
    protoboard::controls(w, body, view, &overlay);
    parts::controls(w, body, view, &overlay);
    let section = group(w, body, "Bench controls");
    assembly::controls(w, section, view);
    typed(w, section, view);
    instruments(w, section, view);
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
/// named-nets view's; these three are the Castle's own. Every one of them shows its parsed quantity
/// before it is committed, and only what parses is committed.
fn typed(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let fields = [
        ("Control position", "0.50", 16usize),
        ("Track resistance", "10000", 32),
        ("Shaft angle", "180", 16),
    ]
    .map(|(name, initial, max)| {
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
        "Type a value with its unit and press Apply typed entry to see the parsed quantity before \
         it is committed.",
    ));
    {
        let v = view.clone();
        look::button(w, row, "Apply typed entry", move |w| {
            let mut lines: Vec<String> = Vec::new();
            let mut committed: BTreeMap<String, f64> = BTreeMap::new();
            // The track is one resistance with its own unit, so it is parsed by the session crate
            // and shown both ways where the two dialects disagree.
            let text = look::field_text(w, fields[1]);
            match parse(&text) {
                Ok(q) => {
                    lines.push(format!(
                        "Track resistance: {} ({} {})",
                        q.text, q.value, q.unit
                    ));
                    committed.insert("track_ohm".to_owned(), q.value);
                    if let Some(both) = interpretations(&text) {
                        lines.push(both);
                    }
                }
                Err(why) => {
                    lines.push(format!("Track resistance: {text} was not accepted · {why}"))
                }
            }
            match look::field_text(w, fields[0]).parse::<f64>() {
                Ok(fraction) if (0.01..=0.99).contains(&fraction) => {
                    lines.push(format!("Control position: {fraction} of travel"));
                    committed.insert("position".to_owned(), fraction);
                }
                Ok(other) => lines.push(format!(
                    "Control position: {other} is outside 0.01–0.99 and was not committed"
                )),
                Err(_) => lines.push("Control position: expected a fraction of travel".to_owned()),
            }
            match look::field_text(w, fields[2]).parse::<f64>() {
                Ok(angle) => {
                    lines.push(format!("Shaft angle: {angle}°"));
                    committed.insert("angle_deg".to_owned(), angle);
                }
                Err(_) => lines.push("Shaft angle: expected degrees".to_owned()),
            }
            if let Some(shared) = v.shared(w) {
                // Only what parsed is committed. A field that did not parse leaves its previous
                // value in place rather than becoming a default.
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
                "Typed entry parsed. Nothing is committed until it parses.",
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
            super::lamps::resume(w, &shared);
            v.say(w, "Resumed the lamps' clock from where it was paused.");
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
                 adds none",
                w.get(shared.work.solvers),
                lamps.steps(),
                lamps.live_timers()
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
            let total = w.get(shared.work.edges);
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
            let _ = w.get(shared.work.edges);
            super::lamps::phase_text(&shared)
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
            let text = format!(
                "{} inferred terminal group(s) and an initial layout of {} symbol(s){open}",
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
            // contact table as they stand now, turned into the codec's own edits, and applied as
            // one guarded change set. A codec refusal is surfaced exactly as it is given. Undo
            // restores the previous staged bytes of every source the change set touched, so an
            // acceptance is undone as one edit, and the placements, the jumper endpoints and the
            // physical discrepancy — which live in the board and the contact table — survive it.
            let staged = match documents(&shared) {
                Ok(both) => both,
                Err(why) => return v.say(w, why),
            };
            let Some(sheet) = sheet_file(&shared) else {
                return v.say(
                    w,
                    "This project has no root sheet yet. Press Add sheet to seed one; a proposal \
                     is never written to a sheet that does not exist.",
                );
            };
            let mut proposal = lince_ailuros_project::bench::propose_sheet(&staged.0, &staged.1);
            // The bindings come from the resolver, never from the board: the contact table has no
            // library symbol in it.
            match library_resolver(&shared, &sheet) {
                Ok((bound, chosen)) => {
                    proposal.symbols_bound = bound;
                    proposal.symbols_library = chosen;
                }
                Err(why) => return v.say(w, why),
            }
            // A part the resolver cannot answer for is a missing link, named as the Inspector
            // names one: the relation that is absent, why, and the editor that would create it.
            // The acceptance is all or nothing, so it stops here — but it stops saying which part
            // and which editor, never silently.
            let unresolved: Vec<Link> = proposal
                .symbols
                .keys()
                .filter(|part| {
                    !proposal.symbols_bound.contains_key(*part)
                        && !proposal.symbols_library.contains_key(*part)
                })
                .map(|part| Link::Missing {
                    relation: "symbol",
                    reason: format!(
                        "the library resolver has not said which library symbol {part} is \
                         placed from; the bench knows its sockets, not its pins"
                    ),
                    editor: "library",
                })
                .collect();
            if !unresolved.is_empty() {
                let each = unresolved
                    .iter()
                    .map(|link| match link {
                        Link::Missing {
                            relation,
                            reason,
                            editor,
                        } => format!(
                            "{relation} is missing: {reason}. The {editor} editor would \
                             create the {relation} relation."
                        ),
                        // Only absent relations are collected above; a relation that holds
                        // is not a reason to stop an acceptance.
                        Link::To { relation, .. } => relation.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join(" · ");
                return v.say(
                    w,
                    format!(
                        "Accept sheet wrote nothing: {} part(s) have no library symbol \
                         chosen. {each} No identity is invented for them here.",
                        unresolved.len()
                    ),
                );
            }
            let open = proposal.open.clone();
            let edits = proposal.accept(&sheet);
            if edits.is_empty() {
                return v.say(
                    w,
                    "The proposal writes nothing: the board has no terminal group to put on the \
                     sheet yet.",
                );
            }
            let mut identities = super::identities(&shared);
            match lince_ailuros_project::bench::to_kicad(&edits, &mut identities) {
                Ok(kicad) => {
                    let batch = lince_ailuros_project::session::Edit::Batch(
                        kicad
                            .into_iter()
                            .map(lince_ailuros_project::session::Edit::Sheet)
                            .collect(),
                    );
                    super::apply_edit(w, &v, &shared, "Accept sheet", batch);
                    if !open.is_empty() {
                        v.say(
                            w,
                            format!(
                                "Accepted. {} terminal(s) stay isolated and unresolved: {}. A \
                                 partly wired prototype is still savable.",
                                open.len(),
                                open.join(", ")
                            ),
                        );
                    }
                }
                // Verbatim: the codec names the object and the field it cannot write.
                Err(e) => v.say(
                    w,
                    format!("Accept sheet was refused by the sheet codec: {e}"),
                ),
            }
        });
    }
}
