//! A bench: one solver group with its probes and at most one capture, a domain of the event
//! kernel's one master (M5.R6).
//!
//! The bench has no clock: its time is the group's, and the master advances it through
//! [`Stepping`]. While a capture records, the bench is due at its next sample; otherwise
//! [`Stepping::next_due`] is `None` and nothing wakes for it (M5.R3). Each probe is an output port
//! carrying its reading. A snapshot is the solver's checkpoint (M6.R3) with the probes and the
//! capture, so restoring one taken before a meter was attached takes the meter's loading out
//! again.

use std::fmt;

use lince_network_solver::{Crossing, ElementId, Error, Group, Model, State, Threshold};
use lince_wire::stepping::{
    Advanced, Clock, Port, PortId, Snapshot, StateHasher, StepError, Stepping, Time, Ty, Value,
};

use crate::capture::{
    Capture, CaptureCheckpoint, Edge, Phase, Setup, SetupError, circuit_fingerprint,
};
use crate::probe::{Probe, ProbeId, VOLT};

/// What a bench refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The solver refused: an unknown net, a stale revision, a singular circuit.
    Solver(Error),
    /// No probe of that id is attached.
    UnknownProbe,
    /// The capture that is recording reads the probe.
    InUse,
    /// The capture's setup is not valid.
    Setup(SetupError),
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
        }
    }
}

impl From<Error> for Fault {
    fn from(e: Error) -> Fault {
        Fault::Solver(e)
    }
}

/// What a bench snapshot holds.
#[derive(Clone)]
struct Saved {
    solver: State,
    probes: Vec<Option<Probe>>,
    capture: Option<Capture>,
    fault: Option<Fault>,
}

/// One solver group with its probes and capture.
pub struct Bench {
    name: String,
    group: Group,
    /// By [`ProbeId`]; a detached probe leaves its place empty so ids and ports stay put.
    probes: Vec<Option<Probe>>,
    /// One output port per probe place.
    ports: Vec<Port>,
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
            capture: None,
            fault: None,
        }
    }

    /// The circuit as the solver holds it, the probes' loading included.
    pub fn group(&self) -> &Group {
        &self.group
    }

    pub fn probe(&self, id: ProbeId) -> Option<&Probe> {
        self.probes.get(id).and_then(Option::as_ref)
    }

    pub fn capture(&self) -> Option<&Capture> {
        self.capture.as_ref()
    }

    /// The last refusal of the solver while advancing.
    pub fn fault(&self) -> Option<Fault> {
        self.fault
    }

    /// Attaches a probe. An ideal one leaves the circuit untouched; a meter's declared loading
    /// enters it as an explicit accepted edit at the current time.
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

    /// Detaches a probe; a meter's loading leaves the circuit. A recording capture's probes stay.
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

    /// Changes an element's model at the current time (stage 119's input timeline): an accepted
    /// edit behind the solver's revision fence, which carries capacitor voltages and inductor
    /// currents over and leaves the old revision intact when it fails.
    pub fn edit(&mut self, element: ElementId, model: Model) -> Result<(), Fault> {
        self.group.edit(self.group.revision(), element, model)?;
        self.sync_capture();
        Ok(())
    }

    /// A probe's reading now, from the solver's accepted state.
    pub fn read(&self, id: ProbeId) -> Result<f64, Fault> {
        Ok(self
            .probe(id)
            .ok_or(Fault::UnknownProbe)?
            .read(&self.group)?)
    }

    /// Arms a capture at the current time; its first sample is due at once. It replaces a
    /// finished one.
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

    /// Stops the capture: whatever it took stays, nothing more is due.
    pub fn disarm(&mut self) {
        self.capture = None;
    }

    /// The circuit the bench's probes and capture are on ([`circuit_fingerprint`]).
    pub fn circuit(&self) -> u64 {
        circuit_fingerprint(&self.group)
    }

    /// Everything the capture is now: its trigger, its channels, its record and the circuit the
    /// record is of.
    pub fn capture_checkpoint(&self) -> Option<CaptureCheckpoint> {
        self.capture.as_ref().map(Capture::checkpoint)
    }

    /// Puts a capture's record and trigger back on this bench.
    ///
    /// It is refused unless the bench is the circuit the record was taken on and stands at the
    /// instant it was taken at: a record belongs to one circuit at one time, and replaying it
    /// onto another is not evidence about that other one. Restore the circuit first
    /// ([`Stepping::set_state`]), then the display.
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
        // On a clone, so a refusal leaves the display that is there as it is.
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

    /// Tells the capture where the circuit stands: which circuit it is and at what instant.
    fn sync_capture(&mut self) {
        let (time_ns, circuit) = (self.group.time_ns(), circuit_fingerprint(&self.group));
        if let Some(c) = self.capture.as_mut() {
            c.at(time_ns, circuit);
        }
    }

    /// The bench a snapshot of one holds, built again: how a caller reads a bench the master
    /// owns (`Master::snapshots`).
    pub fn from_snapshot(name: &str, snapshot: &Snapshot) -> Option<Bench> {
        let saved = snapshot.state.downcast_ref::<Saved>()?;
        let group = Group::from_state(&saved.solver).ok()?;
        Some(Bench {
            name: name.to_string(),
            group,
            ports: saved.probes.iter().map(|p| port_of(p.as_ref())).collect(),
            probes: saved.probes.clone(),
            capture: saved.capture.clone(),
            fault: saved.fault,
        })
    }

    fn readings(&self, ids: &[ProbeId]) -> Result<Vec<f64>, Error> {
        ids.iter()
            .map(|&id| match self.probe(id) {
                Some(p) => p.read(&self.group),
                None => Err(Error::UnknownPort),
            })
            .collect()
    }

    /// The node and edge the solver locates while the capture is armed, when its source is a
    /// voltage against the reference.
    fn located_edge(&self) -> Option<(Threshold, Edge)> {
        let capture = self.capture.as_ref()?;
        let (edge, level) = capture.edge()?;
        let node = self
            .probe(capture.setup().source)?
            .single_ended(&self.group)?;
        Some((Threshold { node, volts: level }, edge))
    }

    /// Advances the group to `t`, stopping at every sample and at a located edge.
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
            capture: self.capture.clone(),
            fault: self.fault,
        }
    }
}

/// The output port of a probe's place.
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

    /// Driven by its capture's samples alone.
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

    fn set_input(&mut self, port: PortId, _value: Value) -> Result<(), StepError> {
        if usize::from(port) < self.ports.len() {
            Err(StepError::NotAnInput(port))
        } else {
            Err(StepError::NoSuchPort(port))
        }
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
            // Another topology: a meter attached or detached since the snapshot.
            self.group =
                Group::from_state(&saved.solver).map_err(|_| StepError::ForeignSnapshot)?;
        }
        self.probes = saved.probes.clone();
        // Ports stay put for the master's wires; a place the snapshot lacks is empty.
        while self.probes.len() < self.ports.len() {
            self.probes.push(None);
        }
        while self.ports.len() < self.probes.len() {
            let port = port_of(self.probes[self.ports.len()].as_ref());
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
