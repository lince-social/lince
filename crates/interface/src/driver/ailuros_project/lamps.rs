//! The lamps of the room: the [blinking lamp](../../../../../institute/trails/ailuros/Blink.lingua)
//! solved as a circuit, and its timed behavior on the kernel's event agenda.
//!
//! **A copy is one lamp.** Each copy the room places owns one [`Lamp`]. While it runs **in
//! detail** the native solver integrates its circuit — an inverting Schmitt trigger whose feedback
//! through R1 and C1 makes the oscillation — and its light changes when the capacitor crosses a
//! threshold: nothing but the circuit decides when. The trigger is the mixed-signal capability of
//! [`lince_mixed_signal::trigger`], expanded from its own `ailuros.behavior/1` definition and
//! supplied by the lamp's 5 V battery, so the battery's demand is the trigger's output current
//! counted once; the light is the synthetic LED read as a current indicator. While it runs
//! **timed** it is one armed timer on [`Agenda`]: an edge is processed only when it is due, and
//! between deadlines nothing runs.
//! `Active solvers` is the number of copies in detail, and `Edge count` the number of light
//! changes the copies actually emitted — the initial display and the frames drawn are not changes.
//!
//! **Phase carries across a switch.** Going timed, the next deadline comes from the capacitor's
//! actual voltage: `τ ln((5 − V) / (5/3))` while charging and `τ ln(V / (5/3))` while discharging.
//! Going back to detail, the voltage is rebuilt from the time `u` spent in the current half-cycle:
//! `5 − (10/3) e^(−u/τ)` while high and `(10/3) e^(−u/τ)` while low, and the timer's pending edge
//! is retired when the solver takes ownership.

pub(crate) mod sheet;
pub(crate) mod source;
pub(crate) mod budget;
mod comparison;
mod flow;
mod checkpoint;
mod lens;
use lens::Lens;
mod board;
mod contacts;
mod revision;
pub(crate) mod display;

use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::world::World;
use lince_kernel::agenda::{Agenda, Job};
use lince_mixed_signal::behavior::{Analysis, Inputs, OccurrenceKey};
use lince_mixed_signal::trigger::{self, Cause, Input, Level, Trigger};
use lince_network_solver::{Element, Group, Model as Device, groups};
use lince_wire::stepping::Stamp;

use lince_ailuros_project::fidelity::OnExpiry;
use lince_ailuros_project::power::{self, Accounting, Question};

use super::Shared;

/// The trigger output: the 5 V rail while high, the return while low.
const Q: u64 = 1;
/// The capacitor.
const SENSE: u64 = 2;
const ANODE: u64 = 3;
const RET: u64 = 0;
/// The battery's positive terminal, the trigger's supply.
const VCC: u64 = 4;
/// The 5 V battery from VCC to RET.
const BATTERY: u64 = 0;
const R1: u64 = 1;
const C1: u64 = 2;
const R2: u64 = 3;
const LED: u64 = 4;
/// The trigger switches Q low on the rising crossing of 10/3 V…
const UPPER: f64 = 10. / 3.;
/// …and high on the falling crossing of 5/3 V.
const LOWER: f64 = 5. / 3.;
const RAIL: f64 = 5.;
/// The agenda source of the lamps' own edges: scheduled, never [`lince_wire::stepping::SOURCE_INPUT`].
const SOURCE: u32 = 1;
/// The one timer each lamp arms.
const TIMER: u16 = 0;

/// The lamp's circuit values.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Circuit {
    pub(crate) r1_ohms: f64,
    pub(crate) c1_farads: f64,
    pub(crate) r2_ohms: f64,
}

impl Circuit {
    /// The values `Blink.lingua` gives: each half-cycle lasts `τ ln 2`, about 500 ms.
    pub(crate) const BLINK: Circuit = Circuit {
        r1_ohms: 72_134.752,
        c1_farads: 10e-6,
        r2_ohms: 300.,
    };

    /// `τ = R1 C1`, ns.
    fn tau_ns(&self) -> f64 {
        self.r1_ohms * self.c1_farads * 1e9
    }

    /// One half-cycle of the circuit, `τ ln 2`, ns.
    pub(crate) fn half_ns(&self) -> f64 {
        self.tau_ns() * std::f64::consts::LN_2
    }

    /// The solved circuit with the capacitor at `sense` volts and Q `high`, and its trigger
    /// attached.
    fn group(&self, sense: f64, high: bool, authority: u64) -> Result<(Group, Trigger), String> {
        let definition = trigger::blink_definition(Input::Continuous);
        let key = OccurrenceKey {
            occurrence: "lamp".to_owned(),
            ports: vec![VCC, RET, SENSE, Q],
            first_private_node: VCC + 1,
            first_element: LED + 1,
        };
        let expansion = definition
            .expand(&key, &Inputs::new(&definition, 1, Analysis::Transient))
            .map_err(|e| format!("the lamp's trigger does not expand: {e}"))?;
        let bound = expansion
            .trigger
            .clone()
            .ok_or_else(|| "the lamp's trigger did not expand".to_owned())?;
        let mut parts = vec![
            Element {
                id: BATTERY,
                a: VCC,
                b: RET,
                model: Device::Voltage { volts: RAIL },
            },
            Element {
                id: R1,
                a: Q,
                b: SENSE,
                model: Device::Resistor {
                    ohms: self.r1_ohms,
                },
            },
            Element {
                id: C1,
                a: SENSE,
                b: RET,
                model: Device::Capacitor {
                    farads: self.c1_farads,
                    initial_volts: sense,
                },
            },
            Element {
                id: R2,
                a: Q,
                b: ANODE,
                model: Device::Resistor {
                    ohms: self.r2_ohms,
                },
            },
            Element {
                id: LED,
                a: ANODE,
                b: RET,
                model: trigger::led(),
            },
        ];
        parts.extend(expansion.elements);
        let mut solved = groups(authority, 1, &parts, &[RET])
            .map_err(|e| format!("the lamp circuit does not solve: {e:?}"))?;
        if solved.len()!=1{return Err("The supply and lamp must form one electrical group".into())}
        let mut group = solved.remove(0);
        // Local voltage error alone accumulates phase drift on the slower
        // material revision. Bound the step in units of the actual RC time
        // constant, independently of view ticks, before the first crossing.
        let limit = (self.tau_ns() / 32.) as u64;
        group.limit_step_ns(limit.max(1))
            .map_err(|e| format!("the lamp cannot resolve the RC interval: {e:?}"))?;
        let level = if high { Level::High } else { Level::Low };
        let trigger = Trigger::resume(bound, &mut group, level)
            .map_err(|e| format!("the lamp's trigger cannot drive: {e:?}"))?;
        Ok((group, trigger))
    }

    /// The time left in the current half-cycle when the capacitor is at `sense` volts, ns.
    fn remaining_ns(&self, sense: f64, high: bool) -> f64 {
        let ratio = if high {
            (RAIL - sense) / LOWER
        } else {
            sense / LOWER
        };
        (self.tau_ns() * ratio.max(1.).ln()).max(0.)
    }

    /// The capacitor's voltage `elapsed` ns into a half-cycle, on this orbit.
    fn voltage_after(&self, elapsed_ns: f64, high: bool) -> f64 {
        let decay = (-elapsed_ns.max(0.) / self.tau_ns()).exp();
        if high {
            RAIL - UPPER * decay
        } else {
            UPPER * decay
        }
    }
}

/// What runs a lamp now.
enum Behavior {
    /// The circuit, solved: its group, its trigger, and the program instant the group's own time
    /// zero stands for.
    Detailed {
        group: Box<Group>,
        trigger: Box<Trigger>,
        origin_ns: u64,
    },
    /// The timed light: the instant of its next edge and the agenda generation that edge carries.
    Timed { due_ns: u64, generation: u32 },
    /// Its supply is cut: dark, no circuit, no timer, nothing pending (Blink, Isolation).
    Unpowered,
    /// Its behavior is stopped (Fidelity, "Keep separate controls"): the light holds where it
    /// was, no circuit and no timer is held, and only `Start` runs it again.
    Stopped,
}

/// One copy's lamp.
struct Lamp {
    lens: Lens,
    behavior: Behavior,
    /// Whether the light is on: in detail, the LED read as a current indicator (lit above 5 mA,
    /// [`trigger::lit`]); timed, the timer's own state.
    on: bool,
    /// Light changes this lamp emitted.
    edges: u64,
    /// The instant this lamp started, and the generation its next timer takes.
    started_ns: u64,
    /// Time already simulated before this process started the copy.
    previous_ns: u64,
    generations: u32,
    /// The light output held at a value while the behavior runs on underneath it.
    frozen: Option<bool>,
    /// The instants of its last timed light changes, newest last, at most [`TRACE`].
    trace: Vec<u64>,
    /// A trace being replayed: the intervals between its changes and the next one to use.
    replay: Option<(Vec<u64>, usize)>,
    /// Its scope (Workbench): each interval's start and the model active in it, and the battery
    /// current sampled while the circuit was solved, newest last.
    intervals: Vec<(u64, Model)>,
    samples: Vec<(u64, f64)>,
    /// Its own timing part, once forked from the room's definition.
    fork: Option<Fork>,
    /// The last comparison of its detailed circuit and its timed light, with the inputs it covers.
    comparison: Option<Comparison>,
    /// What it ran on before its last fork, kept for `Keep old revision`.
    previous: Option<Box<(Option<Fork>, Option<Comparison>)>>,
    /// Whether its timed half-period is a builder's rounded assumption rather than its circuit's
    /// compared value: shown as such, editable, and kept apart from the comparison.
    assumed: bool,
    /// Whether its timer runs as the terminal equivalent: the same light, and the supply current
    /// at its terminals as a load, in place of its internal elements.
    equivalent: bool,
    /// The approved choice when this machine runs another model (a room resumed without a
    /// solver): kept, so the next save still carries what was approved.
    approved: Option<Approved>,
}

/// The model a copy's approved choice names (Package, "Save the approved choice separately from
/// the effective model on a particular machine").
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Approved {
    Detailed,
    Timed,
}

/// A copy's own timing part (Blink, "Change the design"): R1 typed in Commodity or resolved from
/// a strip's material in Custom. Every other copy keeps the room's definition and schedule.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Fork {
    pub(crate) circuit: Circuit,
    /// Its timed half-period, the circuit's `τ ln 2` to the millisecond.
    pub(crate) half_ns: u64,
    /// Where R1 came from, as a reader reads it.
    pub(crate) source: String,
    /// The revision its estimate and its comparison rest on: `typed R1 144269.504 Ω` or the
    /// strip's `<material>@<revision>`.
    pub(crate) revision: String,
    /// For a strip: the temperatures its property was accepted for, and the one it runs at, °C.
    pub(crate) range_c: Option<((f64, f64), f64)>,
    /// For a strip: its length, width and thickness, m, and its temperature, °C — what a reopened
    /// room resolves it from again.
    pub(crate) strip: Option<[f64; 4]>,
    material_digest: Option<String>,
}

/// One comparison of a copy's two alternatives under the same stimulus (Behavior, "Compare the
/// alternatives with the same stimuli"): from the same start, the solver's located edges against
/// the timer's.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Comparison {
    /// The circuit and revision it covers ([`Lamps::inputs`]).
    pub(crate) inputs: String,
    /// The SHA-256 of [`Comparison::inputs`]: the input digest an approved comparison covers.
    pub(crate) digest: String,
    pub(crate) edges: usize,
    circuit_ns: Vec<u64>,
    timer_ns: Vec<u64>,
    fitted_ns: [u64; 2],
    reset: bool,
    pub(crate) worst_ns: f64,
    pub(crate) passed: bool,
    pub(crate) accepted: bool,
}

/// A timed light fitted to a measured trace (Behavior, "reserve separate observations for
/// validation"): the half-period from the first half of the measured intervals, checked against
/// the second half, which the fit never saw.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fit {
    pub(crate) half_ns: u64,
    /// Intervals the half-period was fitted on.
    pub(crate) fitted_on: usize,
    /// Held-out intervals it was validated on.
    pub(crate) validated_on: usize,
    /// The worst held-out interval's distance from the fit, ns.
    pub(crate) worst_ns: f64,
    pub(crate) passed: bool,
}

/// The error a held-out interval may show, ns: 1 ms per half-cycle (Blink, `blink_circuit`).
const FIT_TOLERANCE_NS: f64 = 1e6;

/// Fits a half-period to measured light changes `edges_ns` (strictly increasing): the mean of the
/// first half of the intervals, validated on the rest. At least four intervals are needed, so two
/// are held out.
pub(crate) fn fit_half(edges_ns: &[u64]) -> Result<Fit, String> {
    if edges_ns.windows(2).any(|p| p[1] <= p[0]) {
        return Err("measured light changes must strictly increase".to_owned());
    }
    let intervals: Vec<f64> = edges_ns.windows(2).map(|p| (p[1] - p[0]) as f64).collect();
    if intervals.len() < 4 {
        return Err(format!(
            "{} measured interval(s): fitting needs at least four, half of them held out",
            intervals.len()
        ));
    }
    let (fit, held) = intervals.split_at(intervals.len() / 2);
    let half = fit.iter().sum::<f64>() / fit.len() as f64;
    checkpoint::check_half(half)?;
    let worst_ns = held.iter().map(|i| (i - half).abs()).fold(0.0_f64, f64::max);
    Ok(Fit {
        half_ns: half.round() as u64,
        fitted_on: fit.len(),
        validated_on: held.len(),
        worst_ns,
        passed: worst_ns <= FIT_TOLERANCE_NS,
    })
}

/// Measured light changes as typed: instants in ms, separated by commas or spaces.
pub(crate) fn measured_edges(text: &str) -> Result<Vec<u64>, String> {
    let mut edges = Vec::new();
    for segment in text.split(',') {
        let mut tokens = segment.split_whitespace().peekable();
        while let Some(token) = tokens.next() {
            let number = match token.strip_suffix("ms") {
                Some(number) => number,
                None => {
                    tokens.next_if_eq(&"ms");
                    token
                }
            };
            let ns = number.parse::<f64>().ok()
                .filter(|ms| *ms >= 0.0)
                .map(|ms| (ms * 1e6).round())
                .filter(|ns| *ns < u64::MAX as f64)
                .ok_or_else(|| format!("{token:?} is no instant in ms"))?;
            edges.push(ns as u64);
        }
    }
    Ok(edges)
}

/// Light changes a comparison follows, and the error allowed after them (Blink, `blink_circuit`).
const COMPARE_EDGES: usize = 20;
const COMPARE_TOLERANCE_NS: f64 = 2e6;

/// A half-period to the millisecond, as the timed alternative proposes it.
fn rounded_half(circuit: &Circuit) -> u64 {
    ((circuit.half_ns() / 1e6).round() * 1e6) as u64
}

/// The model a scope interval was run by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Model {
    Detailed,
    Equivalent,
    Timed,
    Unpowered,
    Stopped,
}

impl Model {
    fn name(self) -> &'static str {
        match self {
            Model::Detailed => "detailed circuit",
            Model::Timed => "timed light",
            Model::Equivalent => "terminal equivalent",
            Model::Unpowered => "unpowered",
            Model::Stopped => "stopped",
        }
    }

    /// What the scope cannot show in an interval of this model, and why.
    fn unavailable(self) -> Option<&'static str> {
        match self {
            Model::Detailed => None,
            Model::Equivalent => Some("internal current unavailable · supply current retained at VCC and RET"),
            Model::Timed => Some("current unavailable: only light timing is retained"),
            Model::Unpowered => Some("current 0 by the cut supply, not solved"),
            Model::Stopped => Some("current unavailable: nothing is solved"),
        }
    }
}

/// The intervals and samples a scope keeps.
const SCOPE_INTERVALS: usize = 64;
const SCOPE_SAMPLES: usize = 512;

/// The light changes a lamp's trace keeps.
const TRACE: usize = 64;

/// Every lamp of one room, one agenda and the counts the Castle shows.
pub(crate) struct Lamps {
    circuit: Circuit,
    pub(super) source: Option<sheet::Source>,
    pub(super) lens: Lens,
    proposal: Option<Comparison>,
    review: Option<revision::Review>,
    guard: contacts::Guard,
    /// The timed half-period: the circuit's `τ ln 2` rounded to the millisecond, as the timed
    /// alternative proposes it.
    half_ns: u64,
    lamps: Vec<Lamp>,
    /// Sorted occurrence indices, updated at model switches. No scan of
    /// the other 255 timed lights when one circuit advances.
    active: Vec<usize>,
    agenda: Agenda,
    /// Agenda entries processed: due edges, and retired entries dropped at the head.
    events: u64,
    /// Integration steps the solver took for the lamps in detail.
    steps: u64,
    /// Where the lamps were last advanced to.
    at_ns: u64,
    /// The room's power accounting (12): a lamp in detail is an electrical load; a timed lamp's
    /// whole-cycle energy is counted once by the interval model the moment it takes over, and the
    /// electrical load leaves at the same moment.
    accounting: Accounting,
    /// Timer events still due at the last advance's instant ([`Lamps::advance_bounded`]).
    backlog: usize,
    /// Whether this installation can solve a circuit in detail. A room restored without one
    /// runs every copy on its timed light and refuses internal readings.
    solver: bool,
    /// The last `Measure cost` on this machine: the detailed and the timed run's median work.
    measured: Option<(lince_ailuros_project::fidelity::Cost, lince_ailuros_project::fidelity::Cost)>,
    /// Each timer event delivered, `(instant, lamp)`, in order: what a bounded run must repeat.
    #[cfg(test)]
    delivered: Vec<(u64, u32)>,
}

/// What one bounded advance reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reached {
    /// The instant the lamps stand at: every event at or before it delivered.
    pub(crate) at_ns: u64,
    /// Timer events due by the instant asked for and not yet delivered.
    pub(crate) backlog: usize,
    /// Light changes this batch.
    pub(crate) emitted: u64,
}

/// Timer events one wake of the room delivers at most: a burst of copies due at one instant is
/// taken in turns, the interface between them.
pub(crate) const BATCH: usize = 64;

/// Where the room's checkpoint is kept in the project (Package, `detail_reopen`).
pub(crate) const ROOM_PATH: &str = "experiments/room.json";
const ROOM_SCHEMA: &str = "ailuros.room/1";

/// The room saved mid-run: the simulated instant, and per copy its stable placement, its model
/// and phase, its pending deadline as time left, its inputs and its comparison. Nothing in it
/// names a screen, a library path on one machine or a running worker, and no live authority
/// travels: reopening starts nothing until `Resume room`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RoomCheckpoint {
    pub(crate) schema: String,
    /// The room's simulated instant when it was saved, ns of its own clock.
    pub(crate) at_ns: u64,
    /// The inputs of the room's shared definition ([`Lamps::inputs`] of a copy with no fork).
    pub(crate) room_inputs: String,
    pub(crate) source: Option<sheet::Source>,
    pub(super) lens: Lens,
    proposal: Option<Comparison>,
    /// Whether the room was pinned to the timed light.
    pub(crate) timed: bool,
    /// The shared definition, as its stable reference text.
    pub(crate) definition: Option<String>,
    pub(crate) copies: Vec<CopyState>,
}

/// One copy as a checkpoint keeps it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CopyState {
    /// Its placement, as its stable reference text (`ObjectRef::to_text`).
    pub(crate) placement: String,
    #[serde(default)]
    pub(crate) requests: Vec<super::detail::Request>,
    pub(crate) model: SavedModel,
    pub(crate) on: bool,
    pub(crate) edges: u64,
    /// How long it had run when saved, ns.
    pub(crate) ran_ns: u64,
    pub(crate) frozen: Option<bool>,
    lens: Lens,
    replay: Option<(Vec<u64>, usize)>,
    pub(crate) fork: Option<Fork>,
    pub(crate) comparison: Option<Comparison>,
    /// What its timing rested on when saved ([`Lamps::inputs`]).
    pub(crate) inputs: String,
    /// The revision its estimate waits to be rechecked against, if it does.
    pub(crate) awaiting: Option<String>,
    /// Its private transition count and whether it holds an override of its own.
    pub(crate) transitions: u32,
    pub(crate) overridden: bool,
    /// Whether its half-period was a builder's visible assumption.
    #[serde(default)]
    pub(crate) assumed: bool,
    /// Whether its timer ran as the terminal equivalent.
    #[serde(default)]
    pub(crate) equivalent: bool,
    /// The approved choice, apart from [`CopyState::model`], the model that ran on the machine
    /// that saved it.
    #[serde(default)]
    pub(crate) approved: Option<Approved>,
}

/// A copy's model and phase when saved.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "model", rename_all = "snake_case")]
pub(crate) enum SavedModel {
    /// Solved in detail: the capacitor's voltage and the trigger's output.
    Detailed { sense_v: f64, high: bool },
    /// The timed light: the time left to its pending edge.
    Timed { remaining_ns: u64 },
    Unpowered,
    Stopped,
}

impl RoomCheckpoint {
    pub(crate) fn read(bytes: &[u8]) -> Result<RoomCheckpoint, String> {
        let checkpoint: RoomCheckpoint = serde_json::from_slice(bytes)
            .map_err(|e| format!("{ROOM_PATH} does not read: {e}"))?;
        if checkpoint.schema != ROOM_SCHEMA {
            return Err(format!(
                "{ROOM_PATH} is {}, not {ROOM_SCHEMA}",
                checkpoint.schema
            ));
        }
        Ok(checkpoint)
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).expect("a checkpoint serializes");
        bytes.push(b'\n');
        bytes
    }

    /// What it holds, as a reader reads it.
    pub(crate) fn text(&self) -> String {
        let count = |want: fn(&SavedModel) -> bool| self.copies.iter().filter(|c| want(&c.model)).count();
        format!(
            "saved at {:.3} s of the room's clock · {} copy(ies): {} detailed, {} timed, {} \
             unpowered, {} stopped · nothing runs until Resume room",
            self.at_ns as f64 / 1e9,
            self.copies.len(),
            count(|m| matches!(m, SavedModel::Detailed { .. })),
            count(|m| matches!(m, SavedModel::Timed { .. })),
            count(|m| matches!(m, SavedModel::Unpowered)),
            count(|m| matches!(m, SavedModel::Stopped)),
        )
    }
}

impl Lamps {
    /// The room at `at`, as a checkpoint: every copy advanced to that instant first. `placements`
    /// and `state` are the room's, in the lamps' order.
    pub(crate) fn checkpoint(
        &mut self,
        at: u64,
        definition: Option<String>,
        timed: bool,
        placements: &[(String, u32, bool)],
    ) -> Result<RoomCheckpoint, String> {
        self.advance(at)?;
        if placements.len() != self.lamps.len() {
            return Err(format!(
                "the room has {} placement(s) and {} lamp(s): nothing to save consistently",
                placements.len(),
                self.lamps.len()
            ));
        }
        let mut copies = Vec::with_capacity(self.lamps.len());
        for (index, (placement, transitions, overridden)) in placements.iter().enumerate() {
            let lamp = &self.lamps[index];
            let model = match &lamp.behavior {
                Behavior::Detailed { group, trigger, .. } => SavedModel::Detailed {
                    sense_v: group
                        .volts(SENSE)
                        .map_err(|e| format!("the capacitor cannot be read: {e:?}"))?,
                    high: trigger.output() == Some(Level::High),
                },
                Behavior::Timed { due_ns, .. } => SavedModel::Timed {
                    remaining_ns: due_ns.saturating_sub(at),
                },
                Behavior::Unpowered => SavedModel::Unpowered,
                Behavior::Stopped => SavedModel::Stopped,
            };
            copies.push(CopyState {
                placement: placement.clone(),
                requests: Vec::new(),
                model,
                on: lamp.on,
                edges: lamp.edges,
                ran_ns: lamp.previous_ns.saturating_add(at.saturating_sub(lamp.started_ns)),
                frozen: lamp.frozen,
                lens: lamp.lens.clone(),
                replay: lamp.replay.clone(),
                fork: lamp.fork.clone(),
                comparison: lamp.comparison.clone(),
                inputs: self.inputs(index),
                awaiting: self
                    .accounting
                    .awaiting(&Self::object(index))
                    .map(|r| r.0.clone()),
                transitions: *transitions,
                overridden: *overridden,
                assumed: lamp.assumed,
                equivalent: lamp.equivalent,
                approved: lamp.approved.or(match (&lamp.behavior, *overridden, timed) {
                    (Behavior::Detailed { .. }, true, _) => Some(Approved::Detailed),
                    (Behavior::Timed { .. }, true, _) => Some(Approved::Timed),
                    (Behavior::Unpowered | Behavior::Stopped, true, _) => None,
                    (_, false, true) => Some(Approved::Timed),
                    (_, false, false) => Some(Approved::Detailed),
                }),
            });
        }
        Ok(RoomCheckpoint {
            schema: ROOM_SCHEMA.to_owned(),
            at_ns: at,
            room_inputs: self.inputs_of_room(),
            source: self.source.clone(),
            lens: self.lens.clone(),
            proposal: self.proposal.clone(),
            timed,
            definition,
            copies,
        })
    }

