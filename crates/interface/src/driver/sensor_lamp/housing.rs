//! A separately placed housing subscribes to a stable source in its own workspace.
//! Only authored bindings are saved. A removed or unloaded driver has no reading.
//!
//! # What may drive the lens (Fidelity order 2, `detail_binding`)
//!
//! The lens is not wired to one lamp circuit. An [`OutputBinding`] names **which source** (by its
//! stable placement id), **which of that source's outputs** and **what the lens looks like**, so
//! the same visible light can come from:
//!
//! - a constant flux, with nothing running behind it;
//! - the **Lamp housing**'s own driven lens, which follows the sensor's functional lamp;
//! - its **powered** option, which computes a fresh B44 sample on demand (kept as a regression);
//! - an **authored timer** — a checked activity on `lince-kernel`'s agenda — whose next deadline
//!   drives the visible change **with the electrical solver unloaded**.
//!
//! A timed lens starts no solver, takes no integration step and does no work between its edges:
//! **Active solvers** reads zero groups and zero steps for as long as the timer owns the output.
//! It still accepts a new input while the detailed solver is absent, and **Run in detail**
//! resolves the original circuit on demand — showing the conflict with the pinned timer first and
//! offering the temporary override, which **Return** gives back.
use super::*;
use lince_content::{
    rows::NodeKind,
    style::{Visual, rgba},
};
use lince_kernel::{Quantity, SECOND, Time};
use std::cell::{Cell, RefCell};

pub(super) const KIND: &str = "laboratory.lamp_housing";
pub(crate) const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Lamp housing",
    description: "Place a lens with constant luminous flux or bind it to a sensor and lamp.",
    size: [510., 420.],
    group: StoreGroup::Castles,
};
const KEY: &str = "lamp.lens-binding.v1";

/// What a bound output paints: the authored shape of the lens, which a person may still change.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Round,
    Square,
}

/// A named output of a checked activity bound to this lens, keyed by the **stable source id** of
/// the placement that owns the activity. No lamp circuit is hardwired here: the binding says
/// which source, which of its outputs and what the lens looks like, so an authored timer and a
/// detailed circuit can drive the same visible light.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputBinding {
    /// The source placement's stable id, as `Pid::ulid` writes it.
    pub source: String,
    /// The activity output's name, as its checked form declares it.
    pub output: String,
    pub shape: Shape,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
enum Binding {
    Constant(f64),
    Driven(String),
    Powered(String),
    /// An authored timer drives the bound output; no electrical solver is loaded for it.
    Timed(OutputBinding),
}

#[derive(Clone, Copy)]
struct Source {
    item: ItemId,
    ws: u8,
    pid: Pid,
    flux: Signal<f64>,
    gate: Signal<bool>,
}
struct Bus {
    sources: RefCell<Vec<Source>>,
    revision: Signal<u64>,
}
fn bus(w: &mut World) -> Rc<Bus> {
    if let Some(b) = w.ext::<Bus>() {
        return b;
    }
    let root = w.rt.root();
    let revision = w.within(root, |w| w.signal(0));
    let b = Rc::new(Bus {
        sources: RefCell::new(vec![]),
        revision,
    });
    w.set_ext(b.clone());
    b
}
fn announce(w: &mut World, b: &Bus) {
    let next = w.get(b.revision).wrapping_add(1);
    w.set(b.revision, next)
}
pub(super) fn register(
    w: &mut World,
    item: ItemId,
    ws: u8,
    pid: Pid,
) -> (Signal<f64>, Signal<bool>) {
    let b = bus(w);
    let scope = w.kept_scope(item);
    let flux = w.within(scope, |w| w.signal(0.));
    let gate = w.within(scope, |w| w.signal(false));
    let mut sources = b.sources.borrow_mut();
    sources.retain(|s| s.item != item && (s.ws != ws || s.pid != pid));
    sources.push(Source {
        item,
        ws,
        pid,
        flux,
        gate,
    });
    drop(sources);
    announce(w, &b);
    (flux, gate)
}
pub(super) fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(b) = w.ext::<Bus>() {
        let mut sources = b.sources.borrow_mut();
        let n = sources.len();
        sources.retain(|s| !items.contains(&s.item));
        let changed = n != sources.len();
        drop(sources);
        if changed {
            announce(w, &b)
        }
    }
}
/// Add ordinary editable placements in one undo group on the sensor's workspace.
pub(super) fn place(
    w: &mut World,
    owner: ItemId,
    ws: u8,
    pid: Pid,
    constant: f64,
) -> Result<(), String> {
    use crate::adding::{NewItem, Request, new_placement};
    let placing = w
        .ext::<crate::store::Placing>()
        .ok_or("No active workspace")?;
    let adder = placing.adder.clone().ok_or("Placement unavailable")?;
    let workspace = crate::workspace::pid_of_stage(w, ws).ok_or("Sensor workspace closed")?;
    let mut items = Vec::new();
    for (y, name, binding) in [
        (-440., "Constant lamp", Binding::Constant(constant)),
        (0., "Functional lamp", Binding::Driven(pid.ulid())),
        (440., "Powered lamp", Binding::Powered(pid.ulid())),
    ] {
        let value = serde_json::to_string(&binding).map_err(|e| e.to_string())?;
        items.push(NewItem {
            placement: new_placement(
                lince_scene::Content::Native { kind: KIND.into() },
                [0., y],
                ENTRY.size,
                name,
            ),
            settings: vec![(KEY.into(), Value::Text(value.into()))],
            area: None,
        });
    }
    let added = items.clone();
    let request = Request {
        items,
        groups: Vec::new(),
        world: Default::default(),
        view: placing.view,
        poster: w.poster(),
        done: Box::new(move |w, ids| {
            for (&id, n) in ids.iter().zip(&added) {
                if let Some(id) = id {
                    crate::store::declare_in(w, id, n, Some(ws));
                }
            }
            if ids.iter().flatten().count() != added.len() {
                w.notices
                    .push("Some lamp housings could not be placed.".into());
            }
        }),
    };
    if !adder.add_from(request, owner, workspace, true) {
        return Err("Unable to place lamp housings".into());
    }
    Ok(())
}

