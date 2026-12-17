//! The Cell garden: the Laboratory's showcase of a cellular automaton as an ordinary activity
//! (stage 046a, AUT.T02, [`lince_automata`]). A field of cells following a rule on the one
//! stencil kernel, advanced by the one master of the time and event kernel; placed from the
//! Laboratory's shelf ("Cell garden") or the store.
//!
//! - **Its data**: the master with the garden's activity in it, kept for the item; the seed (the
//!   cells at generation 0, what Reset goes back to); an undo list of states. The placement saves
//!   the rule, the region, the speed, the seed and the state with its generation; a reopened
//!   garden builds the seed and restores the state over it.
//! - **Its rows**: the heading and "Remove"; "Garden", the field drawn as a picture (one texture,
//!   256 px for the region, at 512 px) — a press or a drag through it paints cells with the
//!   brush; "Run", "Pause", "Step", "Reset" (the master's shared controls) and "Undo"; "Rule"
//!   (Life-like or Two species), "Paint" (the state the brush paints), "Region" (64, 128 or 256
//!   cells a side) and "Speed" (generations a second); "Scatter seed", "Clear" and "Check a
//!   mismatched rule"; the status lines: the mode, the generation and the live cells; the last
//!   generation's time; the rule; the checks.
//! - **Its handlers**: generations run as jobs off the Content thread, one at a time. While it
//!   runs, a timer of the Content loop asks for the next generation at the speed set; paused, or
//!   at rest (the last generation changed nothing), no timer is set and nothing wakes. A cell
//!   painted at generation 0 changes the seed; painted later, it changes the state only. Picking
//!   a rule, a region or a scatter starts fresh. Clear checkpoints the old seed as well as the generation.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use lince_automata::garden::{PAINT, X, Y, hash};
use lince_automata::rule::{PRESETS, mismatched};
use lince_automata::{CellRule, Garden as Field, GardenState, Pattern, compile};
use lince_content::image::{ImageFit, ImageKey};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeKind, Role, Semantics, ValueHandler, ValueSpec};
use lince_content::style::{Dir, LayoutStyle, Sizing, Visual, rgba};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, TimerId, World};
use lince_controls::look;
use lince_kernel::{DomainId, Master, SECOND};
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_wire::ValuePhase;
use lince_workspace::model::StoreGroup;

use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "laboratory.garden";
/// The workspace setting of its seeding (it has no default elements).
pub const SEEDED: &str = "laboratory.garden.seeded";
pub const TITLE: &str = "Cell garden";
/// The painting area's name.
pub const PAD: &str = "Garden";
pub const STATUS: &str = "Cell garden status";
pub const TIMING: &str = "Cell garden timing";
pub const RULE_LINE: &str = "Cell garden rule";
pub const CHECK: &str = "Cell garden check";
/// The button that tries the mismatched rule.
pub const MISMATCHED: &str = "Check a mismatched rule";
const REMOVE: &str = "Remove this Castle from the workspace";

/// The settings the placement saves.
const RULE_KEY: &str = "garden.rule";
const REGION_KEY: &str = "garden.region";
const SPEED_KEY: &str = "garden.speed";
const SEED_KEY: &str = "garden.seed";
const STATE_KEY: &str = "garden.state";
const GENERATION_KEY: &str = "garden.generation";

/// Cells a side of the regions offered.
const REGIONS: [u32; 3] = [64, 128, 256];
/// The region a new garden has: B52's 256 × 256.
const REGION: usize = 2;
/// Generations a second.
const SPEEDS: [u64; 4] = [5, 10, 30, 60];
const SPEED: usize = 1;
/// The picture's side, px, whatever the region.
const PICTURE: u32 = 256;
/// The painting area's side, logical px.
const PAD_PX: f32 = 512.0;
/// States a person can undo back through.
const UNDO: usize = 64;
const SOIL: u32 = rgba(34, 40, 30, 255);

/// The store's entry.
pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "A field of cells following a rule: paint cells, pick Life-like or Two species, run, pause, step and reset to the seed.",
    size: [600.0, 920.0],
    group: StoreGroup::Castles,
};

/// The Cell garden on the component seam.
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind,
    is_default,
    declare,
    forget,
    starting: starting_settings,
    seeded: SEEDED,
    seed_ops,
};

pub fn is_kind(kind: &str) -> bool {
    kind == KIND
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

/// The Laboratory shelf's "Cell garden": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices
            .push(Arc::from("The Cell garden could not be placed here."));
    }
}

/// The master with the garden's activity in it.
struct Sim {
    master: Master,
    id: DomainId,
    rule: Arc<CellRule>,
}

impl Sim {
    /// A master holding a garden of `rule` seeded with `seed` (what Reset goes back to), paused,
    /// with `state` restored over it when it is past generation 0.
    fn new(rule: Arc<CellRule>, seed: &Pattern, state: Option<GardenState>) -> Sim {
        let mut master = Master::new();
        let id = master.add(Box::new(Field::new(TITLE, rule.clone(), seed)));
        master.pause(id);
        if let Some(s) = state.filter(|s| s.generation > 0 && s.pattern.width() == seed.width()) {
            // A state of another shape is refused; the seed stays.
            let _ = master.restore(&[s.snapshot(&rule)]);
        }
        Sim { master, id, rule }
    }

    /// The garden's state now.
    fn state(&self) -> Option<GardenState> {
        let snapshot = self.master.domain(self.id)?.get_state();
        snapshot.state.downcast::<GardenState>().ok().map(|s| *s)
    }

