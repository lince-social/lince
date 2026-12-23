//! The Laboratory's own panel ("Performance & Behavior"): an ordinary element, the store's
//! "Laboratory", opened by the
//! Information page's "Laboratory" button too ("open-laboratory").
//!
//! - **Its data**: the run in flight — which selection, the case it is at, the failures so far
//!   (read from the `drive` process's lines as it writes them) — the last report, and the
//!   resource table ([`super::resources`]).
//! - **Its view state** ([`Lab`], one for the program, kept under the root): the status, the lines
//!   under it, the stress run's frame budget and Sand limit, whether the resources show, their
//!   sort and their page.
//! - **Its rows**: the heading and "Remove"; then, in the shelf (a scrolling box of a fixed
//!   height whose lines wrap at the panel's width, so the status line and the page always keep
//!   their place), the selections ("Run all", "Interface checks",
//!   "Protein checks", "Edit checks", "Input checks", "Lifecycle checks", "Components",
//!   "Assistant check", "Stress"), "Test real Fiote conversation" and "Cancel conversation test"
//!   (one greeting through the user's own connection, in the user's Cell: a run of the adapter,
//!   not a case),
//!   "Stop", "Frame budget", "Sand limit", "Export results", "Showoff workspace", "Block of clay",
//!   "Cell garden", "Protein study", "Rigged arm" and "Movement clip" (the shelf), "Sand resources"
//!   with "Sort resources" and "Next Sands", "Workers" with "Greedy worker" and "Endless guest"
//!   (stage 058a: two of fixture B53's jobs as bounded workers, [`super::workers`], each stopped
//!   at its limit with its reason beside a frame meter); "Events bench" and "Wire the counter to
//!   itself" ([`super::events`]); "Resting stone" (stage 032, [`super::stone`]); "Cave overhang"
//!   (stage 033, [`super::cave`]); "Parts catalogue" (stage 113, [`super::parts`]) and "Update a
//!   library part" (stage 114, [`super::part_update`]); "Editable import" (stage 076,
//!   [`super::editable_import`]); "Scope bench" (stage 117, [`super::scope`]); "Fault bench"
//!   (stage 118, [`super::fault`]); "Trail effect", "Face references", "Building exchange",
//!   "Named nets", "Small circuit" and "Fidelity handoff" (stages 056, 060, 065, 066, 071 and
//!   074, [`super::trail_effect`] and its neighbours); "Molecule structure" (stage 049,
//!   [`super::molecule`]); "Enter and return" (stage 044, [`super::scale_entry`]); "Trial as an
//!   object" (stage 048, [`super::object_trial`]); "What recomputed" (stage 012a,
//!   [`super::recompute`]); "Bake a doorway room" (stage 031, [`super::doorway_bake`]); "Place
//!   three model copies" and its selections (stage 030, [`super::model_copies`]);
//!   "Anatomy reference" (stage 040, [`super::anatomy_reference`]);
//!   "Character detail" (stage 042, [`super::character_detail`]); "Physical prototype" (stage
//!   115) and "Typed ports" (stage 014: the native connection editor over fixture B42); "Circuit
//!   experiment" (stage 119, [`super::experiment`]); "Delay preview" (stage 105, [`super::delay`])
//!   and "Site issue" (stage 108, `crate::operations::civic`) and "Two sources" (stage 109,
//!   `crate::operations::federation`); "Possess Bracket assembly 1" and
//!   its controls (stage 047, [`super::possess`]); "Furnish a room" (stage 041,
//!   [`super::furnish_room`]), "Generate a scene" (stage 092, [`super::scene_candidate`]) and
//!   "Model once" (stage 097, [`super::observed_layer`]); "Mounted panel" (stage 025,
//!   [`super::mounted_panel`]), "Camera feeds" (stage 094, [`super::camera_feeds`]) and "Inspect a
//!   frame" (stage 095, [`super::frame_inspection`]); "Quantities" (stage 030a: counts by
//!   definition and mesh-measured quantities); "Show in scene" with its slider and controls (stage
//!   105a, [`super::scenario_scene`]); the observation tour's controls (stage 111,
//!   [`super::tour`]); "Two devices" (stage 088, `crate::hosted_visit`); "Exact takeoff" (stage
//!   063: the quantities measured exactly by the kernel, kept by revision); "Board routing" (stage
//!   067: B43's DRIVE routed through a via from its schematic); "Draft work" (stage 106: draft
//!   Needs and tasks derived from that takeoff by a work recipe); "Walk the supplied character"
//!   (stage 035, [`super::character_walk`]); "Joint loads" (stage 179, [`super::joint_loads`]);
//!   "Circuit heat" (stage 162, [`super::circuit_heat`]); "Attached garment" (stage 177,
//!   [`super::garment`]); under the shelf, the status line; the lines, scrolling.
//! - **Its handlers**: a selection starts `lince-interface drive` as a process of its own at the base
//!   priority, on a temporary data directory and Cell (`super::suite`), one run at a time; "Stop"
//!   writes the run's stop file, which ends the case in flight and starts no other; "Export
//!   results" writes the session's reports and the resource table as JSON.
//! - **Its bindings to the outside**: "open-laboratory" (heard in `insight`); the Showoff
//!   workspace ([`super::showoff`]); a finished run is said in a line too (`World::notices`).
//!
//! What it does not have: a "Behavior" run of tests in place (the interface's checks are the
//! cases); a "Load Park report" (no responsiveness report is written); a "Return" (the panel is an
//! element among the others, removed like any); a component gallery with "Previous" and "Next"
//! (the `components` case places every kind in its own process).

mod ac_sweep;
mod adaptation;
mod area_field;
mod avr_gpio;
mod board_routing;
mod board_rules;
mod bus_trace;
mod capture;
mod capture_fft;
mod clocks;
mod design_system;
mod device_ports;
mod draft_work;
mod elasticity;
mod fabrication;
mod hdl_part;
mod instrument;
mod lamp_equivalent;
mod live_circuit;
pub(super) mod material_file;
mod material_run;
mod materials;
mod mechanism;
mod mixed_line;
mod motion_replay;
mod movement_module;
mod noise_band;
mod offline_circuit;
mod opamp;
mod physical_rig;
mod ports;
mod powered_lamp;
mod prototype;
mod quantities;
pub(crate) mod reconcile;
mod rf_ports;
mod shared_area;
mod takeoff;

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use lince_content::bus::MutationId;
use lince_content::jobs::Poster;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_workspace::model::StoreGroup;
use serde_json::json;

use super::resources::{self, Snapshot, Sort};
use super::workers::{self, Showcase};
use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "laboratory.panel";
/// The workspace setting that says the Laboratory has seen it (it has no default elements).
pub const SEEDED: &str = "laboratory.seeded";
pub const SIZE: [f32; 2] = [640.0, 720.0];
/// The shelf's height, logical px: seven lines of controls; the status line and the page take
/// the rest of the panel.
const SHELF_HEIGHT: f32 = 252.0;
pub const TITLE: &str = "Laboratory";
pub const HEADING: &str = "Performance & Behavior";
pub const STATUS: &str = "Laboratory status";
pub const REMOVE: &str = "Remove this Castle from the workspace";

/// The store's entry.
pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "Explore the design system, run interface and stress checks on a temporary Cell, and inspect resource use.",
    size: SIZE,
    group: StoreGroup::Castles,
};

/// The Laboratory on the component seam.
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind,
    is_default,
    declare,
    forget,
    starting: starting_settings,
    seeded: SEEDED,
    seed_ops,
};

const READY: &str = "Ready";
const NOTE: &str = "Runs use a temporary Cell and workspace in a process of their own: this workspace and your data are not touched and stay usable.";
const BUSY: &str = "A run is in progress: stop it first, or wait for it";
const IDLE: &str = "Nothing is running";
const STOPPING: &str = "Stopping: the case in progress ends, no other starts";
const ALREADY_OPEN: &str = "The Laboratory is already open in this workspace.";

/// The stress run's two frame budgets (ms) and two Sand limits, as the old panel offered them.
const BUDGETS: [u32; 2] = [20, 40];
const LIMITS: [u32; 2] = [8_192, 32_768];

/// Whether a run started from the panel is in progress (one at a time, whichever panel asked).
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Whether a worker started from the Workers page is running (one at a time).
static WORKING: AtomicBool = AtomicBool::new(false);
const WORKER_BUSY: &str = "A worker is running: wait for it to stop at its limit";
/// How often the frame meter's helper thread asks the Content thread for a turn while a worker
/// runs, and how often the meter's line is shown again.
const METER_TICK: Duration = Duration::from_millis(16);
const METER_SHOWN: Duration = Duration::from_millis(250);

pub fn is_kind(kind: &str) -> bool {
    kind == KIND || kind == super::domains::KIND
}

pub fn is_default(_kind: &str) -> bool {
    false
}

pub fn seed_ops(_workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    Vec::new()
}

pub fn starting_settings(_kind: &str) -> Vec<(Text, Value)> {
    Vec::new()
}

/// What a button runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    All,
    Interface,
    Protein,
    Edit,
    Input,
    Lifecycle,
    Components,
    /// The assistant's request form driven by its controls (`cases/fiote-request.case`; the old
    /// Laboratory's "Test real Fiote conversation").
    Fiote,
    Stress,
}

impl Selection {
    /// The button's label.
    pub fn label(self) -> &'static str {
        match self {
            Selection::All => "Run all",
            Selection::Interface => "Interface checks",
            Selection::Protein => "Protein checks",
            Selection::Edit => "Edit checks",
            Selection::Input => "Input checks",
            Selection::Lifecycle => "Lifecycle checks",
            Selection::Components => "Components",
            Selection::Fiote => "Assistant check",
            Selection::Stress => "Stress",
        }
    }

    /// What the status line calls the run.
    pub fn title(self) -> &'static str {
        match self {
            Selection::All => "All checks",
            other => other.label(),
        }
    }

    /// The suite's selections it runs (`drive --suite`); `None`: a case written for the run.
    pub fn suite(self) -> Option<&'static str> {
        match self {
            Selection::All => Some("all,lifecycle,components,resources"),
            Selection::Interface => Some("all"),
            Selection::Protein => Some("protein"),
            Selection::Edit => Some("edit"),
            Selection::Input => Some("input"),
            Selection::Lifecycle => Some("lifecycle"),
            Selection::Components => Some("components"),
            Selection::Fiote => Some("fiote"),
            Selection::Stress => None,
        }
    }
}

const SELECTIONS: [Selection; 9] = [
    Selection::All,
    Selection::Interface,
    Selection::Protein,
    Selection::Edit,
    Selection::Input,
    Selection::Lifecycle,
    Selection::Components,
    Selection::Fiote,
    Selection::Stress,
];

/// The stress case for a frame budget (ms) and a limit of Sands: the bundled one with the panel's
/// two values.
pub fn stress_case(budget_ms: u32, limit: u32) -> String {
    format!(
        "# The Laboratory's stress run: Squares added until a whole redraw takes longer than the budget.\ncase stress_squares\ntags stress\ntimeout 60\n\nwait rest\nstress \"Square\" budget {budget_ms} limit {limit}\n"
    )
}

