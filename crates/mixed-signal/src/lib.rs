//! One electrically coupled mixed-signal bus. The 044a master drives this
//! Stepping domain. The 071 group owns its time and every circuit unknown.
pub mod behavior;
pub mod dialect;
pub mod firmware_pin;
pub mod hdl;
pub mod i2c;
pub mod i2c_fixture;
pub mod mapped;
mod stepping;
pub mod subcircuit;
pub mod trigger;
mod vcd;

use lince_kernel::agenda::{Agenda, Job};
use lince_kernel::{Dim, Port, PortId, Stamp, Stepping, Time, TraceRing, Ty, Value};
use lince_network_solver::{
    Element, ElementId, Error as NumericError, Group, Model, Node, State, Threshold, groups,
};
use std::{collections::BTreeSet, sync::Arc};

pub const SENSE: PortId = 0;
pub const BUS: PortId = 1;
pub const VOLTS: PortId = 2;
pub const FAILED: PortId = 3;
const INPUT: PortId = 4;
const MAX_EVENTS: usize = 65_536;
// Speculate only while the analog state is moving. A hidden crossing becomes
// a real master communication point even when no digital edge is scheduled.
const WINDOW_NS: Time = 1_000_000;

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Logic {
    Low = 0,
    High = 1,
    X = 2,
    Z = 3,
}
impl Logic {
    pub fn value(self) -> Value {
        Value::Int(self as i64)
    }
    fn decode(v: Value) -> Option<Self> {
        match v.as_int()? {
            0 => Some(Self::Low),
            1 => Some(Self::High),
            2 => Some(Self::X),
            3 => Some(Self::Z),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Strength {
    Weak,
    Strong,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputStage {
    OpenDrain,
    PushPull,
}

/// Each output contributes a Thevenin path to each physical rail. Driver
/// commands switch the impedances instantaneously. Capacitive slew is solved
/// by MNA. Released paths retain their declared off-state leakage.
#[derive(Clone, Debug, PartialEq)]
pub struct Driver {
    pub source: u32,
    pub stage: OutputStage,
    pub strength: Strength,
    pub on_ohms: f64,
    pub off_ohms: f64,
    pub initial: Logic,
}
impl Driver {
    fn drive(&self, command: Logic) -> Logic {
        if self.stage == OutputStage::OpenDrain && command == Logic::High {
            Logic::Z
        } else {
            command
        }
    }
    fn model(&self, drive: Logic, rail: Logic) -> Model {
        Model::Resistor {
            ohms: if drive == rail {
                self.on_ohms
            } else {
                self.off_ohms
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BusModel {
    pub authority: u64,
    pub revision: u64,
    pub elements: Vec<Element>,
    pub reference: Node,
    pub supply: Node,
    pub line: Node,
    /// Absolute thresholds in volts above the explicit reference.
    pub low_volts: f64,
    pub high_volts: f64,
    pub drivers: Vec<Driver>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    UnknownVoltage,
    Profile,
    UnknownDriver(u32),
    InvalidDriver(u32),
    Full,
    Past,
    Numeric {
        source: Option<u32>,
        error: NumericError,
    },
}
impl From<NumericError> for Failure {
    fn from(error: NumericError) -> Self {
        Self::Numeric {
            source: None,
            error,
        }
    }
}

#[derive(Clone)]
struct Checkpoint {
    profile: dialect::Profile,
    model: Arc<BusModel>,
    state: State,
    commands: Vec<Logic>,
    sensed: Logic,
    agenda: Agenda,
    trace: TraceRing,
    forecast: Option<Forecast>,
    fault: Option<Failure>,
    last_stamp: Option<Stamp>,
}

#[derive(Clone)]
struct Forecast {
    origin: State,
    time: Time,
    state: Result<State, NumericError>,
    crossing: Option<Logic>,
}

pub struct Circuit {
    initial_sense: Logic,
    profile: dialect::Profile,
    model: Arc<BusModel>,
    ports: Vec<Port>,
    paths: Vec<[ElementId; 2]>,
    group: Group,
    commands: Vec<Logic>,
    sensed: Logic,
    agenda: Agenda,
    trace: TraceRing,
    forecast: Option<Forecast>,
    fault: Option<Failure>,
    last_stamp: Option<Stamp>,
}

impl Circuit {
    pub fn new(evaluator: &str, dialect: &str, mut model: BusModel) -> Result<Self, Failure> {
        let profile = dialect::Profile::admit(evaluator, dialect).map_err(|_| Failure::Profile)?;
        if !model.low_volts.is_finite()
            || !model.high_volts.is_finite()
            || model.low_volts >= model.high_volts
            || BTreeSet::from([model.reference, model.supply, model.line]).len() != 3
            || model.drivers.is_empty()
            || model.drivers.len() > 64
            || model.elements.len() > 3968
        {
            return Err(Failure::Profile);
        }
        // Sorted stable source identities supply both the port map and the
        // kernel tie breaker. Source zero belongs to continuous crossings.
        model.drivers.sort_by_key(|d| d.source);
        let mut elements = model.elements.clone();
        let mut last_id = elements.iter().map(|e| e.id).max().unwrap_or(0);
        let mut paths = Vec::new();
        let mut previous = 0;
        let mut ports = vec![
            Port::output("receiver (0/1/X/Z)", Ty::Int),
            Port::output("resolved drivers (0/1/X/Z)", Ty::Int),
            Port::output("line voltage", Ty::real(Dim([2, 1, -3, -1, 0, 0, 0]))),
            Port::output("evaluator failed", Ty::Bool),
        ];
        for d in &model.drivers {
            if d.source == previous
                || !d.on_ohms.is_finite()
                || !d.off_ohms.is_finite()
                || d.on_ohms <= 0.
                || d.off_ohms <= d.on_ohms
            {
                return Err(Failure::InvalidDriver(d.source));
            }
            let high_id = last_id.checked_add(2).ok_or(Failure::Profile)?;
            let drive = d.drive(d.initial);
            for (id, node, rail) in [
                (high_id - 1, model.reference, Logic::Low),
                (high_id, model.supply, Logic::High),
            ] {
                elements.push(Element {
                    id,
                    a: model.line,
                    b: node,
                    model: d.model(drive, rail),
                });
            }
            paths.push([high_id - 1, high_id]);
            ports.push(Port::input(&format!("driver {}", d.source), Ty::Int));
            last_id = high_id;
            previous = d.source;
        }
        // A declared supply must be present in the authored circuit. Otherwise
        // the added drivers could create a spurious floating rail.
        if !model
            .elements
            .iter()
            .any(|e| e.a == model.supply || e.b == model.supply)
        {
            return Err(Failure::Profile);
        }
        let mut connected = groups(
            model.authority,
            model.revision,
            &elements,
            &[model.reference],
        )?;
        if connected.len() != 1 {
            return Err(Failure::Profile);
        }
        let group = connected.pop().ok_or(Failure::Profile)?;
        let commands = model.drivers.iter().map(|d| d.initial).collect();
        let mut result = Self {
            initial_sense: Logic::X,
            profile,
            model: Arc::new(model),
            ports,
            paths,
            commands,
            group,
            sensed: Logic::X,
            agenda: Agenda::default(),
            trace: TraceRing::new(512),
            forecast: None,
            fault: None,
            last_stamp: None,
        };
        result.sense_voltage()?;
        result.initial_sense = result.sensed;
        result.predict()?;
        Ok(result)
    }

    pub fn port_for(&self, source: u32) -> Option<PortId> {
        self.model
            .drivers
            .binary_search_by_key(&source, |d| d.source)
            .ok()
            .map(|i| INPUT + i as PortId)
    }
    pub fn failure(&self) -> Option<Failure> {
        self.fault
    }
    pub fn trace(&self) -> &TraceRing {
        &self.trace
    }
    pub fn voltage(&self) -> Result<f64, Failure> {
        if let Some(err) = self.fault {
            return Err(err);
        }
        if self.commands.contains(&Logic::X) {
            return Err(Failure::UnknownVoltage);
        }
        Ok(self.group.volts(self.model.line)?)
    }
    /// Resolve the strongest active class. Opposed equal-strength drives and
    /// an unknown drive at the winning strength resolve to X. Weaker paths
    /// remain electrically present in the native network.
    pub fn resolved(&self) -> Logic {
        self.resolve(&self.commands)
    }
    fn resolve(&self, commands: &[Logic]) -> Logic {
        let mut best = None;
        let mut result = Logic::Z;
        for (d, c) in self.model.drivers.iter().zip(commands) {
            let drive = d.drive(*c);
            if drive == Logic::Z || Some(d.strength) < best {
                continue;
            }
            if Some(d.strength) > best {
                best = Some(d.strength);
                result = drive;
            } else if drive != result {
                result = Logic::X;
            }
        }
        result
    }
    pub fn receiver(&self) -> Logic {
        // An X command has no unique analog source. Retain its leakage stamp
        // for continued integration; suppress a definitive receiver reading.
        Self::read_receiver(self.resolved(), &self.commands, self.sensed)
    }
    fn read_receiver(resolved: Logic, commands: &[Logic], sensed: Logic) -> Logic {
        if resolved == Logic::X || commands.contains(&Logic::X) {
            Logic::X
        } else {
            sensed
        }
    }
    pub fn schedule(&mut self, time: Time, source: u32, command: Logic) -> Result<(), Failure> {
        let port = self
            .port_for(source)
            .ok_or(Failure::UnknownDriver(source))?;
        if let Some(err) = self.fault {
            return Err(err);
        }
        if time < self.now() {
            return Err(Failure::Past);
        }
        if self.agenda.len() >= MAX_EVENTS {
            return Err(Failure::Full);
        }
        let micro = match self.last_stamp {
            Some(s) if s.time == time => s.micro.checked_add(1).ok_or(Failure::Full)?,
            _ => 0,
        };
        self.agenda.push(
            Stamp::new(time, micro, source),
            source,
            Job::Deliver {
                port,
                value: command.value(),
            },
            None,
        );
        Ok(())
    }
    fn sense_voltage(&mut self) -> Result<(), Failure> {
        let v = self.group.volts(self.model.line)?;
        if v >= self.model.high_volts {
            self.sensed = Logic::High;
        } else if v <= self.model.low_volts {
            self.sensed = Logic::Low;
        }
        Ok(())
    }
    fn predict(&mut self) -> Result<(), Failure> {
        self.forecast = None;
        if self.group.quiescent() || self.now() == Time::MAX {
            return Ok(());
        }
        let start = self.group.get_state();
        let mut until = self.now().saturating_add(WINDOW_NS);
        // Locate each active hysteresis boundary from the same start. The
        // earliest accepted candidate is cached for the master. Discard all
        // trial state, including controller history, from the live group.
        loop {
            let mut best: Option<Forecast> = None;
            let mut error = None;
            for (logic, level) in [
                (Logic::Low, self.model.low_volts),
                (Logic::High, self.model.high_volts),
            ] {
                if self.sensed == logic {
                    continue;
                }
                let trial = self.group.advance(
                    self.group.revision(),
                    until,
                    Some(Threshold {
                        node: self.model.line,
                        volts: level,
                    }),
                    || false,
                );
                match trial {
                    Ok(a) => {
                        if best.as_ref().is_none_or(|f| {
                            a.reached_ns < f.time
                                || (a.reached_ns == f.time
                                    && f.crossing.is_none()
                                    && a.crossing.is_some())
                        }) {
                            best = Some(Forecast {
                                time: a.reached_ns,
                                origin: start.clone(),
                                state: Ok(self.group.get_state()),
                                crossing: a.crossing.map(|_| logic),
                            });
                        }
                    }
                    Err(err) => error = Some(err),
                }
                self.group.set_state(&start)?;
            }
            let Some(error) = error else {
                self.forecast = best;
                return Ok(());
            };
            // A future numerical failure must not suppress an earlier input
            // that could remove it. Retry closer to the accepted point.
            let remaining = until - self.now();
            if remaining <= 1 {
                self.forecast = Some(Forecast {
                    time: until,
                    origin: start,
                    state: Err(error),
                    crossing: None,
                });
                return Ok(());
            }
            until = self.now() + remaining / 2;
        }
    }
}