    /// Whether the last generation changed no cell (nothing is due, running or not).
    fn at_rest(&self) -> bool {
        self.master
            .domain(self.id)
            .is_none_or(|d| d.next_due().is_none())
    }

    fn paint(&mut self, x: i64, y: i64, state: u8) {
        let id = self.id;
        let _ = self.master.set_input(id, X, lince_kernel::Value::Int(x));
        let _ = self.master.set_input(id, Y, lince_kernel::Value::Int(y));
        let _ = self
            .master
            .set_input(id, PAINT, lince_kernel::Value::Int(i64::from(state)));
    }
}

/// What a generation job does with the master.
enum Work {
    /// Runs the next due generation (Run's loop).
    Tick,
    /// The master's Step.
    Step,
    /// The master's Reset: the seed.
    Reset,
    /// Undo past generation 0.
    Restore(GardenState),
}

/// A job: a new master from a seed, or work on the one there is.
enum Job {
    Build {
        rule: Arc<CellRule>,
        seed: Pattern,
        state: Option<GardenState>,
    },
    On(Box<Sim>, Work),
}

/// What a job hands back.
struct Done {
    sim: Box<Sim>,
    state: GardenState,
    pixels: Arc<[u8]>,
    /// The first picture, encoded, when the garden has none yet.
    png: Option<Arc<[u8]>>,
    /// The seed's text and hash, after a build.
    seed: Option<(String, u64)>,
    state_text: String,
    hash: u64,
    at_rest: bool,
    /// Generations run, and the time they took.
    work: u32,
    took: f64,
    what: &'static str,
}

/// One garden's state, kept for its item.
struct Plot {
    item: ItemId,
    inert: bool,
    gone: Cell<bool>,
    sim: RefCell<Option<Box<Sim>>>,
    busy: Cell<bool>,
    /// The next timer, and the scheduled time of the most recent generation.
    timer: Cell<Option<TimerId>>,
    deadline: Cell<Option<u64>>,
    /// What a person asked for while a job ran: done when it ends (the last ask wins).
    queued: RefCell<Option<Ask>>,
    pending: RefCell<Vec<[i64; 3]>>,
    undo: RefCell<Vec<Checkpoint>>,
    /// The cell a stroke painted last.
    last: Cell<Option<[i64; 2]>>,
    seed_no: Cell<u64>,
    seed_text: RefCell<String>,
    seed_hash: Cell<u64>,
    key: Cell<Option<ImageKey>>,
    latest: RefCell<Option<Arc<[u8]>>>,
    saved: RefCell<Vec<(Text, Value)>>,
    picture: Signal<Option<ImageKey>>,
    running: Signal<bool>,
    preset: Signal<usize>,
    region: Signal<usize>,
    speed: Signal<usize>,
    brush: Signal<u8>,
    status: Signal<Arc<str>>,
    timing: Signal<Arc<str>>,
    rule_line: Signal<Arc<str>>,
    check: Signal<Arc<str>>,
}

/// What a person asked for while a job ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Step,
    Reset,
}

/// The gardens declared.
#[derive(Default)]
struct Plots(RefCell<Vec<Rc<Plot>>>);

fn setting<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a Value> {
    settings.iter().find(|(k, _)| &**k == key).map(|(_, v)| v)
}

fn int_setting(settings: &[(Text, Value)], key: &str, below: usize, default: usize) -> usize {
    match setting(settings, key) {
        Some(Value::Int(i)) if (0..below as i64).contains(i) => *i as usize,
        _ => default,
    }
}

fn text_setting(settings: &[(Text, Value)], key: &str) -> Option<Pattern> {
    match setting(settings, key) {
        Some(Value::Text(t)) => Pattern::decode(t),
        _ => None,
    }
}

/// A new garden's seed: a glider near the top-left corner and a pulsar (period 3) in the
/// middle — 53 cells.
fn first_seed(side: u32) -> Pattern {
    let mut p = Pattern::new(side, side);
    p.place([4, 4], &[[1, 0], [2, 1], [0, 2], [1, 2], [2, 2]], 1);
    let mut pulsar = Vec::new();
    for a in [0, 5, 7, 12] {
        for b in [2, 3, 4, 8, 9, 10] {
            pulsar.push([b, a]);
            pulsar.push([a, b]);
        }
    }
    let c = i64::from(side / 2) - 6;
    p.place([c, c], &pulsar, 1);
    p
}

/// The rule of preset `preset`, checked by the event kernel.
fn preset_rule(preset: usize) -> Result<Arc<CellRule>, String> {
    let def = PRESETS[preset.min(PRESETS.len() - 1)]();
    compile(&def).map(Arc::new).map_err(|e| e.to_string())
}

/// The colours of the states, opaque.
fn palette(states: usize) -> [[u8; 4]; 4] {
    let soil = [34, 40, 30, 255];
    if states <= 2 {
        let live = [118, 196, 96, 255];
        [soil, live, live, live]
    } else {
        [
            soil,
            [214, 84, 72, 255],
            [76, 128, 226, 255],
            [228, 196, 80, 255],
        ]
    }
}

/// The picture of a state: `PICTURE` px a side, a cell a block of pixels.
fn pixels(state: &GardenState, states: usize) -> Arc<[u8]> {
    let p = &state.pattern;
    let side = PICTURE as usize;
    let (w, h) = (p.width() as usize, p.height() as usize);
    let colours = palette(states);
    let cells = p.cells();
    let mut out = vec![0u8; side * side * 4];
    for (i, pixel) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i % side) * w / side, (i / side) * h / side);
        let c = cells.get(y * w + x).copied().unwrap_or(0);
        *pixel = colours[usize::from(c).min(3)];
    }
    out.into()
}