    /// Whether this room can solve a copy in detail.
    pub(crate) fn solver(&self) -> bool {
        self.solver
    }

    /// A circuit or an internal reading asked of a room with no detailed solver.
    fn refuse_without_solver(&self) -> Result<(), String> {
        if self.solver {
            return Ok(());
        }
        Err("this room was resumed without a detailed solver: internal readings are \
             unavailable; the timed light, inspection and the saved comparison remain"
            .to_owned())
    }

    /// The inputs of the room's own definition.
    fn inputs_of_room(&self) -> String {
        revision::inputs(self.circuit, self.source.as_ref(), None)
    }

    /// The room `checkpoint` saved, resumed at `t0` of this run's clock: the simulated instant
    /// carries on from where it was saved, whatever wall time passed. Each copy comes back with
    /// its model, phase, pending deadline as time left, inputs and comparison; its next edge
    /// falls due once. `resolve` re-resolves a strip's fork from the project's materials now: a
    /// checkpoint whose inputs no longer match is refused whole, never half restored.
    ///
    /// Without a `solver` a copy saved in detail comes back on its timed light, its phase carried
    /// from its capacitor; inspection and the timed run stay available, and a request for an
    /// internal reading is denied.
    pub(crate) fn from_checkpoint(
        circuit: Circuit,
        checkpoint: &RoomCheckpoint,
        t0: u64,
        solver: bool,
        resolve: &dyn Fn(&Fork) -> Result<Fork, String>,
    ) -> Result<Lamps, String> {
        checkpoint.validate(circuit, t0)?;
        let mut lamps = Lamps::new(circuit);
        if checkpoint.source.as_ref().is_some_and(|s| s.circuit != circuit) {
            return Err("The saved lamp circuit changed".into());
        }
        lamps.source = checkpoint.source.clone();
        lamps.lens = checkpoint.lens.clone();
        if let Some(p) = &checkpoint.proposal {
            p.review()?;
            if p.inputs != lamps.inputs_of_room() || (p.accepted && p.timer_ns[0] != lamps.half_ns) {
                return Err("The saved timer belongs to another circuit".into());
            }
            lamps.proposal = Some(p.clone());
        }
        lamps.solver = solver;
        if checkpoint.room_inputs != lamps.inputs_of_room() {
            return Err(format!(
                "the checkpoint covers {}, and the room's definition is now {}: reset the room",
                checkpoint.room_inputs,
                lamps.inputs_of_room()
            ));
        }
        lamps.at_ns = t0;
        for (index, copy) in checkpoint.copies.iter().enumerate() {
            let fork = match &copy.fork {
                Some(fork) if fork.strip.is_some() => {
                    let now = resolve(fork).map_err(|why| {
                        format!("copy {}'s checkpoint cannot be restored: {why}", index + 1)
                    })?;
                    if now.material_digest != fork.material_digest || now.range_c != fork.range_c ||
                        (now.circuit.r1_ohms - fork.circuit.r1_ohms).abs()
                        > fork.circuit.r1_ohms * 1e-9
                    {
                        return Err(format!(
                            "copy {}'s checkpoint covers R1 {} Ω from {}; the project's material \
                             now gives {} Ω: the old checkpoint is rejected, reset the room",
                            index + 1,
                            fork.circuit.r1_ohms,
                            fork.revision,
                            now.circuit.r1_ohms
                        ));
                    }
                    Some(fork.clone())
                }
                other => other.clone(),
            };
            if let Some(approved) = &copy.comparison {
                approved.review()?;
            }
            let c = fork.as_ref().map_or(circuit, |f| f.circuit);
            // Saved timed on a machine without a solver but approved in detail: here, where the
            // circuit can run, it comes back in detail from its phase.
            let saved = match (&copy.model, copy.approved) {
                (SavedModel::Timed { remaining_ns }, Some(Approved::Detailed)) if solver => {
                    let elapsed = (c.half_ns() - *remaining_ns as f64).max(0.0);
                    SavedModel::Detailed {
                        sense_v: c.voltage_after(elapsed, copy.on),
                        high: copy.on,
                    }
                }
                (model, _) => model.clone(),
            };
            let behavior = match &saved {
                SavedModel::Detailed { .. } if !solver => Behavior::Stopped,
                SavedModel::Detailed { sense_v, high } => {
                    let (group, trigger) = c.group(*sense_v, *high, 13 + index as u64)?;
                    lamps.accounting.add_electrical(&Self::object(index));
                    Behavior::Detailed {
                        group: Box::new(group),
                        trigger: Box::new(trigger),
                        origin_ns: t0,
                    }
                }
                // Armed below, once the lamp holds its index.
                SavedModel::Timed { .. } => Behavior::Stopped,
                SavedModel::Unpowered => Behavior::Unpowered,
                SavedModel::Stopped => Behavior::Stopped,
            };
            lamps.lamps.push(Lamp {
                behavior,
                on: copy.on,
                edges: copy.edges,
                started_ns: t0,
                previous_ns: copy.ran_ns,
                generations: 0,
                frozen: copy.frozen,
                lens: copy.lens.clone(),
                trace: Vec::new(),
                replay: copy.replay.clone(),
                intervals: Vec::new(),
                samples: Vec::new(),
                fork,
                comparison: copy.comparison.clone(),
                previous: None,
                assumed: copy.assumed,
                equivalent: copy.equivalent,
                approved: (!solver && copy.approved == Some(Approved::Detailed))
                    .then_some(Approved::Detailed),
            });
            if lamps.inputs(index) != copy.inputs {
                return Err(format!(
                    "copy {}'s checkpoint covers {}, not {}: reset the room",
                    index + 1,
                    copy.inputs,
                    lamps.inputs(index)
                ));
            }
            let model = match &saved {
                SavedModel::Detailed { sense_v, high } if !solver => {
                    let remaining = c.remaining_ns(*sense_v, *high);
                    lamps.arm(index, t0.saturating_add((remaining.round() as u64).max(1)));
                    Model::Timed
                }
                SavedModel::Detailed { .. } => Model::Detailed,
                SavedModel::Timed { remaining_ns } => {
                    lamps.arm(index, t0.saturating_add(*remaining_ns));
                    Model::Timed
                }
                SavedModel::Unpowered => Model::Unpowered,
                SavedModel::Stopped => Model::Stopped,
            };
            if matches!(model, Model::Timed) {
                lamps.require_timer(Some(index))?;
            }
            lamps.mark(index, t0, model);
            if let Some(revision) = &copy.awaiting {
                lamps.accounting.expire(
                    &Self::object(index),
                    &lince_ailuros_project::RevisionId(revision.clone()),
                    format!(
                        "copy {}'s estimate was waiting for its recheck against {revision} when \
                         the room was saved",
                        index + 1
                    ),
                );
            }
            if matches!(lamps.lamps[index].behavior, Behavior::Timed { .. }) {
                lamps.interval_takes_over(index)?;
            }
        }
        Ok(lamps)
    }

    pub(crate) fn new(circuit: Circuit) -> Lamps {
        Lamps {
            circuit,
            source: None,
            lens: Lens::default(),
            proposal: None,
            review: None,
            guard: contacts::Guard::default(),
            half_ns: rounded_half(&circuit),
            lamps: Vec::new(),
            active: Vec::new(),
            agenda: Agenda::default(),
            events: 0,
            steps: 0,
            at_ns: 0,
            accounting: Accounting::new(),
            backlog: 0,
            solver: true,
            measured: None,
            #[cfg(test)]
            delivered: Vec::new(),
        }
    }

    /// The accounting's name for lamp `index`.
    fn object(index: usize) -> String {
        format!("copy {}", index + 1)
    }

    /// One whole cycle of this circuit, analytically ([`power::lamp_energy`]): the LED branch at
    /// `(5 V − 2 V) / R2` for one half-period, and C1 charged from 5/3 V to 10/3 V at the source.
    fn cycle_energy(&self, index: usize) -> lince_ailuros_project::objects::Quantity {
        let circuit = self.circuit_of(index);
        power::lamp_energy(
            1,
            RAIL,
            (RAIL - 2.0) / circuit.r2_ohms,
            self.half_of(index) as f64 / 1e9,
            circuit.c1_farads,
            LOWER,
            UPPER,
        )
    }

    /// Lamp `index`'s circuit: its fork's, or the room's.
    pub(crate) fn circuit_of(&self, index: usize) -> Circuit {
        self.lamps
            .get(index)
            .and_then(|l| l.fork.as_ref())
            .map_or(self.circuit, |f| f.circuit)
    }

    /// Lamp `index`'s timed half-period, ns.
    pub(crate) fn half_of(&self, index: usize) -> u64 {
        self.lamps
            .get(index)
            .and_then(|l| l.fork.as_ref())
            .map_or(self.half_ns, |f| f.half_ns)
    }

    /// The revision lamp `index`'s timing rests on.
    fn revision_of(&self, index: usize) -> String {
        self.lamps
            .get(index)
            .and_then(|l| l.fork.as_ref())
            .map_or_else(|| "the room's definition".to_owned(), |f| f.revision.clone())
    }

    /// What a comparison of lamp `index` covers: its three values and their revision.
    pub(crate) fn inputs(&self, index: usize) -> String {
        revision::inputs(
            self.circuit, self.source.as_ref(),
            self.lamps.get(index).and_then(|l| l.fork.as_ref())
        )
    }

    /// Lamp `index` takes its own timing part at `now`. A timed copy keeps its pending edge and
    /// takes the new half-period from the next; a copy in detail is solved on, its capacitor and
    /// output carried into the new circuit. Its estimate expires for it alone, and its earlier
    /// comparison no longer covers its inputs. Every other copy is left as it is.
    pub(crate) fn fork(&mut self, index: usize, now: u64, fork: Fork) -> Result<(), String> {
        if self.physical() && self.due(index).is_some() {
            return Err("Compare the new timing part under Review circuit revision before replacing a physical timer".into());
        }
        checkpoint::check_half(fork.circuit.half_ns())?;
        checkpoint::check_half(fork.half_ns as f64)?;
        self.advance(now)?;
        let lamp = self
            .lamps
            .get(index)
            .ok_or_else(|| format!("there is no lamp {}", index + 1))?;
        let rebuilt = match &lamp.behavior {
            Behavior::Detailed { group, trigger, .. } => {
                let sense = group
                    .volts(SENSE)
                    .map_err(|e| format!("the capacitor cannot be read: {e:?}"))?;
                let high = trigger.output() == Some(Level::High);
                Some(fork.circuit.group(sense, high, 13 + index as u64)?)
            }
            _ => None,
        };
        let reason = format!(
            "copy {}'s timing part is now {}: its earlier estimate rested on {}, so recheck its \
             period, charging contribution and applicable range before using a new one",
            index + 1,
            fork.revision,
            self.revision_of(index)
        );
        let to = lince_ailuros_project::RevisionId(fork.revision.clone());
        let lamp = &mut self.lamps[index];
        if let Some((group, trigger)) = rebuilt {
            lamp.behavior = Behavior::Detailed {
                group: Box::new(group),
                trigger: Box::new(trigger),
                origin_ns: now,
            };
        }
        let before = (lamp.fork.take(), lamp.comparison.clone());
        lamp.previous = Some(Box::new(before));
        lamp.assumed = false;
        lamp.fork = Some(fork);
        self.accounting.expire(&Self::object(index), &to, reason);
        Ok(())
    }

    /// `Recheck estimate`: lamp `index`'s period from its circuit against its timer, its charging
    /// contribution, and for a strip the temperature its property was accepted for; then its
    /// whole-cycle energy is counted once against its revision.
    pub(crate) fn recheck(&mut self, index: usize) -> Result<String, String> {
        let lamp = self
            .lamps
            .get(index)
            .ok_or_else(|| format!("there is no lamp {}", index + 1))?;
        if lamp.equivalent || !matches!(lamp.behavior, Behavior::Timed { .. }) {
            return Err(format!(
                "copy {} is not on the timed light: only the timed light's estimate is counted",
                index + 1
            ));
        }
        if let Some(((low, high), at)) = lamp.fork.as_ref().and_then(|f| f.range_c)
            && !(low..=high).contains(&at)
        {
            return Err(format!(
                "copy {} runs at {at} °C, outside the {low}–{high} °C its strip's property was \
                 accepted for",
                index + 1
            ));
        }
        let circuit = self.circuit_of(index);
        let half = self.half_of(index);
        let analytic = circuit.half_ns();
        if (half as f64 - analytic).abs() > 1e6 {
            return Err(format!(
                "copy {}'s timer half-period {} ms is not its circuit's {:.3} ms",
                index + 1,
                half as f64 / 1e6,
                analytic / 1e6
            ));
        }
        let period_s = 2.0 * half as f64 / 1e9;
        let charge_j = circuit.c1_farads * (UPPER - LOWER) * RAIL;
        let energy = self.cycle_energy(index);
        let per_cycle = energy.value;
        let basis = power::Basis {
            material: lince_ailuros_project::RevisionId(self.revision_of(index)),
            period_s,
            charge_j,
        };
        self.accounting
            .recheck(&Self::object(index), energy, basis)
            .map_err(|e| e.to_string())?;
        let cycles = (60.0 / period_s).floor();
        Ok(format!(
            "copy {} rechecked: period {period_s} s, charging {:.6} mJ per cycle, {:.6} mJ per \
             cycle in all; {cycles} complete cycles in a nominal minute give {:.4} J",
            index + 1,
            charge_j * 1e3,
            per_cycle * 1e3,
            cycles * per_cycle
        ))
    }

    /// `Compare behaviors`: lamp `index`'s detailed circuit and its timed light from the same
    /// start (on, capacitor at 5/3 V) over twenty light changes, edge by edge. Passes within
    /// 2 ms. Run apart from the room: nothing of it moves, and a failure leaves the copy's model
    /// as it was.
    pub(crate) fn compare(&mut self, index: usize) -> Result<Comparison, String> {
        self.fresh()?;
        if index >= self.lamps.len() {
            return Err(format!("there is no lamp {}", index + 1));
        }
        self.refuse_without_solver()?;
        let mut comparison = Comparison::measure(
            self.circuit_of(index),
            self.half_of(index),
            self.inputs(index),
        )?;
        if self.physical() && self.due(index).is_some() && self.basis_at(Some(index)).is_some() {
            if !comparison.passed {
                return Err("The new comparison failed. The previously accepted model is unchanged.".into());
            }
            comparison.accepted = true;
        }
        self.lamps[index].comparison = Some(comparison.clone());
        Ok(comparison)
    }

    /// `Accept comparison`: the timed light of lamp `index` is taken as verified for its light
    /// timing, only on a passed comparison that still covers its inputs.
    pub(crate) fn accept_comparison(&mut self, index: usize) -> Result<(), String> {
        self.fresh()?;
        let inputs = self.inputs(index);
        let lamp = self
            .lamps
            .get_mut(index)
            .ok_or_else(|| format!("there is no lamp {}", index + 1))?;
        match lamp.comparison.as_mut() {
            None => Err(format!("copy {} has no comparison: Compare behaviors first", index + 1)),
            Some(c) if c.inputs != inputs => Err(format!(
                "copy {}'s comparison is stale: it covers {}, and the copy now has {inputs}",
                index + 1,
                c.inputs
            )),
            Some(c) if !c.passed => Err(format!(
                "copy {}'s comparison failed ({} edge(s), worst {:.3} ms): the copy keeps its \
                 model and nothing else changes",
                index + 1,
                c.edges,
                c.worst_ns / 1e6
            )),
            Some(c) => {
                c.review()?;
                c.accepted = true;
                Ok(())
            }
        }
    }

    /// `Copy circuit`: lamp `index`'s timing part, and what its comparison says of it.
    pub(crate) fn fork_text(&self, index: usize) -> String {
        let Some(lamp) = self.lamps.get(index) else {
            return format!("there is no lamp {}", index + 1);
        };
        let part = match &lamp.fork {
            None => "the room's timing part".to_owned(),
            Some(f) => format!("its own timing part: {}", f.source),
        };
        let inputs = self.inputs(index);
        let comparison = match &lamp.comparison {
            None => "no comparison: its timed light is an assumption".to_owned(),
            Some(c) if c.inputs != inputs => format!(
                "comparison stale: it covers {}, not the inputs now",
                c.inputs
            ),
            Some(c) => format!(
                "comparison {} over {} edge(s), worst {:.3} ms{}",
                if c.passed { "passed" } else { "failed" },
                c.edges,
                c.worst_ns / 1e6,
                if c.accepted {
                    " · accepted: verified for light timing only"
                } else {
                    " · not accepted"
                }
            ),
        };
        let assumption = if lamp.assumed {
            " (a builder's rounded assumption, not verified; the comparison is kept apart)"
        } else {
            ""
        };
        let offers: Vec<&str> = self
            .offers(index)
            .into_iter()
            .map(|o| match o {
                OnExpiry::KeepOld => "Keep old revision",
                OnExpiry::Repeat => "Compare behaviors",
                OnExpiry::AssumeVisibly => "Continue with assumption",
            })
            .collect();
        let offers = if offers.is_empty() {
            String::new()
        } else {
            format!(" · offered: {}", offers.join(", "))
        };
        format!(
            "copy {} · {part} · {inputs} · half-period {} ms{assumption} · {comparison}{offers}",
            index + 1,
            self.half_of(index) as f64 / 1e6
        )
    }

    /// What lamp `index` may do about a comparison that no longer covers its inputs: keep the old
    /// revision (when it ran on another), repeat the comparison, or continue with the timed light
    /// as a visible assumption — light timing permits one. Nothing while the comparison covers
    /// them.
    pub(crate) fn offers(&self, index: usize) -> Vec<OnExpiry> {
        let Some(lamp) = self.lamps.get(index) else {
            return Vec::new();
        };
        match &lamp.comparison {
            Some(c) if c.inputs != self.inputs(index) => {
                let mut out = Vec::new();
                if lamp.previous.is_some() {
                    out.push(OnExpiry::KeepOld);
                }
                out.push(OnExpiry::Repeat);
                out.push(OnExpiry::AssumeVisibly);
                out
            }
            _ => Vec::new(),
        }
    }

    /// The terminal equivalent's supply current for lamp `index`, amperes: while lit, the LED
    /// branch at `(5 V − 2 V) / R2` and C1's charge through R1 spread over the half-cycle it
    /// takes; while dark, Q sinks C1's discharge and the supply delivers nothing.
    fn equivalent_amps(&self, index: usize, on: bool) -> f64 {
        if !on {
            return 0.0;
        }
        let c = self.circuit_of(index);
        let half_s = self.half_of(index) as f64 / 1e9;
        (RAIL - 2.0) / c.r2_ohms + c.c1_farads * (UPPER - LOWER) / half_s
    }

    /// `Use terminal equivalent` and `Use timed light`: lamp `index`'s timer runs as the terminal
    /// equivalent, a load drawing its current at the supply's terminals with no internal element,
    /// or as the light alone. A copy in detail takes the choice when it next goes timed.
    pub(crate) fn set_equivalent(&mut self, index: usize, on: bool) -> Result<(), String> {
        if self.due(index).is_some() { self.require_timer(Some(index))?; }
        let lamp = self
            .lamps
            .get_mut(index)
            .ok_or_else(|| format!("there is no lamp {}", index + 1))?;
        if lamp.equivalent == on {
            return Ok(());
        }
        lamp.equivalent = on;
        if matches!(lamp.behavior, Behavior::Timed { .. }) {
            let before=self.accounting.clone();
            self.accounting.release(&Self::object(index),on);
            if let Err(why)=self.interval_takes_over(index){
                self.lamps[index].equivalent=!on;
                self.accounting=before;
                return Err(why)
            }
            self.mark(index,self.at_ns,Model::Timed);
        }
        Ok(())
    }

    /// Whether lamp `index` runs as the terminal equivalent when timed.
    pub(crate) fn equivalent(&self, index: usize) -> bool {
        self.lamps.get(index).is_some_and(|l| l.equivalent)
    }

    /// The typed interface of each alternative lamp `index` can run (Fidelity line 37): the
    /// detailed circuit and the timed light, each with its ports, timing, conditions, error
    /// limits, provenance, state maps and measured cost. Neither is ranked above the other.
    pub(crate) fn interfaces(
        &self,
        index: usize,
    ) -> Result<Vec<lince_ailuros_project::fidelity::Interface>, String> {
        use lince_ailuros_project::fidelity::{Interface, Port};
        let lamp = self
            .lamps
            .get(index)
            .ok_or_else(|| format!("there is no lamp {}", index + 1))?;
        let c = self.circuit_of(index);
        let revision = self.revision_of(index);
        let values = format!(
            "R1 {} Ω, C1 {} µF, R2 {} Ω",
            c.r1_ohms,
            c.c1_farads * 1e6,
            c.r2_ohms
        );
        let supply = Port::new("supply", "V", "+ terminal above RET", Some("RET"));
        let light = Port::new("light", "1", "1 when lit", None);
        let verified = match &lamp.comparison {
            Some(k) if k.inputs == self.inputs(index) && k.accepted => format!(
                "verified for light timing by a comparison over {} edge(s), worst {:.3} ms \
                 (inputs {})",
                k.edges,
                k.worst_ns / 1e6,
                &k.digest[..12.min(k.digest.len())]
            ),
            Some(_) => "its comparison does not cover these inputs as accepted".to_owned(),
            None if lamp.assumed => "a builder's assumption".to_owned(),
            None => "not compared: an assumption".to_owned(),
        };
        let limits = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let detailed = Interface {
            alternative: "detailed-circuit".to_owned(),
            inputs: vec![supply.clone()],
            outputs: vec![
                light.clone(),
                Port::new("supply current", "A", "into the supply's + terminal", Some("RET")),
                Port::new("SENSE", "V", "above RET", Some("RET")),
            ],
            timing: format!(
                "continuous integration, each crossing located by the solver; woken every {} ms",
                TICK_NS / 1_000_000
            ),
            allowed: vec![
                format!("a {RAIL} V supply"),
                values.clone(),
                "this installation's solver present".to_owned(),
            ],
            error_limits: limits(&[
                ("light", "the located crossing, within 1 ms per half-cycle"),
                ("supply current", "the solver's tolerance"),
                ("SENSE", "the solver's tolerance"),
            ]),
            provenance: format!("the circuit of {revision}"),
            state_in: "from the timed light: SENSE rebuilt from the time left to the pending \
                       edge, the output level kept"
                .to_owned(),
            state_out: "to the timed light: the time left from SENSE and the output level"
                .to_owned(),
            cost: self.measured.map(|(d, _)| d),
        };
        let timed = Interface {
            alternative: "timed-light".to_owned(),
            inputs: vec![supply],
            outputs: vec![light],
            timing: format!(
                "events on the kernel agenda, half-period {} ms, 1 ns resolution",
                self.half_of(index) as f64 / 1e6
            ),
            allowed: vec![
                format!("a {RAIL} V supply, present or cut"),
                values,
                "steady operation: no startup, interrupted cycle or shared rail".to_owned(),
            ],
            error_limits: limits(&[("light", "2 ms after 20 edges against the circuit")]),
            provenance: format!("the half-period of {revision}, {verified}"),
            state_in: "from the circuit: the time left from SENSE and the output level".to_owned(),
            state_out: "to the circuit: SENSE rebuilt from the time left, the output level kept"
                .to_owned(),
            cost: self.measured.map(|(_, t)| t),
        };
        // Behavior line 64: the same revision's equivalent for its external terminals — the
        // timer, a checked kernel activity, with the current it draws, never a diode model.
        let equivalent = Interface {
            alternative: "terminal-equivalent".to_owned(),
            inputs: timed.inputs.clone(),
            outputs: vec![
                timed.outputs[0].clone(),
                Port::new("supply current", "A", "into the supply's + terminal", Some("RET")),
            ],
            timing: timed.timing.clone(),
            allowed: timed.allowed.clone(),
            error_limits: limits(&[
                ("light", "2 ms after 20 edges against the circuit"),
                (
                    "supply current",
                    "the R1 branch's swing about its mean while lit, under 0.1 mA; exact while dark",
                ),
            ]),
            provenance: format!(
                "the LED branch and C1's charge of {revision}, on the timed light's schedule"
            ),
            state_in: timed.state_in.clone(),
            state_out: timed.state_out.clone(),
            cost: self.measured.map(|(_, t)| t),
        };
        for interface in [&detailed, &timed, &equivalent] {
            interface.check().map_err(|e| e.to_string())?;
        }
        Ok(vec![detailed, timed, equivalent])
    }

