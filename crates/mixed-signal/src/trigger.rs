//! The [blinking lamp](../../../institute/trails/final/ailuros/Blink.lingua)'s trigger: a stateful
//! mixed-signal capability declared beside a model's electrical primitives (Behavior, "Add the
//! blinking lamp trigger as a separate mixed-signal capability alongside the electrical
//! primitives").
//!
//! A list of passive elements cannot encode hysteresis on its own, so the trigger is never a
//! primitive of [`crate::behavior::REGISTRY`]. An `ailuros.behavior/1` definition names it in its
//! own `trigger` entry next to `elements`: [`Spec`] is what that entry declares and
//! [`Spec::check`] refuses, [`crate::behavior::Definition::expand`] lowers its drive to two solver
//! elements in the occurrence's own range ([`Bound`]), and [`Trigger`] advances its state against
//! the solved network.
//!
//! Everything it does is declared, field by field:
//!
//! - **State.** One input level, `low` or `high`, and the output Q that follows from it through
//!   the `polarity`. `initial` is Q's level when the trigger is attached. The input reads high once
//!   the sense reaches `rising_volts` from below and low once it reaches `falling_volts` from
//!   above; between the two it keeps its previous level. Unpowered there is no level at all
//!   (`None`), never a guessed one.
//! - **Threshold order.** `falling_volts < rising_volts`, both finite and measured from the
//!   trigger's return. Equal or reversed thresholds are refused: there would be no hysteresis.
//! - **Input.** `continuous`: the solver locates the crossing (`Group::advance_edges`); only the
//!   threshold the present level can leave by is armed, with its direction, and it is rebuilt
//!   after every accepted edge, so the wrong crossing direction is never reported. `sampled`: the
//!   sense is read every `period_seconds` from the instant of attachment, and a level between the
//!   thresholds is retained. Either way the drive changes on the next microstep at that instant,
//!   as a new revision of the network, and the capacitor's charge carries across it.
//! - **Drive.** `ideal-rails`: an ideal source from Q to the return holds Q at the supply's
//!   voltage while high and at the return while low. A current mirror from the supply to the
//!   return draws exactly the current Q delivers while high, so the supply's demand counts the
//!   output current once and an isolated source at Q can never report zero battery demand. While
//!   low the mirror draws nothing and Q sinks its current to the return.
//! - **Supply.** Powered while the supply port stands at least `minimum_volts` above the return,
//!   read when the trigger is attached, at the start of every run and at every edge. Below it the
//!   trigger is unpowered: `output-low` holds Q at the return and the state reads no level. When
//!   the supply returns, the state starts again from `initial`.
//!
//! **The LED is an indicator.** The synthetic LED of the lamp ([`led`]) is the exponential diode
//! `Blink.lingua` states, and it is lit only above [`LIT_AMPS`] ([`lit`]). It says whether light is
//! shown, not how much: luminous flux needs a separate light model.
//!
//! **A timed alternative is not here.** A trigger is always solved with its network; replacing the
//! assembled lamp with timing alone goes through Simulation detail (`Fidelity.lingua`), never
//! through this capability.

use crate::behavior::{self, Analysis, Definition, Error, Provenance};
use crate::dialect::EVALUATOR;
use lince_network_solver::{
    Element, ElementId, Error as NumericError, Fired, Group, Model, Monitor, Node,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The only trigger revision this reader runs. Another is preserved for inspection and refused
/// by [`Spec::check`].
pub const KIND: &str = "schmitt/1";

/// The LED of the lamp is lit above 5 mA and dark otherwise.
pub const LIT_AMPS: f64 = 0.005;

/// The synthetic LED's thermal voltage: `Blink.lingua`'s 0.10 V.
pub const LED_THERMAL_VOLTS: f64 = 0.10;

/// The blinking lamp's trigger ports, in the order its model declares them.
pub const BLINK_PORTS: [&str; 4] = ["VCC", "RET", "SENSE", "Q"];

/// The synthetic LED: `I = Is (exp(V / 0.10 V) − 1)` with `Is = 0.01 / (exp(20) − 1)` A, so it
/// carries exactly 10 mA at 2 V.
pub fn led() -> Model {
    Model::Diode {
        saturation_amps: 0.01 / (20_f64.exp() - 1.),
        thermal_volts: LED_THERMAL_VOLTS,
    }
}

/// Whether the LED carrying `amps` from anode to cathode shows light: above [`LIT_AMPS`] only.
pub fn lit(amps: f64) -> bool {
    amps > LIT_AMPS
}

/// How Q follows the input level.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Polarity {
    /// Q is high while the input is low: the lamp's trigger.
    Inverting,
    /// Q is high while the input is high.
    NonInverting,
}

