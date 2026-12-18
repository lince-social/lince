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
//! What stays here is the Castle's own: the two drawings of the board, the clock (`Pause`,
//! `Single step`), `Place in Workspace`, the typed entries neither view owns (`Control position`,
//! `Track resistance`, `Shaft angle`) with their parsed quantities, `Active solvers`, `Edge count`,
//! and the bench-to-sheet proposal (`Propose sheet from bench`, `Accept sheet`).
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
use lince_content::image::ImageFit;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look;

use super::project::Content;
use super::{Castle, caption, group};

/// Where an observation came from, as `lince_av` defines it: a live reading, a recorded sample and
/// a generated one are three different things and stay different.
///
/// This is the feed's own type, not a second copy of it, so the Castle and the receiver can never
/// disagree about what a reading is. [`lince_av::feed::observation::consumers_reached`] is the
/// authority on how many live consumers each may reach, and it is zero for a replay.
pub(crate) use lince_av::feed::observation::Origin;

/// The consumer a replay is routed to: a unit struct whose action type is uninhabited, so it has no
/// method that can act. A recording can never enable a live output, by type and not by a check.
pub(crate) use lince_av::feed::observation::ReplayConsumer;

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
    /// The bound physical unit, whether it is active, and where observations come from.
    ///
    /// `active` starts false and is never restored from settings: reconnecting must never silently
    /// reactivate a device, so a reopened binding shows as present and inactive until `Enable
    /// device` is pressed.
    pub(crate) unit: RefCell<Option<String>>,
    /// The Karma device row the binding came from, and its revision, for the `ENABLE` request.
    pub(crate) karma: RefCell<Option<(lince_content::bus::RecordId, i64)>>,
    pub(crate) active: Cell<bool>,
    pub(crate) origin: RefCell<Origin>,
    /// The replay source, which is a consumer with no method that can act.
    pub(crate) replay: RefCell<Option<ReplayConsumer>>,
    /// What the replay rehearsal decided, row by row.
    pub(crate) rehearsal: RefCell<Vec<String>>,
    /// The age of the newest accepted observation and the bound the consumer requires.
    pub(crate) age_ms: Cell<Option<(i64, i64)>>,
    /// Whether retaining observations as evidence has been authorized by a recorded decision.
    pub(crate) retain: Cell<bool>,
    /// Whether a landed result consumed a replayed observation rather than a measurement.
    pub(crate) from_recording: Cell<bool>,
    /// The five independent simulation-detail controls of this session.
    pub(crate) detail: super::detail::Detail,
    /// The library editor's draft and its published revisions.
    pub(crate) library: super::library::Library,
    /// What the sheet editor has observed and what it has proposed.
    pub(crate) sheet: super::sheet::Sheet,
    /// The copies placed in the Workspace: one shared definition, private state per copy.
    pub(crate) room: RefCell<super::Room>,
    /// The typed values a run is staged with, parsed and committed by `Apply typed entry`.
    ///
    /// Nothing reaches a solve that has not parsed: an unparsable field never silently becomes a
    /// default, and the parsed quantity is shown before it is committed.
    pub(crate) values: RefCell<BTreeMap<String, f64>>,
}

impl Work {
    pub(crate) fn new(w: &mut World, root: ScopeId) -> Work {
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
            unit: RefCell::default(),
            karma: RefCell::default(),
            active: Cell::new(false),
            origin: RefCell::new(Origin::Simulated),
            replay: RefCell::default(),
            rehearsal: RefCell::default(),
            age_ms: Cell::new(None),
            retain: Cell::new(false),
            from_recording: Cell::new(false),
            detail: super::detail::Detail::new(),
            library: super::library::Library::new(),
            sheet: super::sheet::Sheet::new(),
            room: RefCell::default(),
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

/// The prototype layout the bench draws: a board with a visible centre gap and split supply rails.
///
/// The joined holes come from the authored conductive groups, never from a rail's printed colour.
const COLUMNS: usize = 12;
const ROWS: usize = 6;

/// The hole name at a column and row, as `bench/layout.json` names it.
fn hole_name(column: usize, row: usize) -> String {
    format!("{}{}", (b'A' + row as u8) as char, column + 1)
}

/// The conductive group of a hole: the rows above the centre gap join by column, the rows below
/// join by column separately, and the two supply rails are split at the middle column.
fn group_of(column: usize, row: usize) -> String {
    if row == 0 || row == ROWS - 1 {
        let half = if column < COLUMNS / 2 {
            "left"
        } else {
            "right"
        };
        let rail = if row == 0 { "+V" } else { "RET" };
        return format!("rail {rail} {half}");
    }
    let side = if row < ROWS / 2 { "upper" } else { "lower" };
    format!("column {} {side}", column + 1)
}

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

/// The Bench group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Bench controls");
    views(w, section, view);
    typed(w, section, view);
    instruments(w, section, view);
    readings(w, section, view);
    to_sheet(w, section, view);
}

/// The flat overhead view and the 3D view at physical scale, sharing one selection.
///
/// Both are drawn from the same layout and the same selected hole, so panning, zooming or looking
/// at the other view never changes the selection or the circuit. Focus, connection state and
/// polarity are drawn as shapes — a square for a supply rail hole, a circle for a return, a ring
/// around the selection — and reported as text in `Terminal groups`, so colour alone carries
/// nothing.
fn views(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let blank = Arc::<[u8]>::from(blank_png());
    let overhead = w.image_from_bytes(blank.clone());
    let spatial = w.image_from_bytes(blank);
    let row = look::wrap_row(w, section);
    for (key, alt) in [
        (overhead, "Bench overhead view"),
        (spatial, "Bench 3D view"),
    ] {
        let n = w.image(
            row,
            LayoutStyle::default().fixed(256., 128.),
            Visual::NONE,
            key,
            ImageFit::Fill,
        );
        w.semantics(
            n,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::Image,
                name: Some(alt.into()),
                ..Default::default()
            },
        );
    }
    let v = view.clone();
    w.effect(move |w| {
        let selected = match v.shared(w) {
            Some(shared) => {
                let _ = w.get(shared.turn);
                let hole = shared.work.hole.borrow().clone();
                hole
            }
            // With no project the layout is still drawn, unselected: a builder can see the board
            // before opening anything, and nothing is started by looking at it.
            None => String::new(),
        };
        w.set_image_pixels(overhead, [VIEW_W, VIEW_H], draw(&selected, false));
        w.set_image_pixels(spatial, [VIEW_W, VIEW_H], draw(&selected, true));
    });
}