/// A line the `drive` process writes while it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// "lince-interface: case 2 of 6: edit_panel_usable_bounds".
    Case {
        index: u32,
        total: u32,
        name: String,
    },
    /// "lince-interface: NAME failed: FILE:LINE: REASON".
    Failed { name: String, reason: String },
}

impl Progress {
    pub fn read(line: &str) -> Option<Progress> {
        let rest = line.strip_prefix("lince-interface: ")?;
        if let Some(rest) = rest.strip_prefix("case ") {
            let (index, rest) = rest.split_once(" of ")?;
            let (total, name) = rest.split_once(": ")?;
            return Some(Progress::Case {
                index: index.parse().ok()?,
                total: total.parse().ok()?,
                name: name.to_string(),
            });
        }
        let (name, reason) = rest.split_once(" failed: ")?;
        Some(Progress::Failed {
            name: name.to_string(),
            reason: reason.to_string(),
        })
    }
}

/// What the run in flight has said so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Seen {
    index: u32,
    total: u32,
    current: String,
    failures: Vec<String>,
}

impl Seen {
    fn take(&mut self, progress: Progress) {
        match progress {
            Progress::Case { index, total, name } => {
                self.index = index;
                self.total = total;
                self.current = name;
            }
            Progress::Failed { name, reason } => {
                self.failures.push(format!("Failed: {name}: {reason}"))
            }
        }
    }

    /// The case it is at, in words, then the failures (the first three in full).
    fn lines(&self) -> Vec<Arc<str>> {
        let mut out: Vec<Arc<str>> = Vec::new();
        if self.total > 0 {
            out.push(Arc::from(format!(
                "Case {} of {} · {} failed",
                self.index,
                self.total,
                self.failures.len()
            )));
            out.push(Arc::from(self.current.replace('_', " ")));
        }
        out.extend(self.failures.iter().take(3).map(|f| Arc::from(f.as_str())));
        out
    }
}

/// A report in the panel's words: the status line, and the lines under it — the failures with
/// their file, line, reason and requirements (the first three), what a stress step measured, and
/// where the run's directories were kept.
pub fn report_lines(title: &str, report: &serde_json::Value) -> (String, Vec<String>) {
    let count = |key: &str| {
        report
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    let (passed, failed) = (count("passed"), count("failed"));
    let total = report
        .get("total")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(passed + failed);
    let stopped = report
        .get("stopped")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let status = format!(
        "{title}: {} / {total} · {failed} failed{}",
        passed + failed,
        if stopped { " · stopped" } else { "" }
    );
    let empty = Vec::new();
    let cases = report
        .get("cases")
        .and_then(serde_json::Value::as_array)
        .unwrap_or(&empty);
    let mut lines = Vec::new();
    for case in cases
        .iter()
        .filter(|c| c.get("passed").and_then(serde_json::Value::as_bool) != Some(true))
        .take(3)
    {
        let text = |pointer: &str| {
            case.pointer(pointer)
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
        };
        let line = case
            .pointer("/failure/line")
            .and_then(serde_json::Value::as_u64)
            .map(|l| format!(":{l}"))
            .unwrap_or_default();
        lines.push(format!(
            "Failed: {}: {}{line}: {}",
            text("/case"),
            text("/failure/file"),
            text("/failure/reason")
        ));
        for rule in case
            .get("rules")
            .and_then(serde_json::Value::as_array)
            .unwrap_or(&empty)
        {
            let word = |key: &str| {
                rule.get(key)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
            };
            lines.push(format!(
                "[{}] {}:{}",
                word("id"),
                word("source"),
                rule.get("line")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0)
            ));
        }
    }
    for step in cases
        .iter()
        .filter_map(|c| c.get("steps").and_then(serde_json::Value::as_array))
        .flatten()
    {
        let Some(detail) = step
            .get("detail")
            .filter(|d| d.get("items_within_budget").is_some())
        else {
            continue;
        };
        let number = |v: &serde_json::Value, key: &str| {
            v.get(key)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
        };
        lines.push(format!(
            "{} · {:.0} placed · {:.0} within {:.0} ms · an empty frame {:.2} ms",
            detail
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Sands"),
            number(detail, "items_placed"),
            number(detail, "items_within_budget"),
            number(detail, "budget_ms"),
            number(detail, "empty_frame_ms")
        ));
        if let Some(last) = detail
            .get("measurements")
            .and_then(serde_json::Value::as_array)
            .and_then(|m| m.last())
        {
            lines.push(format!(
                "{:.0} Sands · mean {:.2} ms · worst {:.2} ms",
                number(last, "items"),
                number(last, "frame_ms"),
                number(last, "worst_ms")
            ));
        }
    }
    if let Some(kept) = report.get("kept").and_then(serde_json::Value::as_str) {
        lines.push(format!("Kept for reading: {kept}"));
    }
    (status, lines)
}

/// Which lines the panel shows under its status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Geist,
    Trails,
    Molecule,
    Materials,
    BusTrace,
    MotionReplay,
    MaterialRun,
    AreaField,
    MixedLine,
    Reconcile,
    Ports,
    Generate,
    Furnish,
    Vision,
    Federation,
    Inventory,
    Cameras,
    Clocks,
    DevicePorts,
    SharedArea,
    Mechanism,
    PhysicalRig,
    Capture,
    BoardRules,
    AcSweep,
    NoiseBand,
    CaptureFft,
    AvrGpio,
    HdlPart,
    RfPorts,
    OfflineCircuit,
    LiveCircuit,
    Fabrication,
    MovementModule,
    PoweredLamp,
    LampEquivalent,
    Adaptation,
    Elasticity,
    Prototype,
    Quantities,
    ExactTakeoff,
    BoardRouting,
    DraftWork,
    Results,
    Resources,
    Workers,
}

/// The Workers page's frame meter: how late the Content thread took its turns while a worker ran
/// (a turn asked for every [`METER_TICK`]). It stays level when the worker's limits keep it off
/// the interface's threads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Meter {
    ticks: u64,
    worst: Duration,
    total: Duration,
    shown: Option<Instant>,
}

impl Meter {
    fn line(&self) -> String {
        let mean = if self.ticks == 0 {
            0.0
        } else {
            self.total.as_secs_f64() * 1e3 / self.ticks as f64
        };
        format!(
            "Frame meter (interface thread): {} turns · worst {:.1} ms late · mean {mean:.2} ms",
            self.ticks,
            self.worst.as_secs_f64() * 1e3
        )
    }
}

/// The Laboratory's state: one for the program, whichever workspace shows a panel.
pub struct Lab {
    status: Signal<Arc<str>>,
    lines: Signal<Arc<[Arc<str>]>>,
    budget: Signal<u32>,
    limit: Signal<u32>,
    page: Signal<Page>,
    sort: Signal<Sort>,
    from: Signal<usize>,
    table: Signal<Arc<Snapshot>>,
    /// The panels shown, by item.
    items: RefCell<Vec<ItemId>>,
    /// The run in flight, counted: a line of an earlier run changes nothing.
    run: Cell<u64>,
    seen: RefCell<Seen>,
    /// The file whose appearance stops the run in flight.
    stop: RefCell<Option<PathBuf>>,
    /// Every report of this session, for "Export results".
    reports: RefCell<Vec<serde_json::Value>>,
    /// The greeting through the user's own assistant that is under way ([`GREETING`]).
    greeting: Cell<Option<MutationId>>,
    /// The Workers page's lines: the frame meter, then the last worker's report.
    workers: Signal<Arc<[Arc<str>]>>,
    /// The last worker's report, in lines.
    worker_lines: RefCell<Vec<Arc<str>>>,
    /// The worker run in flight, counted.
    worker_run: Cell<u64>,
    meter: RefCell<Meter>,
}

/// The run of one greeting through the user's own assistant, in the user's Cell (the old
/// Laboratory's "Test real Fiote conversation"; answered by `adapter::insight`'s
/// `laboratory_run` with a [`Greeting`]). Unlike the selections it is not a case: a case's Cell
/// holds no Fiote and no connection.
pub const GREETING: &str = "laboratory fiote greeting";

/// The backend's report of that greeting (`cell::fiote::laboratory::Report`) as JSON: `outcome`
/// ("passed", "failed", "cancelled"), `stage`, `detail`, `provider`, `model`, `reasoning`,
/// `tools_enabled`, `elapsed_ms`, `reply`, `persisted`.
#[derive(Clone, Debug, PartialEq)]
pub struct Greeting(pub serde_json::Value);

const GREETING_NOTE: &str = "“Test real Fiote conversation” sends one greeting through your chosen AI connection, in this Cell. Model tools are disabled for the test thread. The conversation is retained.";

/// The status and the lines a greeting's report reads as.
pub fn greeting_lines(report: &serde_json::Value) -> (String, Vec<Arc<str>>) {
    let text = |key: &str| report[key].as_str().unwrap_or("");
    let status = format!(
        "Fiote conversation: {} · {}",
        text("outcome"),
        text("detail")
    );
    let mut lines: Vec<Arc<str>> = vec![
        format!(
            "Connection: {} · {}{}",
            text("provider"),
            text("model"),
            report["reasoning"]
                .as_str()
                .map(|r| format!(" · reasoning {r}"))
                .unwrap_or_default()
        )
        .into(),
        format!(
            "Stage: {} · {} ms",
            text("stage"),
            report["elapsed_ms"].as_u64().unwrap_or(0)
        )
        .into(),
        format!(
            "Model tools: {} · reply kept in the conversation: {}",
            if report["tools_enabled"] == true {
                "enabled"
            } else {
                "disabled"
            },
            if report["persisted"] == true {
                "yes"
            } else {
                "no"
            }
        )
        .into(),
    ];
    if !text("reply").is_empty() {
        lines.push(format!("Reply: {}", text("reply")).into());
    }
    (status, lines)
}

/// "Test real Fiote conversation": one greeting at a time; the report shows as the panel's
/// status and lines and is kept for "Export results".
fn greet(w: &mut World, lab: &Rc<Lab>, item: ItemId) {
    if lab.greeting.get().is_some() {
        return;
    }
    let id = w.run(Some(item), None, GREETING);
    lab.greeting.set(Some(id));
    w.set(
        lab.status,
        Arc::from("Fiote conversation: sending one greeting through your connection…"),
    );
    let lab = lab.clone();
    w.on_run_end(id, move |w, state| {
        if lab.greeting.get() != Some(id) {
            return;
        }
        lab.greeting.set(None);
        match state {
            RunState::Done(Some(reply)) => match reply.get::<Greeting>() {
                Some(Greeting(report)) => {
                    let (status, lines) = greeting_lines(report);
                    w.set(lab.status, Arc::from(status));
                    w.set(lab.lines, Arc::<[Arc<str>]>::from(lines));
                    w.set(lab.page, Page::Results);
                    lab.reports
                        .borrow_mut()
                        .push(json!({ "selection": "Fiote conversation", "report": report }));
                }
                None => w.set(
                    lab.status,
                    Arc::from("Fiote conversation: the report could not be read."),
                ),
            },
            RunState::Failed(why) => {
                w.set(lab.status, Arc::from(format!("Fiote conversation: {why}")))
            }
            _ => w.set(
                lab.status,
                Arc::from("Fiote conversation: stopped. The conversation is retained."),
            ),
        }
        w.forget_run(id);
    });
}

