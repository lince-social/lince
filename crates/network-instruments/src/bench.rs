use std::collections::BTreeMap;
use std::fmt;

use lince_network_solver::{Crossing, ElementId, Error, Group, Model, State, Threshold};
use lince_wire::stepping::{
    Advanced, Clock, Dim, Port, PortId, Snapshot, StateHasher, StepError, Stepping, Time, Ty,
    Value,
};

use crate::capture::{
    Capture, CaptureCheckpoint, Edge, Phase, Setup, SetupError, circuit_fingerprint,
};
use crate::probe::{Probe, ProbeId, VOLT};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Solver(Error),
    UnknownProbe,
    InUse,
    Setup(SetupError),
    Undrivable(ElementId),
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Solver(e) => write!(f, "The circuit refused it: {e:?}."),
            Fault::UnknownProbe => f.write_str("No such probe is attached."),
            Fault::InUse => f.write_str("The capture that is recording reads this probe."),
            Fault::Setup(SetupError::Invalid) => f.write_str(
                "A capture needs a channel, a period and a window, and a level that is a number.",
            ),
            Fault::Setup(SetupError::TooLarge) => {
                f.write_str("The capture would hold more values than a capture may.")
            }
            Fault::Setup(SetupError::NoSuchChannel) => {
                f.write_str("The capture does not record that channel.")
            }
            Fault::Setup(SetupError::OtherCircuit) => {
                f.write_str("That record was taken on another circuit.")
            }
            Fault::Setup(SetupError::OtherTime) => {
                f.write_str("That record was taken at another instant than the circuit is at.")
            }
            Fault::Undrivable(element) => write!(
                f,
                "The circuit has no element {element} with a value a control can set."
            ),
        }
    }
}

impl From<Error> for Fault {
    fn from(e: Error) -> Fault {
        Fault::Solver(e)
    }
}

pub const OHM: Dim = Dim([2, 1, -3, -2, 0, 0, 0]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Ohms,
    Volts,
    Amps,
    Closed,
}

impl Setting {
    pub fn of(model: Model) -> Option<Setting> {
        match model {
            Model::Resistor { .. } => Some(Setting::Ohms),
            Model::Voltage { .. } => Some(Setting::Volts),
            Model::Current { .. } => Some(Setting::Amps),
            Model::Switch { .. } => Some(Setting::Closed),
            _ => None,
        }
    }

    pub fn ty(self) -> Ty {
        match self {
            Setting::Ohms => Ty::real(OHM),
            Setting::Volts => Ty::real(VOLT),
            Setting::Amps => Ty::real(Dim::CURRENT),
            Setting::Closed => Ty::Bool,
        }
    }