/// The size both bench views are drawn at.
const VIEW_W: u32 = 256;
const VIEW_H: u32 = 128;

/// An opaque picture of the view's size, so the key has a natural size the drawing fits in.
fn blank_png() -> Vec<u8> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let pixels = vec![0u8; (VIEW_W * VIEW_H * 4) as usize];
    let mut out = Vec::new();
    let encoded =
        PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::NoFilter)
            .write_image(&pixels, VIEW_W, VIEW_H, image::ExtendedColorType::Rgba8);
    if encoded.is_err() { Vec::new() } else { out }
}

/// The layout as pixels: `tilted` draws the same holes in an isometric projection at physical
/// scale, so the two views show one assembly.
fn draw(selected: &str, tilted: bool) -> Arc<[u8]> {
    let mut pixels = vec![0u8; (VIEW_W * VIEW_H * 4) as usize];
    for p in pixels.chunks_exact_mut(4) {
        p.copy_from_slice(&[24, 27, 31, 255]);
    }
    let plot = |pixels: &mut Vec<u8>, x: i64, y: i64, colour: [u8; 4]| {
        if x < 0 || y < 0 || x >= VIEW_W as i64 || y >= VIEW_H as i64 {
            return;
        }
        let at = 4 * (VIEW_W as usize * y as usize + x as usize);
        pixels[at..at + 4].copy_from_slice(&colour);
    };
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let name = hole_name(column, row);
            let rail = row == 0 || row == ROWS - 1;
            let chosen = name == selected;
            // The centre gap: the two halves of the board are drawn apart, as the board is.
            let gap = if row >= ROWS / 2 { 12 } else { 0 };
            let (cx, cy) = if tilted {
                (
                    20 + column as i64 * 16 + row as i64 * 6,
                    100 - row as i64 * 12 - gap,
                )
            } else {
                (20 + column as i64 * 18, 18 + row as i64 * 16 + gap)
            };
            let colour = if chosen {
                [240, 240, 240, 255]
            } else if rail {
                [90, 173, 189, 255]
            } else {
                [140, 140, 150, 255]
            };
            // A square for a supply rail hole, a circle for every other contact.
            for dy in -3i64..=3 {
                for dx in -3i64..=3 {
                    let inside = if rail {
                        dx.abs() <= 2 && dy.abs() <= 2
                    } else {
                        dx * dx + dy * dy <= 6
                    };
                    if inside {
                        plot(&mut pixels, cx + dx, cy + dy, colour);
                    }
                }
            }
            // The focus ring: a shape, not a tint, so focus reads without colour.
            if chosen {
                for dy in -5i64..=5 {
                    for dx in -5i64..=5 {
                        let d = dx * dx + dy * dy;
                        if (20..=26).contains(&d) {
                            plot(&mut pixels, cx + dx, cy + dy, [240, 240, 240, 255]);
                        }
                    }
                }
            }
        }
    }
    pixels.into()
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
                } else if let Some((column, row)) = find_hole(&hole) {
                    lines.push(format!(
                        "Contact {hole}: actual strip {}",
                        group_of(column, row)
                    ));
                } else {
                    lines.push(format!("Contact {hole}: no such hole in this layout"));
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
    look::status(w, section, "Parsed quantity", move |w| {
        let shown = w.get(parsed);
        let Some(shared) = v.shared(w) else {
            return shown;
        };
        let _ = w.get(shared.turn);
        let values = shared.work.values.borrow();
        let committed = values
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(", ");
        Arc::from(format!("{shown}\ncommitted: {committed}"))
    });
}

/// The column and row of a hole name, when the layout has one.
fn find_hole(name: &str) -> Option<(usize, usize)> {
    let mut chars = name.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let row = (letter as u8).checked_sub(b'A')? as usize;
    let column: usize = chars.as_str().parse::<usize>().ok()?.checked_sub(1)?;
    (row < ROWS && column < COLUMNS).then_some((column, row))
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
        look::status(w, section, "Active solvers", move |w| {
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
        look::status(w, section, "Edge count", move |w| {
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
        look::status(w, section, "Lamp phase", move |w| {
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
            let groups: Vec<String> = (0..COLUMNS)
                .flat_map(|c| (0..ROWS).map(move |r| group_of(c, r)))
                .collect();
            let mut distinct: Vec<String> = Vec::new();
            for g in groups {
                if !distinct.contains(&g) {
                    distinct.push(g);
                }
            }
            *shared.work.proposal.borrow_mut() = Some(format!(
                "{} inferred terminal group(s) and an initial symbol layout",
                distinct.len()
            ));
            shared.changed(w);
            v.say(
                w,
                "Previewed the inferred terminal groups and the initial symbol layout. Nothing is \
                 written to the sheet until Accept sheet.",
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