/// A logic level.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Low,
    High,
}

impl Level {
    pub fn flip(self) -> Level {
        match self {
            Level::Low => Level::High,
            Level::High => Level::Low,
        }
    }
}

impl Polarity {
    /// The output for an input level, and, the map being its own inverse, the input for an
    /// output level.
    pub fn map(self, level: Level) -> Level {
        match self {
            Polarity::Inverting => level.flip(),
            Polarity::NonInverting => level,
        }
    }
}

/// How the input is read.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Input {
    /// The solver locates each crossing to the nanosecond.
    Continuous,
    /// The sense is read every `period_seconds`.
    Sampled { period_seconds: f64 },
}

/// How Q is driven.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Drive {
    /// Q exactly at the supply while high and at the return while low; the supply delivers the
    /// output current.
    IdealRails,
}

/// What an unpowered trigger does.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unpowered {
    /// Q held at the return; the state reads no level.
    OutputLow,
}

/// When the trigger is powered and what it does when it is not.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Power {
    pub minimum_volts: f64,
    pub unpowered: Unpowered,
}

/// One trigger exactly as a definition stores it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub id: String,
    /// Literally [`KIND`] for this reader.
    pub kind: String,
    pub polarity: Polarity,
    /// The node the input reads.
    pub sense: String,
    /// The node Q drives.
    pub output: String,
    /// The node the high rail and the output current come from.
    pub supply: String,
    /// The node every level is measured from and the low rail.
    #[serde(rename = "return")]
    pub ret: String,
    pub rising_volts: f64,
    pub falling_volts: f64,
    pub input: Input,
    /// Q's level when the trigger is attached and when its supply returns.
    pub initial: Level,
    pub drive: Drive,
    pub power: Power,
}

/// The largest sampling period admitted, seconds: one hour.
const MAX_PERIOD_SECONDS: f64 = 3600.;

impl Spec {
    /// The sampling period in whole nanoseconds, for a sampled input.
    pub fn period_ns(&self) -> Option<u64> {
        match self.input {
            Input::Continuous => None,
            Input::Sampled { period_seconds } => Some((period_seconds * 1e9).round() as u64),
        }
    }

    /// Every declared field against the definition's own `nodes`, before anything is expanded.
    pub fn check(&self, nodes: &BTreeSet<String>) -> Result<(), Error> {
        if !behavior::name(&self.id) {
            return Err(Error::Schema(format!(
                "trigger: {:?} is not a name",
                self.id
            )));
        }
        if self.kind != KIND {
            return Err(Error::Schema(format!(
                "trigger {:?}: kind {:?} is not run by this reader, which runs {KIND:?}; the \
                 document is kept for inspection",
                self.id, self.kind
            )));
        }
        let mut seen = BTreeSet::new();
        for pin in [&self.sense, &self.output, &self.supply, &self.ret] {
            if !nodes.contains(pin) {
                return Err(Error::DanglingPin {
                    element: self.id.clone(),
                    pin: pin.clone(),
                });
            }
            if !seen.insert(pin) {
                return Err(Error::DuplicateId(format!(
                    "trigger {}: {pin} is named for two of sense, output, supply and return",
                    self.id
                )));
            }
        }
        for (field, value) in [
            ("rising_volts", self.rising_volts),
            ("falling_volts", self.falling_volts),
            ("power.minimum_volts", self.power.minimum_volts),
        ] {
            if !value.is_finite() {
                return Err(Error::NonFinite(format!("trigger {}.{field}", self.id)));
            }
        }
        if self.falling_volts >= self.rising_volts {
            return Err(Error::Schema(format!(
                "trigger {}: falling_volts {} must lie below rising_volts {}; without that order \
                 there is no hysteresis",
                self.id, self.falling_volts, self.rising_volts
            )));
        }
        if self.power.minimum_volts <= 0. {
            return Err(Error::OutOfRange {
                input: format!("trigger {}.power.minimum_volts", self.id),
                value: self.power.minimum_volts,
                min: f64::MIN_POSITIVE,
                max: f64::MAX,
            });
        }
        if let Input::Sampled { period_seconds } = self.input {
            if !period_seconds.is_finite() {
                return Err(Error::NonFinite(format!(
                    "trigger {}.input.sampled.period_seconds",
                    self.id
                )));
            }
            if !(1e-9..=MAX_PERIOD_SECONDS).contains(&period_seconds) {
                return Err(Error::OutOfRange {
                    input: format!("trigger {}.input.sampled.period_seconds", self.id),
                    value: period_seconds,
                    min: 1e-9,
                    max: MAX_PERIOD_SECONDS,
                });
            }
        }
        Ok(())
    }

