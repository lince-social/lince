//! [`Mapped`] as a coupled-simulation domain: the timed inputs and sampled outputs of the part,
//! bound to [`Stepping`] ports a master (17) connects.
//!
//! Ports, in terminal order:
//!
//! - an input terminal gives two outputs: `<name>` (0/1/X/Z, its reading) and `<name> volts`;
//! - an output terminal takes one input: `<name>` (0/1/Z), applied at the domain's time;
//! - a converter takes `<name> start` (true starts a conversion now) and gives `<name>` (its last
//!   code);
//!
//! and last, the output `failed`. A receiver's crossing happens between inputs, so the domain
//! locates it ahead of time and offers it as [`Stepping::next_due`]: a master that advances to
//! each due time sees every edge at its own nanosecond. The forecast is located when the part is
//! made and after each [`Stepping::advance_to`]; a part driven through [`Mapped::run_to`] directly
//! is not a coupled domain and never pays for it.
use super::{Event, Mapped, Pin};
use crate::Logic;
use lince_kernel::{
    Advanced, Clock, Dim, Port, PortId, Snapshot, StepError, Stepping, Time, Ty, Value,
};

/// The longest a coupled master waits for a settling network without a communication point.
const WINDOW_NS: u64 = 1_000_000;

/// What one port of the domain is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Binding {
    Level(usize),
    Volts(usize),
    Drive(usize),
    Start(usize),
    Code(usize),
    Failed,
}

/// The ports and bindings of a part with these terminals.
pub(super) fn layout(terminals: &[super::Terminal]) -> (Vec<Port>, Vec<Binding>) {
    let volts = Ty::real(Dim([2, 1, -3, -1, 0, 0, 0]));
    let mut ports = Vec::new();
    let mut bindings = Vec::new();
    for (i, t) in terminals.iter().enumerate() {
        match t.pin {
            Pin::Input { .. } => {
                ports.push(Port::output(&t.name, Ty::Int));
                bindings.push(Binding::Level(i));
                ports.push(Port::output(&format!("{} volts", t.name), volts));
                bindings.push(Binding::Volts(i));
            }
            Pin::Output { .. } => {
                ports.push(Port::input(&t.name, Ty::Int));
                bindings.push(Binding::Drive(i));
            }
            Pin::Converter { .. } => {
                ports.push(Port::input(&format!("{} start", t.name), Ty::Bool));
                bindings.push(Binding::Start(i));
                ports.push(Port::output(&t.name, Ty::Int));
                bindings.push(Binding::Code(i));
            }
        }
    }
    ports.push(Port::output("failed", Ty::Bool));
    bindings.push(Binding::Failed);
    (ports, bindings)
}

impl Mapped {
    /// Locate the next receiver crossing before the next timed input, or within [`WINDOW_NS`]
    /// while the network still settles, without changing anything.
    pub(super) fn predict(&mut self) {
        self.forecast = None;
        if self.fault.is_some() {
            return;
        }
        let (monitors, _) = self.monitors();
        let queued = self.queue.keys().next().map(|&(at, _)| at);
        let now = self.now();
        let horizon = queued.unwrap_or(now.saturating_add(WINDOW_NS));
        if monitors.is_empty() || horizon <= now {
            return;
        }
        let saved = self.group.get_state();
        let crossed = match self.group.advance_edges(horizon, &monitors) {
            Ok(_) => self.group.last_fired().iter().map(|f| f.at_ns).min(),
            Err(_) => None,
        };
        let settled = self.group.quiescent();
        if self.group.set_state(&saved).is_err() {
            return;
        }
        self.forecast = match crossed {
            Some(at) => Some(at),
            // Nothing crosses before the next input: no forecast needed. With no input queued, a
            // network still moving gets a communication point at the window's end.
            None if queued.is_none() && !settled => Some(horizon),
            None => None,
        };
    }

    fn binding(&self, port: PortId) -> Result<Binding, StepError> {
        self.bindings
            .get(usize::from(port))
            .copied()
            .ok_or(StepError::NoSuchPort(port))
    }
}