/// "Cancel conversation test": the greeting under way is stopped.
fn stop_greeting(w: &mut World, lab: &Lab) {
    if let Some(id) = lab.greeting.get() {
        w.stop(id);
    }
}

impl std::fmt::Debug for Lab {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lab")
            .field("run", &self.run.get())
            .finish_non_exhaustive()
    }
}

/// The Laboratory's state, made under the root at its first use.
fn lab(w: &mut World) -> Rc<Lab> {
    if let Some(lab) = w.ext::<Lab>() {
        return lab;
    }
    let root = w.rt.root();
    let lab = w.within(root, |w| {
        Rc::new(Lab {
            status: w.signal(Arc::<str>::from(READY)),
            lines: w.signal(Arc::<[Arc<str>]>::from(Vec::new())),
            budget: w.signal(BUDGETS[0]),
            limit: w.signal(LIMITS[0]),
            page: w.signal(Page::Results),
            sort: w.signal(Sort::default()),
            from: w.signal(0usize),
            table: w.signal(Arc::new(Snapshot::default())),
            items: RefCell::new(Vec::new()),
            run: Cell::new(0),
            seen: RefCell::new(Seen::default()),
            stop: RefCell::new(None),
            reports: RefCell::new(Vec::new()),
            greeting: Cell::new(None),
            workers: w.signal(Arc::<[Arc<str>]>::from(Vec::new())),
            worker_lines: RefCell::new(Vec::new()),
            worker_run: Cell::new(0),
            meter: RefCell::new(Meter::default()),
        })
    });
    w.set_ext(lab.clone());
    lab
}

fn say(w: &mut World, lab: &Lab, text: &str) {
    w.set(lab.status, Arc::from(text));
}

/// "open-laboratory": the panel placed at the centre of the view, unless one is shown.
pub fn open(w: &mut World) {
    let lab = lab(w);
    if !lab.items.borrow().is_empty() {
        w.notices.push(Arc::from(ALREADY_OPEN));
        return;
    }
    if !crate::store::add_item(w, KIND) {
        w.notices
            .push(Arc::from("The Laboratory could not be opened here."));
    }
}

/// Declares item `item` as a Laboratory panel; false for another kind.
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    _settings: &[(Text, Value)],
    _pid: Pid,
    _ws: u8,
) -> bool {
    if kind == super::domains::KIND {
        super::domains::declare(w, item, title);
        return true;
    }
    if kind != KIND {
        return false;
    }
    let lab = lab(w);
    let opened = {
        let mut shown = lab.items.borrow_mut();
        shown.push(item);
        shown.len() == 1
    };
    // The first panel opened: leftover throwaway Cells of the Design reconciliation bench go.
    if opened {
        reconcile::sweep(w);
    }
    w.add_item(item, title, builder(lab));
    true
}

/// Items removed: a panel among them is no longer shown. A run in flight goes on, and says its
/// result in a line.
pub fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(lab) = w.ext::<Lab>() {
        let closed = {
            let mut shown = lab.items.borrow_mut();
            let before = shown.len();
            shown.retain(|i| !items.contains(i));
            before > 0 && shown.is_empty()
        };
        // The last panel closed: the Design reconciliation bench's throwaway Cell goes.
        if closed {
            reconcile::close(w);
        }
    }
}

/// Starts `selection` as a process of its own, unless a run is in progress.
fn start(w: &mut World, lab: &Rc<Lab>, selection: Selection) {
    if RUNNING.swap(true, Ordering::AcqRel) {
        return say(w, lab, BUSY);
    }
    let serial = lab.run.get() + 1;
    lab.run.set(serial);
    let (tmp, id) = (std::env::temp_dir(), std::process::id());
    let report = tmp.join(format!("lince-laboratory-{id}-{serial}.json"));
    let stop = tmp.join(format!("lince-laboratory-{id}-{serial}.stop"));
    let _ = std::fs::remove_file(&report);
    let _ = std::fs::remove_file(&stop);
    let mut args: Vec<OsString> = vec!["drive".into()];
    match selection.suite() {
        Some(suite) => args.extend(["--suite".into(), suite.into()]),
        None => {
            let case = tmp.join(format!("lince-laboratory-{id}-stress.case"));
            let (budget, limit) = (
                w.peek(lab.budget).unwrap_or(BUDGETS[0]),
                w.peek(lab.limit).unwrap_or(LIMITS[0]),
            );
            if let Err(e) = std::fs::write(&case, stress_case(budget, limit)) {
                RUNNING.store(false, Ordering::Release);
                return say(
                    w,
                    lab,
                    &format!("The stress case could not be written: {e}"),
                );
            }
            args.extend(["--limit".into(), "1800".into(), case.into_os_string()]);
        }
    }
    args.extend([
        "--report".into(),
        report.clone().into_os_string(),
        "--stop".into(),
        stop.clone().into_os_string(),
    ]);
    *lab.stop.borrow_mut() = Some(stop.clone());
    *lab.seen.borrow_mut() = Seen::default();
    w.set(lab.page, Page::Results);
    w.set(lab.lines, Arc::<[Arc<str>]>::from(Vec::new()));
    let title = selection.title();
    say(w, lab, &format!("Running: {title}"));
    let poster = w.poster();
    let started = std::thread::Builder::new()
        .name("laboratory".into())
        .spawn(move || {
            let outcome = run(&args, &poster, serial);
            let read = std::fs::read_to_string(&report)
                .ok()
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
            let _ = std::fs::remove_file(&stop);
            RUNNING.store(false, Ordering::Release);
            poster.post(move |w: &mut World| finished(w, serial, title, outcome, read, &report));
        });
    if let Err(e) = started {
        RUNNING.store(false, Ordering::Release);
        say(w, lab, &format!("The run could not be started: {e}"));
    }
}

/// Runs `lince-interface ARGS` and waits for it, handing each line of progress to the Content thread:
/// the last line it wrote (why it did not start, when it did not), or why it could not be run.
fn run(args: &[OsString], poster: &Poster, serial: u64) -> Result<Option<String>, String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("this program's file was not found: {e}"))?;
    let mut command = std::process::Command::new(exe);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    lince_stage::gpu::driver_env::remove_from(&mut command);
    let mut child = crate::launch::at_base(|| command.spawn())
        .map_err(|e| format!("the cases could not be started: {e}"))?;
    let mut last = None;
    if let Some(lines) = child.stderr.take() {
        for line in std::io::BufReader::new(lines).lines().map_while(Result::ok) {
            if let Some(progress) = Progress::read(&line) {
                poster.post(move |w: &mut World| told(w, serial, progress));
            } else if !line.trim().is_empty() {
                last = Some(line);
            }
        }
    }
    child
        .wait()
        .map(|_| last)
        .map_err(|e| format!("the cases' process could not be waited for: {e}"))
}

/// A line of run `serial`'s progress, on the Content thread.
fn told(w: &mut World, serial: u64, progress: Progress) {
    let Some(lab) = w.ext::<Lab>() else { return };
    if lab.run.get() != serial {
        return;
    }
    let lines = {
        let mut seen = lab.seen.borrow_mut();
        seen.take(progress);
        seen.lines()
    };
    w.set(lab.lines, Arc::<[Arc<str>]>::from(lines));
}

/// Run `serial` ended, on the Content thread: its report in the panel's words, kept for "Export
/// results", and said in a line for whoever closed the panel meanwhile.
fn finished(
    w: &mut World,
    serial: u64,
    title: &str,
    outcome: Result<Option<String>, String>,
    report: Option<serde_json::Value>,
    path: &Path,
) {
    let Some(lab) = w.ext::<Lab>() else { return };
    *lab.stop.borrow_mut() = None;
    let (status, mut lines) = match (&outcome, &report) {
        (Err(e), _) => (format!("{title}: {e}"), Vec::new()),
        (Ok(_), Some(report)) => report_lines(title, report),
        (Ok(last), None) => (
            format!("{title}: the run did not start"),
            last.iter().cloned().collect(),
        ),
    };
    if let Some(report) = report {
        lines.push(format!("Report: {}", path.display()));
        w.notices.push(Arc::from(
            super::laboratory::said(&report, &path.display().to_string()).as_str(),
        ));
        lab.reports
            .borrow_mut()
            .push(json!({ "selection": title, "report": report }));
    } else {
        w.notices
            .push(Arc::from(format!("Laboratory: {status}").as_str()));
    }
    if lab.run.get() != serial {
        return;
    }
    say(w, &lab, &status);
    let lines: Vec<Arc<str>> = lines.iter().map(|l| Arc::from(l.as_str())).collect();
    w.set(lab.lines, Arc::<[Arc<str>]>::from(lines));
}

/// "Stop": the run's stop file is written; the suite ends the case in flight and starts no other.
fn stop(w: &mut World, lab: &Lab) {
    if super::geist::stop(w) {
        return say(w, lab, "Stopping Geist…");
    }
    if !RUNNING.load(Ordering::Acquire) {
        return say(w, lab, IDLE);
    }
    let file = lab.stop.borrow().clone();
    match file.map(|file| std::fs::write(file, b"stop")) {
        Some(Ok(())) => say(w, lab, STOPPING),
        Some(Err(e)) => say(w, lab, &format!("The run could not be stopped: {e}")),
        None => say(w, lab, IDLE),
    }
}

/// "Export results": this session's reports, the stress settings and the resource table, as one
/// JSON file in the temporary directory, written off the Content thread.
fn export(w: &mut World, lab: &Lab) {
    let table = w.peek(lab.table).unwrap_or_default();
    let exported = json!({
        "schema": 3,
        "runs": *lab.reports.borrow(),
        "frame_budget_ms": w.peek(lab.budget),
        "sand_limit": w.peek(lab.limit),
        "resources": resources::exported(&table),
    });
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = std::env::temp_dir().join(format!("laboratory-{seconds}.json"));
    w.job(
        move || {
            std::fs::write(&path, format!("{exported:#}"))
                .map(|()| path)
                .map_err(|e| e.to_string())
        },
        |w: &mut World, written: Result<PathBuf, String>| {
            let Some(lab) = w.ext::<Lab>() else { return };
            match written {
                Ok(path) => say(w, &lab, &format!("Results saved to {}", path.display())),
                Err(e) => say(w, &lab, &format!("Could not export results: {e}")),
            }
        },
    );
}

/// The resource table read again: Content's counts now, the Stage's answers when they come.
fn read_resources(w: &mut World, lab: &Lab) {
    let snapshot = resources::capture(w);
    let items: Vec<ItemId> = snapshot.elements.iter().map(|e| e.item).collect();
    w.set(lab.table, Arc::new(snapshot));
    let Some(adder) = w
        .ext::<crate::store::Placing>()
        .and_then(|p| p.adder.clone())
    else {
        return;
    };
    let poster = w.poster();
    let asked = items.clone();
    adder.standing(
        items,
        Box::new(move |answers| {
            poster.post(move |w: &mut World| {
                let Some(lab) = w.ext::<Lab>() else { return };
                let table = w.peek(lab.table).unwrap_or_default();
                w.set(
                    lab.table,
                    Arc::new(resources::stand(&table, &asked, &answers)),
                );
            });
        }),
    );
}