    /// The drive of one occurrence: an ideal source from Q to the return, `first`, and the
    /// supply's mirror of its current, `first + 1`, both starting released (0 V, gain 0).
    pub(crate) fn lower(
        &self,
        occurrence: &str,
        local: &BTreeMap<String, Node>,
        first: ElementId,
    ) -> Result<(Bound, [Element; 2]), Error> {
        let node = |pin: &String| {
            local.get(pin).copied().ok_or_else(|| Error::DanglingPin {
                element: self.id.clone(),
                pin: pin.clone(),
            })
        };
        let mirror = first.checked_add(1).ok_or(Error::Budget {
            budget: "solver element identifiers",
            limit: ElementId::MAX as usize,
            found: 1,
        })?;
        let bound = Bound {
            occurrence: occurrence.to_owned(),
            spec: self.clone(),
            sense: node(&self.sense)?,
            output: node(&self.output)?,
            supply: node(&self.supply)?,
            ret: node(&self.ret)?,
            drive: first,
            mirror,
        };
        let elements = [
            Element {
                id: first,
                a: bound.output,
                b: bound.ret,
                model: Model::Voltage { volts: 0. },
            },
            Element {
                id: mirror,
                a: bound.supply,
                b: bound.ret,
                model: Model::Controlled {
                    source: first,
                    gain: 0.,
                },
            },
        ];
        Ok((bound, elements))
    }

    /// What the trigger declares, in words, for the editor to show before anything is kept.
    pub fn describe(&self) -> String {
        let polarity = match self.polarity {
            Polarity::Inverting => "inverting",
            Polarity::NonInverting => "non-inverting",
        };
        let input = match self.input {
            Input::Continuous => format!(
                "continuous crossing: the solver locates the {} V rising or {} V falling crossing \
                 of {} and the drive changes on the next microstep at that instant",
                self.rising_volts, self.falling_volts, self.sense
            ),
            Input::Sampled { .. } => format!(
                "sampled input: {} is read every {} ms from attachment, a level between the \
                 thresholds is retained, and the drive changes on the next microstep after the \
                 sample",
                self.sense,
                self.period_ns().unwrap_or(0) as f64 / 1e6
            ),
        };
        let initial = match self.initial {
            Level::High => "high",
            Level::Low => "low",
        };
        let unpowered = match self.power.unpowered {
            Unpowered::OutputLow => "Q held at the return and no logic level",
        };
        format!(
            "trigger {} {} {polarity} · {input} · state: Q starts {initial}, input high at or \
             above {} V and low at or below {} V from {}, kept between · threshold order: \
             falling {} V below rising {} V · drive: ideal rails, Q at {} while high and at {} \
             while low, the output current drawn from {} once · supply: powered from {} V across \
             {}–{}; below it {unpowered}; restored, Q starts {initial} again · indicator: the \
             synthetic LED, lit above {} mA",
            self.id,
            self.kind,
            self.rising_volts,
            self.falling_volts,
            self.ret,
            self.falling_volts,
            self.rising_volts,
            self.supply,
            self.ret,
            self.supply,
            self.power.minimum_volts,
            self.supply,
            self.ret,
            (LIT_AMPS * 1e6).round() / 1e3
        )
    }
}