/// A picture encoded as PNG, for the first time it is shown.
fn png(pixels: &[u8]) -> Option<Arc<[u8]>> {
    let img = image::RgbaImage::from_raw(PICTURE, PICTURE, pixels.to_vec())?;
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
    Some(out.into_inner().into())
}

/// The status line: the mode, the generation and the live cells.
fn said(state: &GardenState, running: bool, at_rest: bool) -> String {
    let mode = match (running, at_rest) {
        (false, _) => "Paused",
        (true, true) => "At rest",
        (true, false) => "Running",
    };
    format!(
        "{mode} · generation {} · {} live",
        state.generation,
        state.pattern.live()
    )
}

/// The rule line.
fn rule_said(rule: &CellRule) -> String {
    format!(
        "{} · {} · {} states · checked by the event kernel",
        rule.name(),
        rule.def().neighbourhood.name(),
        rule.states()
    )
}

/// Declares item `item` as a Cell garden; false for another kind.
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let root = w.rt.root();
    let inert = w.is_inert(item);
    let preset = int_setting(settings, RULE_KEY, PRESETS.len(), 0);
    let region = int_setting(settings, REGION_KEY, REGIONS.len(), REGION);
    let speed = int_setting(settings, SPEED_KEY, SPEEDS.len(), SPEED);
    let plot = w.within(root, |w| {
        Rc::new(Plot {
            item,
            inert,
            gone: Cell::new(false),
            sim: RefCell::new(None),
            busy: Cell::new(false),
            timer: Cell::new(None),
            deadline: Cell::new(None),
            queued: RefCell::new(None),
            pending: RefCell::new(Vec::new()),
            undo: RefCell::new(Vec::new()),
            last: Cell::new(None),
            seed_no: Cell::new(0),
            seed_text: RefCell::new(String::new()),
            seed_hash: Cell::new(0),
            key: Cell::new(None),
            latest: RefCell::new(None),
            saved: RefCell::new(Vec::new()),
            picture: w.signal(None::<ImageKey>),
            running: w.signal(false),
            preset: w.signal(preset),
            region: w.signal(region),
            speed: w.signal(speed),
            brush: w.signal(1u8),
            status: w.signal(Arc::<str>::from("Seeding the garden…")),
            timing: w.signal(Arc::<str>::from("No generation yet.")),
            rule_line: w.signal(Arc::<str>::from("")),
            check: w.signal(Arc::<str>::from("Nothing checked yet.")),
        })
    });
    if w.ext::<Plots>().is_none() {
        w.set_ext(Rc::new(Plots::default()));
    }
    if let Some(p) = w.ext::<Plots>() {
        p.0.borrow_mut().push(plot.clone());
    }
    let p = plot.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |_w: &mut World, _item: ItemId| p.saved.borrow().clone()),
    );
    w.add_item(item, title, builder(plot.clone()));
    if inert {
        w.set(
            plot.status,
            Arc::from("A field of cells following a rule, stepped on the field's stencil."),
        );
        return true;
    }
    let side = REGIONS[region];
    let seed = text_setting(settings, SEED_KEY)
        .filter(|s| s.width() == side)
        .unwrap_or_else(|| first_seed(side));
    let generation = match setting(settings, GENERATION_KEY) {
        Some(Value::Int(g)) if *g > 0 => *g as u64,
        _ => 0,
    };
    let state = text_setting(settings, STATE_KEY)
        .filter(|s| s.width() == side && generation > 0)
        .map(|pattern| GardenState {
            generation,
            pattern,
        });
    build(w, &plot, seed, state);
    true
}

/// Items removed: their gardens go, and their loops stop.
pub fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(p) = w.ext::<Plots>() {
        p.0.borrow_mut().retain(|plot| {
            let gone = items.contains(&plot.item);
            if gone {
                plot.gone.set(true);
                cancel_tick(w, plot);
            }
            !gone
        });
    }
}

/// A new master from `seed` (and `state` over it), as a job.
fn build(w: &mut World, plot: &Rc<Plot>, seed: Pattern, state: Option<GardenState>) {
    let preset = w.peek(plot.preset).unwrap_or(0);
    let rule = match preset_rule(preset) {
        Ok(rule) => rule,
        Err(why) => {
            w.set(plot.check, Arc::from(format!("Refused: {why}")));
            return;
        }
    };
    w.set(plot.rule_line, Arc::from(rule_said(&rule)));
    let seed = seed.clamped(rule.states());
    start(w, plot, Job::Build { rule, seed, state });
}