/// The `experiments/room.json` policy: 500 ms on, 500 ms off, on from the moment it is powered.
const ON_NS: Time = SECOND / 2;
const OFF_NS: Time = SECOND / 2;
/// What the authored timer shows while the light is on.
const TIMED_FLUX: f64 = 800.;

/// The authored timer behind a bound output: one checked activity on the kernel's agenda, with a
/// logical power input, the current output, the next edge and the phase to recover it.
///
/// **No electrical solver is loaded for it.** Nothing integrates between its edges or on an edge,
/// and nothing but an input or its own deadline moves it.
struct TimedLamp {
    activity: Activity,
    power: PortId,
    light: End,
    /// Inputs delivered to it, so that `edges` counts only what its own timer emitted.
    inputs: u64,
    /// The logical power it was last given; the same value twice is not a new interval.
    powered: Option<bool>,
}

/// What the authored timer reports after one wake.
struct Emitted {
    flux: f64,
    /// Its next edge on its own clock, and how long that is from where it now stands.
    next: Option<Time>,
    delay: Time,
    /// Lamp transitions emitted, counted apart from the initial display.
    edges: u64,
}

impl TimedLamp {
    /// A timed light whose output is called `output`: the name the binding asked for, so a
    /// mis-named output is reported rather than guessed at.
    fn new(output: &str) -> Result<Self, String> {
        let mut f = Form::new("Timed light");
        let enabled = f.port(Port::input("enabled", Ty::Bool));
        let ty = Ty::real(Dim::LUMINOUS);
        let lens = f.port(Port::output(output, ty));
        let on = f.slot("on", Ty::Bool, Reading::Bool(false));
        let timer = f.timer();
        let powered = f.push(Op::Input(enabled));
        let cut = f.push(Op::Not(powered));
        let now_on = f.push(Op::State(on));
        let flipped = f.push(Op::Not(now_on));
        let lit = f.push(Op::Const(Reading::Bool(true), Ty::Bool));
        let out = f.push(Op::Const(Reading::Bool(false), Ty::Bool));
        let bright = f.push(Op::Const(Reading::Real(TIMED_FLUX), ty));
        let black = f.push(Op::Const(Reading::Real(0.), ty));
        let shown = f.push(Op::Select(flipped, bright, black));
        let seconds = |ns: Time| Quantity::seconds(ns as f64 / SECOND as f64);
        let on_for = f.push(seconds(ON_NS).op());
        let off_for = f.push(seconds(OFF_NS).op());
        // After an edge, wait out the interval of the state the light has just taken.
        let wait = f.push(Op::Select(flipped, on_for, off_for));
        // Power on: a new on interval at its full length, never the remainder of a lost one.
        f.react(
            Trigger::Input(enabled),
            Some(powered),
            vec![
                Effect::Set(on, lit),
                Effect::Emit {
                    port: lens,
                    value: bright,
                    delay: 0,
                },
                Effect::Arm {
                    timer,
                    after: on_for,
                },
            ],
        );
        // Power off: the next edge is cancelled and the light goes out at once.
        f.react(
            Trigger::Input(enabled),
            Some(cut),
            vec![
                Effect::Set(on, out),
                Effect::Emit {
                    port: lens,
                    value: black,
                    delay: 0,
                },
                Effect::Cancel(timer),
            ],
        );
        f.react(
            Trigger::Timer(timer),
            Some(powered),
            vec![
                Effect::Set(on, flipped),
                Effect::Emit {
                    port: lens,
                    value: shown,
                    delay: 0,
                },
                Effect::Arm { timer, after: wait },
            ],
        );
        let checked = check(f).map_err(|e| e.to_string())?;
        let mut activity = Activity::new("Timed light", 64);
        let node = activity
            .add("lamp", 1, Arc::new(checked))
            .map_err(|e| e.to_string())?;
        let input = activity.end(node, "enabled").map_err(|e| e.to_string())?;
        let light = activity.end(node, output).map_err(|e| e.to_string())?;
        let power = activity.expose(input, "enabled").map_err(|e| e.to_string())?;
        activity.run_to(0);
        Ok(Self {
            activity,
            power,
            light,
            inputs: 0,
            powered: None,
        })
    }