/// The blinking lamp's trigger as `Blink.lingua` states it: inverting, Q low on the rising
/// crossing of 10/3 V and high on the falling crossing of 5/3 V, Q high at the start, driven
/// between ideal rails, powered from 4.5 V (a stated test value below the 5 V battery).
pub fn blink(input: Input) -> Spec {
    Spec {
        id: "trigger".to_owned(),
        kind: KIND.to_owned(),
        polarity: Polarity::Inverting,
        sense: BLINK_PORTS[2].to_owned(),
        output: BLINK_PORTS[3].to_owned(),
        supply: BLINK_PORTS[0].to_owned(),
        ret: BLINK_PORTS[1].to_owned(),
        rising_volts: 10. / 3.,
        falling_volts: 5. / 3.,
        input,
        initial: Level::High,
        drive: Drive::IdealRails,
        power: Power {
            minimum_volts: 4.5,
            unpowered: Unpowered::OutputLow,
        },
    }
}

/// The blinking lamp's trigger as a whole `ailuros.behavior/1` definition on [`BLINK_PORTS`],
/// with no primitive of its own: the lamp's R1, C1, R2 and LED are parts of the sheet.
pub fn blink_definition(input: Input) -> Definition {
    let id = match input {
        Input::Continuous => "schmitt-blink-continuous".to_owned(),
        Input::Sampled { period_seconds } => {
            format!("schmitt-blink-sampled-{}-ns", (period_seconds * 1e9).round())
        }
    };
    Definition {
        schema: behavior::SCHEMA.to_owned(),
        id,
        revision: "1".to_owned(),
        interface: KIND.to_owned(),
        evaluator: EVALUATOR.to_owned(),
        ports: BLINK_PORTS.iter().map(|p| (*p).to_owned()).collect(),
        private_nodes: None,
        parameters: BTreeMap::new(),
        controls: BTreeMap::new(),
        tables: BTreeMap::new(),
        elements: Vec::new(),
        trigger: Some(blink(input)),
        analyses: vec![Analysis::Transient],
        limits: BTreeMap::from([
            (
                "drive".to_owned(),
                "ideal rails, driver losses unmodeled".to_owned(),
            ),
            ("supply".to_owned(), "aging unmodeled".to_owned()),
        ]),
        provenance: Provenance {
            origin: "Blink.lingua".to_owned(),
            validation: "analytic only".to_owned(),
            digest: None,
            reuse_terms: None,
        },
    }
}

/// One expanded trigger: its declaration, the solver nodes of its four roles and its two drive
/// elements.
#[derive(Clone, Debug, PartialEq)]
pub struct Bound {
    pub occurrence: String,
    pub spec: Spec,
    pub sense: Node,
    pub output: Node,
    pub supply: Node,
    pub ret: Node,
    /// The ideal source from Q to the return.
    pub drive: ElementId,
    /// The supply's mirror of the drive's current.
    pub mirror: ElementId,
}

/// Why the trigger's state changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cause {
    /// The solver located a threshold crossing.
    Crossing,
    /// A sample read a level past a threshold.
    Sample,
    /// The supply fell below its minimum.
    PowerLost,
    /// The supply returned.
    PowerRestored,
}

/// One accepted change of state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub at_ns: u64,
    pub cause: Cause,
    /// Q after the change; `None` while unpowered.
    pub output: Option<Level>,
    /// The sense, from the return, when the change was accepted.
    pub sense_volts: f64,
}

/// What the trigger watches next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Next {
    /// The sense rising through this level, from the return.
    Rising(f64),
    /// The sense falling through this level, from the return.
    Falling(f64),
    /// The next sample instant.
    Sample(u64),
    /// Nothing until the supply returns.
    Power,
}