/// "Greedy worker" or "Endless guest": the job runs as a bounded worker started from this
/// program, on a thread of its own; a helper thread asks the Content thread for a turn every
/// [`METER_TICK`] meanwhile, for the frame meter. One worker at a time.
fn start_worker(w: &mut World, lab: &Rc<Lab>, which: Showcase) {
    if WORKING.swap(true, Ordering::AcqRel) {
        return say(w, lab, WORKER_BUSY);
    }
    let serial = lab.worker_run.get() + 1;
    lab.worker_run.set(serial);
    *lab.meter.borrow_mut() = Meter::default();
    lab.worker_lines.borrow_mut().clear();
    w.set(lab.page, Page::Workers);
    say(w, lab, &format!("{}: running", which.label()));
    show_workers(w, lab);
    let poster = w.poster();
    let started = std::thread::Builder::new()
        .name("laboratory-worker".into())
        .spawn(move || {
            let running = Arc::new(AtomicBool::new(true));
            let meter = {
                let (running, poster) = (Arc::clone(&running), poster.clone());
                std::thread::Builder::new()
                    .name("laboratory-meter".into())
                    .spawn(move || {
                        while running.load(Ordering::Acquire) {
                            std::thread::sleep(METER_TICK);
                            let asked = Instant::now();
                            poster.post(move |w: &mut World| ticked(w, serial, asked));
                        }
                    })
            };
            let (status, lines) = workers::run(which);
            running.store(false, Ordering::Release);
            if let Ok(meter) = meter {
                let _ = meter.join();
            }
            WORKING.store(false, Ordering::Release);
            poster.post(move |w: &mut World| worker_finished(w, serial, status, lines));
        });
    if let Err(e) = started {
        WORKING.store(false, Ordering::Release);
        say(w, lab, &format!("The worker could not be started: {e}"));
    }
}

/// A turn of the frame meter, on the Content thread.
fn ticked(w: &mut World, serial: u64, asked: Instant) {
    let Some(lab) = w.ext::<Lab>() else { return };
    if lab.worker_run.get() != serial {
        return;
    }
    let late = asked.elapsed();
    let due = {
        let mut meter = lab.meter.borrow_mut();
        meter.ticks += 1;
        meter.total += late;
        meter.worst = meter.worst.max(late);
        let due = meter.shown.is_none_or(|t| t.elapsed() >= METER_SHOWN);
        if due {
            meter.shown = Some(Instant::now());
        }
        due
    };
    if due {
        show_workers(w, &lab);
    }
}

/// The Workers page's lines: the meter, then the last report.
fn show_workers(w: &mut World, lab: &Lab) {
    let mut lines: Vec<Arc<str>> = vec![Arc::from(lab.meter.borrow().line())];
    lines.extend(lab.worker_lines.borrow().iter().cloned());
    w.set(lab.workers, Arc::<[Arc<str>]>::from(lines));
}

/// Worker run `serial` ended, on the Content thread: its outcome in the status line, its report
/// under the meter, kept for "Export results".
fn worker_finished(w: &mut World, serial: u64, status: String, lines: Vec<String>) {
    let Some(lab) = w.ext::<Lab>() else { return };
    lab.reports
        .borrow_mut()
        .push(json!({ "selection": "Workers", "status": status, "lines": lines }));
    if lab.worker_run.get() != serial {
        return;
    }
    *lab.worker_lines.borrow_mut() = lines.iter().map(|l| Arc::from(l.as_str())).collect();
    say(w, &lab, &status);
    show_workers(w, &lab);
}