    /// Lamp transitions its timer emitted: every event it handled but the inputs it was given.
    fn edges(&self) -> u64 {
        self.activity.processed().saturating_sub(self.inputs)
    }

    fn flux(&self) -> Result<f64, String> {
        match self.activity.value(self.light) {
            Some(Reading::Real(lm)) => Ok(lm),
            _ => Err("The bound output has no reading.".into()),
        }
    }

    fn emitted(&self) -> Result<Emitted, String> {
        let next = self.activity.next_due();
        Ok(Emitted {
            flux: self.flux()?,
            next,
            delay: next
                .unwrap_or(self.activity.now())
                .saturating_sub(self.activity.now()),
            edges: self.edges(),
        })
    }

    /// The logical power input arrives and the light takes its new state at once. The same value
    /// twice changes nothing: only a real change starts or ends an interval.
    fn set_power(&mut self, on: bool) -> Result<Emitted, String> {
        if self.powered != Some(on) {
            self.powered = Some(on);
            self.inputs = self.inputs.saturating_add(1);
            self.activity
                .set_input(self.power, Reading::Bool(on))
                .map_err(|e| format!("{e:?}"))?;
            self.activity.run_to(self.activity.now());
        }
        self.emitted()
    }

    /// Its own next edge is due: advance exactly to it, and never past an undelivered one.
    fn advance(&mut self, to: Time) -> Result<Emitted, String> {
        self.activity.run_to(to);
        self.emitted()
    }
}

/// One lens's authored timer, built on first use and kept for the life of the placement. One cell
/// per lens, so a copy's phase and state stay its own.
type Timed = Rc<RefCell<Option<TimedLamp>>>;

/// Builds the timer on first use, then powers it.
fn drive(lamp: &Timed, output: &str, powered: bool) -> Result<Emitted, String> {
    let mut held = lamp.borrow_mut();
    if held.is_none() {
        *held = Some(TimedLamp::new(output)?);
    }
    held.as_mut()
        .ok_or("The authored timer is unavailable.")?
        .set_power(powered)
}

const SHAPE: &str = "lamp.square";
const RETURN: &str = "lamp.closed-return";
#[derive(Clone, Copy)]
struct Housing {
    binding: Signal<Binding>,
    square: Signal<bool>,
    closed: Signal<bool>,
}

pub(super) fn declare(
    w: &mut World,
    item: ItemId,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    ws: u8,
) {
    let saved = settings
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(s) if k.as_ref() == KEY => serde_json::from_str(s).ok(),
            _ => None,
        })
        .unwrap_or(Binding::Constant(120.));
    // An authored binding brings its own shape; an explicit shape setting still wins.
    let authored = matches!(&saved, Binding::Timed(bound) if bound.shape == Shape::Square);
    let scope = w.kept_scope(item);
    let binding = w.within(scope, |w| w.signal(saved));
    let setting = |key: &str, default| {
        settings
            .iter()
            .find_map(|(k, v)| {
                if k.as_ref() == key
                    && let Value::Bool(n) = v
                {
                    Some(*n)
                } else {
                    None
                }
            })
            .unwrap_or(default)
    };
    let square = w.within(scope, |w| w.signal(setting(SHAPE, authored)));
    let closed = w.within(scope, |w| w.signal(setting(RETURN, true)));
    let housing = Housing {
        binding,
        square,
        closed,
    };
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            let Some(binding) = w.peek(binding).and_then(|b| serde_json::to_string(&b).ok()) else {
                return Vec::new();
            };
            vec![
                (KEY.into(), Value::Text(binding.into())),
                (SHAPE.into(), Value::Bool(w.peek(square).unwrap_or(false))),
                (RETURN.into(), Value::Bool(w.peek(closed).unwrap_or(true))),
            ]
        }),
    );
    let b = bus(w);
    let title_text = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let panel = look::castle_frame(w, root, &title_text);
            panel_body(w, panel, item, ws, housing, &b)
        }),
    );
}
/// The signals one lens writes: what it paints and what the Inspector reports about it.
#[derive(Clone, Copy)]
struct Reported {
    brightness: Signal<f64>,
    reading: Signal<Arc<str>>,
    /// Lamp transitions emitted, apart from the initial display.
    edges: Signal<u64>,
    /// Electrical groups solving for this lamp right now.
    solvers: Signal<u32>,
    /// Integration steps taken for this lamp since it was placed.
    steps: Signal<u64>,
}