/// The trigger's own state, kept with a checkpoint of its group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Checkpoint {
    /// The input level; `None` while unpowered.
    pub input: Option<Level>,
    /// The threshold or sample instant it watches next.
    pub next: Next,
    pub next_sample_ns: u64,
    /// The drive's applied volts and mirror gain.
    pub applied: (f64, f64),
}

/// What one run did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub edges: Vec<Edge>,
    /// Integration steps the solver took.
    pub steps: u64,
}

/// One trigger advancing against its solved network.
#[derive(Clone, Debug, PartialEq)]
pub struct Trigger {
    bound: Bound,
    input: Option<Level>,
    next_sample_ns: u64,
    applied: (f64, f64),
}

impl Trigger {
    /// Attach to the group its expansion was solved in, at Q's declared initial level.
    pub fn attach(bound: Bound, group: &mut Group) -> Result<Trigger, NumericError> {
        let initial = bound.spec.initial;
        Self::resume(bound, group, initial)
    }

    /// Attach with Q at `output`, as a lamp rebuilt mid-cycle is.
    pub fn resume(
        bound: Bound,
        group: &mut Group,
        output: Level,
    ) -> Result<Trigger, NumericError> {
        let input = bound.spec.polarity.map(output);
        let mut trigger = Trigger {
            next_sample_ns: group
                .time_ns()
                .saturating_add(bound.spec.period_ns().unwrap_or(0)),
            bound,
            input: Some(input),
            applied: (0., 0.),
        };
        if trigger.supply_volts(group)? < trigger.bound.spec.power.minimum_volts {
            trigger.input = None;
        }
        trigger.apply(group)?;
        Ok(trigger)
    }

    pub fn bound(&self) -> &Bound {
        &self.bound
    }

    /// The input level; `None` while unpowered.
    pub fn input(&self) -> Option<Level> {
        self.input
    }

    /// Q's level; `None` while unpowered.
    pub fn output(&self) -> Option<Level> {
        self.input.map(|level| self.bound.spec.polarity.map(level))
    }