    /// `Fit from trace`: lamp `index`'s timed light fitted to measured light changes. Only a fit
    /// that holds on the held-out intervals is adopted, as an equivalent verified for light timing
    /// alone; a failed fit changes nothing, and every other copy is left as it is.
    pub(crate) fn fit(&mut self, index: usize, now: u64, edges_ns: &[u64]) -> Result<Fit, String> {
        if index >= self.lamps.len() {
            return Err(format!("there is no lamp {}", index + 1));
        }
        let fit = fit_half(edges_ns)?;
        if fit.passed {
            let fork = Fork {
                circuit: self.circuit_of(index),
                half_ns: fit.half_ns,
                source: format!(
                    "half-period {} ms fitted on {} measured interval(s), validated on {} held \
                     out within {:.3} ms: an equivalent for light timing only",
                    fit.half_ns as f64 / 1e6,
                    fit.fitted_on,
                    fit.validated_on,
                    fit.worst_ns / 1e6
                ),
                revision: format!(
                    "fitted {} ms from {} measured edges",
                    fit.half_ns as f64 / 1e6,
                    edges_ns.len()
                ),
                range_c: None,
                strip: None,
                material_digest: None,
            };
            self.fork(index, now, fork)?;
        }
        Ok(fit)
    }

    /// `Keep old revision`: lamp `index` goes back to the timing part it ran on before its last
    /// fork, with the comparison that covered it, which covers it again. Its estimate is
    /// rechecked against that revision before it counts.
    pub(crate) fn keep_old(&mut self, index: usize, now: u64) -> Result<(), String> {
        let previous = self
            .lamps
            .get_mut(index)
            .ok_or_else(|| format!("there is no lamp {}", index + 1))?
            .previous
            .take()
            .ok_or_else(|| format!("copy {} has no earlier revision to keep", index + 1))?;
        let (fork, comparison) = *previous;
        let target = match fork {
            Some(fork) => fork,
            None => {
                let circuit = self.circuit;
                Fork {
                    circuit,
                    half_ns: self.half_ns,
                    source: "the room's timing part".to_owned(),
                    revision: "the room's definition".to_owned(),
                    range_c: None,
                    strip: None,
                    material_digest: None,
                }
            }
        };
        let room = target.revision == "the room's definition";
        self.fork(index, now, target)?;
        let lamp = &mut self.lamps[index];
        lamp.previous = None;
        if room {
            lamp.fork = None;
        }
        lamp.comparison = comparison;
        Ok(())
    }

    /// `Continue with assumption`: lamp `index` keeps its timed light with the half-period the
    /// builder typed, rounded as they choose, as a visible assumption. The comparison stays as it
    /// was, apart; the setting stays editable, and the estimate still waits for a recheck.
    pub(crate) fn assume(&mut self, index: usize, now: u64, half_ms: f64) -> Result<(), String> {
        if self.physical() {
            return Err("A physical comparison cannot be replaced with an assumed period".into());
        }
        checkpoint::check_half(half_ms * 1e6)?;
        if !self.offers(index).contains(&OnExpiry::AssumeVisibly) {
            return Err(format!(
                "copy {}'s comparison covers its inputs: there is nothing to assume",
                index + 1
            ));
        }
        self.advance(now)?;
        let circuit = self.circuit_of(index);
        let lamp = &mut self.lamps[index];
        let fork = lamp.fork.get_or_insert_with(|| Fork {
            circuit,
            half_ns: 0,
            source: "the room's timing part".to_owned(),
            revision: "the room's definition".to_owned(),
            range_c: None,
            strip: None,
            material_digest: None,
        });
        fork.half_ns = (half_ms * 1e6).round() as u64;
        lamp.assumed = true;
        Ok(())
    }

    /// The interval model takes lamp `index` over: its cycle energy counted once, its electrical
    /// load removed.
    fn interval_takes_over(&mut self, index: usize) -> Result<(), String> {
        // The terminal equivalent is a load at the terminals: its current is drawn, not
        // estimated, so it stays one electrical load and nothing is counted besides.
        if self.lamps.get(index).is_some_and(|l| l.equivalent) {
            self.accounting.release(&Self::object(index), true);
            return Ok(());
        }
        // An estimate waiting for its recheck is not replaced silently; the detailed load still
        // leaves, and nothing is counted for the copy until `Recheck estimate`.
        if self.accounting.awaiting(&Self::object(index)).is_some() {
            self.accounting.release(&Self::object(index), false);
            return Ok(());
        }
        let energy = self.cycle_energy(index);
        self.accounting
            .adopt_interval(&Self::object(index), energy)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// The room's accounting, as `Lamp power` reads it: loads in detail, estimates counted once.
    pub(crate) fn accounting(&self) -> &Accounting {
        &self.accounting
    }

    /// What can be said of lamp `index`'s power, question by question: whole-cycle energy from
    /// the interval model of a timed lamp, the circuit's own demand for a lamp in detail, and for
    /// a question the interval model cannot answer, the model it would need. Never a zero for a
    /// missing answer.
    pub(crate) fn power_text(&self, index: usize) -> String {
        let object = Self::object(index);
        match self.lamps.get(index).map(|l| &l.behavior) {
            None => format!("there is no lamp {}", index + 1),
            Some(Behavior::Unpowered) => format!("{object} · unpowered · nothing counted · 0 mA"),
            Some(Behavior::Stopped) => format!("{object} · stopped · nothing counted, nothing solved"),
            Some(Behavior::Detailed { .. }) => format!(
                "{object} · detailed circuit, counted as an electrical load · battery {:.3} mA now · \
                 no interval estimate counted",
                self.supply_amps(index).unwrap_or(f64::NAN) * 1e3
            ),
            Some(Behavior::Timed { .. }) if self.equivalent(index) => format!(
                "{object} · terminal equivalent, counted as an electrical load · battery {:.3} mA \
                 now · no interval estimate counted",
                self.supply_amps(index).unwrap_or(f64::NAN) * 1e3
            ),
            Some(Behavior::Timed { .. }) => {
                let answers: Vec<String> = [
                    ("cycle energy", Question::CycleEnergy),
                    ("startup", Question::Startup),
                    ("interrupted cycle", Question::InterruptedCycle),
                    ("peak demand", Question::PeakDemand),
                    ("shared rail", Question::SharedRail),
                ]
                .into_iter()
                .map(|(name, question)| match self.accounting.ask(&object, question) {
                    Ok(q) => format!("{name} {:.6} mJ per cycle, counted once", q.value * 1e3),
                    Err(e) => format!("{name}: {e}"),
                })
                .collect();
                format!("{object} · timed light · {}", answers.join(" · "))
            }
        }
    }

    /// A new lamp in detail at `now`: Q high and the capacitor at 5/3 V, so it begins on.
    pub(crate) fn add(&mut self, now: u64) -> Result<usize, String> {
        self.refuse_without_solver()?;
        let index = self.lamps.len();
        budget::admit(index + 1, self.solvers() + 1, budget::allowance())?;
        let (group, trigger) = self.circuit.group(LOWER, true, 13 + index as u64)?;
        self.accounting.add_electrical(&Self::object(index));
        self.lamps.push(Lamp {
            behavior: Behavior::Detailed {
                group: Box::new(group),
                trigger: Box::new(trigger),
                origin_ns: now,
            },
            on: true,
            edges: 0,
            started_ns: now,
            previous_ns: 0,
            generations: 0,
            frozen: None,
            lens: self.lens.clone(),
            trace: Vec::new(),
            replay: None,
            intervals: Vec::new(),
            samples: Vec::new(),
            fork: None,
            comparison: self.proposal.clone(),
            previous: None,
            assumed: false,
            equivalent: false,
            approved: None,
        });
        self.mark(index, now, Model::Detailed);
        Ok(index)
    }

    /// Lamp `index`'s scope starts a new interval at `at` under `model`.
    fn mark(&mut self, index: usize, at: u64, model: Model) {
        let Some(lamp) = self.lamps.get_mut(index) else {
            return;
        };
        let detailed = matches!(lamp.behavior, Behavior::Detailed { .. });
        debug_assert_eq!(model == Model::Detailed, detailed);
        match (self.active.binary_search(&index), detailed) {
            (Err(at), true) => self.active.insert(at, index),
            (Ok(at), false) => { self.active.remove(at); }
            _ => {}
        }
        let model=if model==Model::Timed && lamp.equivalent {Model::Equivalent}else{model};
        if lamp.intervals.last().map(|(_, m)| *m) == Some(model) {
            return;
        }
        if lamp.intervals.len() == SCOPE_INTERVALS {
            lamp.intervals.remove(0);
        }
        lamp.intervals.push((at, model));
    }

    /// `Lamp scope`: each interval of lamp `index` with its active model, the current where it
    /// was solved and why not elsewhere, and its light changes throughout. A current trace that
    /// resumes after an interval without one starts at its first newly solved sample, and the gap
    /// is said, never bridged.
    pub(crate) fn scope_text(&self, index: usize) -> String {
        let Some(lamp) = self.lamps.get(index) else {
            return format!("there is no lamp {}", index + 1);
        };
        let s = |ns: u64| format!("{:.3}", ns as f64 / 1e9);
        let mut parts = Vec::new();
        let mut gap_from: Option<u64> = None;
        for (i, (start, model)) in lamp.intervals.iter().enumerate() {
            let end = lamp
                .intervals
                .get(i + 1)
                .map_or(self.at_ns, |(next, _)| *next);
            let open = i + 1 == lamp.intervals.len();
            let edges = lamp
                .trace
                .iter()
                .filter(|t| **t >= *start && (open || **t < end))
                .count();
            let span = if open {
                format!("{} s on", s(*start))
            } else {
                format!("{}–{} s", s(*start), s(end))
            };
            let current = match model.unavailable() {
                Some(why) => {
                    gap_from.get_or_insert(*start);
                    why.to_owned()
                }
                None => {
                    let within: Vec<&(u64, f64)> = lamp
                        .samples
                        .iter()
                        .filter(|(t, _)| *t > *start && (open || *t <= end))
                        .collect();
                    let first = within.first().map(|(t, _)| *t);
                    let resumed = match (gap_from.take(), first) {
                        (Some(gap), Some(at)) => format!(
                            " · resumed at the first newly solved sample, {} s; no current from \
                             {} s to {} s",
                            s(at),
                            s(gap),
                            s(*start)
                        ),
                        (Some(gap), None) => format!(
                            " · no sample solved yet; no current from {} s",
                            s(gap)
                        ),
                        _ => String::new(),
                    };
                    let peak = within.iter().map(|(_, a)| *a).fold(0.0_f64, f64::max);
                    format!(
                        "current {} sample(s), peak {:.3} mA{resumed}",
                        within.len(),
                        peak * 1e3
                    )
                }
            };
            parts.push(format!(
                "{span} {} · {current} · {edges} light change(s)",
                model.name()
            ));
        }
        format!("copy {} · {}", index + 1, parts.join(" | "))
    }

    /// A new lamp on the timed behavior at `now`: on, with its first edge one half-period later.
    pub(crate) fn add_timed(&mut self, now: u64) -> usize {
        let index = self.lamps.len();
        self.lamps.push(Lamp {
            behavior: Behavior::Timed {
                due_ns: now,
                generation: 0,
            },
            on: true,
            edges: 0,
            started_ns: now,
            previous_ns: 0,
            generations: 0,
            frozen: None,
            lens: self.lens.clone(),
            trace: Vec::new(),
            replay: None,
            intervals: Vec::new(),
            samples: Vec::new(),
            fork: None,
            comparison: self.proposal.clone(),
            previous: None,
            assumed: false,
            equivalent: false,
            approved: None,
        });
        self.arm(index, now.saturating_add(self.half_ns));
        self.mark(index, now, Model::Timed);
        // A copy placed timed is the interval model's from its start: counted once, no load.
        self.accounting.release(&Self::object(index), false);
        let _ = self.interval_takes_over(index);
        index
    }

    /// One placement has one simulation instant. Building an electrical
    /// group takes wall time, which must not stagger the copies' phases.
    pub(crate) fn place_batch(&mut self, now: u64, timed: bool, count: u64) -> Result<(), String> {
        let before = self.len();
        for _ in 0..count {
            if let Err(why) = self.place_at(now, timed) {
                self.retire_from(before);
                return Err(why);
            }
        }
        Ok(())
    }

    /// One more lamp for a copy placed at `now`: timed when the room's behavior is pinned to the
    /// timed light, and in detail otherwise.
    pub(crate) fn place_at(&mut self, now: u64, timed: bool) -> Result<usize, String> {
        if timed {
            self.require_timer(None)?;
            Ok(self.add_timed(now))
        } else {
            self.add(now)
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.lamps.len()
    }

    /// The lamps from `len` on go, for copies that were never placed (a later lamp or the scene
    /// edit was refused). Reusing a slot must not inherit an old deadline
    /// or a retired generation number.
    pub(crate) fn retire_from(&mut self, len: usize) {
        if len >= self.lamps.len() {
            return;
        }
        self.agenda.discard_timers_from(len as u32);
        self.active.truncate(self.active.partition_point(|&i| i < len));
        for index in len..self.lamps.len() {
            self.accounting.release(&Self::object(index), false);
        }
        self.lamps.truncate(len);
    }

    /// Lamps solved in detail: one electrical group each.
    pub(crate) fn solvers(&self) -> usize {
        self.active.len()
    }

    /// Whether lamp `index` is solved in detail.
    pub(crate) fn detailed(&self, index: usize) -> Option<bool> {
        self.lamps
            .get(index)
            .map(|l| matches!(l.behavior, Behavior::Detailed { .. }))
    }

    pub(crate) fn edges(&self, index: usize) -> Option<u64> {
        self.lamps.get(index).map(|l| l.edges)
    }

    pub(crate) fn total_edges(&self) -> u64 {
        self.lamps.iter().map(|l| l.edges).fold(0, u64::saturating_add)
    }

    pub(crate) fn on(&self, index: usize) -> Option<bool> {
        self.lamps.get(index).map(|l| l.on)
    }

    pub(crate) fn events(&self) -> u64 {
        self.events
    }

    pub(crate) fn steps(&self) -> u64 {
        self.steps
    }

    /// Timers with an edge still pending; a retired generation is not one of them.
    pub(crate) fn live_timers(&self) -> u64 {
        self.agenda.generations().live
    }

    /// Timer generations retired when a solver took a lamp over.
    #[cfg(test)]
    pub(crate) fn cancelled_timers(&self) -> u64 {
        self.agenda.generations().cancelled
    }

    pub(crate) fn at_ns(&self) -> u64 {
        self.at_ns
    }

    /// How long the room has run: from the first copy's start to the last advance.
    pub(crate) fn elapsed_ns(&self) -> u64 {
        self.lamps
            .first()
            .map_or(0, |l| l.previous_ns.saturating_add(self.at_ns.saturating_sub(l.started_ns)))
    }

    /// The capacitor's voltage of a lamp in detail.
    pub(crate) fn sense(&self, index: usize) -> Option<f64> {
        match &self.lamps.get(index)?.behavior {
            Behavior::Detailed { group, .. } => group.volts(SENSE).ok(),
            Behavior::Timed { .. } | Behavior::Unpowered | Behavior::Stopped => None,
        }
    }

    /// The battery's demand of a lamp in detail, amperes: the trigger's supply is the only
    /// high-side path, so R1's current is counted once beside the LED's.
    pub(crate) fn supply_amps(&self, index: usize) -> Option<f64> {
        let lamp = self.lamps.get(index)?;
        match &lamp.behavior {
            Behavior::Detailed { group, .. } => group.amps(BATTERY).ok().map(f64::abs),
            Behavior::Timed { .. } if lamp.equivalent => Some(self.equivalent_amps(index, lamp.on)),
            Behavior::Timed { .. } | Behavior::Stopped => None,
            // No supply, no demand: the one electrical figure an unpowered lamp states exactly.
            Behavior::Unpowered => Some(0.0),
        }
    }

    /// A request for the internal current of lamp `index`: the battery's demand, which only the
    /// circuit holds. A timed lamp keeps its light, its phase and its next edge and nothing
    /// electrical, so the request is refused — never answered with a guess — until the circuit
    /// is active for that copy (13, `divider_equivalent`: "a closed timed lamp also refuses a
    /// request for internal current until the circuit is active").
    pub(crate) fn internal_current(&self, index: usize) -> Result<f64, String> {
        let lamp = self
            .lamps
            .get(index)
            .ok_or_else(|| format!("there is no lamp copy {}", index + 1))?;
        match &lamp.behavior {
            Behavior::Detailed { group, .. } => group
                .amps(BATTERY)
                .map(f64::abs)
                .map_err(|e| format!("the lamp circuit cannot be read: {e:?}")),
            Behavior::Unpowered => Ok(0.0),
            Behavior::Stopped => Err(format!(
                "copy {} is stopped: nothing is solved, so its current is unavailable until Start",
                index + 1
            )),
            Behavior::Timed { .. } => Err(format!(
                "copy {} runs as a timed light, which holds its light, phase and next edge but no \
                 current: the internal current is refused until its circuit is active (Run in \
                 detail)",
                index + 1
            )),
        }
    }

    /// The last real threshold crossing under the current detailed solver.
    pub(crate) fn crossing(&self, index: usize) -> Option<u64> {
        let lamp = self.lamps.get(index)?;
        let Behavior::Detailed { origin_ns, .. } = &lamp.behavior else { return None };
        lamp.trace.last().copied().filter(|t| *t > *origin_ns)
    }

    pub(crate) fn nominal(&self) -> Circuit {
        self.circuit
    }

    /// When the next light change of lamp `index` is due, for a timed lamp.
    pub(crate) fn due(&self, index: usize) -> Option<u64> {
        match self.lamps.get(index)?.behavior {
            Behavior::Timed { due_ns, .. } => Some(due_ns),
            Behavior::Detailed { .. } | Behavior::Unpowered | Behavior::Stopped => None,
        }
    }

    /// How far lamp `index`'s next timed edge is from the uninterrupted timed schedule that
    /// started with it, ns: near zero when the phase continued, up to a half-period when it
    /// restarted.
    pub(crate) fn phase_error_ns(&self, index: usize) -> Option<f64> {
        let lamp = self.lamps.get(index)?;
        let Behavior::Timed { due_ns, .. } = lamp.behavior else {
            return None;
        };
        let expected =
            lamp.started_ns as f64 - lamp.previous_ns as f64
            + (lamp.edges as f64 + 1.) * self.half_of(index) as f64;
        Some((due_ns as f64 - expected).abs())
    }

    /// The earliest instant a timed lamp is due.
    pub(crate) fn next_due(&self) -> Option<u64> {
        if self.live_timers() == 0 {
            return None;
        }
        if let Some(head) = self.agenda.peek()
            && self.due(head.node as usize) == Some(head.stamp.time)
        {
            return Some(head.stamp.time);
        }
        // A cancelled edge at the head must not wake the room.
        self.lamps
            .iter()
            .filter_map(|l| match l.behavior {
                Behavior::Timed { due_ns, .. } => Some(due_ns),
                Behavior::Detailed { .. } | Behavior::Unpowered | Behavior::Stopped => None,
            })
            .min()
    }

    /// Arms lamp `index`'s timer at `due` with a fresh generation.
    fn arm(&mut self, index: usize, due: u64) {
        // Editing faster than simulated time advances must not grow the
        // queue forever. Leave a small batch to drain at normal speed.
        if self.agenda.len() >= self.lamps.len().saturating_add(budget::STALE) {
            self.agenda.compact_retired();
        }
        let lamp = &mut self.lamps[index];
        lamp.generations = lamp.generations.wrapping_add(1);
        let generation = lamp.generations;
        lamp.behavior = Behavior::Timed {
            due_ns: due,
            generation,
        };
        self.agenda.push(
            Stamp::new(due, 0, SOURCE),
            index as u32,
            Job::Fire {
                timer: TIMER,
                generation,
            },
            None,
        );
    }

    /// Every lamp advanced to `now`; the light changes emitted on the way.
    pub(crate) fn advance(&mut self, now: u64) -> Result<u64, String> {
        self.advance_bounded(now, usize::MAX).map(|r| r.emitted)
    }

    /// Commit only the time reached by the solver. In particular a rejected
    /// step must not move the clock used by Resume past a pending edge.
    fn advance_paused(
        &mut self,
        clock: &std::cell::Cell<Option<u64>>,
        requested: u64,
    ) -> Result<u64, String> {
        let advanced = self.advance(requested);
        clock.set(Some(self.at_ns()));
        advanced
    }

    /// As [`Lamps::advance`], delivering at most `budget` timer events (Fidelity,
    /// `detail_binding`). A batch that ends early stands at the last instant whose events were
    /// all delivered, never at `now`: the lamps in detail integrate only that far, and
    /// [`Reached::backlog`] counts what is still due. The next batch resumes from there, in the
    /// same order an unbounded advance takes.
    pub(crate) fn advance_bounded(&mut self, now: u64, budget: usize) -> Result<Reached, String> {
        self.advance_observed(now, budget, || {})
    }

    /// The comparison takes one thread clock reading at the boundary. The
    /// usual path has neither a clock read nor a counter inside either loop.
    fn advance_observed(
        &mut self,
        now: u64,
        budget: usize,
        after_timers: impl FnOnce(),
    ) -> Result<Reached, String> {
        if now < self.at_ns || now > u64::MAX - checkpoint::MAX_GAP {
            return Err("Advance to an ordered instant with room for another deadline".into());
        }
        if budget == 0 {
            return Err("a batch of no events makes no progress".to_owned());
        }
        let mut emitted = 0;
        let mut delivered = 0usize;
        let mut reached = now;
        let mut early = false;
        while let Some(head) = self.agenda.peek().copied() {
            if head.stamp.time > now {
                break;
            }
            if delivered == budget {
                // The head's instant is not all delivered: the clock stands just before it.
                reached = head.stamp.time.saturating_sub(1).max(self.at_ns);
                early = true;
                break;
            }
            let _ = self.agenda.pop();
            delivered += 1;
            self.events += 1;
            #[cfg(test)]
            self.delivered.push((head.stamp.time, head.node));
            let index = head.node as usize;
            let Job::Fire { generation, .. } = head.job else {
                continue;
            };
            let Some(lamp) = self.lamps.get_mut(index) else {
                continue;
            };
            // A retired or superseded generation is dropped here and changes nothing.
            let Behavior::Timed {
                due_ns,
                generation: live,
            } = lamp.behavior
            else {
                continue;
            };
            if live != generation || due_ns != head.stamp.time {
                continue;
            }
            lamp.on = !lamp.on;
            lamp.edges = lamp.edges.saturating_add(1);
            emitted += 1;
            if lamp.trace.len() == TRACE {
                lamp.trace.remove(0);
            }
            lamp.trace.push(due_ns);
            // A replayed trace sets the next interval; otherwise the timed half-period.
            let interval = match &mut lamp.replay {
                Some((intervals, next)) if !intervals.is_empty() => {
                    let interval = intervals[*next % intervals.len()];
                    *next = (*next + 1) % intervals.len();
                    interval
                }
                _ => lamp.fork.as_ref().map_or(self.half_ns, |f| f.half_ns),
            };
            let next = due_ns.checked_add(interval).filter(|n| *n > due_ns)
                .ok_or("The lamp timer cannot advance")?;
            lamp.behavior = Behavior::Timed {
                due_ns: next,
                generation,
            };
            self.agenda.push(
                Stamp::new(next, 0, SOURCE),
                head.node,
                Job::Fire {
                    timer: TIMER,
                    generation,
                },
                Some(head.id),
            );
        }
        after_timers();
        for &index in &self.active {
            let lamp = &mut self.lamps[index];
            let Behavior::Detailed {
                group,
                trigger,
                origin_ns,
            } = &mut lamp.behavior
            else {
                return Err(format!("Copy {} lost its active circuit", index + 1));
            };
            let target = reached.saturating_sub(*origin_ns);
            if group.time_ns() >= target {
                continue;
            }
            // The trigger switches on the next microstep of each crossing it locates; the
            // capacitor's charge carries.
            let run = trigger
                .run_to(group, target)
                .map_err(|e| format!("the lamp circuit stopped solving: {e:?}"))?;
            self.steps += run.steps;
            let mut crossings = 0u64;
            for edge in run.edges.iter().filter(|e| e.cause == Cause::Crossing) {
                crossings += 1;
                if lamp.trace.len() == TRACE {
                    lamp.trace.remove(0);
                }
                lamp.trace.push(origin_ns.saturating_add(edge.at_ns));
            }
            lamp.edges = lamp.edges.saturating_add(crossings);
            emitted += crossings;
            lamp.on = trigger::lit(
                group
                    .amps(LED)
                    .map_err(|e| format!("the LED cannot be read: {e:?}"))?,
            );
            // One newly solved sample of the battery's current, for the scope.
            if let Ok(amps) = group.amps(BATTERY) {
                if lamp.samples.len() == SCOPE_SAMPLES {
                    lamp.samples.remove(0);
                }
                lamp.samples.push((origin_ns.saturating_add(group.time_ns()), amps.abs()));
            }
        }
        self.at_ns = self.at_ns.max(reached);
        let backlog = if early {
            self.agenda.pending_through(now)
        } else {
            0
        };
        self.backlog = backlog;
        Ok(Reached {
            at_ns: self.at_ns,
            backlog,
            emitted,
        })
    }

    /// Timer events still due at the last advance's instant, left for the next batch.
    pub(crate) fn backlog(&self) -> usize {
        self.backlog
    }

    /// Lamp `index` goes timed at `now`, its next deadline derived from the capacitor's actual
    /// voltage. Its group is released. A lamp already timed is left as it is.
    pub(crate) fn time(&mut self, index: usize, now: u64) -> Result<(), String> {
        self.require_timer(Some(index))?;
        self.advance(now)?;
        let (sense, high) = match self.lamps.get(index).map(|l| &l.behavior) {
            Some(Behavior::Detailed { group, trigger, .. }) => (
                group
                    .volts(SENSE)
                    .map_err(|e| format!("the capacitor cannot be read: {e:?}"))?,
                trigger.output() == Some(Level::High),
            ),
            Some(Behavior::Timed { .. } | Behavior::Unpowered | Behavior::Stopped) => return Ok(()),
            None => return Err(format!("there is no lamp {}", index + 1)),
        };
        let remaining = self.circuit_of(index).remaining_ns(sense, high);
        let due=now.checked_add((remaining.round() as u64).max(1)).ok_or("The lamp deadline would overflow")?;
        self.interval_takes_over(index)?;
        self.lamps[index].on = high;
        self.arm(index, due);
        self.mark(index, now, Model::Timed);
        Ok(())
    }

    /// Lamp `index` goes into detail at `now`: the capacitor's voltage is rebuilt from the time
    /// spent in the current half-cycle and the timer's pending edge is retired. Returns the
    /// rebuilt voltage. A lamp already in detail is left as it is.
    pub(crate) fn detail(&mut self, index: usize, now: u64) -> Result<f64, String> {
        self.detail_unless(index, now, budget::allowance(), || false)
    }

    fn detail_unless(
        &mut self,
        index: usize,
        now: u64,
        available: usize,
        cancelled: impl FnOnce() -> bool,
    ) -> Result<f64, String> {
        self.refuse_without_solver()?;
        self.advance(now)?;
        let (due, generation, on) = match self.lamps.get(index) {
            Some(Lamp {
                behavior: Behavior::Timed { due_ns, generation },
                on,
                ..
            }) => (*due_ns, *generation, *on),
            Some(Lamp {
                behavior: Behavior::Unpowered,
                ..
            }) => {
                return Err(format!(
                    "copy {} has no power: restore its supply before running it in detail",
                    index + 1
                ));
            }
            Some(Lamp {
                behavior: Behavior::Stopped,
                ..
            }) => {
                return Err(format!(
                    "copy {} is stopped: Start it before running it in detail",
                    index + 1
                ));
            }
            Some(_) => {
                return self
                    .sense(index)
                    .ok_or_else(|| "the capacitor cannot be read".to_owned());
            }
            None => return Err(format!("there is no lamp {}", index + 1)),
        };
        budget::admit(self.len(), self.solvers() + 1, available)?;
        let remaining = due.saturating_sub(now) as f64;
        let circuit = self.circuit_of(index);
        // A pending edge armed on an earlier timing part can lie further off than this half-cycle.
        let elapsed = (circuit.half_ns() - remaining).max(0.0);
        let sense = circuit.voltage_after(elapsed, on);
        let (group, trigger) = circuit.group(sense, on, 13 + index as u64)?;
        if cancelled() {
            return Err(budget::CANCELLED.to_owned());
        }
        self.agenda.retire_timer(index as u32, TIMER, generation);
        // The circuit takes the lamp back: the interval estimate leaves, the load returns.
        self.accounting.release(&Self::object(index), true);
        self.lamps[index].replay = None;
        self.lamps[index].behavior = Behavior::Detailed {
            group: Box::new(group),
            trigger: Box::new(trigger),
            origin_ns: now,
        };
        self.mark(index, now, Model::Detailed);
        Ok(sense)
    }

    /// Lamp `index` loses its supply at `now`: it goes dark at once, its circuit is released or its
    /// pending edge retired, and nothing of it stays scheduled. Going dark is a light change.
    /// Every other lamp keeps its own state and schedule. An unpowered lamp stays as it is.
    pub(crate) fn cut(&mut self, index: usize, now: u64) -> Result<(), String> {
        self.advance(now)?;
        let lamp = self
            .lamps
            .get(index)
            .ok_or_else(|| format!("there is no lamp {}", index + 1))?;
        if let Behavior::Timed { generation, .. } = lamp.behavior {
            self.agenda.retire_timer(index as u32, TIMER, generation);
        }
        if matches!(lamp.behavior, Behavior::Unpowered) {
            return Ok(());
        }
        // No supply: neither a load nor an estimate stays counted for it.
        self.accounting.release(&Self::object(index), false);
        let lamp = &mut self.lamps[index];
        if lamp.on {
            lamp.edges = lamp.edges.saturating_add(1);
            if lamp.trace.len() >= TRACE {
                lamp.trace.remove(0);
            }
            lamp.trace.push(now);
        }
        lamp.on = false;
        lamp.replay = None;
        lamp.frozen = None;
        lamp.behavior = Behavior::Unpowered;
        self.mark(index, now, Model::Unpowered);
        Ok(())
    }

    /// Lamp `index`'s supply returns at `now`: like a lamp just powered, it comes on with its
    /// capacitor discharged to the lower threshold, on the timed light, its next edge one
    /// half-period later. A lamp that has power is left as it is.
    pub(crate) fn restore(&mut self, index: usize, now: u64) -> Result<(), String> {
        self.advance(now)?;
        match self.lamps.get(index).map(|l| &l.behavior) {
            Some(Behavior::Unpowered) => (),
            Some(_) => return Ok(()),
            None => return Err(format!("there is no lamp {}", index + 1)),
        }
        self.require_timer(Some(index))?;
        let lamp = &mut self.lamps[index];
        lamp.on = true;
        lamp.edges = lamp.edges.saturating_add(1);
        if lamp.trace.len() >= TRACE {
            lamp.trace.remove(0);
        }
        lamp.trace.push(now);
        self.arm(index, now.saturating_add(self.half_of(index)));
        self.mark(index, now, Model::Timed);
        self.interval_takes_over(index)
    }

    /// Whether lamp `index` has its supply.
    pub(crate) fn powered(&self, index: usize) -> Option<bool> {
        self.lamps
            .get(index)
            .map(|l| !matches!(l.behavior, Behavior::Unpowered))
    }

    /// `Stop`: lamp `index`'s behavior ends at `now`. Its light holds, its circuit or its pending
    /// edge is released, and nothing of it is counted or scheduled. Unlike a cut supply the light
    /// does not change; unlike Pause the room's clock runs on for every other copy.
    pub(crate) fn stop(&mut self, index: usize, now: u64) -> Result<(), String> {
        self.advance(now)?;
        let lamp = self
            .lamps
            .get(index)
            .ok_or_else(|| format!("there is no lamp {}", index + 1))?;
        match lamp.behavior {
            Behavior::Timed { generation, .. } => {
                self.agenda.retire_timer(index as u32, TIMER, generation);
            }
            Behavior::Unpowered => return Err("This copy has no supply. Use Restore power.".into()),
            Behavior::Stopped => return Ok(()),
            Behavior::Detailed { .. } => (),
        }
        self.accounting.release(&Self::object(index), false);
        let lamp = &mut self.lamps[index];
        lamp.behavior = Behavior::Stopped;
        lamp.replay = None;
        self.mark(index, now, Model::Stopped);
        Ok(())
    }

    /// `Start`: a stopped lamp runs the timed light again from `now`, its next edge one
    /// half-period later. Any other lamp is left as it is.
    pub(crate) fn start(&mut self, index: usize, now: u64) -> Result<(), String> {
        self.advance(now)?;
        match self.lamps.get(index).map(|l| &l.behavior) {
            Some(Behavior::Stopped) => (),
            Some(Behavior::Unpowered) => {
                return Err("This copy has no supply. Use Restore power.".into());
            }
            Some(Behavior::Detailed { .. }) => {
                return Err("This copy already runs the detailed circuit.".into());
            }
            Some(Behavior::Timed { .. }) => {
                return Err("This copy already runs the timed light.".into());
            }
            None => return Err(format!("there is no lamp {}", index + 1)),
        }
        self.require_timer(Some(index))?;
        self.arm(index, now.saturating_add(self.half_of(index)));
        self.mark(index, now, Model::Timed);
        self.interval_takes_over(index)
    }

    /// `Freeze light` and `Release light`: the output held at its present value, or following its
    /// behavior again. The behavior, its edges and its schedule run on underneath either way.
    pub(crate) fn freeze(&mut self, index: usize, hold: bool) -> Result<(), String> {
        let lamp = self
            .lamps
            .get_mut(index)
            .ok_or_else(|| format!("there is no lamp {}", index + 1))?;
        if hold {
            if matches!(lamp.behavior, Behavior::Stopped | Behavior::Unpowered) {
                return Err("Start the copy or restore power before freezing its light.".into());
            }
            // A second press leaves the original held sample alone.
            lamp.frozen.get_or_insert(lamp.on);
        } else {
            lamp.frozen = None;
        }
        Ok(())
    }

    /// The light lamp `index` shows: its frozen value, or its behavior's.
    pub(crate) fn shown(&self, index: usize) -> Option<bool> {
        self.lamps.get(index).map(|l| l.frozen.unwrap_or(l.on))
    }

    /// Whether lamp `index`'s output is frozen.
    pub(crate) fn frozen(&self, index: usize) -> Option<bool> {
        self.lamps.get(index).map(|l| l.frozen.is_some())
    }

    /// `Replay trace`: a timed lamp follows the intervals between its own recorded light changes,
    /// in order and over again, from its next edge; `Stop replay` returns it to the half-period.
    /// Refused without two recorded changes or for a lamp that is not timed.
    pub(crate) fn replay(&mut self, index: usize, on: bool) -> Result<usize, String> {
        if on && self.physical() {
            return Err("A replay has no comparison against the selected contacts. Use the accepted timer for this wiring.".into());
        }
        let lamp = self
            .lamps
            .get_mut(index)
            .ok_or_else(|| format!("there is no lamp {}", index + 1))?;
        if !on {
            lamp.replay = None;
            return Ok(0);
        }
        if !matches!(lamp.behavior, Behavior::Timed { .. }) {
            return Err(format!(
                "copy {} is not on the timed light: a trace replays on its timer",
                index + 1
            ));
        }
        let intervals: Vec<u64> = lamp.trace.windows(2).map(|p| p[1] - p[0]).collect();
        if intervals.iter().any(|d| !(1_000_000..=checkpoint::MAX_GAP).contains(d)) {
            return Err("Replay needs distinct changes between 1 ms and 60 s apart".into());
        }
        if intervals.is_empty() {
            return Err(format!(
                "copy {} has recorded fewer than two light changes: nothing to replay",
                index + 1
            ));
        }
        let n = intervals.len();
        lamp.replay = Some((intervals, 0));
        Ok(n)
    }

    /// Whether lamp `index` is stopped, and whether it replays a trace.
    pub(crate) fn stopped(&self, index: usize) -> Option<bool> {
        self.lamps
            .get(index)
            .map(|l| matches!(l.behavior, Behavior::Stopped))
    }

    pub(crate) fn replaying(&self, index: usize) -> Option<bool> {
        self.lamps.get(index).map(|l| l.replay.is_some())
    }
}

/// This thread's CPU time, ns: what simulating took, whatever else the machine was doing.
fn cpu_ns() -> u64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    (t.tv_sec as u64).saturating_mul(1_000_000_000) + t.tv_nsec as u64
}

/// One measured run of one lamp over the compared duration.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Run {
    /// Solver steps integrated.
    pub(crate) steps: u64,
    /// Timer events processed.
    pub(crate) events: u64,
    /// Light changes delivered.
    pub(crate) edges: u64,
    /// Observer ticks on which nothing was due and nothing changed.
    pub(crate) idle_ticks: u64,
    /// Simulation CPU time on this thread, ns. Rendering is not in it.
    pub(crate) cpu_ns: u64,
    /// The greatest number of solved circuits held at once.
    pub(crate) peak_solvers: usize,
    /// Greatest absolute departure of an emitted edge from its scheduled instant, ns.
    pub(crate) edge_error_ns: f64,
    /// Greatest error between adjacent edges, ns.
    pub(crate) interval_error_ns: f64,
}