/// What **Simulation detail** reports for this lens.
#[derive(Clone, Copy, PartialEq)]
enum Detail {
    /// The authored timer owns the output and the electrical solver is unloaded.
    Timed,
    /// A request for the detailed circuit met the pin: the override is offered, not taken.
    Conflict,
    /// The detailed circuit runs for this use only; **Return** gives the pin back.
    Override,
}

/// Show what the authored timer emitted.
fn show(w: &mut World, reported: Reported, emitted: &Emitted) {
    w.set(reported.brightness, emitted.flux);
    w.set(reported.edges, emitted.edges);
    let flux = emitted.flux;
    let state = if flux > 0. { "on" } else { "off" };
    let next = match emitted.next {
        Some(at) => format!("next edge at {}.{:03} s", at / SECOND, (at % SECOND) / 1_000_000),
        None => "no live deadline".to_owned(),
    };
    w.set(
        reported.reading,
        format!("Timed light · {state} · {flux:.1} lm · {next}").into(),
    );
}

/// Wake when the activity's own next deadline is due — never before it, and never on a frame.
/// A camera, a view or a redraw cannot schedule this.
fn wake(
    w: &mut World,
    lamp: Timed,
    serial: u64,
    version: Rc<Cell<u64>>,
    reported: Reported,
    emitted: &Emitted,
) {
    let Some(due) = emitted.next else {
        return;
    };
    w.after(emitted.delay, move |w| {
        if version.get() != serial || w.peek(reported.reading).is_none() {
            return;
        }
        let advanced = {
            let mut held = lamp.borrow_mut();
            match held.as_mut() {
                Some(timer) => timer.advance(due),
                None => Err("The authored timer is unavailable.".to_owned()),
            }
        };
        match advanced {
            Ok(emitted) => {
                show(w, reported, &emitted);
                wake(w, lamp, serial, version, reported, &emitted);
            }
            Err(reason) => {
                w.set(
                    reported.reading,
                    format!("Timed light unavailable · {reason}").into(),
                );
            }
        }
    });
}

/// Resolve the original circuit on demand: one solve, started only when it is asked for, and
/// counted — so a lens that has never asked reads zero groups and zero steps.
fn resolve(w: &mut World, reported: Reported, active: bool, connected: bool) {
    let solving = w.peek(reported.solvers).unwrap_or(0).saturating_add(1);
    w.set(reported.solvers, solving);
    w.set(reported.reading, "Solving the original circuit".into());
    w.job(
        move || power(active, connected),
        move |w, result| {
            let left = w.peek(reported.solvers).unwrap_or(1).saturating_sub(1);
            w.set(reported.solvers, left);
            let steps = w
                .peek(reported.steps)
                .unwrap_or(0)
                .saturating_add(SOLVER_STEPS);
            w.set(reported.steps, steps);
            match result {
                Ok(sample) => {
                    let lm = 800. * sample.brightness;
                    w.set(reported.brightness, lm);
                    w.set(
                        reported.reading,
                        format!(
                            "Original circuit · {lm:.1} lm · {:.4} W · {:.3} mA · {steps} integration steps",
                            sample.watts,
                            sample.amps * 1000.,
                        )
                        .into(),
                    );
                }
                Err(e) => {
                    w.set(reported.brightness, 0.);
                    w.set(
                        reported.reading,
                        format!("Original circuit unavailable · {e:?}").into(),
                    );
                }
            }
        },
    );
}