impl Stepping for Mapped {
    fn name(&self) -> &str {
        "Mapped mixed-signal part"
    }
    fn clock(&self) -> Clock {
        Clock::EVENTS
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    /// A drive is applied at the domain's time and every receiver reads the network it changed;
    /// a converter with no delay delivers at the instant it starts.
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        let id = |i: usize| PortId::try_from(i).unwrap_or(PortId::MAX);
        let mut out = Vec::new();
        for (p, input) in self.bindings.iter().enumerate() {
            for (q, output) in self.bindings.iter().enumerate() {
                let through = match (input, output) {
                    (Binding::Drive(_), Binding::Level(_) | Binding::Volts(_)) => true,
                    (Binding::Start(a), Binding::Code(b)) => {
                        a == b
                            && matches!(
                                self.terminals[*a].pin,
                                Pin::Converter { delay_ns: 0, .. }
                            )
                    }
                    _ => false,
                };
                if through {
                    out.push((id(p), id(q)));
                }
            }
        }
        out
    }
    fn now(&self) -> Time {
        self.group.time_ns()
    }
    fn next_due(&self) -> Option<Time> {
        if self.fault.is_some() {
            return None;
        }
        self.queue
            .keys()
            .next()
            .map(|&(at, _)| at)
            .into_iter()
            .chain(self.forecast)
            .min()
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let now = self.now();
        match self.binding(port)? {
            Binding::Drive(t) => {
                let level = Logic::decode(value)
                    .filter(|l| *l != Logic::X)
                    .ok_or(StepError::WrongType {
                        port,
                        expected: Ty::Int,
                    })?;
                let terminal = self.terminals[t].name.clone();
                if let Err(refused) = self.drive(now, &terminal, level) {
                    self.fault = Some(refused);
                }
            }
            Binding::Start(t) => {
                let Value::Bool(start) = value else {
                    return Err(StepError::WrongType {
                        port,
                        expected: Ty::Bool,
                    });
                };
                if start {
                    let terminal = self.terminals[t].name.clone();
                    if let Err(refused) = self.convert(now, &terminal) {
                        self.fault = Some(refused);
                    }
                }
            }
            _ => return Err(StepError::NotAnInput(port)),
        }
        Ok(())
    }
    fn output(&self, port: PortId) -> Option<Value> {
        let binding = self.binding(port).ok()?;
        if binding == Binding::Failed {
            return Some(Value::Bool(self.fault.is_some()));
        }
        if self.fault.is_some() {
            return None;
        }
        match binding {
            Binding::Level(t) => Some(self.levels[t].value()),
            Binding::Volts(t) => self
                .group
                .volts(self.terminals[t].node)
                .ok()
                .map(Value::Real),
            Binding::Code(t) => self.codes[t].map(|c| Value::Int(i64::from(c))),
            _ => None,
        }
    }
    fn advance_to(&mut self, target: Time) -> Advanced {
        let now = self.now();
        if target < now || self.fault.is_some() {
            return Advanced {
                reached: now,
                work: 0,
            };
        }
        let before = self.checkpoint();
        let work = match self.run_to(target) {
            Ok(log) => u32::try_from(log.len()).unwrap_or(u32::MAX),
            Err(refused) => {
                // A refused advance publishes nothing: the part returns to where it was.
                if self.restore(&before).is_ok() {
                    self.fault = Some(refused);
                }
                0
            }
        };
        // Only a coupled master reads the forecast, so only its advances pay for locating it:
        // a caller of `run_to` alone never does.
        self.predict();
        Advanced {
            reached: self.now(),
            work,
        }
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(self.checkpoint()),
        }
    }
    fn set_state(&mut self, snapshot: &Snapshot) -> Result<(), StepError> {
        let checkpoint = snapshot
            .state
            .downcast_ref::<super::Checkpoint>()
            .ok_or(StepError::ForeignSnapshot)?;
        self.restore(checkpoint)
            .map_err(|_| StepError::ForeignSnapshot)
    }
    fn state_hash(&self) -> u64 {
        // FNV-1a over little-endian words, the same on every machine.
        let mut h = Fnv(0xcbf2_9ce4_8422_2325);
        h.u64(self.group.fingerprint());
        for t in &self.terminals {
            h.u64(t.node);
        }
        for level in self.levels.iter().chain(&self.commands) {
            h.u64(*level as u64);
        }
        for code in &self.codes {
            h.u64(code.map_or(u64::MAX, u64::from));
        }
        for (&(at, order), event) in &self.queue {
            h.u64(at);
            h.u64(order);
            let (kind, terminal, value) = match *event {
                Event::Drive { terminal, level } => (0, terminal, level as u64),
                Event::Start { terminal } => (1, terminal, 0),
                Event::Deliver { terminal, code, .. } => (2, terminal, u64::from(code)),
            };
            h.u64(kind);
            h.u64(terminal as u64);
            h.u64(value);
        }
        h.u64(self.sequence);
        h.u64(self.forecast.unwrap_or(u64::MAX));
        h.u64(u64::from(self.fault.is_some()));
        h.0
    }
}

struct Fnv(u64);

impl Fnv {
    fn u64(&mut self, v: u64) {
        for b in v.to_le_bytes() {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}