/// Blink, "Cost": repeated detailed and timed runs of one lamp over the same simulated duration,
/// observed on the same fixed tick (the bench's own detail wake-up), and what stays behind after
/// repeated entry and return.
#[derive(Clone, Debug)]
pub(crate) struct Cost {
    pub(crate) detailed: Vec<Run>,
    pub(crate) timed: Vec<Run>,
    /// After `returns` entries into detail and returns to the timer on one lamp: solved circuits,
    /// live timers, queued agenda entries, counted estimates and electrical loads left behind.
    pub(crate) at_rest: (usize, u64, usize, usize, usize),
    pub(crate) returns: usize,
    /// The simulated duration of each run, ns, the last `idle_ns` of it with the lamp cut, so
    /// nothing is due.
    pub(crate) duration_ns: u64,
    pub(crate) idle_ns: u64,
}

impl Cost {
    fn median(runs: &[Run]) -> u64 {
        let mut cpu: Vec<u64> = runs.iter().map(|r| r.cpu_ns).collect();
        cpu.sort_unstable();
        cpu.get(cpu.len() / 2).copied().unwrap_or(0)
    }

    /// The median run of each alternative as [`lince_ailuros_project::fidelity::Cost`]: the work
    /// measured here. Memory was not measured; its fields stay at their default.
    pub(crate) fn medians(
        &self,
    ) -> (lince_ailuros_project::fidelity::Cost, lince_ailuros_project::fidelity::Cost) {
        let one = |runs: &[Run]| {
            let mut sorted = runs.to_vec();
            sorted.sort_by_key(|r| r.cpu_ns);
            let r = sorted.get(sorted.len() / 2).copied().unwrap_or_default();
            lince_ailuros_project::fidelity::Cost {
                solver_steps: r.steps,
                events: r.events,
                cpu_ns: r.cpu_ns,
                ..Default::default()
            }
        };
        (one(&self.detailed), one(&self.timed))
    }

    pub(crate) fn median_detailed_ns(&self) -> u64 {
        Self::median(&self.detailed)
    }

    pub(crate) fn median_timed_ns(&self) -> u64 {
        Self::median(&self.timed)
    }

    /// What the comparison found, for a reader, with the machine it ran on.
    pub(crate) fn text(&self) -> String {
        let line = |name: &str, runs: &[Run], median: u64| {
            let worst = runs.iter().map(|r| r.edge_error_ns).fold(0.0_f64, f64::max);
            let interval = runs.iter().map(|r| r.interval_error_ns).fold(0.0_f64, f64::max);
            let samples: Vec<_> = runs.iter().map(|r| r.cpu_ns).collect();
            let first = runs.first().copied();
            first.map_or_else(String::new, |r| {
                format!(
                    "{name}: median CPU {:.3} ms over {} run(s) · {} solver step(s) · {} event(s) \
                     · {} edge(s) · {} idle tick(s) · peak {} solved circuit(s) · worst edge \
                     error {:.3} ms · worst interval error {:.3} ms · CPU samples {samples:?} ns",
                    median as f64 / 1e6,
                    runs.len(),
                    r.steps,
                    r.events,
                    r.edges,
                    r.idle_ticks,
                    r.peak_solvers,
                    worst / 1e6,
                    interval / 1e6
                )
            })
        };
        let (solvers, live, queued, counted, loads) = self.at_rest;
        let equivalent = self.detailed.iter().zip(&self.timed).all(|(d, t)| {
            d.edges == t.edges
                && t.steps == 0
                && [d, t].iter().all(|run| {
                    run.edge_error_ns <= COMPARE_TOLERANCE_NS
                        && run.interval_error_ns <= 1e6
                })
        });
        let cheaper = if !equivalent {
            "incomparable output or timing"
        } else if self.median_timed_ns() < self.median_detailed_ns() {
            "timed is cheaper"
        } else {
            "timed is NOT cheaper"
        };
        format!(
            "{} s simulated, the last {} s unpowered with nothing due · {} · {} · {cheaper} · at \
             rest after {} entries and returns: {solvers} solved circuit(s), {live} live \
             timer(s), {queued} queued, {counted} estimate(s), {loads} load(s), no worker \
             threads · rendering not counted · machine {} {}, {} core(s)",
            self.duration_ns as f64 / 1e9,
            self.idle_ns as f64 / 1e9,
            line("detailed", &self.detailed, self.median_detailed_ns()),
            line("timed", &self.timed, self.median_timed_ns()),
            self.returns,
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::thread::available_parallelism().map_or(0, |n| n.get()),
        )
    }
}

/// Observe each edge once, before the supply cut can add its own unscheduled change.
/// Both versions use the same fixed tick and the same bounded trace.
#[derive(Default)]
struct Schedule {
    observed: u64,
    last: u64,
    worst_edge: f64,
    worst_interval: f64,
}

impl Schedule {
    fn observe(&mut self, lamps: &Lamps, index: usize) -> Result<(), String> {
        let lamp = &lamps.lamps[index];
        let unseen = lamp.edges - self.observed;
        if unseen > lamp.trace.len() as u64 {
            return Err("The lamp changed more often than the observer could record.".into());
        }
        let half = lamps.half_of(index) as f64;
        for &edge in &lamp.trace[lamp.trace.len() - unseen as usize..] {
            self.observed += 1;
            let interval = edge.checked_sub(self.last).ok_or("The lamp edges are out of order.")?;
            self.worst_interval = self.worst_interval.max((interval as f64 - half).abs());
            let expected = self.observed as f64 * half;
            self.worst_edge = self.worst_edge.max((edge as f64 - expected).abs());
            self.last = edge;
        }
        Ok(())
    }
}

/// One lamp of `circuit`, detailed or timed from 0, ticked every [`TICK_NS`] to `duration_ns`;
/// its supply cut `idle_ns` before the end so that stretch has nothing due.
fn one_run(circuit: Circuit, timed: bool, duration_ns: u64, idle_ns: u64) -> Result<Run, String> {
    let mut lamps = Lamps::new(circuit);
    let lamp = lamps.add(0)?;
    if timed {
        lamps.time(lamp, 0)?;
    }
    let cut_at = duration_ns.saturating_sub(idle_ns);
    let (mut idle_ticks, mut peak_solvers) = (0, lamps.solvers());
    let start = cpu_ns();
    let mut now = 0;
    let mut cut = false;
    let mut schedule = Schedule::default();
    while now < duration_ns {
        now = (now + TICK_NS).min(duration_ns);
        if !cut && now > cut_at {
            lamps.advance(cut_at)?;
            schedule.observe(&lamps, lamp)?;
            lamps.time(lamp, cut_at)?;
            peak_solvers = peak_solvers.max(lamps.solvers());
            lamps.cut(lamp, cut_at)?;
            cut = true;
        }
        let work = (lamps.events(), lamps.steps());
        if lamps.advance(now)? == 0 && (lamps.events(), lamps.steps()) == work {
            idle_ticks += 1;
        }
        if !cut {
            schedule.observe(&lamps, lamp)?;
        }
        peak_solvers = peak_solvers.max(lamps.solvers());
    }
    let cpu = cpu_ns().saturating_sub(start);
    Ok(Run {
        steps: lamps.steps(),
        events: lamps.events(),
        edges: lamps.total_edges(),
        idle_ticks,
        cpu_ns: cpu,
        peak_solvers,
        edge_error_ns: schedule.worst_edge,
        interval_error_ns: schedule.worst_interval,
    })
}

/// [`Cost`] over `repeats` runs of each behavior and `returns` entries and returns.
pub(crate) fn cost(
    circuit: Circuit,
    repeats: usize,
    duration_ns: u64,
    idle_ns: u64,
    returns: usize,
) -> Result<Cost, String> {
    let mut detailed = Vec::with_capacity(repeats);
    let mut timed = Vec::with_capacity(repeats);
    // Alternated, so neither behavior always runs on a warmer cache.
    for pair in 0..repeats {
        for is_timed in [pair % 2 == 1, pair % 2 == 0] {
            let run = one_run(circuit, is_timed, duration_ns, idle_ns)?;
            if is_timed {
                timed.push(run);
            } else {
                detailed.push(run);
            }
        }
    }
    let mut lamps = Lamps::new(circuit);
    let lamp = lamps.add(0)?;
    lamps.time(lamp, 0)?;
    let mut now = 0;
    for cycle in 0..returns {
        now += 100 * 1_000_000;
        lamps.advance(now)?;
        let on = lamps.on(lamp);
        lamps.detail(lamp, now)?;
        if lamps.on(lamp) != on || lamps.solvers() != 1 || lamps.live_timers() != 0
            || !lamps.accounting.counted().is_empty()
            || lamps.accounting.electrical_loads().len() != 1
        {
            return Err(format!("Entry {} lost the light or its single electrical load", cycle + 1));
        }
        now += 100 * 1_000_000;
        lamps.advance(now)?;
        let on = lamps.on(lamp);
        lamps.time(lamp, now)?;
        if lamps.on(lamp) != on || lamps.solvers() != 0 || lamps.live_timers() != 1
            || lamps.accounting.counted().len() != 1
            || !lamps.accounting.electrical_loads().is_empty()
        {
            return Err(format!("Return {} lost the light or its single interval estimate", cycle + 1));
        }
    }
    // A retired edge leaves the queue when its instant passes; a period later none is left.
    now += 2 * lamps.half_ns;
    lamps.advance(now)?;
    let at_rest = (
        lamps.solvers(),
        lamps.live_timers(),
        lamps.agenda.len(),
        lamps.accounting.counted().len(),
        lamps.accounting.electrical_loads().len(),
    );
    Ok(Cost {
        detailed,
        timed,
        at_rest,
        returns,
        duration_ns,
        idle_ns,
    })
}

/// `Measure cost`: the comparison on this machine, run on lamps of the room's circuit apart from
/// the room, so the room's own lamps are not touched.
pub(crate) fn measure_cost(shared: &Shared) -> Result<String, String> {
    let circuit = shared.work.lamps.borrow().circuit;
    let cost = cost(circuit, 5, 10_000_000_000, 1_750_000_000, 100)?;
    shared.work.lamps.borrow_mut().measured = Some(cost.medians());
    Ok(cost.text())
}

/// How often a lamp in detail is woken to integrate on, ns: a solver integrates continuously,
/// so it cannot sleep until its next edge the way a timer does.
const TICK_NS: u64 = 50_000_000;

/// The lamps' clock now: the program's clock less what pausing took out of it, or the instant it
/// was paused at.
pub(crate) fn now(shared: &Shared) -> u64 {
    match shared.work.paused_at.get() {
        Some(at) => at,
        None => (i128::from(lince_wire::now_ns()) - shared.work.behind_ns.get())
            .clamp(0, i128::from(u64::MAX)) as u64,
    }
}

/// A room decision cannot stand in for the selected copy's private inputs.
pub(crate) fn basis(w: &mut World, shared: &Shared, index: Option<usize>) -> Option<String> {
    sheet::current(w, shared).ok()?;
    let room = shared.work.lamps.borrow();
    revision::current_strips(&shared.session.borrow(), &room).ok()?;
    room.basis_at(index)
}