fn panel_body(w: &mut World, panel: NodeIdx, item: ItemId, ws: u8, housing: Housing, b: &Rc<Bus>) {
    let Housing {
        binding,
        square,
        closed,
    } = housing;
    let reduced = w.signal(false);
    let visual = |lm: f64, square: bool, reduced: bool| {
        let level = (lm.max(0.) / (lm.max(0.) + 200.)).sqrt();
        let channel = |dark: f64, light: f64| (dark + (light - dark) * level).round() as u8;
        Visual {
            fill: rgba(
                channel(44., 255.),
                channel(42., 232.),
                channel(37., 159.),
                255,
            ),
            border: if reduced { 0. } else { 4. },
            border_colour: look::BORDER,
            radius: if reduced {
                0.
            } else if square {
                2.
            } else {
                28.
            },
            ..Visual::NONE
        }
    };
    let lens = w.node(
        panel,
        NodeKind::Box,
        LayoutStyle::default().fixed(64., 56.),
        visual(0., false, false),
    );
    let reading = w.signal(Arc::<str>::from(""));
    let brightness = w.signal(0.);
    let reported = Reported {
        brightness,
        reading,
        edges: w.signal(0u64),
        solvers: w.signal(0u32),
        steps: w.signal(0u64),
    };
    let detail = w.signal(Detail::Timed);
    let entered = w.signal(false);
    let timed: Timed = Rc::new(RefCell::new(None));
    let sources = b.clone();
    let version = Rc::new(Cell::new(0u64));
    let lamp = timed.clone();
    w.effect(move |w| {
        let serial = version.get().wrapping_add(1);
        version.set(serial);
        let chosen = w.get(binding);
        let find = |w: &mut World, id: &str| {
            w.get(sources.revision);
            sources
                .sources
                .borrow()
                .iter()
                .find(|s| s.ws == ws && Some(s.pid) == Pid::from_ulid(id))
                .copied()
        };
        let v = match chosen {
            Binding::Constant(lm) => (Some(lm), String::from("Constant")),
            Binding::Driven(id) => (find(w, &id).map(|s| w.get(s.flux)), format!("Lamp {id}")),
            Binding::Powered(id) => {
                if let Some(source) = find(w, &id) {
                    let active = w.get(source.gate);
                    let connected = w.get(closed);
                    let current = version.clone();
                    w.set(reading, "Solving powered lamp".into());
                    w.job(
                        move || power(active, connected),
                        move |w, result| {
                            if current.get() != serial || w.peek(reading).is_none() {
                                return;
                            }
                            match result {
                                Ok(sample) => {
                                    let lm = 800. * sample.brightness;
                                    w.set(brightness, lm);
                                    w.set(
                                        reading,
                                        format!(
                                            "B44 · {lm:.1} lm · {:.4} W · {:.3} mA · return {}",
                                            sample.watts,
                                            sample.amps * 1000.,
                                            if connected { "closed" } else { "open" },
                                        )
                                        .into(),
                                    );
                                }
                                Err(e) => {
                                    w.set(brightness, 0.);
                                    w.set(
                                        reading,
                                        format!("Powered lamp unavailable · {e:?}").into(),
                                    );
                                }
                            }
                        },
                    );
                    return;
                }
                (None, format!("Powered lamp {id}"))
            }
            // An authored timer owns the output: it takes the logical power input, emits its own
            // edges and loads no electrical solver at all.
            Binding::Timed(bound) => match find(w, &bound.source) {
                Some(source) => {
                    let powered = w.get(source.gate);
                    match drive(&lamp, &bound.output, powered) {
                        Ok(emitted) => {
                            show(w, reported, &emitted);
                            if emitted.next.is_some() {
                                wake(w, lamp.clone(), serial, version.clone(), reported, &emitted);
                            }
                        }
                        Err(reason) => {
                            w.set(brightness, 0.);
                            w.set(reading, format!("Timed light unavailable · {reason}").into());
                        }
                    }
                    return;
                }
                None => (
                    None,
                    format!("Timed light {} on {}", bound.output, bound.source),
                ),
            },
        };
        w.set(brightness, v.0.unwrap_or(0.));
        let message = match v.0 {
            Some(lm) => format!("{} · {lm:.1} lm", v.1),
            None => format!("{} · source unavailable", v.1),
        };
        w.set(reading, Arc::from(message));
    });
    // Shape changes never trigger a circuit solve or affect another lamp.
    w.effect(move |w| {
        let paint = visual(w.get(brightness), w.get(square), w.get(reduced));
        w.set_visual(lens, paint);
    });
    look::status(w, panel, "Lens brightness", move |w| w.get(reading));
    // Measured values stay selectable text even where the drawing is unloaded, so the inert
    // gallery copy reports them too.
    look::status(w, panel, "Simulation detail", move |w| {
        let timed = matches!(w.get(binding), Binding::Timed(_));
        let inside = if w.get(entered) {
            " · internals open"
        } else {
            ""
        };
        Arc::from(match (timed, w.get(detail)) {
            (false, _) => "Detailed model · inherited · no simpler behavior accepted".to_owned(),
            (true, Detail::Timed) => {
                format!("Timed light · pinned · electrical solver unloaded{inside}")
            }
            (true, Detail::Conflict) => format!(
                "Timed light · pinned · a request for the original circuit conflicts with the pin · Run in detail accepts a temporary override{inside}"
            ),
            (true, Detail::Override) => format!(
                "Original circuit · temporary override of the pinned timer · Return restores the pin{inside}"
            ),
        })
    });
    look::status(w, panel, "Active solvers", move |w| {
        let groups = w.get(reported.solvers);
        let steps = w.get(reported.steps);
        format!("{groups} electrical groups · {steps} integration steps").into()
    });
    look::status(w, panel, "Edge count", move |w| {
        match w.get(reported.edges) {
            1 => Arc::from("1 lamp transition"),
            n => Arc::from(format!("{n} lamp transitions")),
        }
    });
    if w.is_inert(item) {
        return;
    }
    let current = w.get(binding);
    let constant = match &current {
        Binding::Constant(lm) => lm.to_string(),
        _ => "120".into(),
    };
    let id = match &current {
        Binding::Driven(id) | Binding::Powered(id) => id.as_str(),
        Binding::Timed(bound) => bound.source.as_str(),
        Binding::Constant(_) => "",
    };
    let constant = look::input(
        w,
        panel,
        LayoutStyle::default(),
        "Constant flux in lumens",
        &constant,
        24,
    );
    let driver = look::input(
        w,
        panel,
        LayoutStyle::default(),
        "Source placement ID",
        id,
        26,
    );
    let message = w.signal(Arc::<str>::from(""));
    let row = look::row(w, panel, 4.);
    look::button(w, row, "Set constant", move |w| {
        let lm = look::field_text(w, constant)
            .parse::<f64>()
            .ok()
            .filter(|lm| lm.is_finite() && (0.0..=1e9).contains(lm));
        if let Some(lm) = lm {
            w.set(binding, Binding::Constant(lm));
            w.set(message, Arc::from(""));
        } else {
            w.set(message, Arc::from("Enter 0 to 1 billion lumens."));
        }
    });
    for (label, powered) in [("Bind driver", false), ("Bind B44", true)] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            let id = look::field_text(w, driver).trim().to_owned();
            let sources = b.sources.borrow();
            let mut same = sources.iter().filter(|s| s.ws == ws);
            let pid = if id.is_empty() {
                let first = same.next().map(|s| s.pid);
                if same.next().is_some() { None } else { first }
            } else {
                Pid::from_ulid(&id).filter(|pid| same.any(|s| s.pid == *pid))
            };
            if let Some(pid) = pid {
                w.set(
                    binding,
                    if powered {
                        Binding::Powered(pid.ulid())
                    } else {
                        Binding::Driven(pid.ulid())
                    },
                );
                w.set(message, Arc::from(""));
            } else {
                w.set(
                    message,
                    Arc::from("Choose the ID of a sensor and lamp in this workspace."),
                );
            }
        });
    }
    let row = look::wrap_row(w, panel);
    look::button(w, row, "Toggle lens detail", move |w| {
        let next = !w.get(reduced);
        w.set(reduced, next);
    });
    let previous = w.signal(None::<bool>);
    look::button(w, row, "Change housing shape", move |w| {
        let before = w.get(square);
        w.set(previous, Some(before));
        w.set(square, !before);
    });
    look::button(w, row, "Undo shape", move |w| {
        if let Some(before) = w.get(previous) {
            w.set(square, before);
            w.set(previous, None);
        }
    });
    look::button(w, row, "Open or close return", move |w| {
        if matches!(w.get(binding), Binding::Powered(_)) {
            let next = !w.get(closed);
            w.set(closed, next);
            w.set(message, Arc::from(""));
        } else {
            w.set(message, Arc::from("Only the B44 lamp has a return."));
        }
    });
    // Fidelity navigation. Entering opens the internals and starts nothing; asking for the
    // original circuit shows the conflict with the pin before anything runs, and only a second
    // press accepts the temporary override. Returning restores the pin and the timer's phase.
    let row = look::wrap_row(w, panel);
    look::button(w, row, "Enter", move |w| {
        w.set(entered, true);
        w.set(
            message,
            Arc::from("Internals open for inspection; no calculation was started."),
        );
    });
    look::button(w, row, "Run in detail", move |w| {
        if !matches!(w.get(binding), Binding::Timed(_)) {
            w.set(
                message,
                Arc::from("Only an authored timer can be overridden; this lens runs its own model."),
            );
            return;
        }
        match w.get(detail) {
            Detail::Timed => {
                w.set(detail, Detail::Conflict);
                w.set(
                    message,
                    Arc::from(
                        "A request for the original circuit conflicts with the pinned timer. Run in detail again to accept the override for this use.",
                    ),
                );
            }
            Detail::Conflict | Detail::Override => {
                w.set(detail, Detail::Override);
                w.set(message, Arc::from(""));
                let connected = w.get(closed);
                let active = w.get(brightness) > 0.;
                resolve(w, reported, active, connected);
            }
        }
    });
    let held = timed.clone();
    look::button(w, row, "Return", move |w| {
        w.set(entered, false);
        w.set(detail, Detail::Timed);
        w.set(
            message,
            Arc::from("Returned to the authored timer; its pin holds and its phase continues."),
        );
        // The timer kept running on its own deadlines, so its own reading is still the truth.
        let emitted = held.borrow().as_ref().and_then(|timer| timer.emitted().ok());
        if let Some(emitted) = emitted {
            show(w, reported, &emitted);
        }
    });
    look::status(w, panel, "Binding status", move |w| w.get(message));
}