    /// What the trigger watches next.
    pub fn next(&self) -> Next {
        let spec = &self.bound.spec;
        match (self.input, spec.input) {
            (None, _) => Next::Power,
            (Some(_), Input::Sampled { .. }) => Next::Sample(self.next_sample_ns),
            (Some(Level::Low), Input::Continuous) => Next::Rising(spec.rising_volts),
            (Some(Level::High), Input::Continuous) => Next::Falling(spec.falling_volts),
        }
    }

    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            input: self.input,
            next: self.next(),
            next_sample_ns: self.next_sample_ns,
            applied: self.applied,
        }
    }

    /// Return to `checkpoint`; the owner restores the group's own state beside it.
    pub fn restore(&mut self, checkpoint: Checkpoint) {
        self.input = checkpoint.input;
        self.next_sample_ns = checkpoint.next_sample_ns;
        self.applied = checkpoint.applied;
    }

    /// The current the trigger draws from its supply, amperes: Q's output current while high,
    /// counted here once, and nothing while low.
    pub fn drawn_amps(&self, group: &Group) -> Result<f64, NumericError> {
        group.amps(self.bound.mirror)
    }

    fn supply_volts(&self, group: &Group) -> Result<f64, NumericError> {
        Ok(group.volts(self.bound.supply)? - group.volts(self.bound.ret)?)
    }

    fn sense_volts(&self, group: &Group) -> Result<f64, NumericError> {
        Ok(group.volts(self.bound.sense)? - group.volts(self.bound.ret)?)
    }

    /// Q to the rail its level selects, as a new revision at the present instant: the drive at
    /// the supply's present voltage and the mirror drawing the output current while high, both
    /// released while low or unpowered.
    fn apply(&mut self, group: &mut Group) -> Result<(), NumericError> {
        let wanted = match self.output() {
            Some(Level::High) => (self.supply_volts(group)?, -1.),
            _ => (0., 0.),
        };
        // The same level on a supply that has not moved is no new revision: re-solving the
        // instant would only discard the step the solver holds, and move where later steps fall
        // with where a run happens to be read.
        if wanted.1 == self.applied.1 && (wanted.0 - self.applied.0).abs() <= FOLLOW_VOLTS {
            return Ok(());
        }
        let (volts, gain) = wanted;
        group.edit(group.revision(), self.bound.drive, Model::Voltage { volts })?;
        group.edit(
            group.revision(),
            self.bound.mirror,
            Model::Controlled {
                source: self.bound.drive,
                gain,
            },
        )?;
        self.applied = wanted;
        Ok(())
    }

    /// Read the supply: lose or regain power, then drive Q.
    fn refresh(&mut self, group: &mut Group, edges: &mut Vec<Edge>) -> Result<(), NumericError> {
        let powered = self.supply_volts(group)? >= self.bound.spec.power.minimum_volts;
        let cause = match (self.input.is_some(), powered) {
            (true, false) => {
                self.input = None;
                Some(Cause::PowerLost)
            }
            (false, true) => {
                self.input = Some(self.bound.spec.polarity.map(self.bound.spec.initial));
                self.next_sample_ns = group
                    .time_ns()
                    .saturating_add(self.bound.spec.period_ns().unwrap_or(0));
                Some(Cause::PowerRestored)
            }
            _ => None,
        };
        self.apply(group)?;
        if let Some(cause) = cause {
            edges.push(Edge {
                at_ns: group.time_ns(),
                cause,
                output: self.output(),
                sense_volts: self.sense_volts(group)?,
            });
        }
        Ok(())
    }

    /// Advance the group to `target_ns`, changing the drive at every accepted edge on the way.
    /// A numerical failure leaves the group at its last accepted edge.
    pub fn run_to(&mut self, group: &mut Group, target_ns: u64) -> Result<Run, NumericError> {
        let joint = run_together(std::slice::from_mut(self), group, target_ns, &[])?;
        Ok(Run {
            edges: joint.edges.into_iter().map(|(_, edge)| edge).collect(),
            steps: joint.steps,
        })
    }

    /// The crossing a powered continuous trigger watches next, from the return as it stands.
    fn monitor(&self, group: &Group) -> Result<Option<Monitor>, NumericError> {
        let spec = &self.bound.spec;
        let (Some(input), None) = (self.input, spec.period_ns()) else {
            return Ok(None);
        };
        let ret = group.volts(self.bound.ret)?;
        Ok(Some(match input {
            Level::Low => Monitor::rising(self.bound.sense, spec.rising_volts + ret),
            Level::High => Monitor::falling(self.bound.sense, spec.falling_volts + ret),
        }))
    }

    /// The located crossing of its armed threshold: the input flips, Q follows on the next
    /// microstep at that instant, and the supply is read again.
    fn cross(&mut self, group: &mut Group, edges: &mut Vec<Edge>) -> Result<(), NumericError> {
        let Some(input) = self.input else {
            return Ok(());
        };
        self.input = Some(input.flip());
        self.apply(group)?;
        edges.push(Edge {
            at_ns: group.time_ns(),
            cause: Cause::Crossing,
            output: self.output(),
            sense_volts: self.sense_volts(group)?,
        });
        self.refresh(group, edges)
    }

    /// The sample due now: a level past a threshold flips the input, one between them is kept.
    fn sample(&mut self, group: &mut Group, edges: &mut Vec<Edge>) -> Result<(), NumericError> {
        let (Some(input), Some(period)) = (self.input, self.bound.spec.period_ns()) else {
            return Ok(());
        };
        self.next_sample_ns = self.next_sample_ns.saturating_add(period);
        let sense = self.sense_volts(group)?;
        let read = if sense >= self.bound.spec.rising_volts {
            Level::High
        } else if sense <= self.bound.spec.falling_volts {
            Level::Low
        } else {
            input
        };
        if read != input {
            self.input = Some(read);
            self.apply(group)?;
            edges.push(Edge {
                at_ns: group.time_ns(),
                cause: Cause::Sample,
                output: self.output(),
                sense_volts: sense,
            });
        }
        self.refresh(group, edges)
    }

    /// The next sample instant of a powered sampled trigger.
    fn due_ns(&self) -> Option<u64> {
        (self.input.is_some() && self.bound.spec.period_ns().is_some())
            .then_some(self.next_sample_ns)
    }
}