/// Runs `job` off the Content thread; the garden is busy until it ends.
fn start(w: &mut World, plot: &Rc<Plot>, job: Job) {
    plot.busy.set(true);
    let first = plot.key.get().is_none();
    let p = plot.clone();
    w.job(
        move || {
            let began = Instant::now();
            let (sim, seed, work, what) = match job {
                Job::Build { rule, seed, state } => {
                    let text = seed.encode();
                    let h = hash(&rule, 0, &seed);
                    let sim = Box::new(Sim::new(rule, &seed, state));
                    (sim, Some((text, h)), 0, "Seeded")
                }
                Job::On(mut sim, work) => {
                    let id = sim.id;
                    let (work, what) = match work {
                        Work::Tick => {
                            let done = match sim.master.next_due() {
                                Some(t) => sim.master.advance_to(t).work,
                                None => 0,
                            };
                            (done, "Ran")
                        }
                        Work::Step => (sim.master.step(id).work, "Stepped"),
                        Work::Reset => {
                            let _ = sim.master.reset(id);
                            (0, "Reset")
                        }
                        Work::Restore(s) => {
                            let snapshot = s.snapshot(&sim.rule);
                            let _ = sim.master.restore(&[snapshot]);
                            (0, "Undone")
                        }
                    };
                    (sim, None, work, what)
                }
            };
            let took = began.elapsed().as_secs_f64() * 1e3;
            let state = sim.state().unwrap_or_else(|| GardenState {
                generation: 0,
                pattern: Pattern::new(8, 8),
            });
            let pixels = pixels(&state, sim.rule.states());
            let png = if first { png(&pixels) } else { None };
            Done {
                hash: hash(&sim.rule, state.generation, &state.pattern),
                at_rest: sim.at_rest(),
                state_text: state.pattern.encode(),
                sim,
                state,
                pixels,
                png,
                seed,
                work,
                took,
                what,
            }
        },
        move |w: &mut World, done: Done| settle(w, &p, done),
    );
}

/// A job's result taken in, on the Content thread.
fn settle(w: &mut World, plot: &Rc<Plot>, done: Done) {
    plot.busy.set(false);
    if plot.gone.get() {
        return;
    }
    let running = w.peek(plot.running).unwrap_or(false);
    let mut sim = done.sim;
    let id = sim.id;
    if running {
        sim.master.run(id);
    } else {
        sim.master.pause(id);
    }
    if let Some((text, h)) = done.seed {
        *plot.seed_text.borrow_mut() = text;
        plot.seed_hash.set(h);
    }
    // Cells painted while the job ran.
    let pending = std::mem::take(&mut *plot.pending.borrow_mut());
    let mut state = done.state;
    let mut pixels = done.pixels;
    let mut at_rest = done.at_rest;
    let mut state_text = done.state_text;
    if !pending.is_empty() {
        for [x, y, s] in pending {
            sim.paint(x, y, s as u8);
        }
        if let Some(now) = sim.state() {
            pixels = self::pixels(&now, sim.rule.states());
            state_text = now.pattern.encode();
            state = now;
        }
        at_rest = sim.at_rest();
    }
    let due = sim.master.next_due().is_some();
    let rule = sim.rule.clone();
    *plot.sim.borrow_mut() = Some(sim);

    match (done.png, plot.key.get()) {
        (Some(png), None) => {
            let key = w.image_from_bytes(png);
            plot.key.set(Some(key));
            w.set(plot.picture, Some(key));
        }
        (_, Some(key)) => w.set_image_pixels(key, [PICTURE, PICTURE], pixels.clone()),
        (None, None) => {}
    }
    *plot.latest.borrow_mut() = Some(pixels);
    w.set(plot.status, Arc::from(said(&state, running, at_rest)));
    if done.work > 0 {
        w.set(
            plot.timing,
            Arc::from(format!(
                "Last generation of {} × {} cells: {:.2} ms",
                state.pattern.width(),
                state.pattern.height(),
                done.took / f64::from(done.work)
            )),
        );
    }
    match done.what {
        "Reset" => {
            let back =
                hash(&rule, 0, &state.pattern) == plot.seed_hash.get() && state.generation == 0;
            w.set(
                plot.check,
                Arc::from(if back {
                    "Back at the seed: the state hash matches"
                } else {
                    "Not back at the seed: the state hash differs"
                }),
            );
        }
        "Ran" => {}
        what => w.set(
            plot.check,
            Arc::from(format!("{what} · state hash {:016x}", done.hash)),
        ),
    }
    if !running {
        save(w, plot, &state, state_text);
    }

    if running && due {
        schedule(w, plot);
    } else {
        cancel_tick(w, plot);
    }
    let queued = plot.queued.borrow_mut().take();
    match queued {
        Some(Ask::Step) => step(w, plot),
        Some(Ask::Reset) => reset(w, plot),
        None => {}
    }
}

/// The settings the placement saves, as of now.
fn save(w: &mut World, plot: &Plot, state: &GardenState, state_text: String) {
    let preset = w.peek(plot.preset).unwrap_or(0);
    let region = w.peek(plot.region).unwrap_or(REGION);
    let speed = w.peek(plot.speed).unwrap_or(SPEED);
    let seed = plot.seed_text.borrow().clone();
    *plot.saved.borrow_mut() = vec![
        (Text::from(RULE_KEY), Value::Int(preset as i64)),
        (Text::from(REGION_KEY), Value::Int(region as i64)),
        (Text::from(SPEED_KEY), Value::Int(speed as i64)),
        (Text::from(SEED_KEY), Value::Text(Text::from(seed.as_str()))),
        (
            Text::from(STATE_KEY),
            Value::Text(Text::from(state_text.as_str())),
        ),
        (
            Text::from(GENERATION_KEY),
            Value::Int(state.generation as i64),
        ),
    ];
}

/// Keep the selected cadence across worker and image preparation time. If a
/// job spans several intervals, skip elapsed deadlines without a burst of jobs.
fn next_deadline(previous: Option<u64>, now: u64, speed: u64) -> u64 {
    let period = SECOND.div_ceil(speed);
    let last = previous.unwrap_or(now);
    let periods = now.saturating_sub(last) / period + 1;
    last.saturating_add(period.saturating_mul(periods))
}