/// The builder of a Laboratory panel.
fn builder(lab: Rc<Lab>) -> Builder {
    let bench = Rc::new(std::cell::OnceCell::new());
    let editor = Rc::new(std::cell::OnceCell::new());
    let board = Rc::new(std::cell::OnceCell::new());
    Rc::new(move |w: &mut World, item: ItemId, root| {
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(12.0)
                .gap(6.0)
                .clip(),
            look::panel_visual(),
        );
        w.semantics(
            frame,
            Semantics {
                role: Role::Group,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        let header = look::row(w, frame, 12.0);
        let title = w.label(
            header,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(22.0, look::INK),
            HEADING,
        );
        w.semantics(
            title,
            Semantics {
                role: Role::Label,
                name: Some(HEADING.into()),
                ..Default::default()
            },
        );
        w.rows.handlers.entry(title).or_default().drag = true;
        design_system::button(w, header);
        let remove = w.label(
            header,
            LayoutStyle::default().pad(4.0),
            look::text(look::BODY, look::ACCENT),
            "Remove",
        );
        look::make_button(w, remove, Some(REMOVE.into()), move |w| {
            w.remove(&[item]);
            crate::store::forget(w, &[item]);
        });
        look::paragraph(w, frame, look::SMALL, look::MUTED, NOTE);

        // The shelf: the selections, the places and every bench, in lines that wrap at the
        // panel's width, in a scrolling box of its own height. However many benches it holds,
        // the status line and the page under it keep their place in the panel; a control below
        // the shelf's fold is scrolled to, as any panel's.
        let shelf = w.node(
            frame,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(SHELF_HEIGHT))
                .gap(6.0)
                .scroll_y(),
            Visual::NONE,
        );

        for group in SELECTIONS.chunks(4) {
            let line = look::wrap_row(w, shelf);
            for &selection in group {
                let l = lab.clone();
                look::button(w, line, selection.label(), move |w| start(w, &l, selection));
            }
        }
        let line = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, line, "Stop", move |w| stop(w, &l));
        let geist = lab.clone();
        look::button(w, line, "Geist", move |w| {
            say(w, &geist, "Geist · goals and behaviors");
            w.set(geist.page, Page::Geist);
        });
        let (budget, limit) = (lab.budget, lab.limit);
        look::bound_button(
            w,
            line,
            "Frame budget",
            move |w| Arc::from(format!("Frame budget: {} ms", w.get(budget))),
            move |w| {
                let next = if w.peek(budget) == Some(BUDGETS[0]) {
                    BUDGETS[1]
                } else {
                    BUDGETS[0]
                };
                w.set(budget, next);
            },
        );
        look::bound_button(
            w,
            line,
            "Sand limit",
            move |w| Arc::from(format!("Sand limit: {}", w.get(limit))),
            move |w| {
                let next = if w.peek(limit) == Some(LIMITS[0]) {
                    LIMITS[1]
                } else {
                    LIMITS[0]
                };
                w.set(limit, next);
            },
        );
        let l = lab.clone();
        look::button(w, line, "Export results", move |w| export(w, &l));

        let line = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, line, "Test real Fiote conversation", move |w| {
            greet(w, &l, item)
        });
        let l = lab.clone();
        look::button(w, line, "Cancel conversation test", move |w| {
            stop_greeting(w, &l)
        });
        look::paragraph(w, shelf, look::SMALL, look::MUTED, GREETING_NOTE);

        super::ailuros_project::offers(w, shelf);
        let line = look::wrap_row(w, shelf);
        look::button(w, line, "Showoff workspace", super::showoff::open);
        look::button(w, line, "Domains", super::showoff::open_domains);
        look::button(w, line, super::clay::TITLE, super::clay::place);
        look::button(w, line, super::garden::TITLE, super::garden::place);
        look::button(w, line, super::study::TITLE, super::study::place);
        // Rigged arm and Movement clip on the next line: with the places above they ran past the
        // panel's right edge.
        let line = look::wrap_row(w, shelf);
        look::button(w, line, super::rig::TITLE, super::rig::place);
        look::button(w, line, super::motion::TITLE, super::motion::place);
        // The pages on a line of their own: with the places above they ran past the panel's
        // right edge, where its clip hid "Workers" and a click on it pressed nothing.
        let line = look::row(w, shelf, 6.0);
        let (page, l) = (lab.page, lab.clone());
        look::bound_button(
            w,
            line,
            "Sand resources",
            move |w| {
                Arc::from(if w.get(page) == Page::Resources {
                    "Hide Sand resources"
                } else {
                    "Sand resources"
                })
            },
            move |w| {
                if w.peek(page) == Some(Page::Resources) {
                    w.set(page, Page::Results);
                } else {
                    read_resources(w, &l);
                    w.set(page, Page::Resources);
                }
            },
        );
        let (l, workers_page) = (lab.clone(), lab.page);
        look::bound_button(
            w,
            line,
            "Workers",
            move |w| {
                Arc::from(if w.get(workers_page) == Page::Workers {
                    "Hide Workers"
                } else {
                    "Workers"
                })
            },
            move |w| {
                if w.peek(workers_page) == Some(Page::Workers) {
                    w.set(workers_page, Page::Results);
                } else {
                    show_workers(w, &l);
                    w.set(workers_page, Page::Workers);
                }
            },
        );
        let (sort, from, table) = (lab.sort, lab.from, lab.table);
        let controls = look::row(w, line, 6.0);
        w.effect(move |w| {
            if w.get(page) != Page::Resources {
                return;
            }
            w.untrack(|w| {
                look::button(w, controls, "Sort resources", move |w| {
                    let next = w.peek(sort).unwrap_or_default().next();
                    w.set(sort, next);
                    w.set(from, 0);
                });
                look::button(w, controls, "Next Sands", move |w| {
                    let pages = resources::pages(&w.peek(table).unwrap_or_default());
                    let next = (w.peek(from).unwrap_or(0) + 1) % pages;
                    w.set(from, next);
                });
            });
        });

        // The events bench (stage 044a): the time and event kernel's trace strip, and the loop it
        // refuses.
        let line = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, line, super::events::BENCH, move |w| {
            let (status, lines) = super::events::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        let l = lab.clone();
        look::button(w, line, super::events::LOOP, move |w| {
            say(w, &l, &super::events::wire_loop())
        });
        super::behavior_detail::controls(w, shelf);
        super::lamp_trace::controls(w, shelf);
        // The worker allowance bench (stages 164-182): a study kind's worker held until released.
        super::study_allowance::controls(w, shelf);
        // The scope bench (stage 117): an ideal probe, a meter and a triggered capture on the
        // native network solver.
        let l = lab.clone();
        look::button(w, line, super::scope::BENCH, move |w| {
            let (status, lines) = super::scope::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The fault bench (stage 118): wiring, model, solver and rating faults told apart, and a
        // fuse's dwell, damage, pause, reset, power cycle and restart.
        let l = lab.clone();
        look::button(w, line, super::fault::BENCH, move |w| {
            let (status, lines) = super::fault::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        let stage_row = look::wrap_row(w, shelf);
        let trail_revision = w.signal(0u64);
        let l = lab.clone();
        look::button(w, stage_row, super::trail_effect::BENCH, move |w| {
            let revision = w.peek(trail_revision).unwrap_or_default();
            w.set(trail_revision, revision.wrapping_add(1));
            w.set(l.page, Page::Trails);
        });
        // Stages without a page of their own, a bench each.
        let benches: [(&'static str, fn() -> (String, Vec<String>)); 5] = [
            (super::face_references::BENCH, super::face_references::bench),
            (
                super::building_exchange::BENCH,
                super::building_exchange::bench,
            ),
            (super::named_nets::BENCH, super::named_nets::bench),
            (super::small_circuit::BENCH, super::small_circuit::bench),
            (
                super::fidelity_handoff::BENCH,
                super::fidelity_handoff::bench,
            ),
        ];
        for (name, run) in benches {
            let l = lab.clone();
            look::button(w, stage_row, name, move |w| {
                let (status, lines) = run();
                let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
                w.set(l.page, Page::Results);
                w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
                say(w, &l, &status);
            });
        }
        // The molecule bench (stage 049): a bond of the V2000 fixture edited and exported, the
        // export reopened with its rows reordered and the selected atoms matched again, stereo
        // reported for review and what the subset does not take refused.
        let l = lab.clone();
        look::button(w, stage_row, super::molecule::BENCH, move |w| {
            let (status, lines) = super::molecule::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Molecule);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The scale entry bench (stage 044): Enter, Surroundings and Back over the Showoff room's
        // declared views, a subject with no interior, refusals and a revoked source recovered.
        let l = lab.clone();
        look::button(w, stage_row, super::scale_entry::BENCH, move |w| {
            let (status, lines) = super::scale_entry::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The object trial bench (stage 048): a placement driven in a temporary trial, discarded
        // with nothing written, kept as one guarded move and undone, revoked mid-trial.
        let l = lab.clone();
        look::button(w, stage_row, super::object_trial::BENCH, move |w| {
            let (status, lines) = super::object_trial::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The incremental engine's bench (stage 012a): what recomputed when one of 10,000
        // placements moved and moved back, a closed inspector, and selections carried by maps.
        let l = lab.clone();
        look::button(w, stage_row, super::recompute::BENCH, move |w| {
            let (status, lines) = super::recompute::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The model copies (stage 030): three copies of one model package and the selections the
        // Topology Castle's mesh-copy scope reads.
        let copies_row = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, copies_row, super::model_copies::PLACE, move |w| {
            let said = super::model_copies::place(w);
            say(w, &l, &said);
        });
        for (label, names) in super::model_copies::SELECTIONS {
            let l = lab.clone();
            look::button(w, copies_row, label, move |w| {
                let said = super::model_copies::select(w, names);
                say(w, &l, &said);
            });
        }
        // The doorway bake bench (stage 031): the "Bake protected mesh detail" form's operations
        // on a room wall with a doorway made in code, reviewed, cancelled, baked and sampled.
        let l = lab.clone();
        look::button(w, stage_row, super::doorway_bake::BENCH, move |w| {
            let (status, lines) = super::doorway_bake::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The anatomical reference (stage 040): a structure of a pack generated in code found in
        // two views of the rigged arm, annotated, the detail hidden, reopened and recovered.
        let anatomy_row = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, anatomy_row, super::anatomy_reference::TITLE, move |w| {
            let (status, lines) = super::anatomy_reference::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The character detail (stage 042): a low-detail walker while its anatomy is inspected,
        // the detailed view closed and its release measured, pose and annotation recovered.
        let l = lab.clone();
        look::button(w, anatomy_row, super::character_detail::TITLE, move |w| {
            let (status, lines) = super::character_detail::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });

        // The physical prototype, the resting stone, the cave overhang and the circuit experiment
        // share the next line: on the benches' line they ran past the panel's right edge.
        let experiment_row = look::wrap_row(w, shelf);
        let page = lab.page;
        look::button(w, experiment_row, "Physical prototype", move |w| {
            w.set(page, Page::Prototype)
        });
        // Stage 032: a collision proxy replaced under a resting object.
        look::button(w, experiment_row, super::stone::TITLE, super::stone::place);
        // Stage 033: a cave overhang and a protected passage carved in a field of bricks.
        look::button(w, experiment_row, super::cave::TITLE, super::cave::place);
        // The assemblies on the one store, a row of their own: stage 034's constrained joint.
        let assembly_row = look::wrap_row(w, shelf);
        look::button(w, assembly_row, super::joint::TITLE, super::joint::place);
        // Stage 062: an exact part's finish inside its assembly.
        look::button(w, assembly_row, super::finish::TITLE, super::finish::place);
        // Stage 037: an articulated model posed forward or by its end effector.
        look::button(
            w,
            assembly_row,
            super::articulated::TITLE,
            super::articulated::place,
        );
        // Stage 064: a structure from reusable parts, with its drawings.
        look::button(
            w,
            assembly_row,
            super::structure::TITLE,
            super::structure::place,
        );
        // Stage 126: a rigid body run with a joint, on a row of its own: the assembly row is
        // full at the panel's 616 px.
        let jointed_row = look::wrap_row(w, shelf);
        look::button(w, jointed_row, super::rigid::TITLE, super::rigid::place);
        // The circuit experiment (stage 119): an RC's resistor swept against assertions, one value
        // adopted, the experiment reopened and reproduced.
        let l = lab.clone();
        look::button(w, experiment_row, super::experiment::BENCH, move |w| {
            let (status, lines) = super::experiment::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The delay preview (stage 105): a shipment delayed in an isolated operational
        // scenario, its consequences beside the accepted plan, and the accepted ledger after the
        // scenario is discarded.
        let operations_row = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, operations_row, super::delay::BENCH, move |w| {
            let (status, lines) = super::delay::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The site issue (stage 108): observations on the surveyed corridor grouped into issues,
        // proposals reviewed by their authority, the reviewer's view beside a visitor's, and the
        // corridor's accepted quantities inspected.
        let l = lab.clone();
        look::button(
            w,
            operations_row,
            crate::operations::civic::BENCH,
            move |w| {
                let (status, lines) = crate::operations::civic::bench();
                let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
                w.set(l.page, Page::Results);
                w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
                say(w, &l, &status);
            },
        );
        // Two sources (stage 109): the home Organ and the city's Roads Organ in one desktop,
        // furnishing and a repair through the same path, a disconnection, a revoked grant, a late
        // event and pages that show their cut.
        look::button(
            w,
            operations_row,
            crate::operations::federation::BENCH,
            move |w| w.set(page, Page::Federation),
        );
        let l = lab.clone();
        look::button(
            w,
            operations_row,
            "Local version-vector exercise",
            move |w| {
                let (status, lines) = crate::operations::federation::bench();
                let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
                w.set(l.page, Page::Results);
                w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
                say(w, &l, &status);
            },
        );
        // Beside it, the scenario shown in the scene (stage 105a): a shed planned on the plot,
        // its parts ghosted on their delivery dates, one part kept and the rest discarded.
        let l = lab.clone();
        let show: super::scenario_scene::Show =
            Rc::new(move |w: &mut World, status: &str, lines: Vec<String>| {
                let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
                w.set(l.page, Page::Results);
                w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
                say(w, &l, status);
            });
        super::scenario_scene::controls(w, operations_row, shelf, show);
        // The observation tour (stage 111): opt in, interrupt a transition, return to the start.
        let l = lab.clone();
        let show: super::tour::Show =
            Rc::new(move |w: &mut World, status: &str, lines: Vec<String>| {
                let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
                w.set(l.page, Page::Results);
                w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
                say(w, &l, status);
            });
        super::tour::controls(w, shelf, show);
        // Possession for placement (stage 047): one of two copies of a shared definition moved
        // and turned as it, cancelled, committed, undone and reopened.
        let l = lab.clone();
        let show: super::possess::Show =
            Rc::new(move |w: &mut World, status: &str, lines: Vec<String>| {
                let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
                w.set(l.page, Page::Results);
                w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
                say(w, &l, status);
            });
        super::possess::controls(w, shelf, show);
        // The material, domain and electrical benches fill three more lines, each kept inside the
        // panel's 616 px: on the benches' line they ran past its right edge.
        let materials_row = look::wrap_row(w, shelf);
        let opamp_row = look::wrap_row(w, shelf);
        let mechanism_row = look::wrap_row(w, shelf);
        look::button(w, materials_row, "Material evidence", move |w| {
            w.set(page, Page::Materials)
        });
        let materials_state = Rc::new(RefCell::new(materials::Bench::default()));
        let materials_revision = w.signal(0u64);
        look::button(w, materials_row, "Physical domains", move |w| {
            w.set(page, Page::Clocks)
        });
        let clocks_state = Rc::new(RefCell::new(clocks::Bench::default()));
        let clocks_revision = w.signal(0u64);
        let measuring = w.signal(false);
        for (row, title, swapped) in [
            (materials_row, "Validate OPA2-DIP8", false),
            (opamp_row, "Swap OPA2 terminals 2 and 3", true),
        ] {
            let l = lab.clone();
            look::button(w, row, title, move |w| {
                if w.get(measuring) {
                    return;
                }
                w.set(measuring, true);
                w.set(l.page, Page::Results);
                let poster = w.poster();
                let status = l.status;
                let lines = l.lines;
                std::thread::spawn(move || {
                    let (message, detail) = opamp::run(swapped)
                        .unwrap_or_else(|e| ("Electrical reference unavailable".into(), e));
                    poster.post(move |w| {
                        w.set(measuring, false);
                        w.set(status, Arc::<str>::from(message));
                        w.set(
                            lines,
                            Arc::<[Arc<str>]>::from(vec![Arc::<str>::from(detail)]),
                        );
                    });
                });
            });
        }
        look::button(w, opamp_row, "Bus trace", move |w| {
            w.set(page, Page::BusTrace)
        });
        let bus_trace_state = Rc::new(RefCell::new(bus_trace::Bench::default()));
        let bus_trace_revision = w.signal(0u64);
        look::button(w, opamp_row, "Device ports", move |w| {
            w.set(page, Page::DevicePorts)
        });
        let device_ports_state = Rc::new(RefCell::new(device_ports::Bench::default()));
        let device_ports_revision = w.signal(0u64);
        look::button(w, opamp_row, "Shared Area", move |w| {
            w.set(page, Page::SharedArea)
        });
        let shared_area_state = Rc::new(RefCell::new(shared_area::Bench::default()));
        let shared_area_revision = w.signal(0u64);
        look::button(w, mechanism_row, "Mechanical aggregate", move |w| {
            w.set(page, Page::Mechanism)
        });
        let mechanism_state = Rc::new(RefCell::new(mechanism::Bench::default()));
        let mechanism_revision = w.signal(0u64);
        look::button(w, mechanism_row, "Motion replay", move |w| {
            w.set(page, Page::MotionReplay)
        });
        let motion_replay_state = Rc::new(RefCell::new(motion_replay::Bench::default()));
        let motion_replay_revision = w.signal(0u64);
        // Physical joints driving the B41 mechanism rig (stage 142), on a row of its own.
        let physical_rig_row = look::wrap_row(w, shelf);
        look::button(w, physical_rig_row, physical_rig::TITLE, move |w| {
            w.set(page, Page::PhysicalRig)
        });
        let physical_rig_state = Rc::new(RefCell::new(physical_rig::Bench::default()));
        let physical_rig_revision = w.signal(0u64);
        // Beside it, a selected interval of that mechanism captured, reopened and replayed (stage
        // 143).
        look::button(w, physical_rig_row, capture::TITLE, move |w| {
            w.set(page, Page::Capture)
        });
        let capture_state = Rc::new(RefCell::new(capture::Bench::default()));
        let capture_revision = w.signal(0u64);
        look::button(w, line, "Board rules", move |w| {
            w.set(page, Page::BoardRules)
        });
        let board = board.clone();
        let board_changed = w.signal(0u64);
        // The circuit analyses (stages 183, 184, 185 and 190) and the firmware, HDL and audio
        // benches (stages 186 to 189) fill two lines of their own, each kept inside the panel's
        // 616 px: on the benches' line they ran past its right edge.
        let analysis_row = look::wrap_row(w, shelf);
        look::button(w, analysis_row, "AC response", move |w| {
            w.set(page, Page::AcSweep)
        });
        let ac_sweep_state = Rc::new(RefCell::new(instrument::Bench::default()));
        let ac_sweep_revision = w.signal(0u64);
        look::button(w, analysis_row, "Thermal noise", move |w| {
            w.set(page, Page::NoiseBand)
        });
        let noise_band_state = Rc::new(RefCell::new(instrument::Bench::default()));
        let noise_band_revision = w.signal(0u64);
        look::button(w, analysis_row, "RF network", move |w| {
            w.set(page, Page::RfPorts)
        });
        let rf_ports_state = Rc::new(RefCell::new(instrument::Bench::default()));
        let rf_ports_revision = w.signal(0u64);
        look::button(w, analysis_row, "Capture spectrum", move |w| {
            w.set(page, Page::CaptureFft)
        });
        let capture_fft_state = Rc::new(RefCell::new(instrument::Bench::default()));
        let capture_fft_revision = w.signal(0u64);
        let firmware_row = look::wrap_row(w, shelf);
        look::button(w, firmware_row, "AVR GPIO", move |w| {
            w.set(page, Page::AvrGpio)
        });
        let avr_gpio_state = Rc::new(RefCell::new(instrument::Bench::default()));
        let avr_gpio_revision = w.signal(0u64);
        look::button(w, firmware_row, "HDL part", move |w| {
            w.set(page, Page::HdlPart)
        });
        let hdl_part_state = Rc::new(RefCell::new(instrument::Bench::default()));
        let hdl_part_revision = w.signal(0u64);
        look::button(w, firmware_row, "Saved audio circuit", move |w| {
            w.set(page, Page::OfflineCircuit)
        });
        let offline_circuit_state = Rc::new(RefCell::new(instrument::Bench::default()));
        let offline_circuit_revision = w.signal(0u64);
        look::button(w, firmware_row, "Live audio circuit", move |w| {
            w.set(page, Page::LiveCircuit)
        });
        let live_circuit_state = Rc::new(RefCell::new(instrument::Bench::default()));
        let live_circuit_revision = w.signal(0u64);
        // The board revision's and the powered lamp's benches (stages 069-073) on a line of their
        // own, under the panel's 616 px: the benches' line above is already full.
        let line = look::wrap_row(w, shelf);
        look::button(w, line, "Board fabrication", move |w| {
            w.set(page, Page::Fabrication)
        });
        let fabrication_state = Rc::new(RefCell::new(fabrication::Bench::default()));
        let fabrication_revision = w.signal(0u64);
        look::button(w, line, "Movement module", move |w| {
            w.set(page, Page::MovementModule)
        });
        let movement_module_state = Rc::new(RefCell::new(movement_module::Bench::default()));
        let movement_module_revision = w.signal(0u64);
        look::button(w, line, "Powered lamp", move |w| {
            w.set(page, Page::PoweredLamp)
        });
        let powered_lamp_state = Rc::new(RefCell::new(powered_lamp::Bench::default()));
        let powered_lamp_revision = w.signal(0u64);
        look::button(w, line, "Lamp equivalent", move |w| {
            w.set(page, Page::LampEquivalent)
        });
        let lamp_equivalent_state = Rc::new(RefCell::new(lamp_equivalent::Bench::default()));
        let lamp_equivalent_revision = w.signal(0u64);
        // A second line for the simulation-cost, running-material and elastic-part benches
        // (stages 075, 139, 145), so neither line passes the panel's 616 px.
        let line = look::wrap_row(w, shelf);
        look::button(w, line, "Simulation cost", move |w| {
            w.set(page, Page::Adaptation)
        });
        let adaptation_state = Rc::new(RefCell::new(adaptation::Bench::default()));
        let adaptation_revision = w.signal(0u64);
        look::button(w, line, "Running material", move |w| {
            w.set(page, Page::MaterialRun)
        });
        let material_run = Rc::new(RefCell::new(material_run::Run::default()));
        let material_signal = w.signal(0u64);
        // Stage 127: an Area's physical force law on a world of its own.
        look::button(w, line, "Area force law", move |w| {
            w.set(page, Page::AreaField)
        });
        let area_field = Rc::new(RefCell::new(area_field::Bench::default()));
        let area_field_revision = w.signal(0u64);
        // Stage 120: analog and digital parts of one line on one clock.
        look::button(w, line, "Mixed-signal line", move |w| {
            w.set(page, Page::MixedLine)
        });
        let mixed_line = Rc::new(RefCell::new(mixed_line::Bench::default()));
        let mixed_line_revision = w.signal(0u64);
        // Stage 107: a design change reviewed against accepted work.
        look::button(w, line, "Design reconciliation", move |w| {
            w.set(page, Page::Reconcile)
        });
        let reconcile = Rc::new(RefCell::new(reconcile::Bench::default()));
        let reconcile_revision = w.signal(0u64);
        look::button(w, line, "Elastic part", move |w| {
            w.set(page, Page::Elasticity)
        });
        let elasticity_state = Rc::new(RefCell::new(elasticity::Bench::default()));
        let elasticity_revision = w.signal(0u64);
        let bench = bench.clone();
        let editor = editor.clone();
        let prototype_changed = w.signal(0u64);
        let ports_changed = w.signal(0u64);

        // The parts catalogue (stage 113): the newest parts library opened in Ailuros Project
        // searched by a typed parameter, the part found placed and its locally permitted closure
        // reopened offline, in a thread of its own; its report comes back as the status and the
        // lines. With no library opened it says where to open one: no sample ships.
        let line = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, line, super::parts::TITLE, move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::parts::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-parts-catalogue".into())
                .spawn(move || {
                    let (text, out) = super::parts::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::parts::NO_THREAD);
            }
        });
        // Beside it, the library part update (stage 114): a part pinned from the earlier of two
        // opened releases of one library, placed twice and refreshed three-way against the newer
        // release; accepted, then undone.
        let l = lab.clone();
        look::button(w, line, super::part_update::TITLE, move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::part_update::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-part-update".into())
                .spawn(move || {
                    let (text, out) = super::part_update::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::part_update::NO_THREAD);
            }
        });
        // Beside them, the editable import (stage 076): the kiosk imported in a bounded worker as
        // a pinned source, placed twice, one copy edited, reopened and inspected apart.
        let l = lab.clone();
        look::button(w, line, super::editable_import::TITLE, move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::editable_import::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-editable-import".into())
                .spawn(move || {
                    let (text, out) = super::editable_import::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::editable_import::NO_THREAD);
            }
        });
        // The typed ports page (stage 014): the native connection editor over fixture B42.
        look::button(w, line, ports::TITLE, move |w| w.set(page, Page::Ports));
        // The furnished room (stage 041): Fiote furnishes a bounded room through the native
        // command path and the operator continues by hand, on a scratch store, in a thread of
        // its own.
        let furnish_row = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, furnish_row, super::furnish_room::TITLE, move |w| {
            w.set(page, Page::Furnish)
        });
        look::button(w, furnish_row, "Scripted room", move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::furnish_room::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-furnish-room".into())
                .spawn(move || {
                    let (text, out) = super::furnish_room::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::furnish_room::NO_THREAD);
            }
        });
        // The generated scene (stage 092): a Fiote worker's recipe for the village square,
        // refused, repaired, laid out around the fountain, previewed, adopted and edited by hand.
        let l = lab.clone();
        look::button(w, furnish_row, super::scene_candidate::TITLE, move |w| {
            w.set(page, Page::Generate)
        });
        look::button(w, furnish_row, "Scripted square", move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::scene_candidate::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-scene-candidate".into())
                .spawn(move || {
                    let (text, out) = super::scene_candidate::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::scene_candidate::NO_THREAD);
            }
        });
        // The observed layer (stage 097): Model once over the ceiling camera's window, an old
        // calibration generation rejected, the layer adopted and reopened without frames.
        let l = lab.clone();
        look::button(w, furnish_row, super::observed_layer::TITLE, move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::observed_layer::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-observed-layer".into())
                .spawn(move || {
                    let (text, out) = super::observed_layer::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::observed_layer::NO_THREAD);
            }
        });
        // The mounted panel (stage 025): a Sand mounted on a wall used as a panel, its focus
        // given back to the canvas, reopened with one content identity, in a thread of its own.
        let panel_row = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, panel_row, super::mounted_panel::TITLE, move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::mounted_panel::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-mounted-panel".into())
                .spawn(move || {
                    let (text, out) = super::mounted_panel::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::mounted_panel::NO_THREAD);
            }
        });
        // The camera feeds (stage 094): two providers attached to a room through one interface,
        // a 1080p feed on shared surfaces, the frustum following the room, a format change, a
        // stall, revocations and a save with no frame, in a thread of its own.
        let l = lab.clone();
        look::button(w, panel_row, super::camera_feeds::TITLE, move |w| {
            w.set(page, Page::Cameras)
        });
        look::button(w, panel_row, "Synthetic camera feeds", move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::camera_feeds::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-camera-feeds".into())
                .spawn(move || {
                    let (text, out) = super::camera_feeds::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::camera_feeds::NO_THREAD);
            }
        });
        // Beside it, the frame inspection (stage 095): Fiote and the native control inspect the
        // doorway camera through one expiring frame reference; a revoked request is refused.
        let l = lab.clone();
        look::button(w, panel_row, super::frame_inspection::TITLE, move |w| {
            w.set(page, Page::Vision)
        });
        look::button(w, panel_row, "Local luma exercise", move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::frame_inspection::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-frame-inspection".into())
                .spawn(move || {
                    let (text, out) = super::frame_inspection::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::frame_inspection::NO_THREAD);
            }
        });
        // The inventory ledger (stage 104): a delivery tracked through the store's lot ledger,
        // racing reservations, a 4/5 yield, a retried delivery and an offline Cell's share.
        let l = lab.clone();
        look::button(w, panel_row, super::inventory_ledger::TITLE, move |w| {
            w.set(page, Page::Inventory)
        });
        look::button(w, panel_row, "Scratch inventory", move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::inventory_ledger::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-inventory-ledger".into())
                .spawn(move || {
                    let (text, out) = super::inventory_ledger::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::inventory_ledger::NO_THREAD);
            }
        });
        // Sun and water on a plot (stage 091a): a wall's noon shadow, a day's sun hours with a
        // moved building, a valley's drainage and the poles, in a thread of its own.
        let l = lab.clone();
        look::button(w, panel_row, super::sun_water::BENCH, move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::sun_water::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-sun-water".into())
                .spawn(move || {
                    let (text, out) = super::sun_water::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::sun_water::NO_THREAD);
            }
        });
        // A city region download (stage 086): the Navigation panel's regional acquisition from a
        // local source, interrupted, resumed and published, in a thread of its own.
        let l = lab.clone();
        look::button(w, panel_row, super::city_region::BENCH, move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::city_region::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-city-region".into())
                .spawn(move || {
                    let (text, out) = super::city_region::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::city_region::NO_THREAD);
            }
        });
        // Two devices on one hosted place (stage 088): the editor's desktop and the visitor's
        // phone walk the street, the ball is edited, the visitor revoked, the desktop reconnects.
        let l = lab.clone();
        look::button(w, panel_row, crate::hosted_visit::BENCH, move |w| {
            let (status, lines) = crate::hosted_visit::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The place package writer (stages 089 and 093): the workspace packages the place
        // castles open by their path, written from the supplied scene into the folder named here.
        let packages_row = look::row(w, shelf, 6.0);
        look::label(
            w,
            packages_row,
            look::BODY,
            look::INK,
            super::place_packages::FOLDER,
        );
        let packages_folder = look::input(
            w,
            packages_row,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            super::place_packages::FOLDER,
            "",
            4096,
        );
        let l = lab.clone();
        look::button(w, packages_row, super::place_packages::TITLE, move |w| {
            let folder = look::field_text(w, packages_folder);
            let (status, lines) = super::place_packages::write(&folder);
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The observed captures (stage 098): the registered views "Refresh an observed layer"
        // reads on its schedule, written, changed and lost in the folder named here, and a day of
        // minute updates through the layer's history.
        let captures_row = look::row(w, shelf, 6.0);
        look::label(
            w,
            captures_row,
            look::BODY,
            look::INK,
            super::observed_captures::FOLDER,
        );
        let captures_folder = look::input(
            w,
            captures_row,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            super::observed_captures::FOLDER,
            "",
            4096,
        );
        let captures_buttons = look::wrap_row(w, shelf);
        for button in [
            super::observed_captures::WRITE,
            super::observed_captures::CHANGE_FRONT,
            super::observed_captures::CHANGE_SIDE,
            super::observed_captures::LOSE_SIDE,
        ] {
            let l = lab.clone();
            look::button(w, captures_buttons, button, move |w| {
                let folder = look::field_text(w, captures_folder);
                let status = super::observed_captures::write(&folder, button);
                say(w, &l, &status);
            });
        }
        let l = lab.clone();
        look::button(
            w,
            captures_buttons,
            super::observed_captures::DAY,
            move |w| {
                let line: Arc<str> =
                    Arc::from(crate::periodic_observation::day_of_minute_updates());
                w.set(l.page, Page::Results);
                w.set(l.lines, Arc::<[Arc<str>]>::from(vec![line.clone()]));
                say(w, &l, &line);
            },
        );
        // The deferred study methods each get a line of their own, kept inside the panel's 616 px.
        // The circuit heat bench (stage 162): the B44 device's losses on its thermal ladder in
        // the circuit's own group, against the exact piecewise-exponential reference.
        let study_row = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, study_row, super::circuit_heat::BENCH, move |w| {
            let (status, lines) = super::circuit_heat::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // Counts by definition and mesh-measured quantities (stage 030a): fixture B49's room of
        // lamp housings on the incremental engine, on a row of its own.
        let quantities_row = look::wrap_row(w, shelf);
        look::button(w, quantities_row, quantities::TITLE, move |w| {
            w.set(page, Page::Quantities)
        });
        let quantities_state = Rc::new(RefCell::new(quantities::Bench::default()));
        let quantities_revision = w.signal(0u64);
        // Beside it, the exact takeoff (stage 063): fixture B50's door set measured by stage
        // 062's kernel through the same rows, each takeoff kept by its revision.
        look::button(w, quantities_row, takeoff::TITLE, move |w| {
            w.set(page, Page::ExactTakeoff)
        });
        let takeoff_state = Rc::new(RefCell::new(takeoff::Bench::default()));
        let takeoff_revision = w.signal(0u64);
        // Then board routing (stage 067): B43's output net routed from its schematic through a
        // via, cross-selected in every view, with its closed forms.
        look::button(w, quantities_row, board_routing::TITLE, move |w| {
            w.set(page, Page::BoardRouting)
        });
        let routing_state = Rc::new(RefCell::new(board_routing::Bench::default()));
        let routing_revision = w.signal(0u64);
        // Then draft work (stage 106): that takeoff bound to an installation recipe whose items
        // make draft Needs and tasks, refreshed when the design changes.
        look::button(w, quantities_row, draft_work::TITLE, move |w| {
            w.set(page, Page::DraftWork)
        });
        let draft_work_state = Rc::new(RefCell::new(draft_work::Bench::default()));
        let draft_work_revision = w.signal(0u64);
        // The character walk (stage 035): the supplied character walked through the starter room
        // while another participant observes, in a thread of its own.
        let walk_row = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, walk_row, super::character_walk::TITLE, move |w| {
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(Vec::new()));
            say(w, &l, super::character_walk::WORKING);
            let (poster, status, lines) = (w.poster(), l.status, l.lines);
            let started = std::thread::Builder::new()
                .name("lince-character-walk".into())
                .spawn(move || {
                    let (text, out) = super::character_walk::showcase();
                    poster.post(move |w: &mut World| {
                        let out: Vec<Arc<str>> =
                            out.iter().map(|t| Arc::from(t.as_str())).collect();
                        w.set(lines, Arc::<[Arc<str>]>::from(out));
                        w.set(status, Arc::from(text.as_str()));
                    });
                });
            if started.is_err() {
                say(w, &l, super::character_walk::NO_THREAD);
            }
        });
        // Joint loads from a measured motion (stage 179), on a line of its own inside the panel's
        // 616 px: the fixture arm's elbow and shoulder moments by inverse dynamics, against the
        // closed-form Lagrangian.
        let joint_loads_row = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, joint_loads_row, super::joint_loads::BENCH, move |w| {
            let (status, lines) = super::joint_loads::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });
        // The attached garment (stage 177), on a line of its own inside the panel's 616 px: a knit
        // panel on the mechanism's upper link, interactive then validated, against the closed-form
        // drape.
        let garment_row = look::wrap_row(w, shelf);
        let l = lab.clone();
        look::button(w, garment_row, super::garment::BENCH, move |w| {
            let (status, lines) = super::garment::bench();
            let lines: Vec<Arc<str>> = lines.iter().map(|t| Arc::from(t.as_str())).collect();
            w.set(l.page, Page::Results);
            w.set(l.lines, Arc::<[Arc<str>]>::from(lines));
            say(w, &l, &status);
        });

        let status = lab.status;
        look::status(w, frame, STATUS, move |w| w.get(status));
        let body = w.node(
            frame,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(2.0)
                .scroll_y(),
            Visual::NONE,
        );
        let (lines, workers_lines, l) = (lab.lines, lab.workers, lab.clone());
        w.effect(move |w| {
            let current = w.get(page);
            let shown: Vec<Arc<str>> = match current {
                Page::Trails => {
                    w.get(trail_revision);
                    w.untrack(|w| {
                        let status = super::trail_effect::show(w, body);
                        say(w, &l, &status);
                    });
                    return;
                }
                Page::Materials => {
                    w.get(materials_revision);
                    w.untrack(|w| materials::show(w, body, &materials_state, materials_revision));
                    return;
                }
                Page::BusTrace => {
                    w.get(bus_trace_revision);
                    w.untrack(|w| bus_trace::show(w, body, &bus_trace_state, bus_trace_revision));
                    return;
                }
                Page::MaterialRun => {
                    w.get(material_signal);
                    w.untrack(|w| material_run::show(w, body, &material_run, material_signal));
                    return;
                }
                Page::AreaField => {
                    w.get(area_field_revision);
                    w.untrack(|w| area_field::show(w, body, &area_field, area_field_revision));
                    return;
                }
                Page::MixedLine => {
                    w.get(mixed_line_revision);
                    w.untrack(|w| mixed_line::show(w, body, &mixed_line, mixed_line_revision));
                    return;
                }
                Page::Reconcile => {
                    w.get(reconcile_revision);
                    w.untrack(|w| reconcile::show(w, body, &reconcile, reconcile_revision));
                    return;
                }
                Page::MotionReplay => {
                    w.get(motion_replay_revision);
                    w.untrack(|w| {
                        motion_replay::show(w, body, &motion_replay_state, motion_replay_revision)
                    });
                    return;
                }
                Page::Cameras => {
                    w.untrack(|w| super::camera_feeds::live::show(w, body));
                    return;
                }
                Page::Inventory => {
                    w.untrack(|w| super::inventory_ledger::live::show(w, body));
                    return;
                }
                Page::Federation => {
                    w.untrack(|w| crate::operations::federation::cells::show(w, body));
                    return;
                }
                Page::Vision => {
                    w.untrack(|w| super::frame_inspection::live::show(w, body));
                    return;
                }
                Page::Geist => {
                    w.untrack(|w| super::geist::show(w, body, l.status));
                    return;
                }
                Page::Generate => {
                    w.untrack(|w| super::scene_candidate::live::show(w, body));
                    return;
                }
                Page::Furnish => {
                    w.untrack(|w| super::furnish_room::live::controls(w, body));
                    return;
                }
                Page::Ports => {
                    w.get(ports_changed);
                    w.untrack(|w| {
                        match editor
                            .get_or_init(|| ports::Editor::new().map(|e| Rc::new(RefCell::new(e))))
                        {
                            Ok(e) => ports::show(w, body, e, ports_changed),
                            Err(error) => {
                                look::paragraph(w, body, look::BODY, look::INK, error);
                            }
                        }
                    });
                    return;
                }
                Page::BoardRules => {
                    w.get(board_changed);
                    w.untrack(|w| match board.get_or_init(board_rules::fixture) {
                        Ok(doc) => board_rules::show(w, body, doc, board_changed),
                        Err(e) => {
                            look::paragraph(w, body, look::BODY, look::INK, e);
                        }
                    });
                    return;
                }
                Page::Clocks => {
                    w.get(clocks_revision);
                    w.untrack(|w| clocks::show(w, body, &clocks_state, clocks_revision));
                    return;
                }
                Page::DevicePorts => {
                    w.get(device_ports_revision);
                    w.untrack(|w| {
                        device_ports::show(w, body, &device_ports_state, device_ports_revision)
                    });
                    return;
                }
                Page::SharedArea => {
                    w.get(shared_area_revision);
                    w.untrack(|w| {
                        shared_area::show(w, body, &shared_area_state, shared_area_revision)
                    });
                    return;
                }
                Page::Quantities => {
                    w.get(quantities_revision);
                    w.untrack(|w| {
                        quantities::show(w, body, &quantities_state, quantities_revision)
                    });
                    return;
                }
                Page::Capture => {
                    w.get(capture_revision);
                    w.untrack(|w| capture::show(w, body, &capture_state, capture_revision));
                    return;
                }
                Page::PhysicalRig => {
                    w.get(physical_rig_revision);
                    w.untrack(|w| {
                        physical_rig::show(w, body, &physical_rig_state, physical_rig_revision)
                    });
                    return;
                }
                Page::BoardRouting => {
                    w.get(routing_revision);
                    w.untrack(|w| board_routing::show(w, body, &routing_state, routing_revision));
                    return;
                }
                Page::DraftWork => {
                    w.get(draft_work_revision);
                    w.untrack(|w| {
                        draft_work::show(w, body, &draft_work_state, draft_work_revision)
                    });
                    return;
                }
                Page::ExactTakeoff => {
                    w.get(takeoff_revision);
                    w.untrack(|w| takeoff::show(w, body, &takeoff_state, takeoff_revision));
                    return;
                }
                Page::Mechanism => {
                    w.get(mechanism_revision);
                    w.untrack(|w| mechanism::show(w, body, &mechanism_state, mechanism_revision));
                    return;
                }
                Page::AcSweep => {
                    w.get(ac_sweep_revision);
                    w.untrack(|w| {
                        ac_sweep::PANEL.show(w, body, &ac_sweep_state, ac_sweep_revision)
                    });
                    return;
                }
                Page::NoiseBand => {
                    w.get(noise_band_revision);
                    w.untrack(|w| {
                        noise_band::PANEL.show(w, body, &noise_band_state, noise_band_revision)
                    });
                    return;
                }
                Page::CaptureFft => {
                    w.get(capture_fft_revision);
                    w.untrack(|w| {
                        capture_fft::PANEL.show(w, body, &capture_fft_state, capture_fft_revision)
                    });
                    return;
                }
                Page::AvrGpio => {
                    w.get(avr_gpio_revision);
                    w.untrack(|w| {
                        avr_gpio::PANEL.show(w, body, &avr_gpio_state, avr_gpio_revision)
                    });
                    return;
                }
                Page::HdlPart => {
                    w.get(hdl_part_revision);
                    w.untrack(|w| {
                        hdl_part::PANEL.show(w, body, &hdl_part_state, hdl_part_revision)
                    });
                    return;
                }
                Page::RfPorts => {
                    w.get(rf_ports_revision);
                    w.untrack(|w| {
                        rf_ports::PANEL.show(w, body, &rf_ports_state, rf_ports_revision)
                    });
                    return;
                }
                Page::OfflineCircuit => {
                    w.get(offline_circuit_revision);
                    w.untrack(|w| {
                        offline_circuit::PANEL.show(
                            w,
                            body,
                            &offline_circuit_state,
                            offline_circuit_revision,
                        )
                    });
                    return;
                }
                Page::LiveCircuit => {
                    w.get(live_circuit_revision);
                    w.untrack(|w| {
                        live_circuit::PANEL.show(
                            w,
                            body,
                            &live_circuit_state,
                            live_circuit_revision,
                        )
                    });
                    return;
                }
                Page::Fabrication => {
                    w.get(fabrication_revision);
                    w.untrack(|w| {
                        fabrication::show(w, body, &fabrication_state, fabrication_revision)
                    });
                    return;
                }
                Page::MovementModule => {
                    w.get(movement_module_revision);
                    w.untrack(|w| {
                        movement_module::show(
                            w,
                            body,
                            &movement_module_state,
                            movement_module_revision,
                        )
                    });
                    return;
                }
                Page::PoweredLamp => {
                    w.get(powered_lamp_revision);
                    w.untrack(|w| {
                        powered_lamp::show(w, body, &powered_lamp_state, powered_lamp_revision)
                    });
                    return;
                }
                Page::LampEquivalent => {
                    w.get(lamp_equivalent_revision);
                    w.untrack(|w| {
                        lamp_equivalent::show(
                            w,
                            body,
                            &lamp_equivalent_state,
                            lamp_equivalent_revision,
                        )
                    });
                    return;
                }
                Page::Adaptation => {
                    w.get(adaptation_revision);
                    w.untrack(|w| {
                        adaptation::show(w, body, &adaptation_state, adaptation_revision)
                    });
                    return;
                }
                Page::Elasticity => {
                    w.get(elasticity_revision);
                    w.untrack(|w| {
                        elasticity::show(w, body, &elasticity_state, elasticity_revision)
                    });
                    return;
                }
                Page::Prototype => {
                    w.get(prototype_changed);
                    w.untrack(|w| {
                        match bench.get_or_init(|| {
                            prototype::Bench::new().map(|b| Rc::new(RefCell::new(b)))
                        }) {
                            Ok(b) => prototype::show(w, body, b, prototype_changed),
                            Err(error) => {
                                look::paragraph(w, body, look::BODY, look::INK, error);
                            }
                        }
                    });
                    return;
                }
                Page::Results | Page::Molecule => w.get(lines).to_vec(),
                Page::Workers => w.get(workers_lines).to_vec(),
                Page::Resources => {
                    let (table, sort, from) = (w.get(table), w.get(sort), w.get(from));
                    resources::lines(&table, sort, from)
                        .iter()
                        .map(|l| Arc::from(l.as_str()))
                        .collect()
                }
            };
            w.untrack(|w| {
                if current == Page::Molecule {
                    super::molecule::show(w, body);
                }
                if current == Page::Workers {
                    let row = look::row(w, body, 6.0);
                    for which in workers::SHOWCASES.into_iter().chain([Showcase::Glb]) {
                        let l = l.clone();
                        look::button(w, row, which.label(), move |w| start_worker(w, &l, which));
                    }
                }
                for line in &shown {
                    look::paragraph(w, body, look::SMALL, look::INK, line);
                }
            });
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_the_laboratory_from_its_header_releases_the_open_panel() {
        use lince_content::{
            harness::{StageDouble, headless_content},
            vocab::Lod,
        };

        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1000., 900.]);
        let state = lab(stage.w());
        assert!(declare(stage.w(), 1, KIND, TITLE, &[], Pid::generate(), 0));
        stage.place(1, [16., 16.], SIZE, Lod::Live);
        stage.attach();
        assert_eq!(state.items.borrow().as_slice(), &[1]);
        stage.click(Role::Button, REMOVE).unwrap();
        assert!(!stage.w().items.contains_key(&1));
        assert!(state.items.borrow().is_empty(), "the panel must open again");
    }

    #[test]
    fn the_runs_lines_are_read_as_progress() {
        assert_eq!(
            Progress::read("lince-interface: case 2 of 6: edit_panel_usable_bounds"),
            Some(Progress::Case {
                index: 2,
                total: 6,
                name: "edit_panel_usable_bounds".into()
            })
        );
        assert_eq!(
            Progress::read(
                "lince-interface: showoff failed: /tmp/x/showoff.case:12: no button “Run”"
            ),
            Some(Progress::Failed {
                name: "showoff".into(),
                reason: "/tmp/x/showoff.case:12: no button “Run”".into()
            })
        );
        assert_eq!(Progress::read("something else"), None);
        assert_eq!(Progress::read("lince-interface: case two of 6: x"), None);
        let mut seen = Seen::default();
        assert!(seen.lines().is_empty());
        seen.take(Progress::Case {
            index: 2,
            total: 6,
            name: "edit_panel_usable_bounds".into(),
        });
        seen.take(Progress::Failed {
            name: "showoff".into(),
            reason: "x.case:12: no button".into(),
        });
        let lines: Vec<String> = seen.lines().iter().map(|l| l.to_string()).collect();
        assert_eq!(
            lines,
            [
                "Case 2 of 6 · 1 failed",
                "edit panel usable bounds",
                "Failed: showoff: x.case:12: no button"
            ]
        );
    }

    #[test]
    fn a_report_reads_as_a_status_and_its_failures() {
        let report = json!({
            "passed": 1, "failed": 1, "total": 4, "stopped": true, "kept": "/tmp/lince-drive-1-2",
            "cases": [
                { "case": "a", "passed": true, "steps": [{ "step": "stress", "detail": { "kind": "sands.square", "budget_ms": 20.0, "empty_frame_ms": 0.5, "items_within_budget": 512, "items_placed": 1024, "measurements": [{ "items": 1024, "frame_ms": 21.25, "worst_ms": 30.0 }] } }] },
                { "case": "b", "passed": false, "failure": { "file": "cases/b.case", "line": 7, "reason": "no button “Run”" }, "rules": [{ "id": "edit-panel-geometry", "source": "institute/trails/Lince.lingua", "line": 40 }] },
            ],
        });
        let (status, lines) = report_lines("Edit checks", &report);
        assert_eq!(status, "Edit checks: 2 / 4 · 1 failed · stopped");
        assert_eq!(
            lines,
            [
                "Failed: b: cases/b.case:7: no button “Run”",
                "[edit-panel-geometry] institute/trails/Lince.lingua:40",
                "sands.square · 1024 placed · 512 within 20 ms · an empty frame 0.50 ms",
                "1024 Sands · mean 21.25 ms · worst 30.00 ms",
                "Kept for reading: /tmp/lince-drive-1-2",
            ]
        );
        assert_eq!(
            report_lines("Run", &json!({})),
            ("Run: 0 / 0 · 0 failed".to_string(), Vec::new())
        );
    }

    #[test]
    fn a_greetings_report_reads_as_a_status_and_lines() {
        let report = json!({ "outcome": "passed", "stage": "persistence", "detail": "Completed assistant reply and user message read back from storage", "provider": "local", "model": "small", "reasoning": "low", "tools_enabled": false, "elapsed_ms": 1200, "reply": "Hello!", "persisted": true });
        let (status, lines) = greeting_lines(&report);
        assert_eq!(
            status,
            "Fiote conversation: passed · Completed assistant reply and user message read back from storage"
        );
        assert_eq!(&*lines[0], "Connection: local · small · reasoning low");
        assert_eq!(&*lines[1], "Stage: persistence · 1200 ms");
        assert_eq!(
            &*lines[2],
            "Model tools: disabled · reply kept in the conversation: yes"
        );
        assert_eq!(&*lines[3], "Reply: Hello!");
        assert_eq!(
            greeting_lines(&json!({ "outcome": "failed" })).1.len(),
            3,
            "no reply, no reply line"
        );
    }

    #[test]
    fn the_stress_case_reads_with_the_panels_values() {
        let case = super::super::case::parse("stress.case", &stress_case(40, 32_768))
            .expect("the case reads");
        assert_eq!(
            case.steps.last().map(|l| &l.step),
            Some(&super::super::case::Step::Stress(
                "Square".into(),
                40.0,
                32_768
            ))
        );
        assert_eq!(
            Selection::All.suite(),
            Some("all,lifecycle,components,resources")
        );
        assert!(
            SELECTIONS
                .iter()
                .all(|s| s.suite().is_some() != (*s == Selection::Stress))
        );
    }
}