/// How far the supply may move before a high Q follows it with a new revision, volts.
const FOLLOW_VOLTS: f64 = 1e-9;

/// What one run of several triggers on one group did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Joint {
    /// Every accepted edge in the order it was accepted, with the index of its trigger in the
    /// slice the run was given.
    pub edges: Vec<(usize, Edge)>,
    /// Every watched monitor that fired, `monitor` being its index in the watched slice. A
    /// watched monitor fires once in a run and is not armed again.
    pub watched: Vec<Fired>,
    /// Integration steps the solver took.
    pub steps: u64,
}

/// Whose monitor a located crossing is.
#[derive(Clone, Copy)]
enum Owner {
    Trigger(usize),
    Watched(usize),
}

/// Advance `group` to `target_ns` with every trigger of `triggers` attached to it.
///
/// The armed threshold of each powered continuous trigger and every monitor of `watch` are
/// located together, so the earliest crossing of any of them is accepted first, wherever the
/// triggers sit in the slice; crossings located at one instant are accepted together, in monitor
/// order (the triggers' in slice order, then the watched). Each sampled trigger is read at its own
/// instants, the earliest first. After every accepted edge each trigger reads its supply again.
///
/// The run never stops a solver step to suit `target_ns`: a run split at any instants reaches the
/// same edges as one run, so the rate at which a display reads it moves nothing.
/// A numerical failure leaves the group at its last accepted edge.
pub fn run_together(
    triggers: &mut [Trigger],
    group: &mut Group,
    target_ns: u64,
    watch: &[Monitor],
) -> Result<Joint, NumericError> {
    /// The edges trigger `index` just accepted, kept in order.
    fn accept(joint: &mut Joint, index: usize, edges: &mut Vec<Edge>) {
        joint.edges.extend(edges.drain(..).map(|edge| (index, edge)));
    }
    let mut joint = Joint::default();
    let mut edges = Vec::new();
    for (index, trigger) in triggers.iter_mut().enumerate() {
        trigger.refresh(group, &mut edges)?;
        accept(&mut joint, index, &mut edges);
    }
    let mut armed = vec![true; watch.len()];
    while group.time_ns() < target_ns {
        let stop = triggers
            .iter()
            .filter_map(Trigger::due_ns)
            .min()
            .map_or(target_ns, |due| due.min(target_ns));
        let mut monitors = Vec::new();
        let mut owners = Vec::new();
        for (index, trigger) in triggers.iter().enumerate() {
            if let Some(monitor) = trigger.monitor(group)? {
                monitors.push(monitor);
                owners.push(Owner::Trigger(index));
            }
        }
        for (index, monitor) in watch.iter().enumerate() {
            if armed[index] {
                monitors.push(*monitor);
                owners.push(Owner::Watched(index));
            }
        }
        let mut fired = Vec::new();
        if stop > group.time_ns() {
            if monitors.is_empty() {
                joint.steps += group.advance_to(stop)?.steps;
            } else {
                joint.steps += group.advance_edges(stop, &monitors)?.steps;
                fired = group.last_fired().to_vec();
            }
        }
        if !fired.is_empty() {
            for f in fired {
                match owners[f.monitor] {
                    Owner::Trigger(index) => {
                        triggers[index].cross(group, &mut edges)?;
                        accept(&mut joint, index, &mut edges);
                    }
                    Owner::Watched(index) => {
                        armed[index] = false;
                        joint.watched.push(Fired { monitor: index, ..f });
                    }
                }
            }
            for (index, trigger) in triggers.iter_mut().enumerate() {
                trigger.refresh(group, &mut edges)?;
                accept(&mut joint, index, &mut edges);
            }
            continue;
        }
        // No crossing: the run stands at `stop`, where the earliest samples fall due.
        let now = group.time_ns();
        for (index, trigger) in triggers.iter_mut().enumerate() {
            if trigger.due_ns().is_some_and(|due| due <= now) {
                trigger.sample(group, &mut edges)?;
                accept(&mut joint, index, &mut edges);
            }
        }
    }
    Ok(joint)
}