/// Freeze the clock at the last solved instant if the physical reference
/// was edited underneath it. The builder can still inspect every copy.
pub(super) fn watch(w: &mut World, shared: &Shared) {
    let Ok(mut lamps) = shared.work.lamps.try_borrow_mut() else { return };
    if lamps.fresh().is_err() {
        return;
    }
    let Ok(session) = shared.session.try_borrow() else { return };
    let hold = shared.work.detail.watch_studies(&session, &lamps);
    if let Some(why) = lamps.observe(&session).err().or(hold) {
        if lamps.len() > 0 {
            if shared.work.paused_at.get().is_none() {
                shared.work.paused_at.set(Some(lamps.at_ns));
            }
            if let Some(id) = shared.work.wake.take() { w.cancel_timer(id); }
            w.set(shared.work.paused, true);
        }
        w.notices.push(Arc::from(why));
    }
}

/// The lamps advanced to now, the counts written, and the next wake-up asked for.
pub(crate) fn run(w: &mut World, shared: &Rc<Shared>) {
    watch(w, shared);
    if shared.work.lamps.borrow().fresh().is_err() || shared.work.detail.studies_ready().is_err() {
        publish(w, shared);
        return;
    }
    let at = now(shared);
    // In batches: a burst due at one instant is taken in turns, and what is left wakes the room
    // again at once (`schedule` finds it due).
    let advanced = shared.work.lamps.borrow_mut().advance_bounded(at, BATCH);
    if let Err(why) = &advanced {
        shared.work.paused_at.set(Some(shared.work.lamps.borrow().at_ns()));
        w.set(shared.work.paused, true);
        w.notices.push(Arc::from(format!("The lamps stopped: {why}")));
    }
    let backlog = advanced.as_ref().map_or(0, |r| r.backlog);
    // An ordinary tick publishes in full. Only a burst with work
    // left after this batch needs to consult the display clock.
    let wall_ns = if backlog == 0 { 0 } else { lince_wire::time::real_ns() };
    let refresh = refresh_due(&shared.work.backlog_update, backlog, wall_ns);
    publish_batch(w, shared, refresh);
    if advanced.is_ok() {
        schedule(w, shared);
    } else if let Some(id) = shared.work.wake.take() {
        w.cancel_timer(id);
    }
}

/// Keep the first sign of a backlog, a bounded cadence while it lasts
/// and its final state. Only redraw requests use the monotonic wall clock.
/// Timers and observations still advance in their original batches.
fn refresh_due(last: &std::cell::Cell<Option<u64>>, backlog: usize, wall_ns: u64) -> bool {
    const FRAME_NS: u64 = 1_000_000_000 / 60;
    if backlog == 0 {
        last.set(None);
        return true;
    }
    if last.get().is_some_and(|at| wall_ns.saturating_sub(at) < FRAME_NS) {
        return false;
    }
    last.set(Some(wall_ns));
    true
}

/// `Active solvers` and `Edge count` written from what the lamps did.
pub(crate) fn publish(w: &mut World, shared: &Rc<Shared>) {
    shared.work.backlog_update.set(None);
    publish_batch(w, shared, true);
}

fn publish_batch(w: &mut World, shared: &Rc<Shared>, refresh: bool) {
    let (solvers, edges, progress) = {
        let lamps = shared.work.lamps.borrow();
        (
            lamps.solvers() as u32,
            lamps.total_edges(),
            lamps.events() + lamps.steps(),
        )
    };
    if w.peek(shared.work.solvers) != Some(solvers) {
        w.set(shared.work.solvers, solvers);
    }
    if w.peek(shared.work.edges) != Some(edges) {
        w.set(shared.work.edges, edges);
    }
    if !refresh {
        return;
    }
    if w.peek(shared.work.view_edges) != Some(edges) {
        w.set(shared.work.view_edges, edges);
    }
    if w.peek(shared.work.progress) != Some(progress) {
        w.set(shared.work.progress, progress);
    }
}

/// One wake-up: at the earliest due edge of a timed lamp, or a tick later while a lamp is in
/// detail. With nothing due and nothing solving, none, so a room at rest costs nothing.
fn schedule(w: &mut World, shared: &Rc<Shared>) {
    if let Some(id) = shared.work.wake.take() {
        w.cancel_timer(id);
    }
    if shared.work.paused_at.get().is_some() {
        return;
    }
    let at = now(shared);
    let next = {
        let lamps = shared.work.lamps.borrow();
        let due = lamps.next_due();
        if lamps.solvers() > 0 {
            let tick = at.saturating_add(TICK_NS);
            Some(due.map_or(tick, |d| d.min(tick)))
        } else {
            due
        }
    };
    let Some(next) = next else { return };
    // The work lands after the view that started it may have gone: the session owns its lamps, and
    // finds them again by its project.
    let project = shared.project.clone();
    let id = w.after(next.saturating_sub(at), move |w| {
        if let Some(shared) = super::shared_of(w, &project) {
            run(w, &shared);
        }
    });
    shared.work.wake.set(Some(id));
}

/// `Pause`: the lamps' clock stops where it is; nothing is due while it is stopped.
pub(crate) fn pause(w: &mut World, shared: &Rc<Shared>) -> Result<(), String> {
    let mut paused = Ok(());
    if shared.work.paused_at.get().is_none() {
        let at = now(shared);
        paused = shared.work.lamps.borrow_mut()
            .advance_paused(&shared.work.paused_at, at)
            .map(|_| ());
        publish(w, shared);
    }
    if let Some(id) = shared.work.wake.take() {
        w.cancel_timer(id);
    }
    w.set(shared.work.paused, true);
    shared.changed(w);
    paused
}

/// `Resume`: the lamps' clock goes on from the instant it was paused at.
pub(crate) fn resume(w: &mut World, shared: &Rc<Shared>) -> Result<(), String> {
    watch(w, shared);
    shared.work.detail.studies_ready()?;
    shared.work.lamps.borrow().fresh()?;
    if shared.work.lamps.borrow().physical() { sheet::current(w, shared)?; }
    if let Some(at) = shared.work.paused_at.take() {
        shared
            .work
            .behind_ns
            .set(i128::from(lince_wire::now_ns()) - i128::from(at));
    }
    w.set(shared.work.paused, false);
    run(w, shared);
    shared.changed(w);
    Ok(())
}

/// `Single step`: the paused lamps' clock moves `ns` on, and only what falls due in that interval
/// happens. A step that crosses no edge changes no count.
pub(crate) fn step(w: &mut World, shared: &Rc<Shared>, ns: u64) -> String {
    watch(w, shared);
    if let Err(why) = shared.work.detail.studies_ready() { return why }
    if let Err(why) = shared.work.lamps.borrow().fresh() { return why }
    if shared.work.paused_at.get().is_none()
        && let Err(why) = pause(w, shared)
    {
        return format!("The step stopped: {why}");
    }
    let from = now(shared);
    let to = from.saturating_add(ns);
    let before = shared.work.lamps.borrow().total_edges();
    let advanced = shared.work.lamps.borrow_mut().advance_paused(&shared.work.paused_at, to);
    publish(w, shared);
    shared.changed(w);
    match advanced {
        Ok(_) => format!(
            "Stepped the paused lamps {} ms, to {:.3} s: {} light change(s) fell due.",
            ns as f64 / 1e6,
            to as f64 / 1e9,
            shared.work.lamps.borrow().total_edges() - before
        ),
        Err(why) => format!("The step stopped: {why}"),
    }
}

/// Take the pending edge once, including all other changes due by its instant.
pub(crate) fn step_to_light(w: &mut World, shared: &Rc<Shared>, index: usize) -> Result<String, String> {
    watch(w, shared);
    shared.work.detail.studies_ready()?;
    shared.work.lamps.borrow().fresh()?;
    pause(w, shared)?;
    let at = now(shared);
    let (before, to) = {
        let lamps = shared.work.lamps.borrow();
        (lamps.edges(index).ok_or("Select a copy")?,
         lamps.due(index).ok_or("The selected copy has no pending timed edge")?)
    };
    let advanced = shared.work.lamps.borrow_mut().advance_paused(&shared.work.paused_at, to);
    publish(w, shared);
    shared.changed(w);
    let moved = advanced?;
    let after = shared.work.lamps.borrow().edges(index).ok_or("Copy no longer present")?;
    Ok(format!("Copy {} emitted {} change(s) at its saved deadline · {} ns elapsed · {moved} room change(s) · paused",
        index + 1, after.saturating_sub(before), to.saturating_sub(at)))
}

/// Every copy in `indices` goes timed now, its phase carried from its circuit.
pub(crate) fn time(w: &mut World, shared: &Rc<Shared>, indices: &[usize]) -> Result<(), String> {
    sheet::current(w, shared)?;
    for &index in indices {
        let lamps=shared.work.lamps.borrow();
        if index>=lamps.len(){return Err("Select an existing lamp".into())}
        lamps.require_timer(Some(index))?;
        super::detail::allowed(shared,index,lamps.equivalent(index))?;
    }
    let at = now(shared);
    let done = {
        let mut lamps = shared.work.lamps.borrow_mut();
        indices.iter().try_for_each(|i| lamps.time(*i, at))
    };
    run(w, shared);
    done
}

/// Copy `index` goes into detail now, its capacitor rebuilt from its phase; the rebuilt voltage.
pub(crate) fn detail(w: &mut World, shared: &Rc<Shared>, index: usize) -> Result<f64, String> {
    sheet::current(w, shared)?;
    let at = now(shared);
    let done = shared.work.lamps.borrow_mut().detail(index, at);
    run(w, shared);
    done
}

/// Copy `index` loses its supply now ([`Lamps::cut`]), or has it back ([`Lamps::restore`]).
pub(crate) fn power(w: &mut World, shared: &Rc<Shared>, index: usize, on: bool) -> Result<(), String> {
    if on && shared.work.lamps.borrow().powered(index)==Some(false) {
        sheet::current(w, shared)?;
        super::detail::allowed(shared,index,shared.work.lamps.borrow().equivalent(index))
            .map_err(|e|format!("{e}. Use Start in detail to restore the circuit."))?;
    }
    let at = now(shared);
    let done = {
        let mut lamps = shared.work.lamps.borrow_mut();
        if on { lamps.restore(index, at) } else { lamps.cut(index, at) }
    };
    run(w, shared);
    shared.changed(w);
    done
}

/// The five separate controls of one copy (Fidelity): run the substitute is `Use simpler
/// behavior`, pausing is the room's `Pause`; these are the other three. Each acts on copy `index`
/// alone, and the room runs on.
pub(crate) fn control(
    w: &mut World,
    shared: &Rc<Shared>,
    index: usize,
    action: &str,
) -> Result<String, String> {
    if matches!(action,"Use timed light"|"Use terminal equivalent"|"Start copy"|"Start in detail"|"Replay trace") {
        sheet::current(w, shared)?;
    }
    if matches!(action,"Use timed light"|"Use terminal equivalent") {
        super::detail::allowed(shared,index,action=="Use terminal equivalent")?;
    } else if action=="Start copy" && shared.work.lamps.borrow().stopped(index)==Some(true) {
        super::detail::allowed(shared,index,shared.work.lamps.borrow().equivalent(index))
            .map_err(|e|format!("{e}. Use Start in detail to restore the circuit."))?;
    }
    let at = now(shared);
    let said = {
        let mut lamps = shared.work.lamps.borrow_mut();
        let copy = index + 1;
        if matches!(action,"Use timed light"|"Use terminal equivalent") { lamps.advance(at)?; }
        let running_timer = lamps.due(index).is_some();
        match action {
            "Start in detail" => lamps.start_detailed(index,at).map(|()|format!("Copy {copy} restarted with the detailed circuit, charged to the lower threshold.")),
            "Stop copy" => lamps.stop(index, at).map(|()| {
                format!("Copy {copy} stopped: its light holds, nothing of it is solved or scheduled.")
            }),
            "Start copy" => lamps
                .start(index, at)
                .map(|()| format!("Copy {copy} runs the timed light again from now.")),
            "Freeze light" => lamps.freeze(index, true).map(|()| {
                format!("Copy {copy}'s light is frozen; its behavior runs on underneath.")
            }),
            "Release light" => lamps
                .freeze(index, false)
                .map(|()| format!("Copy {copy}'s light follows its behavior again.")),
            "Use terminal equivalent" => lamps.set_equivalent(index, true).map(|()| {
                if !running_timer {
                    return format!("Copy {copy} will use the terminal equivalent when its timer starts.");
                }
                format!(
                    "Copy {copy}'s timer runs as its terminal equivalent: the light and the \
                     current at its supply's terminals, one load, no internal element."
                )
            }),
            "Use timed light" => lamps.set_equivalent(index, false).map(|()| {
                if !running_timer {
                    return format!("Copy {copy} will supply light alone when its timer starts.");
                }
                format!("Copy {copy}'s timer supplies the light alone; its energy is estimated once.")
            }),
            "Replay trace" => lamps.replay(index, true).map(|n| {
                format!("Copy {copy} replays its last {n} recorded interval(s) from its next edge.")
            }),
            "Stop replay" if lamps.replaying(index) == Some(true) => lamps
                .replay(index, false)
                .map(|_| format!("Copy {copy} is back on its half-period.")),
            "Stop replay" => Err(format!("Copy {copy} is not replaying a trace.")),
            _ => Err(format!("Unknown lamp action {action}.")),
        }
    };
    if action == "Start in detail" && said.is_ok() {
        shared.work.detail.started_in_detail(index);
    }
    run(w, shared);
    shared.changed(w);
    said
}

/// A fork whose R1 is typed in Commodity: `144269.504`, `144269.504 Ω` or `144.269504 kΩ`.
/// Every other value of `base` is held.
pub(crate) fn typed_fork(text: &str, base: Circuit) -> Result<Fork, String> {
    let t = text.trim().trim_end_matches("ohm").trim_end_matches('Ω').trim();
    let (number, factor) = match t.strip_suffix('k') {
        Some(n) => (n.trim(), 1e3),
        None => (t, 1.),
    };
    let ohms = number
        .parse::<f64>()
        .map_err(|_| format!("{text:?} is no resistance: type ohms, such as 144269.504 Ω"))?
        * factor;
    if !(ohms.is_finite() && ohms > 0.) {
        return Err(format!("{text:?} is no positive resistance"));
    }
    let circuit = Circuit {
        r1_ohms: ohms,
        ..base
    };
    checkpoint::check_half(circuit.half_ns())?;
    Ok(Fork {
        circuit,
        half_ns: rounded_half(&circuit),
        source: format!("R1 typed as {ohms} Ω"),
        revision: format!("typed R1 {ohms} Ω"),
        range_c: None,
        strip: None,
        material_digest: None,
    })
}

/// The strip the Custom route makes R1 of: length, width and thickness, and the temperature it
/// runs at, as typed `10 mm, 1 mm, 10 µm, 20 °C` (the units may be left out in that order).
pub(crate) fn strip_dimensions(text: &str) -> Result<[f64; 4], String> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    let [l, wd, t, c] = parts[..] else {
        return Err(format!(
            "{text:?}: type length, width, thickness and temperature, such as 10 mm, 1 mm, \
             10 µm, 20 °C"
        ));
    };
    let number = |s: &str, unit: &str| -> Result<f64, String> {
        s.trim_end_matches(unit)
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("{s:?} is no number of {unit}"))
    };
    Ok([
        number(l, "mm")? * 1e-3,
        number(wd, "mm")? * 1e-3,
        number(t, "µm")? * 1e-6,
        number(c, "°C")?,
    ])
}

/// A fork whose R1 is resolved from a material revision in Custom (06, `material_to_light`):
/// the revision's accepted electrical conductivity at the strip's temperature, then
/// `R = L / (σ w t)` through [`lince_ecad::routing::Conductor`]. Every other value of `base` is
/// held. A temperature outside the property's accepted range is refused, never extrapolated.
pub(crate) fn strip_fork(
    library: &lince_specimen::properties::library::Library,
    material: &str,
    [length_m, width_m, thickness_m, celsius]: [f64; 4],
    base: Circuit,
) -> Result<Fork, String> {
    use lince_ecad::routing::{Conductor, extract};
    use lince_specimen::properties::library::Assigned;
    use lince_specimen::properties::material::query;
    use lince_specimen::properties::pack;
    let assigned = Assigned::parse(material)?;
    let revision = library
        .revision(&assigned)
        .ok_or_else(|| format!("the project holds no material {}", assigned.identity()))?;
    // The electrical property the revision accepted: a conductivity, else a resistivity.
    let (name, property) = ["electrical_conductivity", "electrical_resistivity"]
        .into_iter()
        .find_map(|name| revision.properties.get(name).map(|p| (name, p)))
        .ok_or_else(|| {
            format!(
                "{} states no electrical conductivity or resistivity: R1 cannot be obtained \
                 from it",
                assigned.identity()
            )
        })?;
    let kelvin = celsius + 273.15;
    let answer = query(revision, name, None, kelvin);
    let value = answer.value().ok_or_else(|| {
        answer
            .reason()
            .unwrap_or("no electrical property there")
            .to_owned()
    })?;
    // Typed by kind (06 line 26): a thermal unit is refused, a resistivity inverted, and zero or
    // invalid conductivity is no conductor at DC.
    let unit = property.unit.as_str();
    let typed = match (name, unit) {
        (_, "W/(m K)" | "W/m/K" | "W/(m·K)") => pack::Property::Conductivity {
            value,
            unit: unit.to_owned(),
        },
        ("electrical_conductivity", _) => pack::Property::ElectricalConductivity {
            value,
            unit: unit.to_owned(),
        },
        (_, "Ω·m" | "Ω m" | "ohm·m") => pack::Property::Resistivity {
            value,
            unit: "ohm m".to_owned(),
        },
        _ => pack::Property::Resistivity {
            value,
            unit: unit.to_owned(),
        },
    };
    let sigma = pack::electrical_conductivity_s_per_m(&typed)?;
    let rho = pack::resistivity_ohm_m(sigma)?;
    let resolved = Conductor {
        material: extract::Material {
            resistivity_ohm_m: rho,
            reference_c: celsius,
            alpha_per_k: 0.0,
        },
        source: assigned.identity(),
        length_m,
        width_m,
        thickness_m,
        celsius,
    }
    .resolve()?;
    let circuit = Circuit {
        r1_ohms: resolved.ohms,
        ..base
    };
    checkpoint::check_half(circuit.half_ns())?;
    let (low, high) = property.valid_k;
    Ok(Fork {
        circuit,
        half_ns: rounded_half(&circuit),
        source: format!(
            "R1 {:.3} Ω from {} at {sigma} S/m, {}",
            resolved.ohms, resolved.source, resolved.dimensions
        ),
        revision: assigned.identity(),
        range_c: Some(((low - 273.15, high - 273.15), celsius)),
        strip: Some([length_m, width_m, thickness_m, celsius]),
        material_digest: Some(lince_ailuros_project::session::sha256_hex(&revision.to_json())),
    })
}

/// `Fork timing part`, `Recheck estimate`, `Compare behaviors`, `Accept comparison`, `Keep old
/// revision` and `Continue with assumption` on lamp `index`, at the room's clock.
pub(crate) fn design(
    w: &mut World,
    shared: &Rc<Shared>,
    index: usize,
    action: &str,
    fork: Option<Fork>,
    half_ms: Option<f64>,
) -> Result<String, String> {
    if (action == "Fork from material" && shared.work.lamps.borrow().source.is_some())
        || (fork.is_some() && shared.work.lamps.borrow().physical()) {
        return revision::preview(w, shared, Some((index, fork.ok_or("Choose a timing part")?)));
    }
    if matches!(action, "Compare behaviors" | "Accept comparison" | "Recheck estimate") {
        sheet::current(w, shared)?;
        revision::current_strips(&shared.session.borrow(), &shared.work.lamps.borrow())?;
    }
    let at = now(shared);
    let said = {
        let mut lamps = shared.work.lamps.borrow_mut();
        let copy = index + 1;
        match (action, fork) {
            (_, Some(fork)) => {
                let half = fork.half_ns;
                lamps.fork(index, at, fork).map(|()| {
                    format!(
                        "Copy {copy} has its own timing part: half-period {} ms from its next \
                         edge. Its estimate and its comparison are stale; every other copy \
                         keeps its revision and schedule.",
                        half as f64 / 1e6
                    )
                })
            }
            ("Recheck estimate", None) => lamps.recheck(index),
            ("Keep old revision", None) => lamps.keep_old(index, at).map(|()| {
                format!(
                    "Copy {copy} is back on its earlier timing part, with the comparison that \
                     covers it; Recheck estimate before its energy counts."
                )
            }),
            ("Continue with assumption", None) => {
                let half = half_ms.ok_or("type the assumed half-period in ms")?;
                lamps.assume(index, at, half).map(|()| {
                    format!(
                        "Copy {copy} continues on a {half} ms half-period as a visible \
                         assumption; its comparison is kept apart, unchanged."
                    )
                })
            }
            ("Compare behaviors", None) => lamps.compare(index).map(|c| {
                format!(
                    "Copy {copy}: {} edge(s) compared, worst {:.3} ms — {}.",
                    c.edges,
                    c.worst_ns / 1e6,
                    if c.passed { "passed" } else { "failed; the copy keeps its model" }
                )
            }),
            (_, None) => lamps.accept_comparison(index).map(|()| {
                format!("Copy {copy}'s timed light is accepted: verified for light timing only.")
            }),
        }
    };
    run(w, shared);
    shared.changed(w);
    said
}

/// The room's placements in the lamps' order, each with its private transition count and
/// override, as a checkpoint keeps them.
fn placements_of(room: &super::Room) -> Vec<(String, u32, bool)> {
    room.placements
        .iter()
        .map(|placement| {
            let (transitions, overridden) = match &placement.key {
                lince_ailuros_project::objects::ObjectKey::Placement(slot) => room
                    .state
                    .get(&slot.to_string())
                    .copied()
                    .unwrap_or((0, false)),
                _ => (0, false),
            };
            (placement.to_text(), transitions, overridden)
        })
        .collect()
}

/// `Save room`: the room at the lamps' instant now, staged as [`ROOM_PATH`] in one guarded edit
/// (Undo takes it back); `Save` writes it with the project.
pub(crate) fn save_room(w: &mut World, shared: &Rc<Shared>) -> Result<String, String> {
    run(w, shared);
    shared.work.lamps.borrow().fresh()?;
    let at = now(shared);
    let mut checkpoint = {
        let room = shared.work.room.borrow();
        shared.work.lamps.borrow_mut().checkpoint(
            at,
            room.definition.as_ref().map(|d| d.to_text()),
            room.timed,
            &placements_of(&room),
        )?
    };
    let session=shared.session.borrow();
    for (i,copy) in checkpoint.copies.iter_mut().enumerate() {
        copy.requests=shared.work.detail.saved_requests(&session,i)?;
    }
    super::detail::Requests::read(&session,&checkpoint.copies)?.check(&shared.work.lamps.borrow())?;
    if let Some(source) = &checkpoint.source {
        source.current(&session)?;
        let room = shared.work.room.borrow();
        source.validate_room(&session, room.definition.as_ref(), &room.placements)?;
    }
    drop(session);
    publish(w, shared);
    revision::current_strips(&shared.session.borrow(), &shared.work.lamps.borrow())?;
    let text = checkpoint.text();
    super::power::stage(
        &mut shared.session.borrow_mut(),
        ROOM_PATH,
        checkpoint.write(),
        "Save room",
    )?;
    shared.changed(w);
    Ok(format!("Room saved to {ROOM_PATH}: {text}. Save the project to keep it."))
}