    pub fn apply(self, model: Model, value: Value) -> Option<Model> {
        match (self, model, value) {
            (Setting::Ohms, Model::Resistor { .. }, Value::Real(ohms))
                if ohms.is_finite() && ohms > 0.0 =>
            {
                Some(Model::Resistor { ohms })
            }
            (Setting::Volts, Model::Voltage { .. }, Value::Real(volts)) if volts.is_finite() => {
                Some(Model::Voltage { volts })
            }
            (Setting::Amps, Model::Current { .. }, Value::Real(amps)) if amps.is_finite() => {
                Some(Model::Current { amps })
            }
            (
                Setting::Closed,
                Model::Switch {
                    on_ohms, off_ohms, ..
                },
                Value::Bool(closed),
            ) => Some(Model::Switch {
                closed,
                on_ohms,
                off_ohms,
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub element: ElementId,
    pub setting: Setting,
    pub name: String,
}

#[derive(Clone)]
struct Saved {
    solver: State,
    probes: Vec<Option<Probe>>,
    drives: BTreeMap<PortId, Drive>,
    capture: Option<Capture>,
    fault: Option<Fault>,
}

pub struct Bench {
    name: String,
    group: Group,
    probes: Vec<Option<Probe>>,
    ports: Vec<Port>,
    drives: BTreeMap<PortId, Drive>,
    capture: Option<Capture>,
    fault: Option<Fault>,
}

impl Bench {
    pub fn new(name: &str, group: Group) -> Bench {
        Bench {
            name: name.to_string(),
            group,
            probes: Vec::new(),
            ports: Vec::new(),
            drives: BTreeMap::new(),
            capture: None,
            fault: None,
        }
    }

    pub fn drive(&mut self, element: ElementId, name: &str) -> Result<PortId, Fault> {
        let setting = self
            .group
            .elements()
            .into_iter()
            .find(|e| e.id == element)
            .and_then(|e| Setting::of(e.model))
            .ok_or(Fault::Undrivable(element))?;
        let port = PortId::try_from(self.ports.len()).map_err(|_| Fault::Undrivable(element))?;
        self.probes.push(None);
        self.ports.push(Port::input(name, setting.ty()));
        self.drives.insert(
            port,
            Drive {
                element,
                setting,
                name: name.to_string(),
            },
        );
        Ok(port)
    }

    pub fn driven(&self, port: PortId) -> Option<&Drive> {
        self.drives.get(&port)
    }

    fn place_port(&self, place: usize) -> Port {
        match PortId::try_from(place)
            .ok()
            .and_then(|p| self.drives.get(&p))
        {
            Some(drive) => Port::input(&drive.name, drive.setting.ty()),
            None => port_of(self.probes.get(place).and_then(Option::as_ref)),
        }
    }

    pub fn group(&self) -> &Group {
        &self.group
    }

    pub fn probe(&self, id: ProbeId) -> Option<&Probe> {
        self.probes.get(id).and_then(Option::as_ref)
    }

    pub fn capture(&self) -> Option<&Capture> {
        self.capture.as_ref()
    }

    pub fn fault(&self) -> Option<Fault> {
        self.fault
    }

    pub fn attach(&mut self, probe: Probe) -> Result<ProbeId, Fault> {
        probe.check(&self.group)?;
        if let Some(element) = probe.loading_element() {
            self.group.insert(self.group.revision(), element)?;
        }
        self.ports.push(port_of(Some(&probe)));
        self.probes.push(Some(probe));
        self.sync_capture();
        Ok(self.probes.len() - 1)
    }

    pub fn detach(&mut self, id: ProbeId) -> Result<(), Fault> {
        let loading = self.probe(id).ok_or(Fault::UnknownProbe)?.loading_element();
        if let Some(c) = self.capture.as_ref().filter(|c| c.recording())
            && (c.setup().source == id || c.setup().channels.contains(&id))
        {
            return Err(Fault::InUse);
        }
        if let Some(element) = loading {
            self.group.remove(self.group.revision(), element.id)?;
        }
        self.probes[id] = None;
        self.sync_capture();
        Ok(())
    }

    pub fn edit(&mut self, element: ElementId, model: Model) -> Result<(), Fault> {
        self.group.edit(self.group.revision(), element, model)?;
        self.sync_capture();
        Ok(())
    }

    pub fn edit_batch(&mut self, changes: &[(ElementId, Model)]) -> Result<(), Fault> {
        self.group.edit_batch(self.group.revision(), changes)?;
        self.sync_capture();
        Ok(())
    }

    pub fn read(&self, id: ProbeId) -> Result<f64, Fault> {
        Ok(self
            .probe(id)
            .ok_or(Fault::UnknownProbe)?
            .read(&self.group)?)
    }

    pub fn arm(&mut self, setup: Setup) -> Result<(), Fault> {
        for &id in setup.channels.iter().chain([&setup.source]) {
            self.probe(id).ok_or(Fault::UnknownProbe)?;
        }
        let units: Vec<&'static str> = setup
            .channels
            .iter()
            .map(|&id| self.probe(id).map_or("", Probe::unit))
            .collect();
        let mut capture = Capture::arm(setup, self.group.time_ns()).map_err(Fault::Setup)?;
        capture.label(units);
        self.capture = Some(capture);
        self.sync_capture();
        Ok(())
    }

    pub fn disarm(&mut self) {
        self.capture = None;
    }

    pub fn circuit(&self) -> u64 {
        circuit_fingerprint(&self.group)
    }

    pub fn capture_checkpoint(&self) -> Option<CaptureCheckpoint> {
        self.capture.as_ref().map(Capture::checkpoint)
    }

    pub fn restore_capture(&mut self, checkpoint: &CaptureCheckpoint) -> Result<(), Fault> {
        if checkpoint.circuit() != Some(self.circuit()) {
            return Err(Fault::Setup(SetupError::OtherCircuit));
        }
        if checkpoint.time_ns() != self.group.time_ns() {
            return Err(Fault::Setup(SetupError::OtherTime));
        }
        for &id in checkpoint.channels() {
            self.probe(id).ok_or(Fault::UnknownProbe)?;
        }
        let mut capture = match self.capture.as_ref() {
            Some(capture) => capture.clone(),
            None => Capture::arm(checkpoint.setup().clone(), self.group.time_ns())
                .map_err(Fault::Setup)?,
        };
        capture.at(self.group.time_ns(), self.circuit());
        capture.restore(checkpoint).map_err(Fault::Setup)?;
        self.capture = Some(capture);
        Ok(())
    }

    fn sync_capture(&mut self) {
        let (time_ns, circuit) = (self.group.time_ns(), circuit_fingerprint(&self.group));
        if let Some(c) = self.capture.as_mut() {
            c.at(time_ns, circuit);
        }
    }

    pub fn from_snapshot(name: &str, snapshot: &Snapshot) -> Option<Bench> {
        let saved = snapshot.state.downcast_ref::<Saved>()?;
        let group = Group::from_state(&saved.solver).ok()?;
        let mut bench = Bench {
            name: name.to_string(),
            group,
            ports: Vec::new(),
            probes: saved.probes.clone(),
            drives: saved.drives.clone(),
            capture: saved.capture.clone(),
            fault: saved.fault,
        };
        bench.ports = (0..bench.probes.len()).map(|i| bench.place_port(i)).collect();
        Some(bench)
    }

    fn readings(&self, ids: &[ProbeId]) -> Result<Vec<f64>, Error> {
        ids.iter()
            .map(|&id| match self.probe(id) {
                Some(p) => p.read(&self.group),
                None => Err(Error::UnknownPort),
            })
            .collect()
    }

    fn located_edge(&self) -> Option<(Threshold, Edge)> {
        let capture = self.capture.as_ref()?;
        let (edge, level) = capture.edge()?;
        let node = self
            .probe(capture.setup().source)?
            .single_ended(&self.group)?;
        Some((Threshold { node, volts: level }, edge))
    }

    fn run(&mut self, t: Time) -> Result<u64, Error> {
        let mut steps = 0u64;
        loop {
            let now = self.group.time_ns();
            let due = self.capture.as_ref().and_then(Capture::next_due);
            let stop = match due {
                Some(d) if d <= t => d.max(now),
                _ => t,
            };
            if stop > now {
                let edge = self.located_edge();
                let revision = self.group.revision();
                let done = self
                    .group
                    .advance(revision, stop, edge.map(|(th, _)| th), || false)?;
                steps += done.steps;
                if let (Some((_, wanted)), Some(crossing)) = (edge, done.crossing) {
                    let same_way = matches!(
                        (wanted, crossing),
                        (Edge::Rising, Crossing::Rising) | (Edge::Falling, Crossing::Falling)
                    );
                    if same_way {
                        let channels = self.capture_channels();
                        let values = self.readings(&channels)?;
                        if let Some(c) = self.capture.as_mut() {
                            c.located(done.reached_ns, values);
                        }
                    }
                    continue;
                }
            }
            if let Some(d) = due
                && d <= self.group.time_ns()
            {
                let (channels, source) = match self.capture.as_ref() {
                    Some(c) => (c.setup().channels.clone(), c.setup().source),
                    None => break,
                };
                let values = self.readings(&channels)?;
                let source = self.readings(&[source])?[0];
                if let Some(c) = self.capture.as_mut() {
                    c.sample(self.group.time_ns(), values, source);
                }
                continue;
            }
            if self.group.time_ns() >= t {
                break;
            }
        }
        Ok(steps)
    }

    fn capture_channels(&self) -> Vec<ProbeId> {
        self.capture
            .as_ref()
            .map(|c| c.setup().channels.clone())
            .unwrap_or_default()
    }

    fn saved(&self) -> Saved {
        Saved {
            solver: self.group.get_state(),
            probes: self.probes.clone(),
            drives: self.drives.clone(),
            capture: self.capture.clone(),
            fault: self.fault,
        }
    }
}

fn port_of(probe: Option<&Probe>) -> Port {
    match probe {
        Some(p) => Port::output(&p.name, p.ty()),
        None => Port::output("detached probe", Ty::real(VOLT)),
    }
}

impl Stepping for Bench {
    fn name(&self) -> &str {
        &self.name
    }

    fn clock(&self) -> Clock {
        Clock::EVENTS
    }

    fn ports(&self) -> &[Port] {
        &self.ports
    }

    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        Vec::new()
    }

    fn now(&self) -> Time {
        self.group.time_ns()
    }

    fn next_due(&self) -> Option<Time> {
        self.capture.as_ref().and_then(Capture::next_due)
    }

    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let Some(&Drive {
            element, setting, ..
        }) = self.drives.get(&port)
        else {
            return if usize::from(port) < self.ports.len() {
                Err(StepError::NotAnInput(port))
            } else {
                Err(StepError::NoSuchPort(port))
            };
        };
        let wrong = StepError::WrongType {
            port,
            expected: setting.ty(),
        };
        let model = self
            .group
            .elements()
            .into_iter()
            .find(|e| e.id == element)
            .map(|e| e.model)
            .ok_or(StepError::NoSuchPort(port))?;
        let next = setting.apply(model, value).ok_or(wrong.clone())?;
        self.edit(element, next).map_err(|_| wrong)
    }

    fn output(&self, port: PortId) -> Option<Value> {
        self.read(usize::from(port)).ok().map(Value::Real)
    }

    fn advance_to(&mut self, t: Time) -> Advanced {
        let before = self.group.time_ns();
        if t < before {
            return Advanced {
                reached: before,
                work: 0,
            };
        }
        let work = match self.run(t) {
            Ok(steps) => steps,
            Err(e) => {
                self.fault = Some(Fault::Solver(e));
                if let Some(c) = self.capture.as_mut() {
                    c.fail(e);
                }
                0
            }
        };
        self.sync_capture();
        Advanced {
            reached: self.group.time_ns(),
            work: u32::try_from(work).unwrap_or(u32::MAX),
        }
    }

    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(self.saved()),
        }
    }

    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let saved = snapshot
            .state
            .downcast_ref::<Saved>()
            .ok_or(StepError::ForeignSnapshot)?;
        if self.group.set_state(&saved.solver).is_err() {
            self.group =
                Group::from_state(&saved.solver).map_err(|_| StepError::ForeignSnapshot)?;
        }
        self.probes = saved.probes.clone();
        for (port, drive) in &saved.drives {
            self.drives.entry(*port).or_insert_with(|| drive.clone());
        }
        while self.probes.len() < self.ports.len() {
            self.probes.push(None);
        }
        while self.ports.len() < self.probes.len() {
            let port = self.place_port(self.ports.len());
            self.ports.push(port);
        }
        self.capture = saved.capture.clone();
        self.fault = saved.fault;
        Ok(())
    }

    fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u64(self.group.get_state().fingerprint());
        h.u64(self.probes.len() as u64);
        for p in &self.probes {
            h.bytes(&[u8::from(p.is_some())]);
        }
        if let Some(c) = &self.capture {
            let phase = match c.phase() {
                Phase::Armed => 0,
                Phase::Triggered => 1,
                Phase::Done => 2,
                Phase::TimedOut => 3,
                Phase::Failed(_) => 4,
            };
            h.bytes(&[1, phase]);
            h.u64(c.armed_ns());
            h.u64(c.trigger_ns().unwrap_or(u64::MAX));
            for s in c.samples() {
                h.u64(s.time_ns);
                for &v in &s.values {
                    h.f64(v);
                }
            }
        }
        h.finish()
    }
}