/// Integration steps one on-demand solve takes: 1 ms each, to the 20 ms observation boundary.
/// A lens whose authored timer owns the output takes none of them.
const SOLVER_STEPS: u64 = 20;

// Read 20 ms after the input is set, the same observation boundary as
// the B44 bench. This is an on-demand sample with no periodic idle work.
pub(in crate::driver) fn power(
    active: bool,
    connected: bool,
) -> Result<lince_ecad::powered::Reading, lince_network_solver::Error> {
    let mut lamp = lince_ecad::powered::Lamp::new(72)?;
    lamp.return_path(connected)?;
    for i in 0..SOLVER_STEPS {
        lamp.step(active && i == 0)?;
    }
    lamp.read()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::Action,
        vocab::Lod,
    };

    fn named(w: &World, item: ItemId, name: &str) -> NodeIdx {
        w.rows
            .semantics
            .iter()
            .find_map(|(&n, s)| {
                (w.rows.item[n as usize] == item && s.name.as_deref() == Some(name)).then_some(n)
            })
            .expect(name)
    }

    fn press(stage: &mut StageDouble, item: ItemId, label: &str) {
        // All three housings have the same controls. Address this occurrence.
        let w = stage.w();
        let n = named(w, item, label);
        let Some(Action::Fn(click)) = w.rows.handlers[&n].click.clone() else {
            panic!("{label}")
        };
        click(w, n);
        stage.pump();
    }

    fn lamp(stage: &StageDouble, item: ItemId) -> (Visual, Arc<str>) {
        let w = &stage.c.w;
        let lens = w
            .rows
            .item
            .iter()
            .enumerate()
            .position(|(n, &id)| {
                id == item
                    && w.rows.live[n]
                    && w.styles.l(w.rows.lstyle[n]).size == [Sizing::Fixed(64.), Sizing::Fixed(56.)]
            })
            .unwrap();
        let reading = named(w, item, "Lens brightness");
        (
            w.styles.v_src(w.rows.vstyle[lens]),
            w.rows.text[&reading].text.clone(),
        )
    }

    fn reads(stage: &StageDouble, item: ItemId, name: &str) -> Arc<str> {
        let w = &stage.c.w;
        w.rows.text[&named(w, item, name)].text.clone()
    }

    /// Fidelity order 2 · `detail_binding`: an authored timer drives the same visible output with
    /// the electrical solver unloaded, accepts a new input, and resolves the original circuit on
    /// demand. While the timer owns the output there are **zero** active electrical groups and
    /// **zero** integration steps for this lamp.
    #[test]
    fn an_authored_timer_drives_the_lens_with_the_electrical_solver_unloaded() {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1800., 1400.]);
        let pid = Pid::generate();
        super::super::declare(stage.w(), 1, super::super::KIND, "Sensor", &[], pid, 0);
        stage.place(1, [0., 0.], [800., 600.], Lod::Live);
        let binding = Binding::Timed(OutputBinding {
            source: pid.ulid(),
            output: "light".into(),
            shape: Shape::Round,
        });
        let settings = [(
            KEY.into(),
            Value::Text(serde_json::to_string(&binding).unwrap().into()),
        )];
        declare(stage.w(), 2, "Timed housing", &settings, Pid::generate(), 0);
        stage.place(2, [900., 0.], [800., 600.], Lod::Live);
        stage.pump();
        let idle = "0 electrical groups · 0 integration steps";

        // Unpowered: dark, with no solver, no integration step and no wake of its own.
        assert_eq!(&*reads(&stage, 2, "Active solvers"), idle);
        assert_eq!(&*reads(&stage, 2, "Edge count"), "0 lamp transitions");
        assert!(
            reads(&stage, 2, "Simulation detail").contains("electrical solver unloaded"),
            "{}",
            reads(&stage, 2, "Simulation detail")
        );
        assert_eq!(stage.w().next_timer(), None, "an unpowered timer arms none");
        let jobs = stage.w().jobs.stats.started;
        let dark = lamp(&stage, 2).0;

        // It accepts a new input while the detailed solver is absent.
        press(&mut stage, 1, "Trigger sensor");
        let lit = lamp(&stage, 2);
        assert!(lit.1.contains("800.0 lm"), "{}", lit.1);
        assert!(lit.1.contains("next edge at 0.500 s"), "{}", lit.1);
        assert_ne!(lit.0.fill, dark.fill);
        assert_eq!(&*reads(&stage, 2, "Active solvers"), idle, "no group loaded");
        assert_eq!(stage.w().jobs.stats.started, jobs, "and no solver job");
        assert_eq!(
            &*reads(&stage, 2, "Edge count"),
            "0 lamp transitions",
            "powering on is the initial display, not an emitted transition"
        );
        assert!(stage.w().next_timer().is_some(), "its own deadline is armed");

        // The activity's next deadline, and nothing else, drives the visible change.
        assert!(stage.w().run_timers(lince_wire::now_ns() + SECOND));
        stage.pump();
        let off = lamp(&stage, 2);
        assert_ne!(off.0.fill, lit.0.fill, "the edge changed the lens");
        assert_eq!(&*reads(&stage, 2, "Edge count"), "1 lamp transition");
        assert_eq!(&*reads(&stage, 2, "Active solvers"), idle, "still no group");
        assert_eq!(stage.w().jobs.stats.started, jobs, "and still no step");

        // Entering the internals starts no calculation.
        press(&mut stage, 2, "Enter");
        assert_eq!(&*reads(&stage, 2, "Active solvers"), idle);
        assert_eq!(stage.w().jobs.stats.started, jobs);
        assert!(reads(&stage, 2, "Simulation detail").contains("internals open"));

        // Asking for the original circuit shows the conflict with the pin before anything runs.
        press(&mut stage, 2, "Run in detail");
        assert!(
            reads(&stage, 2, "Simulation detail").contains("conflicts with the pin"),
            "{}",
            reads(&stage, 2, "Simulation detail")
        );
        assert_eq!(stage.w().jobs.stats.started, jobs, "a conflict starts nothing");
        assert_eq!(&*reads(&stage, 2, "Active solvers"), idle);

        // Accepting the temporary override resolves the original circuit on demand, once.
        press(&mut stage, 2, "Run in detail");
        assert_eq!(stage.w().jobs.stats.started, jobs + 1, "one solve on demand");
        assert!(reads(&stage, 2, "Simulation detail").contains("temporary override"));
        assert_eq!(
            &*reads(&stage, 2, "Active solvers"),
            "0 electrical groups · 20 integration steps",
            "the solve finished and its steps are counted"
        );

        // Return restores the pin, and the timer's own reading is the truth again.
        press(&mut stage, 2, "Return");
        assert!(
            reads(&stage, 2, "Simulation detail").contains("electrical solver unloaded"),
            "{}",
            reads(&stage, 2, "Simulation detail")
        );
        assert_eq!(&*reads(&stage, 2, "Edge count"), "1 lamp transition");

        // Cutting power darkens it at once and leaves no live deadline.
        press(&mut stage, 1, "Clear sensor");
        let cut = lamp(&stage, 2);
        assert!(cut.1.contains("no live deadline"), "{}", cut.1);
        assert_eq!(cut.0.fill, dark.fill);
    }

    #[test]
    fn one_solve_per_gate_or_return_change_and_none_for_housing_edits() {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1800., 1400.]);
        let pid = Pid::generate();
        super::super::declare(stage.w(), 1, super::super::KIND, "Sensor", &[], pid, 0);
        stage.place(1, [0., 0.], [800., 600.], Lod::Live);
        for (item, at, binding) in [
            (2, [900., 0.], Binding::Constant(120.)),
            (3, [0., 700.], Binding::Driven(pid.ulid())),
            (4, [900., 700.], Binding::Powered(pid.ulid())),
        ] {
            let settings = [(
                KEY.into(),
                Value::Text(serde_json::to_string(&binding).unwrap().into()),
            )];
            declare(stage.w(), item, "Housing", &settings, Pid::generate(), 0);
            stage.place(item, at, [800., 600.], Lod::Live);
        }
        stage.pump();
        let constant = lamp(&stage, 2);
        assert!(constant.1.contains("120.0 lm"));
        let dark = lamp(&stage, 4).0;
        assert_ne!(constant.0.fill, dark.fill);
        let initial = stage.w().jobs.stats.started;
        press(&mut stage, 1, "Trigger sensor");
        assert_eq!(stage.w().jobs.stats.started, initial + 1);
        let functional = lamp(&stage, 3);
        assert!(functional.1.contains("800.0 lm"));
        let lit = lamp(&stage, 4);
        let sample = power(true, true).unwrap();
        assert_eq!(sample.ns, 20_000_000);
        assert!((sample.brightness - (100_f64 / 100.2).powi(2)).abs() < 1e-6);
        assert!(
            lit.1
                .contains(&format!("{:.1} lm", 800. * sample.brightness))
        );
        assert_ne!(lit.0.fill, dark.fill);
        press(&mut stage, 4, "Toggle lens detail");
        let reduced = lamp(&stage, 4);
        assert_eq!(reduced.0.border, 0.);
        assert_eq!(reduced.0.fill, lit.0.fill);
        assert_eq!(reduced.1, lit.1);
        press(&mut stage, 4, "Toggle lens detail");
        press(&mut stage, 4, "Open or close return");
        let open = lamp(&stage, 4);
        assert_eq!(open.0, dark);
        assert!(open.1.contains("return open"));
        press(&mut stage, 4, "Change housing shape");
        assert_ne!(lamp(&stage, 4).0.radius, open.0.radius);
        press(&mut stage, 4, "Undo shape");
        assert_eq!(lamp(&stage, 4), open);
        assert_eq!(lamp(&stage, 3), functional);
        assert_eq!(lamp(&stage, 2), constant);
        assert_eq!(stage.w().jobs.stats.started, initial + 2);
        press(&mut stage, 1, "Clear sensor");
        assert_eq!(stage.w().jobs.stats.started, initial + 3);
        assert_eq!(lamp(&stage, 4).0, dark);
        assert_eq!(lamp(&stage, 3).0, dark);
        assert_eq!(lamp(&stage, 2), constant);
    }
}