fn cancel_tick(w: &mut World, plot: &Plot) {
    if let Some(timer) = plot.timer.take() {
        w.cancel_timer(timer);
    }
    plot.deadline.set(None);
}

fn schedule(w: &mut World, plot: &Rc<Plot>) {
    if plot.busy.get() || plot.gone.get() || plot.timer.get().is_some() {
        return;
    }
    let speed = SPEEDS[w.peek(plot.speed).unwrap_or(SPEED).min(SPEEDS.len() - 1)];
    let now = lince_wire::now_ns();
    let due = next_deadline(plot.deadline.get(), now, speed);
    plot.deadline.set(Some(due));
    let p = plot.clone();
    let timer = w.after(due.saturating_sub(now), move |w| {
        if p.deadline.get() == Some(due) && p.timer.take().is_some() {
            tick(w, &p);
        }
    });
    plot.timer.set(Some(timer));
}

/// Run's loop: one generation as a job, unless paused, gone or at rest.
fn tick(w: &mut World, plot: &Rc<Plot>) {
    let running = w.peek(plot.running).unwrap_or(false);
    if plot.gone.get() || !running || plot.busy.get() {
        return;
    }
    let Some(sim) = plot.sim.borrow_mut().take() else {
        return;
    };
    start(w, plot, Job::On(sim, Work::Tick));
}

/// The garden's state now, when no job holds it.
fn state_now(plot: &Plot) -> Option<GardenState> {
    plot.sim.borrow().as_ref().and_then(|s| s.state())
}

struct Checkpoint {
    state: GardenState,
    // Only Clear can cross a seed boundary at a nonzero generation.
    seed: Option<Pattern>,
}

/// Remembers the state now for Undo.
fn remember(plot: &Plot) {
    if let Some(state) = state_now(plot) {
        checkpoint(plot, state, None);
    }
}

fn checkpoint(plot: &Plot, state: GardenState, seed: Option<Pattern>) {
    let mut undo = plot.undo.borrow_mut();
    if undo.len() >= UNDO {
        undo.remove(0);
    }
    undo.push(Checkpoint { state, seed });
}

/// Work on the master as a job; asked again when the running job ends if one runs.
fn work(w: &mut World, plot: &Rc<Plot>, work: Work, ask: Ask) {
    if plot.inert {
        return;
    }
    if plot.busy.get() {
        *plot.queued.borrow_mut() = Some(ask);
        return;
    }
    let Some(sim) = plot.sim.borrow_mut().take() else {
        return;
    };
    start(w, plot, Job::On(sim, work));
}

fn run(w: &mut World, plot: &Rc<Plot>) {
    if plot.inert {
        return;
    }
    w.set(plot.running, true);
    let mut due = false;
    if let Some(sim) = plot.sim.borrow_mut().as_mut() {
        let id = sim.id;
        sim.master.run(id);
        due = sim.master.next_due().is_some();
    }
    if let Some(s) = state_now(plot) {
        w.set(plot.status, Arc::from(said(&s, true, !due)));
    }
    if due {
        schedule(w, plot);
    }
}

fn pause(w: &mut World, plot: &Rc<Plot>) {
    cancel_tick(w, plot);
    w.set(plot.running, false);
    if let Some(sim) = plot.sim.borrow_mut().as_mut() {
        let id = sim.id;
        sim.master.pause(id);
    }
    if let Some(s) = state_now(plot) {
        w.set(plot.status, Arc::from(said(&s, false, false)));
        let text = s.pattern.encode();
        save(w, plot, &s, text);
    }
}

fn step(w: &mut World, plot: &Rc<Plot>) {
    if !plot.busy.get() {
        remember(plot);
    }
    work(w, plot, Work::Step, Ask::Step);
}

fn reset(w: &mut World, plot: &Rc<Plot>) {
    if !plot.busy.get() {
        remember(plot);
    }
    work(w, plot, Work::Reset, Ask::Reset);
}

/// Undo: the state before the last paint, step, reset or clear. At generation 0 that is a seed, which
/// Reset then goes back to.
fn undo(w: &mut World, plot: &Rc<Plot>) {
    if plot.inert || plot.busy.get() {
        return;
    }
    let Some(Checkpoint { state: s, seed }) = plot.undo.borrow_mut().pop() else {
        w.set(plot.check, Arc::from("Nothing to undo."));
        return;
    };
    if let Some(seed) = seed {
        build(w, plot, seed, Some(s));
    } else if s.generation == 0 {
        build(w, plot, s.pattern, None);
    } else {
        work(w, plot, Work::Restore(s), Ask::Step);
    }
}

/// A new seed from `pattern`: Undo starts again.
fn reseed(w: &mut World, plot: &Rc<Plot>, pattern: Pattern) {
    if plot.inert || plot.busy.get() {
        return;
    }
    plot.undo.borrow_mut().clear();
    build(w, plot, pattern, None);
}

/// The cells now, or an empty region of the side chosen.
fn cells_now(w: &mut World, plot: &Plot) -> Pattern {
    let side = REGIONS[w.peek(plot.region).unwrap_or(REGION).min(REGIONS.len() - 1)];
    state_now(plot).map_or_else(|| Pattern::new(side, side), |s| s.pattern)
}