/// The checkpoint the project holds, if it reads.
pub(crate) fn saved_room(shared: &Shared) -> Option<Result<RoomCheckpoint, String>> {
    let session = shared.session.borrow();
    session.bytes_of(ROOM_PATH).map(RoomCheckpoint::read)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Restore { Run, Paused, TimedOnly, Review }

/// `Resume room` (and `Resume without solver`): the saved room comes back at this run's clock
/// and runs on. Every placement must resolve in the opened design and every input must still
/// match; otherwise nothing changes and `Reset room` is offered.
pub(crate) fn resume_room(
    w: &mut World,
    shared: &Rc<Shared>,
    mode: Restore,
) -> Result<String, String> {
    let solver = mode != Restore::TimedOnly;
    let paused = matches!(mode, Restore::Paused | Restore::Review);
    if shared.work.lamps.borrow().len() > 0 {
        return Err("the room already runs: Reset room to start over".to_owned());
    }
    let checkpoint = saved_room(shared)
        .ok_or_else(|| format!("the project holds no {ROOM_PATH}: there is no room to resume"))??;
    let (definition, placements) = {
        use lince_ailuros_project::objects::ObjectRef;
        let session = shared.session.borrow();
        let read = |text: &str| -> Result<ObjectRef, String> {
            let object = ObjectRef::from_text(text).map_err(|e| e.to_string())?;
            session
                .resolve(&object)
                .map_err(|e| format!("{}: {e}; reset the room", object.label()))?;
            Ok(object)
        };
        let definition = checkpoint.definition.as_deref().map(read).transpose()?;
        let placements = checkpoint
            .copies
            .iter()
            .map(|c| read(&c.placement))
            .collect::<Result<Vec<_>, _>>()?;
        let mut slots = std::collections::BTreeSet::new();
        for object in &placements {
            let lince_ailuros_project::objects::ObjectKey::Placement(slot) = &object.key else {
                return Err("Every saved lamp must refer to an actual placement".into());
            };
            if !slots.insert(slot.to_string()) {
                return Err(format!("Two copies claim placement {slot}"));
            }
        }
        (definition, placements)
    };
    if let Some(source) = &checkpoint.source {
        if !paused { source.check_choice(w.get(shared.work.experiment.which()))?; }
        source.validate_room(&shared.session.borrow(), definition.as_ref(), &placements)?;
    }
    let circuit = match &checkpoint.source {
        Some(source) if mode == Restore::Review => source.circuit,
        Some(source) => source.current(&shared.session.borrow())?,
        None => Circuit::BLINK,
    };
    let resolve = |fork: &Fork| -> Result<Fork, String> {
        let session = shared.session.borrow();
        let library = lince_specimen::properties::library::Library::read_or_empty(
            session.bytes_of(lince_specimen::properties::library::PATH),
        )?;
        let strip = fork.strip.ok_or("not a strip")?;
        strip_fork(&library, &fork.revision, strip, circuit)
    };
    let t0 = checkpoint.at_ns;
    let mut lamps = Lamps::from_checkpoint(circuit, &checkpoint, t0, solver, &resolve)?;
    if mode == Restore::Review {
        // Compare a held physical checkpoint even after the original inputs
        // have changed. An invalid graph is reported by review_saved below.
        let _ = lamps.observe(&shared.session.borrow());
        revision::review_saved(
            &mut lamps, &shared.session.borrow(), placements.iter().map(|p|p.to_text()).collect(),
        )?;
    }
    let requests=super::detail::Requests::read(&shared.session.borrow(),&checkpoint.copies)?;
    requests.check(&lamps)?;
    *shared.work.lamps.borrow_mut() = lamps;
    {
        let mut room = shared.work.room.borrow_mut();
        room.definition = definition;
        room.timed = checkpoint.timed;
        shared.work.detail.restore_room(checkpoint.timed);
        requests.apply(&shared.work.detail);
        shared.work.detail.restored_basis(shared.work.lamps.borrow().timing_basis());
        room.state.clear();
        room.retired.clear();
        for (placement, copy) in placements.iter().zip(&checkpoint.copies) {
            if let lince_ailuros_project::objects::ObjectKey::Placement(slot) = &placement.key {
                room.state
                    .insert(slot.to_string(), (copy.transitions, copy.overridden));
            }
        }
        room.placements = placements;
    }
    shared.work.paused_at.set(Some(t0));
    if paused {
        pause(w, shared)?;
        publish(w, shared);
    } else {
        resume(w, shared)?;
    }
    Ok(format!(
        "Room {} from {:.3} s of its clock{}: {} copy(ies), each at its saved phase and \
         pending deadline; the wall time since it was saved is ignored.",
        if paused { "restored paused" } else { "resumed" },
        checkpoint.at_ns as f64 / 1e9,
        if solver { "" } else { " without a detailed solver: every copy on its timed light" },
        checkpoint.copies.len()
    ))
}

/// `Reset room`: no saved state is used. The saved placements start again from now, each as a
/// new copy on the room's behavior; the checkpoint stays in the project untouched.
pub(crate) fn reset_room(w: &mut World, shared: &Rc<Shared>) -> Result<String, String> {
    let checkpoint = saved_room(shared).transpose()?;
    let timed = checkpoint
        .as_ref()
        .map_or(shared.work.room.borrow().timed, |c| c.timed);
    let placements = match &checkpoint {
        Some(c) => c
            .copies
            .iter()
            .map(|copy| {
                lince_ailuros_project::objects::ObjectRef::from_text(&copy.placement)
                    .map_err(|e| e.to_string())
            })
            .collect::<Result<Vec<_>, _>>()?,
        None => shared.work.room.borrow().placements.clone(),
    };
    let definition = match &checkpoint {
        Some(c) => c.definition.as_deref().map(lince_ailuros_project::objects::ObjectRef::from_text)
            .transpose().map_err(|e| e.to_string())?,
        None => shared.work.room.borrow().definition.clone(),
    };
    for object in definition.iter().chain(&placements) {
        shared.session.borrow().resolve(object).map_err(|e| e.to_string())?;
    }
    let at = now(shared);
    let source = match &checkpoint {
        Some(c) => c.source.as_ref().map(|s| sheet::Source::read(&shared.session.borrow(), &s.reference, s.which)).transpose()?,
        None => shared.work.lamps.borrow().source.clone(),
    };
    if let Some(s) = &source {
        s.check_choice(w.get(shared.work.experiment.which()))?;
        s.current(&shared.session.borrow())?;
        s.validate_room(&shared.session.borrow(), definition.as_ref(), &placements)?;
    }
    let circuit = source.as_ref().map_or(Circuit::BLINK, |s| s.circuit);
    let mut lamps = Lamps::new(circuit);
    lamps.source = source;
    // A reset never imports a previous phase. An unchanged physical
    // reference can retain its reviewed comparison.
    if lamps.physical() && timed {
        let previous = shared.work.lamps.borrow();
        previous.fresh()?;
        let trial = previous.proposal.as_ref().or_else(|| checkpoint.as_ref()?.proposal.as_ref());
        if let Some(t) = trial.filter(|t| t.inputs == lamps.inputs_of_room()) {
            t.review()?;
            lamps.proposal = Some(t.clone());
        }
        lamps.require_timer(None)?;
    }
    lamps.lens = checkpoint.as_ref().map_or_else(|| shared.work.lamps.borrow().lens.clone(), |c| c.lens.clone());
    lamps.at_ns = at;
    for (i,_) in placements.iter().enumerate() {
        lamps.place_at(at, timed)?;
        if let Some(saved)=checkpoint.as_ref().and_then(|c|c.copies.get(i)) {
            lamps.set_equivalent(i,saved.equivalent)?;
            saved.lens.validate()?;
            lamps.lamps[i].lens = saved.lens.clone();
        } else {
            lamps.lamps[i].lens = shared.work.lamps.borrow().lens_of(Some(i)).clone();
        }
    }
    let requests=match &checkpoint {
        Some(c)=>super::detail::Requests::read(&shared.session.borrow(),&c.copies)?,
        None=>super::detail::Requests::current(&shared.session.borrow(),&shared.work.detail,placements.len())?,
    };
    requests.check(&lamps)?;
    *shared.work.lamps.borrow_mut() = lamps;
    {
        let mut room = shared.work.room.borrow_mut();
        room.timed = timed;
        shared.work.detail.restore_room(timed);
        requests.apply(&shared.work.detail);
        room.definition = definition;
        room.state.clear();
        room.retired.clear();
        for placement in &placements {
            if let lince_ailuros_project::objects::ObjectKey::Placement(slot) = &placement.key {
                room.state.insert(slot.to_string(), (0, false));
            }
        }
        room.placements = placements;
    }
    run(w, shared);
    shared.changed(w);
    Ok(format!(
        "Room reset: {} copy(ies) start again from now on {}; no saved state was used.",
        shared.work.room.borrow().placements.len(),
        if timed { "the timed light" } else { "their circuits" }
    ))
}

/// `Fit from trace` on lamp `index` with the typed measured light changes.
pub(crate) fn fit_trace(
    w: &mut World,
    shared: &Rc<Shared>,
    index: usize,
    typed: &str,
) -> Result<String, String> {
    let edges = measured_edges(typed)?;
    let at = now(shared);
    let fit = shared.work.lamps.borrow_mut().fit(index, at, &edges)?;
    run(w, shared);
    shared.changed(w);
    let copy = index + 1;
    Ok(if fit.passed {
        format!(
            "Copy {copy} runs a timed light fitted from measurement: half-period {} ms on {} \
             interval(s), within {:.3} ms on {} held out. Verified for light timing only.",
            fit.half_ns as f64 / 1e6,
            fit.fitted_on,
            fit.worst_ns / 1e6,
            fit.validated_on
        )
    } else {
        format!(
            "The fit failed: {:.3} ms off on the {} held-out interval(s), past 1 ms. Copy {copy} \
             keeps its model, and nothing else changed.",
            fit.worst_ns / 1e6,
            fit.validated_on
        )
    })
}

/// After `Undo` or `Redo`: the room follows the scene its copies are placed in (Behavior,
/// `model_isolation`).
///
/// Undo takes back the newest placement edit, so the copies whose placements no longer resolve
/// are the newest ones: their lamps go, with their timers and counted loads, and their placements
/// are kept for Redo. Redo puts those placements back, and each returns as a new copy from
/// `now` on the room's behavior: the state it had was released with it and is not invented. A
/// copy whose placement is gone from inside the room (deleted by another edit, not undone) is
/// stopped and named, never renumbered. Every other copy keeps its own parameters, phase and
/// stored state exactly as they were.
pub(crate) fn follow(
    room: &mut super::Room,
    lamps: &mut Lamps,
    holds: &dyn Fn(&lince_ailuros_project::objects::ObjectRef) -> bool,
    now: u64,
) -> Result<Vec<String>, String> {
    use lince_ailuros_project::objects::ObjectKey;
    let mut said = Vec::new();
    let mut keep = room.placements.len().min(lamps.len());
    while keep > 0 && !holds(&room.placements[keep - 1]) {
        keep -= 1;
    }
    if keep < room.placements.len() {
        let gone: Vec<_> = room.placements.drain(keep..).collect();
        lamps.retire_from(keep);
        for placement in gone.iter().rev() {
            if let ObjectKey::Placement(slot) = &placement.key {
                room.state.remove(&slot.to_string());
            }
            room.retired.push(placement.clone());
        }
        said.push(format!(
            "{} copy(ies) left with their placements; every other copy keeps its state",
            gone.len()
        ));
    }
    let mut back = 0;
    while room.retired.last().is_some_and(|placement| holds(placement)) {
        lamps.place_at(now, room.timed)?;
        let placement = room.retired.pop().expect("the last retired placement holds");
        if let ObjectKey::Placement(slot) = &placement.key {
            room.state.insert(slot.to_string(), (0, false));
        }
        room.placements.push(placement);
        back += 1;
    }
    if back > 0 {
        said.push(format!(
            "{back} copy(ies) placed again, each starting now on {}: the state they had was \
             released when they left",
            if room.timed { "the timed light" } else { "its circuit" }
        ));
    }
    for (index, placement) in room.placements.iter().enumerate() {
        // An unpowered copy holds nothing to release; a stopped one was released already.
        if !holds(placement)
            && lamps.stopped(index) == Some(false)
            && lamps.powered(index) == Some(true)
        {
            lamps.stop(index, now)?;
            said.push(format!(
                "copy {} is stopped: its placement {} is no longer in the design",
                index + 1,
                placement.label()
            ));
        }
    }
    Ok(said)
}

/// [`follow`] over the session's scene now, then the room runs on. Answers what changed, if
/// anything did.
pub(crate) fn follow_scene(w: &mut World, shared: &Rc<Shared>) -> Option<String> {
    let at = now(shared);
    let said = {
        let session = shared.session.borrow();
        let holds = |placement: &lince_ailuros_project::objects::ObjectRef| {
            session.resolve(placement).is_ok()
        };
        let mut room = shared.work.room.borrow_mut();
        let mut lamps = shared.work.lamps.borrow_mut();
        let result=follow(&mut room, &mut lamps, &holds, at);
        shared.work.detail.retire_from(lamps.len());
        result
    };
    let said = match said {
        Ok(said) if said.is_empty() => return None,
        Ok(said) => said.join(" · "),
        Err(why) => format!("the room could not follow the design: {why}"),
    };
    run(w, shared);
    Some(said)
}

/// The copy the one selection names, by its place in the room.
pub(crate) fn selected_copy(shared: &Shared) -> Option<usize> {
    let selected = shared.selected()?;
    shared
        .work
        .room
        .borrow()
        .placements
        .iter()
        .position(|p| *p == selected)
}

/// The copy the detail controls act on: the entered one, else the selected one.
pub(crate) fn acted_on(shared: &Shared) -> Option<usize> {
    shared
        .work
        .detail
        .entered()
        .or_else(|| selected_copy(shared))
}

/// `Lamp phase`: the copy acted on — on or off, its behavior, its next edge and how far that
/// edge is from the uninterrupted schedule, or its capacitor and supply while in detail.
pub(crate) fn phase_text(shared: &Shared) -> Arc<str> {
    let lamps = shared.work.lamps.borrow();
    let Some(index) = acted_on(shared).filter(|i| *i < lamps.len()) else {
        return Arc::from(format!(
            "no copy entered or selected · {} copy(ies), {} in detail",
            lamps.len(),
            lamps.solvers()
        ));
    };
    let light = match (lamps.shown(index), lamps.frozen(index), lamps.on(index)) {
        (Some(true), Some(true), Some(under)) => {
            format!("on, frozen (behavior {})", if under { "on" } else { "off" })
        }
        (Some(false), Some(true), Some(under)) => {
            format!("off, frozen (behavior {})", if under { "on" } else { "off" })
        }
        (Some(true), _, _) => "on".to_owned(),
        _ => "off".to_owned(),
    };
    let edges = lamps.edges(index).unwrap_or(0);
    let at = lamps.at_ns();
    if lamps.stopped(index) == Some(true) {
        return Arc::from(format!(
            "copy {} · light {light} · {edges} change(s) · stopped · nothing pending · nothing \
             solved",
            index + 1
        ));
    }
    let replaying = if lamps.replaying(index) == Some(true) {
        " · replaying its trace"
    } else {
        ""
    };
    if lamps.powered(index) == Some(false) {
        return Arc::from(format!(
            "copy {} · light off · {edges} change(s) · unpowered · nothing pending · 0 mA",
            index + 1
        ));
    }
    Arc::from(match lamps.detailed(index) {
        Some(true) => format!(
            "copy {} · light {light} · {edges} change(s) · detailed circuit · capacitor {:.6} V · \
             supply {:.3} mA",
            index + 1,
            lamps.sense(index).unwrap_or(f64::NAN),
            lamps.supply_amps(index).unwrap_or(f64::NAN) * 1e3
        ),
        _ => {
            let due = lamps.due(index).unwrap_or(at);
            let error = lamps.phase_error_ns(index).unwrap_or(f64::INFINITY);
            format!(
                "copy {} · light {light} · {edges} change(s) · timed light{replaying} · next edge \
                 in {:.1} ms · {} ({:.3} ms from the uninterrupted schedule)",
                index + 1,
                due.saturating_sub(at) as f64 / 1e6,
                if error <= 2e6 {
                    "phase continuous"
                } else {
                    "phase restarted"
                },
                error / 1e6
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    #[test]
    fn the_saved_phase_survives_an_installation_with_a_younger_clock() {
        let mut room = Lamps::new(Circuit::BLINK);
        room.lens = Lens::Sphere;
        room.add_timed(0);
        room.add_timed(0);
        let saved = room.checkpoint(3_750_000_000, None, true, &placements(2)).unwrap();
        let read = RoomCheckpoint::read(&saved.write()).unwrap();
        let mut back = Lamps::from_checkpoint(Circuit::BLINK, &read, 10, false, &no_strip).unwrap();
        assert_eq!(back.lens, Lens::Sphere);
        assert_eq!(back.solvers(), 0);
        for index in 0..2 {
            assert_eq!(back.due(index), Some(250_000_010));
            assert_eq!(back.phase_error_ns(index), Some(0.));
        }
        assert_eq!(back.advance(250_000_010).unwrap(), 2);
        assert_eq!(back.total_edges(), 16);
    }

    fn close(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} vs {expected} (tolerance {tolerance})"
        );
    }

    /// `detail_transfer` as `Blink.lingua` tables it: the circuit runs to 250 ms, the timer takes
    /// over with its deadline from the actual voltage, and at 3.75 s the circuit takes over again
    /// with the voltage rebuilt from the phase. The expectations are the analytic ones the Record
    /// states, not values this code computed.
    #[test]
    fn a_lamp_carries_its_phase_from_the_circuit_to_the_timer_and_back() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let lamp = lamps.add(0).unwrap();
        assert_eq!(lamps.solvers(), 1);
        lamps.advance(250 * MS).unwrap();
        // 250 ms: light on, capacitor about 2.642977 V, next edge near 500 ms.
        assert_eq!(lamps.on(lamp), Some(true));
        close(lamps.sense(lamp).unwrap(), 2.642977, 1e-3);
        assert_eq!(lamps.edges(lamp), Some(0));
        lamps.time(lamp, 250 * MS).unwrap();
        assert_eq!(lamps.solvers(), 0, "the timer releases the group");
        close(lamps.due(lamp).unwrap() as f64, 500. * MS as f64, 2. * MS as f64);
        // Between deadlines nothing is processed and nothing is integrated.
        let (events, steps) = (lamps.events(), lamps.steps());
        assert_eq!(lamps.advance(499 * MS).unwrap(), 0);
        assert_eq!((lamps.events(), lamps.steps()), (events, steps));
        // 3.75 s: light off, seven edges delivered since startup, capacitor rebuilt about
        // 2.357023 V; the timer's pending edge is retired, not left live.
        lamps.advance(3_750 * MS).unwrap();
        assert_eq!(lamps.edges(lamp), Some(7));
        assert_eq!(lamps.on(lamp), Some(false));
        assert_eq!(lamps.live_timers(), 1);
        let rebuilt = lamps.detail(lamp, 3_750 * MS).unwrap();
        close(rebuilt, 2.357023, 1e-3);
        assert_eq!(lamps.live_timers(), 0);
        assert_eq!(lamps.cancelled_timers(), 1);
        assert_eq!(lamps.solvers(), 1);
        // 4 s: the eighth edge turns the light on exactly once, located by the solver.
        lamps.advance(3_990 * MS).unwrap();
        assert_eq!(lamps.edges(lamp), Some(7));
        lamps.advance(4_010 * MS).unwrap();
        assert_eq!(lamps.edges(lamp), Some(8));
        assert_eq!(lamps.on(lamp), Some(true));
        // While on, the battery delivers about 10 mA to the LED plus R1's current.
        let amps = lamps.supply_amps(lamp).unwrap();
        assert!((0.0095..0.0115).contains(&amps), "{amps} A");
    }

    /// A timed lamp refuses a request for its internal current until its circuit is active, then
    /// answers it from the circuit: entered at the start of an on half-cycle the capacitor is at
    /// 5/3 V, so by hand the battery delivers the LED's 10 mA (2.000 V across it, 3 V over 300 Ω)
    /// plus R1's (5 − 5/3) V / 72,134.752 Ω. Timed again, it refuses again.
    #[test]
    fn a_timed_lamp_refuses_internal_current_until_its_circuit_is_active() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let lamp = lamps.add_timed(0);
        let refused = lamps.internal_current(lamp).unwrap_err();
        assert!(refused.contains("refused until its circuit is active"), "{refused}");
        assert!(lamps.internal_current(lamp + 1).is_err(), "no such copy");

        let sense = lamps.detail(lamp, 0).unwrap();
        close(sense, 5. / 3., 1e-3);
        let by_hand = 0.010 + (5. - 5. / 3.) / 72_134.752;
        let amps = lamps.internal_current(lamp).unwrap();
        assert!((amps - by_hand).abs() <= 1e-6, "{amps} A against {by_hand} A");

        lamps.time(lamp, 0).unwrap();
        assert!(lamps.internal_current(lamp).is_err(), "timed again, refused again");
    }

    #[test]
    fn cancelled_placement_reuses_the_timer_slot_without_inheriting_its_generation() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let first = lamps.add_timed(0);
        let slot = lamps.add_timed(0);
        lamps.detail(slot, 0).unwrap();
        lamps.time(slot, 0).unwrap();
        lamps.add(0).unwrap();
        assert_eq!(lamps.solvers(), 1);
        lamps.retire_from(1);
        assert_eq!(lamps.solvers(), 0);
        assert_eq!(lamps.live_timers(), 1);
        assert_eq!(lamps.agenda.len(), 1);
        assert_eq!(lamps.advance(100 * MS).unwrap(), 0);
        let replacement = lamps.add_timed(100 * MS);
        assert_eq!(replacement, slot);
        assert_eq!(lamps.live_timers(), 2);
        assert_eq!(lamps.advance(500 * MS).unwrap(), 1);
        assert_eq!(lamps.on(first), Some(false));
        assert_eq!(lamps.on(replacement), Some(true));
        assert_eq!(lamps.next_due(), Some(600 * MS));
        assert_eq!(lamps.advance(600 * MS).unwrap(), 1);
        assert_eq!(lamps.events(), 2);
        lamps.detail(first, 600 * MS).unwrap();
        lamps.stop(first, 600 * MS).unwrap();
        lamps.start_detailed(first, 600 * MS).unwrap();
        lamps.cut(first, 600 * MS).unwrap();
        assert_eq!(lamps.solvers(), 0);
        lamps.stop(replacement, 600 * MS).unwrap();
        assert_eq!(lamps.next_due(), None);
        assert_eq!(lamps.live_timers(), 0);
    }

    #[test]
    fn one_placement_sets_one_epoch_and_keeps_the_phase_through_conversion() {
        let start = 123_456_789;
        let mut room = Lamps::new(Circuit::BLINK);
        room.place_batch(start, false, 4).unwrap();
        for copy in 0..4 {
            room.time(copy, start + 73 * MS).unwrap();
        }
        let due = room.next_due().unwrap();
        assert!(due > start + 73 * MS);
        assert_eq!(room.advance(due - 1).unwrap(), 0);
        assert_eq!(room.advance(due).unwrap(), 4);
        assert!((0..4).all(|i| room.on(i) == Some(false) && room.edges(i) == Some(1)));
        assert_eq!(room.live_timers(), 4);

        let mut timed = Lamps::new(Circuit::BLINK);
        timed.place_batch(start, true, 256).unwrap();
        let later = start + 17 * MS;
        timed.place_batch(later, true, 1).unwrap();
        let deadline = start + 500 * MS;
        assert_eq!(timed.advance(deadline - 1).unwrap(), 0);
        for batch in 1..=4 {
            let reached = timed.advance_bounded(deadline, BATCH).unwrap();
            assert_eq!(reached.emitted, 64);
            assert_eq!(reached.backlog, 256 - batch * 64);
            assert_eq!(timed.edges(256), Some(0));
        }
        assert!((0..256).all(|i| timed.edges(i) == Some(1)));
        assert_eq!(timed.advance(later + 500 * MS).unwrap(), 1);
        assert_eq!(timed.edges(256), Some(1));
        assert_eq!(timed.events(), 257);
        assert_eq!(timed.steps(), 0);
    }

    /// The room: 256 copies, all on at time zero, each changes 120 times in `0 < t ≤ 60 s` and
    /// 30,720 in all, with no solver and no integration step; between deadlines with the inputs
    /// unchanged nothing is processed.
    #[test]
    fn a_room_of_timed_lamps_changes_120_times_a_copy_in_a_minute() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        for _ in 0..256 {
            lamps.add(0).unwrap();
        }
        assert_eq!(lamps.solvers(), 256);
        for lamp in 0..256 {
            lamps.time(lamp, 0).unwrap();
        }
        assert_eq!(lamps.solvers(), 0);
        assert_eq!(lamps.live_timers(), 256);
        assert_eq!(lamps.advance(250 * MS).unwrap(), 0);
        assert_eq!(lamps.events(), 0, "no event between deadlines");
        assert_eq!(lamps.advance(60_000 * MS).unwrap(), 30_720);
        assert_eq!(lamps.total_edges(), 30_720);
        assert!((0..256).all(|lamp| lamps.edges(lamp) == Some(120)));
        assert_eq!(lamps.events(), 30_720, "one event per change, none between");
        assert_eq!(lamps.steps(), 0, "no integration step for a timed lamp");
        let events = lamps.events();
        assert_eq!(lamps.advance(60_450 * MS).unwrap(), 0);
        assert_eq!(lamps.events(), events);
        // A copy added later on the timed behavior starts on and keeps its own count.
        let late = lamps.add_timed(60_450 * MS);
        lamps.advance(61_000 * MS).unwrap();
        assert_eq!(lamps.edges(late), Some(1));
        assert_eq!(lamps.on(late), Some(false));
        assert_eq!(lamps.phase_error_ns(late), Some(0.));
    }

    /// Every timer tick has one place in the electrical history, even
    /// if it falls between frames, on a frame, or across a long absence.
    #[test]
    fn changing_observation_cadence_preserves_every_timed_deadline() {
        const SECOND: u64 = 1_000_000_000;
        let mut expected = Vec::new();
        for i in 1..=120 {
            for copy in 0..256 {
                expected.push((i * SECOND / 2, copy));
            }
        }
        for hz in [0, 24, 60, 144] {
            let mut room = Lamps::new(Circuit::BLINK);
            for _ in 0..256 {
                room.add_timed(0);
            }
            assert_eq!(room.total_edges(), 0);
            for frame in 1..=60 * hz {
                let now = frame * SECOND / hz;
                let before = room.events();
                let changes = room.advance(now).unwrap();
                let due = (now / (SECOND / 2)) * 256;
                assert_eq!(changes, due - before);
                assert_eq!(room.events(), due, "{hz} Hz frame {frame}");
            }
            room.advance(60 * SECOND).unwrap();
            assert_eq!(room.delivered, expected, "{hz} Hz");
            assert_eq!((room.total_edges(), room.live_timers()), (30_720, 256));
            assert_eq!((room.steps(), room.solvers()), (0, 0));
        }
    }

    /// Blink, Isolation: in a room of 256 timed lamps, copy 1 loses power at 1.25 s and goes dark at
    /// once with no pending 1.5 s edge; its supply returns at 2.1 s and its next off edge is at
    /// 2.6 s. Another copy entered in detail is then the one lamp that owns a circuit while 255
    /// continue on events, and returning it to the timed light releases that circuit. The other
    /// copies' schedules never move.
    #[test]
    fn a_cut_lamp_goes_dark_alone_and_resumes_on_its_own_schedule() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        for _ in 0..256 {
            lamps.add_timed(0);
        }
        assert_eq!(lamps.live_timers(), 256);
        lamps.advance(1_250 * MS).unwrap();
        assert_eq!(lamps.on(0), Some(true), "on again after the 1.0 s edge");
        lamps.cut(0, 1_250 * MS).unwrap();
        assert_eq!(lamps.on(0), Some(false), "dark at once");
        assert_eq!(lamps.powered(0), Some(false));
        assert_eq!(lamps.due(0), None, "nothing pending for it");
        assert_eq!(lamps.live_timers(), 255, "its 1.5 s edge is retired");
        assert_eq!(lamps.supply_amps(0), Some(0.0));
        assert!(lamps.detail(0, 1_250 * MS).is_err(), "no circuit without a supply");
        let edges = lamps.edges(0);
        lamps.advance(2_000 * MS).unwrap();
        assert_eq!(lamps.edges(0), edges, "no edge while unpowered");
        assert_eq!(lamps.on(0), Some(false));
        assert_eq!(lamps.edges(1), Some(4), "the others keep their own schedule");

        lamps.restore(0, 2_100 * MS).unwrap();
        assert_eq!(lamps.on(0), Some(true));
        assert_eq!(lamps.due(0), Some(2_600 * MS), "the next off edge is at 2.6 s");
        lamps.advance(2_600 * MS).unwrap();
        assert_eq!(lamps.on(0), Some(false));

        lamps.detail(5, 2_600 * MS).unwrap();
        assert_eq!(lamps.solvers(), 1, "exactly one lamp owns a circuit");
        assert_eq!(lamps.live_timers(), 255, "the other 255 continue on events");
        lamps.time(5, 2_700 * MS).unwrap();
        assert_eq!(lamps.solvers(), 0, "returning releases the circuit");
        // 12: one estimate counted per powered timed lamp, no electrical load left behind.
        assert_eq!(lamps.accounting().counted().len(), 256);
        assert!(lamps.accounting().electrical_loads().is_empty());
        assert_eq!(lamps.live_timers(), 256);
        assert_eq!(lamps.edges(1), Some(5));
    }

    /// 12 line 22: when the timed light takes a lamp over, its whole-cycle energy is counted once
    /// (25.083333 mJ by hand: 5 V × 10 mA × 0.5 s plus 10 µF × 5/3 V × 5 V) and its electrical load
    /// leaves at the same moment; startup, an interrupted cycle, peak demand and a shared rail
    /// each name the model they need, never a zero; back in detail the estimate leaves and the
    /// load returns.
    #[test]
    fn the_interval_model_counts_a_lamp_once_and_names_what_it_cannot_answer() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let lamp = lamps.add(0).unwrap();
        assert!(lamps.accounting().electrical_loads().contains("copy 1"));
        assert!(lamps.accounting().counted().is_empty());
        lamps.time(lamp, 250 * MS).unwrap();
        assert!(lamps.accounting().electrical_loads().is_empty(), "the load left");
        let counted = &lamps.accounting().counted()["copy 1"];
        close(counted.value, 0.025_083_333, 1e-6);
        let text = lamps.power_text(lamp);
        assert!(text.contains("cycle energy 25.083333 mJ per cycle, counted once"), "{text}");
        for model in ["startup-model", "interrupted-cycle-model", "peak-demand-model", "shared-rail-model"] {
            assert!(text.contains(model), "{model}: {text}");
        }
        assert!(lamps.time(lamp, 300 * MS).is_ok(), "already timed: nothing counted again");
        assert_eq!(lamps.accounting().counted().len(), 1);
        lamps.detail(lamp, 400 * MS).unwrap();
        assert!(lamps.accounting().counted().is_empty(), "the estimate left");
        assert!(lamps.accounting().electrical_loads().contains("copy 1"), "the load returned");
        assert!(lamps.power_text(lamp).contains("counted as an electrical load"));
    }

    /// Blink line 80: the same 6 s with a 0.75 s unpowered stretch, five times each way. The timed
    /// run integrates nothing, changes the light as often, costs less CPU at the median, and its
    /// edges keep the schedule; twenty entries and returns leave one live timer and nothing else.
    #[test]
    fn a_timed_lamp_costs_less_and_repeated_entry_leaves_nothing_behind() {
        let cost = cost(Circuit::BLINK, 5, 6_000 * MS, 750 * MS, 20).unwrap();
        let (d, t) = (cost.detailed[0], cost.timed[0]);
        assert_eq!(t.steps, 0, "the timer integrates nothing");
        assert!(d.steps > 0 && d.peak_solvers == 1 && t.peak_solvers == 0);
        assert_eq!(d.edges, t.edges, "the same light changes, one of them the cut");
        assert!(t.idle_ticks > d.idle_ticks, "{} vs {}", t.idle_ticks, d.idle_ticks);
        assert!(cost.median_timed_ns() < cost.median_detailed_ns(), "{}", cost.text());
        assert!(t.edge_error_ns < 1.0, "{}", t.edge_error_ns);
        assert!(d.edge_error_ns < 2.0 * MS as f64, "{}", d.edge_error_ns);
        for (pair, (d, t)) in cost.detailed.iter().zip(&cost.timed).enumerate() {
            assert_eq!(d.edges, t.edges, "pair {pair}");
            assert_eq!(t.steps, 0, "pair {pair}");
            for run in [d, t] {
                assert!(run.interval_error_ns <= MS as f64, "pair {pair}: {run:?}");
                assert!(run.edge_error_ns <= 2.0 * MS as f64, "pair {pair}: {run:?}");
            }
        }
        assert_eq!(cost.at_rest, (0, 1, 1, 1, 0), "{}", cost.text());
        assert!(cost.text().contains("timed is cheaper"), "{}", cost.text());
    }

    #[test]
    fn catching_up_keeps_every_light_event_and_exposes_progress_until_the_last_batch() {
        let mut room = Lamps::new(Circuit::BLINK);
        let mut reference = Lamps::new(Circuit::BLINK);
        for _ in 0..256 {
            room.add_timed(0);
            reference.add_timed(0);
        }
        let to = 30_000 * MS;
        reference.advance(to).unwrap();
        let last = std::cell::Cell::new(None);
        let mut displayed = Vec::new();
        let mut at = 0;
        for turn in 0..240 {
            let reached = room.advance_bounded(to, BATCH).unwrap();
            assert_eq!(reached.emitted, BATCH as u64);
            // Each light has exactly one pending entry until its last
            // deadline. Count the agenda, not all later recurrences.
            let delivered = (turn + 1) * BATCH as u64;
            assert_eq!(reached.backlog as u64, (15_360 - delivered).min(256));
            assert!(reached.at_ns >= at);
            at = reached.at_ns;
            let wall = turn * MS;
            if refresh_due(&last, reached.backlog, wall) {
                displayed.push((wall, room.total_edges(), reached.backlog));
            }
        }
        assert_eq!(at, to);
        assert_eq!(room.delivered, reference.delivered);
        assert_eq!(room.next_due(), reference.next_due());
        assert_eq!(displayed[0], (0, 64, 256));
        assert_eq!(displayed[1], (17 * MS, 18 * 64, 256));
        assert_eq!(displayed.last(), Some(&(239 * MS, 15_360, 0)));
        assert!(displayed.len() <= 16);
        assert!(refresh_due(&last, 192, 239 * MS), "a new burst reports its backlog");
    }

    /// Fidelity line 49, `detail_binding`: 256 timed copies all due at one instant, taken ten
    /// events a batch, deliver the same events in the same order as one unbounded advance; while
    /// a batch ends early the room stands before the burst's instant, never at the instant asked
    /// for, and states its backlog; a batch of nothing is refused.
    #[test]
    fn detail_binding() {
        let room = |lamps: &mut Lamps| {
            for _ in 0..256 {
                lamps.add_timed(0);
            }
        };
        let mut whole = Lamps::new(Circuit::BLINK);
        room(&mut whole);
        whole.advance(600 * MS).unwrap();
        assert_eq!(whole.delivered.len(), 256);

        let mut batched = Lamps::new(Circuit::BLINK);
        room(&mut batched);
        assert!(batched.advance_bounded(600 * MS, 0).is_err());
        let mut batches = 0;
        loop {
            let reached = batched.advance_bounded(600 * MS, 10).unwrap();
            batches += 1;
            assert!(batches < 64, "every batch makes progress");
            if reached.backlog == 0 {
                assert_eq!(reached.at_ns, 600 * MS);
                break;
            }
            assert!(reached.at_ns < 500 * MS, "the clock stands before the undelivered burst");
            assert_eq!(batched.backlog(), reached.backlog);
        }
        assert!(batches > 1, "the budget split the burst");
        assert_eq!(batched.delivered, whole.delivered, "the same events, in the same order");
        assert_eq!(batched.total_edges(), whole.total_edges());
        assert_eq!(batched.next_due(), whole.next_due());
    }

    #[test]
    fn a_refused_lamp_step_resumes_at_the_last_solved_instant() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let i = lamps.add_timed(0);
        let clock = std::cell::Cell::new(None);
        assert_eq!(lamps.advance_paused(&clock, 490 * MS).unwrap(), 0);
        assert_eq!(clock.get(), Some(490 * MS));
        for refused in [u64::MAX, 20 * MS] {
            assert!(lamps.advance_paused(&clock, refused).is_err());
            assert_eq!(clock.get(), Some(490 * MS));
            assert_eq!(lamps.due(i), Some(500 * MS));
            assert_eq!(lamps.edges(i), Some(0));
        }
        assert_eq!(lamps.advance_paused(&clock, clock.get().unwrap() + 10 * MS).unwrap(), 1);
        assert_eq!(clock.get(), Some(500 * MS));
        assert_eq!(lamps.edges(i), Some(1));
        assert_eq!(lamps.due(i), Some(1000 * MS));
    }

    #[test]
    fn stopped_unpowered_and_running_copies_need_distinct_commands() {
        let mut room = Lamps::new(Circuit::BLINK);
        let a = room.add_timed(0);
        let b = room.add_timed(0);
        assert!(room.start(a, 0).is_err());
        room.freeze(a, true).unwrap();
        room.advance(500 * MS).unwrap();
        room.freeze(a, true).unwrap();
        assert_eq!(room.shown(a), Some(true));
        assert_eq!(room.on(a), Some(false));
        room.cut(a, 500 * MS).unwrap();
        assert!(room.start(a, 500 * MS).is_err());
        assert!(room.stop(a, 500 * MS).is_err());
        assert!(room.freeze(a, true).is_err());
        assert_eq!(room.shown(a), Some(false));
        assert_eq!(room.live_timers(), 1);
        assert_eq!(room.due(a), None);
        assert_eq!(room.due(b), Some(1000 * MS));
        room.restore(a, 550 * MS).unwrap();
        assert_eq!(room.due(a), Some(1050 * MS));
        room.detail(a, 600 * MS).unwrap();
        assert!(room.start(a, 600 * MS).is_err());
        assert_eq!(room.solvers(), 1);
        room.stop(a, 600 * MS).unwrap();
        assert_eq!(room.solvers(), 0);
        room.start(a, 620 * MS).unwrap();
        assert_eq!(room.due(a), Some(1120 * MS));
        assert_eq!(room.due(b), Some(1000 * MS));
    }

    /// Fidelity line 40: stop, freeze and replay are separate from each other, from Pause and
    /// from the substitute. A stopped copy holds its light and its timer is released while the
    /// others run on; a frozen light holds while the behavior changes underneath; a replayed trace
    /// repeats the recorded intervals; a detailed copy stopped releases its circuit.
    #[test]
    fn stop_freeze_and_replay_act_on_one_copy_and_release_what_they_hold() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let (a, b) = (lamps.add_timed(0), lamps.add_timed(0));
        lamps.advance(2_100 * MS).unwrap();
        assert_eq!(lamps.edges(a), Some(4));
        lamps.stop(a, 2_100 * MS).unwrap();
        assert_eq!(lamps.stopped(a), Some(true));
        assert_eq!(lamps.on(a), Some(true), "the light holds");
        assert_eq!(lamps.live_timers(), 1, "only copy 2's timer is live");
        assert!(lamps.internal_current(a).unwrap_err().contains("stopped"));
        lamps.advance(3_100 * MS).unwrap();
        assert_eq!(lamps.edges(a), Some(4));
        assert_eq!(lamps.edges(b), Some(6), "the other copy runs on");
        lamps.start(a, 3_100 * MS).unwrap();
        assert_eq!(lamps.due(a), Some(3_600 * MS));

        lamps.freeze(b, true).unwrap();
        let held = lamps.shown(b);
        lamps.advance(3_700 * MS).unwrap();
        assert_eq!(lamps.edges(b), Some(7), "the behavior runs on underneath");
        assert_eq!(lamps.shown(b), held, "the shown light holds");
        lamps.freeze(b, false).unwrap();
        assert_eq!(lamps.shown(b), lamps.on(b));

        assert_eq!(lamps.replay(b, true), Ok(6), "seven recorded changes, six intervals");
        lamps.advance(4_100 * MS).unwrap();
        assert_eq!(lamps.due(b), Some(4_500 * MS), "the replayed interval is the recorded one");
        assert_eq!(lamps.replay(b, false), Ok(0));

        let c = lamps.add(4_100 * MS).unwrap();
        assert_eq!(lamps.solvers(), 1);
        lamps.stop(c, 4_200 * MS).unwrap();
        assert_eq!(lamps.solvers(), 0, "stopping releases the circuit");
        assert!(lamps.detail(c, 4_300 * MS).unwrap_err().contains("Start it"));
    }

    /// Workbench line 36: the scope marks each interval with its model. The circuit's current
    /// ends where only light timing is retained, the light changes go on being shown, and on
    /// return the current resumes at the first newly solved sample with the gap said.
    #[test]
    fn the_scope_marks_each_interval_and_leaves_the_current_gap_visible() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let lamp = lamps.add(0).unwrap();
        lamps.advance(250 * MS).unwrap();
        lamps.time(lamp, 250 * MS).unwrap();
        lamps.advance(3_750 * MS).unwrap();
        lamps.detail(lamp, 3_750 * MS).unwrap();
        lamps.advance(3_990 * MS).unwrap();
        lamps.advance(4_010 * MS).unwrap();
        let scope = lamps.scope_text(lamp);
        assert!(scope.contains("0.000–0.250 s detailed circuit · current 1 sample(s)"), "{scope}");
        assert!(
            scope.contains(
                "0.250–3.750 s timed light · current unavailable: only light timing is retained \
                 · 7 light change(s)"
            ),
            "{scope}"
        );
        assert!(
            scope.contains(
                "3.750 s on detailed circuit · current 2 sample(s), peak"
            ),
            "{scope}"
        );
        assert!(
            scope.contains(
                "resumed at the first newly solved sample, 3.990 s; no current from 0.250 s to \
                 3.750 s · 1 light change(s)"
            ),
            "{scope}"
        );
    }

    /// The synthetic strip of `material_to_light` as one revision of `sense-strip`, accepted for
    /// 10–30 °C.
    fn strip_revision(
        library: &mut lince_specimen::properties::library::Library,
        revision: &str,
        sigma: f64,
    ) {
        use lince_specimen::properties::library::Change;
        use lince_specimen::properties::material::{MaterialRevision, Property, Source};
        let mut m = MaterialRevision::new("sense-strip", revision).unwrap();
        m.accept(
            Property::new(
                "electrical_conductivity",
                "S/m",
                sigma,
                1e-6,
                (283.15, 303.15),
                Source::Supplier {
                    reference: "synthetic strip".into(),
                },
                revision,
            )
            .unwrap(),
        )
        .unwrap();
        let change = if library.materials.contains_key("sense-strip") {
            Change::Revise(m)
        } else {
            Change::Start(m)
        };
        library.apply(&change).unwrap();
    }

    const STRIP: [f64; 4] = [10e-3, 1e-3, 10e-6, 20.0];

    /// A temperature-dependent conductivity is valid on the supplier's
    /// closed interval, including each endpoint. Its nominal DC value is
    /// never a fallback outside that interval.
    #[test]
    fn study_limits_bounds() {
        use lince_specimen::properties::{
            library::{Change, Library},
            material::{MaterialRevision, Property, Relation, Source, from_json},
        };
        let name = "electrical_conductivity";
        let mut m = MaterialRevision::new("sensor", "B").unwrap();
        m.accept(Property::new(
            name, "S/m", 10., 0.01, (283.15, 303.15),
            Source::Supplier { reference: "test strip table 1".into() }, "B",
        ).unwrap()).unwrap();
        m.relate(name, Relation::Linear { at_k: 293.15, value: 10., per_k: 0.1 }).unwrap();
        let mut library = Library::default();
        library.apply(&Change::Start(from_json(&m.to_json()).unwrap())).unwrap();
        let at = |degrees| {
            let mut strip = STRIP;
            strip[3] = degrees;
            strip_fork(&library, "sensor@B", strip, Circuit::BLINK)
        };
        // L / (width × thickness) = 10⁶ m⁻¹. The three conductivities
        // are 9, 10 and 11 S/m, respectively.
        for (t, sigma) in [(10., 9.), (20., 10.), (30., 11.)] {
            close(at(t).unwrap().circuit.r1_ohms, 1_000_000. / sigma, 1e-6);
        }
        for t in [9.999, 30.001] {
            let error = at(t).unwrap_err();
            assert!(error.contains("never extrapolated") && error.contains("283.15")
                && error.contains("303.15"), "{error}");
        }
    }

    /// 06 line 28, `material_to_light`, through the room: the strip of revision A resolves R1 to
    /// 72,134.752 Ω and a 1 s period, revision B to 144,269.504 Ω and 2 s, every other value
    /// held; each solved circuit's edges keep that period within 1 ms; outside the accepted
    /// temperatures, or with no conductivity, nothing is resolved.
    #[test]
    fn material_to_light_resolves_r1_from_the_strip_and_doubles_the_period() {
        let mut library = lince_specimen::properties::library::Library::default();
        strip_revision(&mut library, "A", 13.862_943_611_2);
        strip_revision(&mut library, "B", 6.931_471_805_6);
        let a = strip_fork(&library, "sense-strip@A", STRIP, Circuit::BLINK).unwrap();
        let b = strip_fork(&library, "sense-strip@B", STRIP, Circuit::BLINK).unwrap();
        close(a.circuit.r1_ohms, 72_134.752, 0.01);
        close(b.circuit.r1_ohms, 144_269.504, 0.01);
        for fork in [&a, &b] {
            assert_eq!(fork.circuit.c1_farads, Circuit::BLINK.c1_farads);
            assert_eq!(fork.circuit.r2_ohms, Circuit::BLINK.r2_ohms);
        }
        assert_eq!((a.half_ns, b.half_ns), (500 * MS, 1_000 * MS));
        assert_eq!(b.revision, "sense-strip@B");
        assert!(b.source.contains("10 mm long, 1 mm wide, 10 µm thick, at 20 °C"), "{}", b.source);
        for (fork, period) in [(&a, 1_000 * MS), (&b, 2_000 * MS)] {
            let mut lamps = Lamps::new(fork.circuit);
            lamps.add(0).unwrap();
            lamps.advance(5 * period).unwrap();
            let trace = &lamps.lamps[0].trace;
            assert!(trace.len() >= 9, "{trace:?}");
            for (k, at) in trace.iter().enumerate() {
                close(*at as f64, (k as u64 + 1) as f64 * period as f64 / 2.0, MS as f64);
            }
        }
        let hot = strip_fork(&library, "sense-strip@B", [10e-3, 1e-3, 10e-6, 120.0], Circuit::BLINK);
        assert!(hot.unwrap_err().contains("never extrapolated"));
        assert!(strip_fork(&library, "sense-strip@C", STRIP, Circuit::BLINK).is_err());
        // A thermal value under the electrical name is refused by its unit.
        let mut thermal = lince_specimen::properties::library::Library::default();
        {
            use lince_specimen::properties::library::Change;
            use lince_specimen::properties::material::{MaterialRevision, Property, Source};
            let mut m = MaterialRevision::new("sense-strip", "T").unwrap();
            m.accept(
                Property::new(
                    "electrical_conductivity",
                    "W/(m K)",
                    150.,
                    1.,
                    (283.15, 303.15),
                    Source::Supplier {
                        reference: "a thermal sheet".into(),
                    },
                    "T",
                )
                .unwrap(),
            )
            .unwrap();
            thermal.apply(&Change::Start(m)).unwrap();
        }
        let refused = strip_fork(&thermal, "sense-strip@T", STRIP, Circuit::BLINK).unwrap_err();
        assert!(refused.contains("W/(m K)"), "{refused}");
        let typed = strip_dimensions("10 mm, 1 mm, 10 µm, 20 °C").unwrap();
        for (found, want) in typed.into_iter().zip(STRIP) {
            close(found, want, want.abs() * 1e-12);
        }
    }

    /// Blink line 81 and 12 line 23: one copy forks its timing part (typed, then from the
    /// strip's material). Its estimate expires though its light looks the same, its comparison
    /// goes stale, a recheck finds 30 cycles and 1.5025 J in the nominal minute, and the slower
    /// blink is compared and accepted. The other copy keeps its revision, schedule and estimate.
    #[test]
    fn one_copy_forks_its_timing_part_and_is_rechecked_while_the_other_keeps_its_schedule() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let (one, two) = (lamps.add_timed(0), lamps.add_timed(0));
        assert!(lamps.compare(one).unwrap().passed);
        lamps.accept_comparison(one).unwrap();
        lamps.advance(1_200 * MS).unwrap();
        let other_before = lamps.lamps[two].trace.clone();

        let typed = typed_fork("144269.504 Ω", Circuit::BLINK).unwrap();
        lamps.fork(one, 1_200 * MS, typed).unwrap();
        let expired = lamps.accounting().ask("copy 1", Question::CycleEnergy).unwrap_err();
        assert!(expired.to_string().contains("recheck"), "{expired}");
        assert!(lamps.accounting().counted().contains_key("copy 2"));
        assert!(lamps.fork_text(one).contains("comparison stale"), "{}", lamps.fork_text(one));
        assert!(lamps.accept_comparison(one).unwrap_err().contains("stale"));
        // Detail and back does not check it: the estimate waits for its recheck.
        lamps.detail(one, 1_300 * MS).unwrap();
        lamps.time(one, 1_400 * MS).unwrap();
        assert!(lamps.accounting().ask("copy 1", Question::CycleEnergy).is_err());
        assert!(lamps.accounting().electrical_loads().is_empty(), "its load left all the same");

        // In Custom the same change comes from the strip's material.
        let mut library = lince_specimen::properties::library::Library::default();
        strip_revision(&mut library, "B", 6.931_471_805_6);
        let strip = strip_fork(&library, "sense-strip@B", STRIP, Circuit::BLINK).unwrap();
        lamps.fork(one, 1_400 * MS, strip).unwrap();
        let said = lamps.recheck(one).unwrap();
        assert!(said.contains("period 2 s"), "{said}");
        assert!(said.contains("30 complete cycles"), "{said}");
        let counted = lamps.accounting().counted()["copy 1"].value;
        close(30.0 * counted, 1.5025, 1e-3);
        assert_eq!(lamps.accounting().basis("copy 1").unwrap().material.0, "sense-strip@B");

        let comparison = lamps.compare(one).unwrap();
        assert!(comparison.passed, "{comparison:?}");
        lamps.accept_comparison(one).unwrap();
        assert!(lamps.fork_text(one).contains("accepted"), "{}", lamps.fork_text(one));

        // The other copy: the room's revision, its 500 ms schedule, its estimate untouched.
        lamps.advance(4_000 * MS).unwrap();
        let other = &lamps.lamps[two].trace;
        assert_eq!(other[..other_before.len()], other_before[..]);
        for (k, at) in other.iter().enumerate() {
            assert_eq!(*at, (k as u64 + 1) * 500 * MS);
        }
        assert!(lamps.fork_text(two).contains("the room's timing part"));
        close(lamps.accounting().counted()["copy 2"].value, 0.025_083_333, 1e-6);
        // The forked copy's edges now come a second apart.
        let mine = &lamps.lamps[one].trace;
        let last = mine[mine.len() - 1] - mine[mine.len() - 2];
        assert_eq!(last, 1_000 * MS);
    }

    fn placements(n: usize) -> Vec<(String, u32, bool)> {
        (0..n).map(|i| (format!("placement {i}"), i as u32, i == 0)).collect()
    }

    fn no_strip(_: &Fork) -> Result<Fork, String> {
        Err("no strip".to_owned())
    }

    /// Package line 145, `detail_reopen`: saved mid-blink, read back from its bytes and resumed
    /// at an unrelated instant of a new clock. Each copy's next edge falls due once, a quarter
    /// second on, whatever time passed; the detailed copy's located crossing agrees within 2 ms.
    #[test]
    fn a_saved_room_resumes_each_copy_at_its_phase_and_crosses_the_next_edge_once() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let detailed = lamps.add(0).unwrap();
        let timed = lamps.add_timed(0);
        let saved = lamps
            // The first placement overrides the room in detail. The second
            // inherits the room's approved timer, as in detail_reopen.
            .checkpoint(1_250 * MS, Some("definition".into()), true, &placements(2))
            .unwrap();
        let bytes = saved.write();
        let read = RoomCheckpoint::read(&bytes).unwrap();
        assert_eq!(read, saved);
        assert!(read.text().contains("1 detailed, 1 timed"), "{}", read.text());
        assert!(RoomCheckpoint::read(br#"{"schema":"other"}"#).is_err());

        let t0 = 7_000 * MS;
        let mut back = Lamps::from_checkpoint(Circuit::BLINK, &read, t0, true, &no_strip).unwrap();
        assert_eq!(back.solvers(), 1);
        let before = back.total_edges();
        back.advance(t0 + 240 * MS).unwrap();
        assert_eq!(back.total_edges(), before, "nothing falls due early");
        back.advance(t0 + 260 * MS).unwrap();
        assert_eq!(back.total_edges(), before + 2, "each copy crossed its next edge once");
        assert_eq!(back.lamps[timed].trace, vec![t0 + 250 * MS]);
        let crossed = back.lamps[detailed].trace[0];
        close(crossed as f64, (t0 + 250 * MS) as f64, 2.0 * MS as f64);
        assert_eq!(back.lamps[timed].edges, lamps.lamps[timed].edges + 1);
        // Nothing of the earlier run travels: one live timer, the timed copy's.
        assert_eq!(back.live_timers(), 1);
    }

    /// Package line 146: the same checkpoint resumed without a detailed solver runs the detailed
    /// copy on its timed light from its saved phase, denies an internal reading and keeps
    /// inspection; a checkpoint whose strip's material now gives another R1 is rejected whole.
    #[test]
    fn without_a_solver_the_room_runs_timed_and_a_changed_material_rejects_the_checkpoint() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let detailed = lamps.add(0).unwrap();
        let mut library = lince_specimen::properties::library::Library::default();
        strip_revision(&mut library, "B", 6.931_471_805_6);
        let strip = strip_fork(&library, "sense-strip@B", STRIP, Circuit::BLINK).unwrap();
        let forked = lamps.add_timed(0);
        lamps.fork(forked, 100 * MS, strip).unwrap();
        let saved = lamps.checkpoint(1_250 * MS, None, false, &placements(2)).unwrap();

        let same = |f: &Fork| strip_fork(&library, &f.revision, f.strip.unwrap(), Circuit::BLINK);
        let t0 = 3_000 * MS;
        let mut back = Lamps::from_checkpoint(Circuit::BLINK, &saved, t0, false, &same).unwrap();
        assert_eq!(back.solvers(), 0, "no circuit is solved");
        assert!(!back.solver());
        let denied = back.detail(detailed, t0).unwrap_err();
        assert!(denied.contains("without a detailed solver"), "{denied}");
        back.advance(t0 + 260 * MS).unwrap();
        let first = back.lamps[detailed].trace[0];
        close(first as f64, (t0 + 250 * MS) as f64, MS as f64);
        assert!(back.fork_text(forked).contains("sense-strip@B"));
        assert!(back.scope_text(detailed).contains("timed"), "{}", back.scope_text(detailed));
        // The forked copy still waits for its recheck: saving did not check it.
        assert!(back.accounting().awaiting("copy 2").is_some());

        let mut changed = lince_specimen::properties::library::Library::default();
        strip_revision(&mut changed, "B", 13.862_943_611_2);
        let other = |f: &Fork| strip_fork(&changed, &f.revision, f.strip.unwrap(), Circuit::BLINK);
        let rejected = Lamps::from_checkpoint(Circuit::BLINK, &saved, t0, true, &other).err().unwrap();
        assert!(rejected.contains("rejected"), "{rejected}");
        let empty = lince_specimen::properties::library::Library::default();
        let gone = |f: &Fork| strip_fork(&empty, &f.revision, f.strip.unwrap(), Circuit::BLINK);
        assert!(Lamps::from_checkpoint(Circuit::BLINK, &saved, t0, true, &gone).is_err());
    }

    /// Ailuros line 95: 256 timed copies saved and reopened; one circuit is examined in detail
    /// while the other 255 keep their timers and never solve, each saying which model it uses
    /// and which questions that model can answer.
    #[test]
    fn blink_room() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        for k in 0..256u64 {
            lamps.add_timed(k * MS);
        }
        let saved = lamps.checkpoint(1_300 * MS, None, true, &placements(256)).unwrap();
        let read = RoomCheckpoint::read(&saved.write()).unwrap();
        let t0 = 50_000 * MS;
        let mut back = Lamps::from_checkpoint(Circuit::BLINK, &read, t0, true, &no_strip).unwrap();
        assert_eq!((back.len(), back.solvers(), back.live_timers()), (256, 0, 256));
        back.detail(7, t0 + 10 * MS).unwrap();
        assert_eq!(back.solvers(), 1, "only the examined copy solves");
        back.advance(t0 + 1_000 * MS).unwrap();
        assert_eq!(back.solvers(), 1);
        assert_eq!(back.live_timers(), 255, "every other copy kept its timer");
        assert!(back.power_text(7).contains("detailed circuit"), "{}", back.power_text(7));
        let other = back.power_text(8);
        assert!(other.contains("timed light") && other.contains("cycle energy"), "{other}");
        assert!(other.contains("peak-demand-model"), "{other}");
        // Each copy kept its own phase: copy k was placed k ms after the first.
        for k in [0usize, 100, 255] {
            let first = back.lamps[k].trace[0];
            assert_eq!(first, t0 + ((1_500 + k as u64 - 1_300) * MS));
        }
    }

    /// Package line 144: an approved comparison keeps its result and the digest of the inputs it
    /// covers. A changed source expires it and offers keeping the old revision, repeating it or
    /// continuing with a visible assumption; an assumed rounded half-period stays an editable
    /// setting apart from the comparison, and both travel in the room's checkpoint.
    #[test]
    fn an_expired_comparison_offers_the_old_revision_a_repeat_or_a_visible_assumption() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let copy = lamps.add_timed(0);
        let compared = lamps.compare(copy).unwrap();
        assert_eq!(
            compared.digest,
            lince_ailuros_project::session::sha256_hex(compared.inputs.as_bytes())
        );
        lamps.accept_comparison(copy).unwrap();
        assert!(lamps.offers(copy).is_empty(), "a covering comparison offers nothing");

        let doubled = typed_fork("144269.504 Ω", Circuit::BLINK).unwrap();
        lamps.fork(copy, 100 * MS, doubled).unwrap();
        assert_eq!(
            lamps.offers(copy),
            vec![OnExpiry::KeepOld, OnExpiry::Repeat, OnExpiry::AssumeVisibly]
        );
        let text = lamps.fork_text(copy);
        assert!(
            text.contains("offered: Keep old revision, Compare behaviors, Continue with assumption"),
            "{text}"
        );

        lamps.assume(copy, 200 * MS, 1_000.0).unwrap();
        assert_eq!(lamps.half_of(copy), 1_000 * MS);
        let text = lamps.fork_text(copy);
        assert!(text.contains("rounded assumption") && text.contains("comparison stale"), "{text}");
        lamps.assume(copy, 300 * MS, 999.0).unwrap();
        assert_eq!(lamps.half_of(copy), 999 * MS, "the assumption stays editable");
        let saved = lamps.checkpoint(400 * MS, None, false, &placements(1)).unwrap();
        let read = RoomCheckpoint::read(&saved.write()).unwrap();
        assert!(read.copies[0].assumed);
        assert_eq!(read.copies[0].comparison.as_ref().unwrap().digest, compared.digest);

        lamps.keep_old(copy, 500 * MS).unwrap();
        assert_eq!(lamps.half_of(copy), 500 * MS);
        assert!(lamps.offers(copy).is_empty(), "the old comparison covers it again");
        let text = lamps.fork_text(copy);
        assert!(text.contains("the room's timing part") && text.contains("accepted"), "{text}");
        assert!(lamps.recheck(copy).is_ok());
        assert!(lamps.keep_old(copy, 600 * MS).is_err(), "nothing earlier is left to keep");
    }

    /// Behavior line 65: a timed light fitted on half of a measured trace and validated on the
    /// held-out half is adopted as an equivalent for light timing; one that fails on the held-out
    /// intervals leaves the copy's model and every other copy as they were. The builder's
    /// assumption and the verified equivalent read apart.
    #[test]
    fn a_fit_is_validated_on_held_out_intervals_and_a_failed_one_changes_nothing() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let (copy, other) = (lamps.add_timed(0), lamps.add_timed(0));
        let steady: Vec<u64> = (0..9).map(|k| k * 1_001 * MS).collect();
        let fit = lamps.fit(copy, 10 * MS, &steady).unwrap();
        assert_eq!((fit.half_ns, fit.fitted_on, fit.validated_on), (1_001 * MS, 4, 4));
        assert!(fit.passed);
        assert_eq!(lamps.half_of(copy), 1_001 * MS);
        assert!(lamps.fork_text(copy).contains("light timing only"), "{}", lamps.fork_text(copy));
        assert_eq!(lamps.half_of(other), 500 * MS);

        // The held-out half drifts 3 ms per interval: refused, the fitted model stays.
        let mut drifting = steady[..5].to_vec();
        for k in 1..=4 {
            drifting.push(drifting[4] + k * 1_004 * MS);
        }
        let failed = lamps.fit(copy, 20 * MS, &drifting).unwrap();
        assert!(!failed.passed && failed.worst_ns > 2.0 * MS as f64, "{failed:?}");
        assert_eq!(lamps.half_of(copy), 1_001 * MS);
        assert!(lamps.fit(copy, 30 * MS, &steady[..4]).is_err(), "three intervals are too few");
        assert_eq!(
            measured_edges("0, 1001 ms 2002").unwrap(),
            vec![0, 1_001 * MS, 2_002 * MS]
        );

        assert!(measured_edges("ms 1001").is_err());
        assert!(measured_edges("0ms ms").is_err());
        assert!(measured_edges("0, ms").is_err());
        assert!(measured_edges("1e300 ms").is_err());

        // A builder's assumption reads as one; the comparison is a separate verdict.
        let doubled = typed_fork("144269.504 Ω", Circuit::BLINK).unwrap();
        lamps.compare(other).unwrap();
        lamps.fork(other, 40 * MS, doubled).unwrap();
        lamps.assume(other, 50 * MS, 1_000.0).unwrap();
        let assumed = lamps.fork_text(other);
        assert!(assumed.contains("assumption, not verified"), "{assumed}");
        assert!(!assumed.contains("light timing only"), "{assumed}");
    }

    /// Fidelity line 37: each alternative keeps its own typed interface — ports with units,
    /// signs and reference, timing, conditions, error limits, provenance, state maps both ways
    /// and its measured cost — and the timed light promises no current, so a question for it is
    /// unavailable rather than zero.
    #[test]
    fn each_alternative_keeps_a_typed_interface_with_its_own_promises_and_cost() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let copy = lamps.add_timed(0);
        let [detailed, timed, equivalent] =
            <[_; 3]>::try_from(lamps.interfaces(copy).unwrap()).unwrap();
        assert!(equivalent.answers("supply current") && !equivalent.answers("SENSE"));
        assert!(detailed.answers("supply current") && detailed.answers("light"));
        assert!(timed.answers("light") && !timed.answers("supply current"));
        assert_eq!(detailed.outputs[1].reference.as_deref(), Some("RET"));
        assert!(timed.provenance.contains("not compared"), "{}", timed.provenance);
        assert!(timed.cost.is_none() && timed.text().contains("cost not measured"));
        assert!(timed.timing.contains("half-period 500 ms"), "{}", timed.timing);

        lamps.compare(copy).unwrap();
        lamps.accept_comparison(copy).unwrap();
        let cost = cost(Circuit::BLINK, 3, 3_000 * MS, 500 * MS, 4).unwrap();
        lamps.measured = Some(cost.medians());
        let after = lamps.interfaces(copy).unwrap();
        assert!(after[1].provenance.contains("verified for light timing"), "{}", after[1].provenance);
        assert_eq!(after[1].cost.unwrap().solver_steps, 0, "the timer integrates nothing");
        assert!(after[0].cost.unwrap().solver_steps > 0);

        let mut broken = after[1].clone();
        broken.error_limits.clear();
        assert!(broken.check().is_err(), "a promised output needs an error limit");
        let mut unmapped = after[0].clone();
        unmapped.state_out.clear();
        assert!(unmapped.check().is_err(), "a state map is needed each way");
    }

    /// Behavior line 64 and Fidelity line 39: one revision offers its circuit, an equivalent for
    /// its terminals and the timed light. The equivalent replaces the internal elements: no
    /// circuit is solved behind it, it is one electrical load and nothing is estimated besides,
    /// and its current agrees with the solved circuit's lit and dark draw.
    #[test]
    fn the_terminal_equivalent_draws_the_circuits_current_with_no_circuit_behind_it() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let copy = lamps.add(0).unwrap();
        lamps.advance(250 * MS).unwrap();
        let lit = lamps.supply_amps(copy).unwrap();
        lamps.advance(750 * MS).unwrap();
        let dark = lamps.supply_amps(copy).unwrap();
        lamps.set_equivalent(copy, true).unwrap();
        lamps.time(copy, 760 * MS).unwrap();
        assert_eq!(lamps.solvers(), 0, "no circuit is solved behind its substitute");
        assert!(lamps.accounting().counted().is_empty(), "nothing estimated besides the load");
        assert_eq!(lamps.accounting().electrical_loads().len(), 1);
        let off = lamps.supply_amps(copy).unwrap();
        close(off, dark, 0.5e-3);
        lamps.advance(1_010 * MS).unwrap();
        let on = lamps.supply_amps(copy).unwrap();
        close(on, lit, 0.5e-3);
        assert!(lamps.power_text(copy).contains("terminal equivalent"));
        // The light alone: the load leaves and its energy is counted once instead.
        lamps.set_equivalent(copy, false).unwrap();
        assert!(lamps.supply_amps(copy).is_none(), "the timed light promises no current");
        assert!(lamps.accounting().electrical_loads().is_empty());
        assert_eq!(lamps.accounting().counted().len(), 1);
    }

    /// Package line 143: the approved choice is saved apart from the model that ran. A copy
    /// approved in detail, resumed where no solver exists, runs timed there and is saved again
    /// still approved in detail; resumed where the solver exists it comes back in detail at its
    /// phase. A child's own selection — the copy's forked timing part — survives the room's timer,
    /// and every copy is named by its placement, nothing else.
    #[test]
    fn the_approved_choice_survives_a_machine_that_runs_another_model() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let copy = lamps.add(0).unwrap();
        let forked = lamps.add_timed(0);
        let doubled = typed_fork("144269.504 Ω", Circuit::BLINK).unwrap();
        lamps.fork(forked, 100 * MS, doubled).unwrap();
        // The room is pinned to its timer; copy 1 holds its own override in detail.
        let first = lamps.checkpoint(1_250 * MS, None, true, &placements(2)).unwrap();
        assert_eq!(first.copies[copy].approved, Some(Approved::Detailed));
        assert_eq!(first.copies[forked].approved, Some(Approved::Timed));
        assert_eq!(first.copies[1].placement, "placement 1");

        let mut elsewhere =
            Lamps::from_checkpoint(Circuit::BLINK, &first, 2_000 * MS, false, &no_strip).unwrap();
        assert_eq!(elsewhere.solvers(), 0);
        let second = elsewhere
            .checkpoint(2_100 * MS, None, true, &placements(2))
            .unwrap();
        assert!(matches!(second.copies[copy].model, SavedModel::Timed { .. }));
        assert_eq!(second.copies[copy].approved, Some(Approved::Detailed), "kept, not replaced");
        assert!(second.copies[forked].fork.is_some(), "the child's selection survives");

        let mut home =
            Lamps::from_checkpoint(Circuit::BLINK, &second, 9_000 * MS, true, &no_strip).unwrap();
        assert_eq!(home.solvers(), 1, "back in detail where the circuit can run");
        assert_eq!(home.half_of(forked), 1_000 * MS);
        // Saved at 2.1 s of a run whose edge fell at 2.25 s: the next crossing 150 ms on.
        home.advance(9_000 * MS + 160 * MS).unwrap();
        let crossed = home.lamps[copy].trace[0];
        close(crossed as f64, (9_000 + 150) as f64 * MS as f64, 2.0 * MS as f64);
    }

    /// Behavior line 93, `model_isolation`: two copies of one definition, each lamp's circuit
    /// built on the same private node names in a group of its own. Only copy 1 is driven — its
    /// own timing part, undone by Keep old revision, then forked again. Copy 2 keeps its
    /// parameters and its capacitor's stored charge through a session Undo and Redo of a later
    /// placement, a reopen from the saved bytes and a replay of its own trace.
    #[test]
    fn driving_one_copy_leaves_the_other_through_undo_reopen_and_replay() {
        use std::cell::RefCell;
        use std::collections::BTreeSet;

        use lince_ailuros_project::ProjectId;
        use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
        use lince_scene::ids::SlotId;

        let placement = || {
            ObjectRef::new(
                ProjectId("room".to_owned()),
                Vec::new(),
                Discipline::Assembly,
                ObjectKey::Placement(SlotId::generate()),
            )
            .unwrap()
        };
        let mut lamps = Lamps::new(Circuit::BLINK);
        let mut room = super::super::Room::default();
        let (one, two) = (lamps.add(0).unwrap(), lamps.add(0).unwrap());
        room.placements = vec![placement(), placement()];
        lamps.advance(300 * MS).unwrap();
        let charge = lamps.sense(two).expect("copy 2 is solved in detail");
        let half = lamps.half_of(two);
        assert_eq!(lamps.half_of(one), half, "one definition, one timing part");

        // Drive copy 1 alone.
        let own = typed_fork("144269.504 Ω", Circuit::BLINK).unwrap();
        lamps.fork(one, 300 * MS, own.clone()).unwrap();
        assert_ne!(lamps.half_of(one), half);
        assert_eq!(lamps.half_of(two), half);
        assert_eq!(lamps.sense(two), Some(charge), "the same node names, another group");
        // Its undo: Keep old revision puts copy 1 back; copy 2 never moved.
        lamps.keep_old(one, 300 * MS).unwrap();
        assert_eq!(lamps.half_of(one), half);
        assert_eq!(lamps.sense(two), Some(charge));
        lamps.fork(one, 300 * MS, own).unwrap();

        // A third copy is placed, then the session's Undo takes its placement back and Redo
        // returns it: the room follows, and the first two copies are untouched.
        let present: RefCell<BTreeSet<String>> = RefCell::new(BTreeSet::new());
        let third = placement();
        lamps.add_timed(300 * MS);
        room.placements.push(third.clone());
        for p in &room.placements {
            present.borrow_mut().insert(p.to_text());
        }
        let holds = |p: &ObjectRef| present.borrow().contains(&p.to_text());
        assert!(follow(&mut room, &mut lamps, &holds, 300 * MS).unwrap().is_empty());
        present.borrow_mut().remove(&third.to_text());
        let undone = follow(&mut room, &mut lamps, &holds, 300 * MS).unwrap();
        assert!(undone[0].starts_with("1 copy(ies) left"), "{undone:?}");
        assert_eq!((lamps.len(), room.placements.len()), (2, 2));
        assert_eq!(room.retired, vec![third.clone()]);
        assert_eq!(lamps.sense(two), Some(charge));
        assert_ne!(lamps.half_of(one), lamps.half_of(two));
        present.borrow_mut().insert(third.to_text());
        let redone = follow(&mut room, &mut lamps, &holds, 300 * MS).unwrap();
        assert!(redone[0].starts_with("1 copy(ies) placed again"), "{redone:?}");
        assert_eq!(room.placements.last(), Some(&third));
        assert!(room.retired.is_empty());
        assert_eq!(lamps.sense(two), Some(charge));
        assert_eq!(lamps.half_of(two), half);

        // Reopen from the saved bytes: copy 2 comes back with its own charge and timing part.
        let saved = lamps
            .checkpoint(300 * MS, Some("definition".into()), false, &placements(3))
            .unwrap();
        let read = RoomCheckpoint::read(&saved.write()).unwrap();
        let t0 = 5_000 * MS;
        let mut back = Lamps::from_checkpoint(Circuit::BLINK, &read, t0, true, &no_strip).unwrap();
        close(back.sense(two).expect("still in detail"), charge, 1e-6);
        assert_eq!(back.half_of(two), half);
        assert_ne!(back.half_of(one), half, "copy 1 keeps its own timing part");

        // Replay copy 2's own trace: its recorded interval, and copy 1's part stays its own.
        back.time(two, t0).unwrap();
        back.advance(t0 + 1_800 * MS).unwrap();
        assert!(back.replay(two, true).unwrap() >= 1);
        let due = back.due(two).expect("copy 2 is armed");
        let last = *back.lamps[two].trace.last().expect("copy 2 changed");
        back.advance(due).unwrap();
        assert_eq!(*back.lamps[two].trace.last().unwrap() - last, half);
        assert_eq!(back.half_of(two), half);
        assert_ne!(back.half_of(one), half);

        // A placement deleted from inside the room stops its copy by name, never renumbering.
        present.borrow_mut().remove(&room.placements[1].to_text());
        let said = follow(&mut room, &mut lamps, &holds, 300 * MS).unwrap();
        assert!(said[0].starts_with("copy 2 is stopped"), "{said:?}");
        assert_eq!(lamps.len(), 3);
        assert_eq!(lamps.stopped(two), Some(true));
        assert_eq!(lamps.stopped(one), Some(false));
    }
}
