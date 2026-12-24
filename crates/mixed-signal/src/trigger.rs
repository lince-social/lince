use crate::behavior::{self, Analysis, Definition, Error, Provenance};
use crate::dialect::EVALUATOR;
use lince_network_solver::{
    Element, ElementId, Error as NumericError, Fired, Group, Model, Monitor, Node,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const KIND: &str = "schmitt/1";

pub const LIT_AMPS: f64 = 0.005;

pub const LED_THERMAL_VOLTS: f64 = 0.10;

pub const BLINK_PORTS: [&str; 4] = ["VCC", "RET", "SENSE", "Q"];

pub fn led() -> Model {
    Model::Diode {
        saturation_amps: 0.01 / (20_f64.exp() - 1.),
        thermal_volts: LED_THERMAL_VOLTS,
    }
}

pub fn lit(amps: f64) -> bool {
    amps > LIT_AMPS
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Polarity {
    Inverting,
    NonInverting,
}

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
    pub fn map(self, level: Level) -> Level {
        match self {
            Polarity::Inverting => level.flip(),
            Polarity::NonInverting => level,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Input {
    Continuous,
    Sampled { period_seconds: f64 },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Drive {
    IdealRails,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unpowered {
    OutputLow,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Power {
    pub minimum_volts: f64,
    pub unpowered: Unpowered,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub id: String,
    pub kind: String,
    pub polarity: Polarity,
    pub sense: String,
    pub output: String,
    pub supply: String,
    #[serde(rename = "return")]
    pub ret: String,
    pub rising_volts: f64,
    pub falling_volts: f64,
    pub input: Input,
    pub initial: Level,
    pub drive: Drive,
    pub power: Power,
}

const MAX_PERIOD_SECONDS: f64 = 3600.;

impl Spec {
    pub fn period_ns(&self) -> Option<u64> {
        match self.input {
            Input::Continuous => None,
            Input::Sampled { period_seconds } => Some((period_seconds * 1e9).round() as u64),
        }
    }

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

#[derive(Clone, Debug, PartialEq)]
pub struct Bound {
    pub occurrence: String,
    pub spec: Spec,
    pub sense: Node,
    pub output: Node,
    pub supply: Node,
    pub ret: Node,
    pub drive: ElementId,
    pub mirror: ElementId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cause {
    Crossing,
    Sample,
    PowerLost,
    PowerRestored,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub at_ns: u64,
    pub cause: Cause,
    pub output: Option<Level>,
    pub sense_volts: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Next {
    Rising(f64),
    Falling(f64),
    Sample(u64),
    Power,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Checkpoint {
    pub input: Option<Level>,
    pub next: Next,
    pub next_sample_ns: u64,
    pub applied: (f64, f64),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub edges: Vec<Edge>,
    pub steps: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trigger {
    bound: Bound,
    input: Option<Level>,
    next_sample_ns: u64,
    applied: (f64, f64),
}

impl Trigger {
    pub fn attach(bound: Bound, group: &mut Group) -> Result<Trigger, NumericError> {
        let initial = bound.spec.initial;
        Self::resume(bound, group, initial)
    }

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

    pub fn input(&self) -> Option<Level> {
        self.input
    }

    pub fn output(&self) -> Option<Level> {
        self.input.map(|level| self.bound.spec.polarity.map(level))
    }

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

    pub fn restore(&mut self, checkpoint: Checkpoint) {
        self.input = checkpoint.input;
        self.next_sample_ns = checkpoint.next_sample_ns;
        self.applied = checkpoint.applied;
    }

    pub fn drawn_amps(&self, group: &Group) -> Result<f64, NumericError> {
        group.amps(self.bound.mirror)
    }

    fn supply_volts(&self, group: &Group) -> Result<f64, NumericError> {
        Ok(group.volts(self.bound.supply)? - group.volts(self.bound.ret)?)
    }

    fn sense_volts(&self, group: &Group) -> Result<f64, NumericError> {
        Ok(group.volts(self.bound.sense)? - group.volts(self.bound.ret)?)
    }

    fn apply(&mut self, group: &mut Group) -> Result<(), NumericError> {
        let wanted = match self.output() {
            Some(Level::High) => (self.supply_volts(group)?, -1.),
            _ => (0., 0.),
        };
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

    pub fn run_to(&mut self, group: &mut Group, target_ns: u64) -> Result<Run, NumericError> {
        let joint = run_together(std::slice::from_mut(self), group, target_ns, &[])?;
        Ok(Run {
            edges: joint.edges.into_iter().map(|(_, edge)| edge).collect(),
            steps: joint.steps,
        })
    }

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

    fn due_ns(&self) -> Option<u64> {
        (self.input.is_some() && self.bound.spec.period_ns().is_some())
            .then_some(self.next_sample_ns)
    }
}

const FOLLOW_VOLTS: f64 = 1e-9;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Joint {
    pub edges: Vec<(usize, Edge)>,
    pub watched: Vec<Fired>,
    pub steps: u64,
}

#[derive(Clone, Copy)]
enum Owner {
    Trigger(usize),
    Watched(usize),
}

pub fn run_together(
    triggers: &mut [Trigger],
    group: &mut Group,
    target_ns: u64,
    watch: &[Monitor],
) -> Result<Joint, NumericError> {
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