/// The picture and the status line from the state now (after a paint).
fn show_now(w: &mut World, plot: &Plot) {
    let (state, states, at_rest) = {
        let sim = plot.sim.borrow();
        let Some(sim) = sim.as_ref() else {
            return;
        };
        let Some(state) = sim.state() else {
            return;
        };
        (state, sim.rule.states(), sim.at_rest())
    };
    let pixels = pixels(&state, states);
    if let Some(key) = plot.key.get() {
        w.set_image_pixels(key, [PICTURE, PICTURE], pixels.clone());
    }
    *plot.latest.borrow_mut() = Some(pixels);
    let running = w.peek(plot.running).unwrap_or(false);
    w.set(plot.status, Arc::from(said(&state, running, at_rest)));
}

/// The cell under fraction `f` of the painting area (x right, y down).
fn cell_of(f: [f32; 2], side: u32) -> [i64; 2] {
    let n = side as f32;
    let at = |v: f32| ((v.clamp(0.0, 1.0) * n) as i64).min(i64::from(side) - 1);
    [at(f[0]), at(f[1])]
}

/// The cells of a line from `a` to `b`, both ends included.
fn line(a: [i64; 2], b: [i64; 2]) -> Vec<[i64; 2]> {
    let (dx, dy) = ((b[0] - a[0]).abs(), -(b[1] - a[1]).abs());
    let (sx, sy) = (
        if a[0] < b[0] { 1 } else { -1 },
        if a[1] < b[1] { 1 } else { -1 },
    );
    let (mut x, mut y, mut err) = (a[0], a[1], dx + dy);
    let mut out = Vec::new();
    loop {
        out.push([x, y]);
        if x == b[0] && y == b[1] {
            return out;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// A press or a drag through the painting area: the cells along it painted with the brush.
fn paint(w: &mut World, plot: &Rc<Plot>, f: [f32; 2], phase: ValuePhase) {
    if plot.inert {
        return;
    }
    let side = REGIONS[w.peek(plot.region).unwrap_or(REGION).min(REGIONS.len() - 1)];
    let at = cell_of(f, side);
    let brush = w.peek(plot.brush).unwrap_or(1);
    if phase == ValuePhase::Begin {
        if !plot.busy.get() {
            remember(plot);
        }
        plot.last.set(None);
    }
    let cells = match plot.last.get() {
        Some(from) => line(from, at),
        None => vec![at],
    };
    plot.last.set(Some(at));
    let painted = match plot.sim.borrow_mut().as_mut() {
        Some(sim) => {
            for [x, y] in &cells {
                sim.paint(*x, *y, brush);
            }
            true
        }
        None => {
            plot.pending
                .borrow_mut()
                .extend(cells.iter().map(|&[x, y]| [x, y, i64::from(brush)]));
            false
        }
    };
    if painted {
        show_now(w, plot);
        // A field at rest that a cell woke goes on running.
        let due = plot
            .sim
            .borrow()
            .as_ref()
            .is_some_and(|s| s.master.next_due().is_some());
        if due && w.peek(plot.running).unwrap_or(false) {
            schedule(w, plot);
        }
    }
    if phase == ValuePhase::End {
        plot.last.set(None);
        // Painted at generation 0: the cells are the new seed, what Reset goes back to.
        if let Some(s) = state_now(plot) {
            if s.generation == 0 && !plot.busy.get() {
                build(w, plot, s.pattern, None);
            } else {
                let text = s.pattern.encode();
                if !w.peek(plot.running).unwrap_or(false) {
                    save(w, plot, &s, text);
                }
            }
        }
    }
}

/// The builder of a Cell garden.
fn builder(plot: Rc<Plot>) -> Builder {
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
            TITLE,
        );
        w.rows.handlers.entry(title).or_default().drag = true;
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
        look::paragraph(
            w,
            frame,
            look::SMALL,
            look::MUTED,
            "Press or drag through the field to paint cells. Run steps a generation at the speed set; Step steps one; Reset goes back to the seed, the cells painted at generation 0.",
        );

        // The field, drawn as one picture, and the brush's track over it.
        let pad = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle {
                dir: Dir::Free,
                ..LayoutStyle::default()
            }
            .fixed(PAD_PX, PAD_PX),
            Visual {
                fill: SOIL,
                border: 1.0,
                border_colour: look::INK,
                ..Visual::NONE
            },
        );
        w.semantics(
            pad,
            Semantics {
                role: Role::Group,
                name: Some(PAD.into()),
                ..Default::default()
            },
        );
        let picture = plot.picture;
        let shown = plot.clone();
        look::keyed(
            w,
            pad,
            move |w| w.get(picture).into_iter().collect(),
            move |w, parent, key: &ImageKey| {
                let n = w.image(
                    parent,
                    LayoutStyle::default().fixed(PAD_PX, PAD_PX),
                    Visual::NONE,
                    *key,
                    ImageFit::Fill,
                );
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Image,
                        name: Some("The cells".into()),
                        ..Default::default()
                    },
                );
                // Once the picture is decoded and has its slot, the latest cells go to it.
                let natural = w.image_natural(n);
                let p = shown.clone();
                let key = *key;
                w.effect(move |w| {
                    if w.get(natural).is_none() {
                        return;
                    }
                    w.untrack(|w| {
                        let latest = p.latest.borrow().clone();
                        if let Some(pixels) = latest {
                            w.set_image_pixels(key, [PICTURE, PICTURE], pixels);
                        }
                    });
                });
                n
            },
        );
        let p = plot.clone();
        let on_pad: ValueHandler =
            Rc::new(move |w: &mut World, _n, f: [f32; 2], phase: ValuePhase| {
                paint(w, &p, f, phase)
            });
        w.rows.handlers.entry(pad).or_default().value = Some((
            ValueSpec {
                axes: [true, true],
                steps: [0, 0],
                thumb: None,
            },
            on_pad,
        ));
        let pad_item = w.rows.item[pad as usize];
        w.hit_dirty.insert(pad_item);

        // The master's shared controls.
        let line = look::row(w, frame, 6.0);
        let p = plot.clone();
        look::button(w, line, "Run", move |w| run(w, &p));
        let p = plot.clone();
        look::button(w, line, "Pause", move |w| pause(w, &p));
        let p = plot.clone();
        look::button(w, line, "Step", move |w| step(w, &p));
        let p = plot.clone();
        look::button(w, line, "Reset", move |w| reset(w, &p));
        let p = plot.clone();
        look::button(w, line, "Undo", move |w| undo(w, &p));

        // The rule, the brush, the region and the speed.
        let line = look::row(w, frame, 6.0);
        let (preset, p) = (plot.preset, plot.clone());
        look::bound_button(
            w,
            line,
            "Rule",
            move |w| {
                let def = PRESETS[w.get(preset).min(PRESETS.len() - 1)]();
                Arc::from(format!("Rule: {}", def.name))
            },
            move |w| {
                if p.inert || p.busy.get() {
                    return;
                }
                let cells = cells_now(w, &p);
                let next = (w.peek(p.preset).unwrap_or(0) + 1) % PRESETS.len();
                w.set(p.preset, next);
                w.set(p.brush, 1);
                reseed(w, &p, cells);
            },
        );
        let (brush, p) = (plot.brush, plot.clone());
        look::bound_button(
            w,
            line,
            "Paint",
            move |w| {
                let def = PRESETS[w.get(preset).min(PRESETS.len() - 1)]();
                let b = usize::from(w.get(brush));
                let name = if b == 0 {
                    "erase"
                } else {
                    def.states.get(b).map_or("erase", String::as_str)
                };
                Arc::from(format!("Paint: {name}"))
            },
            move |w| {
                let states = PRESETS[w.peek(p.preset).unwrap_or(0).min(PRESETS.len() - 1)]()
                    .states
                    .len();
                let next = (usize::from(w.peek(p.brush).unwrap_or(1)) + 1) % states.max(1);
                w.set(p.brush, next as u8);
            },
        );
        let (region, p) = (plot.region, plot.clone());
        look::bound_button(
            w,
            line,
            "Region",
            move |w| {
                let side = REGIONS[w.get(region).min(REGIONS.len() - 1)];
                Arc::from(format!("Region: {side} × {side}"))
            },
            move |w| {
                if p.inert || p.busy.get() {
                    return;
                }
                let cells = cells_now(w, &p);
                let next = (w.peek(p.region).unwrap_or(REGION) + 1) % REGIONS.len();
                w.set(p.region, next);
                let side = REGIONS[next];
                reseed(w, &p, cells.resized(side, side));
            },
        );
        let (speed, p) = (plot.speed, plot.clone());
        look::bound_button(
            w,
            line,
            "Speed",
            move |w| {
                let s = SPEEDS[w.get(speed).min(SPEEDS.len() - 1)];
                Arc::from(format!("Speed: {s} a second"))
            },
            move |w| {
                let next = (w.peek(p.speed).unwrap_or(SPEED) + 1) % SPEEDS.len();
                w.set(p.speed, next);
                let waiting = p.timer.get().is_some();
                cancel_tick(w, &p);
                if waiting {
                    schedule(w, &p);
                }
            },
        );

        // New seeds, and the rule the checker refuses.
        let line = look::row(w, frame, 6.0);
        let p = plot.clone();
        look::button(w, line, "Scatter seed", move |w| {
            if p.inert || p.busy.get() {
                return;
            }
            let side = REGIONS[w.peek(p.region).unwrap_or(REGION).min(REGIONS.len() - 1)];
            let states = PRESETS[w.peek(p.preset).unwrap_or(0).min(PRESETS.len() - 1)]()
                .states
                .len();
            let n = p.seed_no.get() + 1;
            p.seed_no.set(n);
            reseed(w, &p, Pattern::scatter(side, side, n, states, 30));
        });
        let p = plot.clone();
        look::button(w, line, "Clear", move |w| {
            let side = REGIONS[w.peek(p.region).unwrap_or(REGION).min(REGIONS.len() - 1)];
            if p.inert || p.busy.get() {
                return;
            }
            let Some(state) = state_now(&p) else { return };
            let seed = if state.generation == 0 {
                None
            } else {
                let Some(seed) = Pattern::decode(&p.seed_text.borrow()) else {
                    return;
                };
                Some(seed)
            };
            checkpoint(&p, state, seed);
            build(w, &p, Pattern::new(side, side), None);
        });
        let p = plot.clone();
        look::button(w, line, MISMATCHED, move |w| {
            let def = mismatched();
            let said = match compile(&def) {
                Ok(_) => format!("“{}” passed the checker", def.expression),
                Err(e) => format!("Refused by the event kernel's checker: {e}"),
            };
            w.set(p.check, Arc::from(said));
        });

        let (status, timing, rule_line, check) =
            (plot.status, plot.timing, plot.rule_line, plot.check);
        look::status(w, frame, STATUS, move |w| w.get(status));
        look::status(w, frame, TIMING, move |w| w.get(timing));
        look::status(w, frame, RULE_LINE, move |w| w.get(rule_line));
        look::status(w, frame, CHECK, move |w| w.get(check));
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_deadlines_do_not_accumulate_preparation_time_or_backlog() {
        let period = SECOND.div_ceil(60);
        let mut due = next_deadline(None, 0, 60);
        for frame in 1..=60 {
            assert_eq!(due, period * frame);
            due = next_deadline(Some(due), due + 3_000_000, 60);
        }
        assert_eq!(
            next_deadline(Some(due), due + 3 * period + 1, 60),
            due + 4 * period
        );
    }

    #[test]
    fn generation_changes_the_visible_texture_and_pause_and_removal_cancel_the_timer() {
        use lince_content::harness::{StageDouble, headless_content};
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [900., 1200.]);
        let settings = [(SPEED_KEY.into(), Value::Int(3))];
        assert!(declare(
            stage.w(),
            1,
            KIND,
            TITLE,
            &settings,
            Pid::generate(),
            0
        ));
        stage.place(1, [0., 0.], ENTRY.size, lince_wire::Lod::Live);
        stage.pump();
        let plot = stage.w().ext::<Plots>().unwrap().0.borrow()[0].clone();
        assert_eq!(SPEEDS[stage.c.w.peek(plot.speed).unwrap()], 60);
        let initial = state_now(&plot).unwrap();
        assert_eq!((initial.generation, initial.pattern.width()), (0, 256));
        let seed = pixels(&initial, 2);
        let slot = stage
            .images
            .iter()
            .find_map(|(&slot, (size, data))| {
                (*size == [256, 256] && data == &seed).then_some(slot)
            })
            .expect("visible seed");
        run(stage.w(), &plot);
        let timer = plot.timer.get().unwrap();
        run(stage.w(), &plot);
        assert_eq!(plot.timer.get(), Some(timer));
        // Advance the timer without sleeping. Pause while the job is in flight
        // so that exactly this generation reaches the image.
        assert!(stage.w().run_timers(u64::MAX));
        assert!(plot.busy.get());
        pause(stage.w(), &plot);
        stage.pump();
        let shown = state_now(&plot).unwrap();
        assert_eq!(shown.generation, 1);
        assert_eq!(stage.images[&slot].1, pixels(&shown, 2));
        assert_ne!(stage.images[&slot].1, seed);
        assert_eq!(stage.w().next_timer(), None);
        run(stage.w(), &plot);
        assert!(plot.timer.get().is_some());
        pause(stage.w(), &plot);
        assert_eq!(stage.w().next_timer(), None);
        run(stage.w(), &plot);
        assert!(plot.timer.get().is_some());
        forget(stage.w(), &[1]);
        assert!(plot.gone.get());
        assert_eq!(stage.w().next_timer(), None);
        assert!(!stage.w().run_timers(u64::MAX));
    }

    #[test]
    fn the_painting_area_maps_to_cells_and_strokes_are_continuous() {
        assert_eq!(cell_of([0.0, 0.0], 256), [0, 0]);
        assert_eq!(cell_of([1.0, 1.0], 256), [255, 255]);
        assert_eq!(cell_of([0.5, 0.25], 64), [32, 16]);
        assert_eq!(cell_of([-1.0, 2.0], 64), [0, 63]);
        assert_eq!(line([0, 0], [3, 0]), vec![[0, 0], [1, 0], [2, 0], [3, 0]]);
        assert_eq!(line([2, 2], [0, 0]), vec![[2, 2], [1, 1], [0, 0]]);
        assert_eq!(line([5, 5], [5, 5]), vec![[5, 5]]);
        assert!(is_kind(KIND) && !is_default(KIND) && !is_kind("laboratory.clay"));
    }

    #[test]
    fn a_new_garden_has_a_glider_and_a_pulsar_and_its_picture() {
        let seed = first_seed(256);
        assert_eq!(seed.live(), 53);
        let state = GardenState {
            generation: 0,
            pattern: seed,
        };
        let px = pixels(&state, 2);
        assert_eq!(px.len(), (PICTURE * PICTURE * 4) as usize);
        // Cell (5, 4) of the glider is live: pixel (5, 4) at one pixel a cell.
        let at = (4 * PICTURE as usize + 5) * 4;
        assert_eq!(&px[at..at + 4], &palette(2)[1]);
        assert_eq!(&px[0..4], &palette(2)[0]);
        assert!(png(&px).is_some_and(|b| b.starts_with(&[0x89, b'P', b'N', b'G'])));
        let rule = preset_rule(0).expect("Life-like checks");
        assert_eq!(
            rule_said(&rule),
            "Life-like · eight neighbours · 2 states · checked by the event kernel"
        );
        assert_eq!(
            said(&state, false, false),
            "Paused · generation 0 · 53 live"
        );
    }

    #[test]
    fn saved_settings_read_back() {
        let seed = first_seed(64);
        let settings = vec![
            (Text::from(RULE_KEY), Value::Int(1)),
            (Text::from(REGION_KEY), Value::Int(9)),
            (
                Text::from(SEED_KEY),
                Value::Text(Text::from(seed.encode().as_str())),
            ),
        ];
        assert_eq!(int_setting(&settings, RULE_KEY, PRESETS.len(), 0), 1);
        assert_eq!(
            int_setting(&settings, REGION_KEY, REGIONS.len(), REGION),
            REGION,
            "out of range: the default"
        );
        assert_eq!(text_setting(&settings, SEED_KEY), Some(seed));
        assert_eq!(text_setting(&settings, STATE_KEY), None);
    }
}
