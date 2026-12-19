//! A digital part attached to arbitrary terminals of one native network.
//!
//! [`Circuit`](crate::Circuit) is one bus line. A part has many pins, and a drawn sheet connects
//! each of them to whatever node it likes: an input behind a resistor and a capacitor, two
//! outputs on one node, a converter on a divider tap. Here every terminal names its own node of a
//! single network, and the network is solved once for all of them.
//!
//! - **Inputs** are Schmitt receivers. A reading becomes High at or above `high_volts`, Low at or
//!   below `low_volts`, and keeps its last value between them. A level that has never reached
//!   either threshold reads X. Crossings are located by the solver to the nanosecond.
//! - **Outputs** add a path from their node to the supply and one to the reference, as
//!   [`Driver`](crate::Driver) does. Push-pull drives both ways; open-drain releases on High;
//!   Z releases both paths, leaving pull-ups and loads to set the level. Two outputs on one node
//!   contend through their own resistances, and the receiver reads what the network gives;
//!   [`Mapped::contention`] names every pair driving one node to opposite rails.
//! - **Pull-ups** and every other load are elements of the network itself, a sheet's resistors
//!   among them: a released open-drain line rises only as fast as its pull-up charges it.
//! - **Clocks** are a schedule of timed inputs on an output terminal.
//! - **Converters** sample their node's voltage at the instant a conversion starts and deliver
//!   the code `delay_ns` later. What the node does in between does not reach the code.
//!
//! Timed inputs ([`Mapped::drive`], [`Mapped::clock`], [`Mapped::convert`]) and the sampled
//! outputs ([`Mapped::run_to`]) are what firmware and coupled simulations exchange with it. An
//! input change is applied at its own instant, as one revision of the network.
//!
//! A bus transaction is decoded from what the receivers read, never from what was commanded:
//! [`i2c_samples`] turns the readings of a clock and a data input into the samples
//! [`crate::i2c::decode`] reads.
//!
//! The part is also a [`lince_kernel::Stepping`] domain (`stepping`), so a coupled simulation
//! (17) binds the same timed inputs and sampled outputs to its ports.
use crate::{Logic, OutputStage, i2c};
use lince_kernel::Port;
use lince_network_solver::{
    Crossing, Element, ElementId, Error as NumericError, Group, Model, Monitor, Node, State, groups,
};
use std::collections::{BTreeMap, BTreeSet};

mod stepping;

/// Pins one part may map.
pub const MAX_TERMINALS: usize = 64;
/// Timed inputs one part may hold.
pub const MAX_PENDING: usize = 65_536;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pin {
    /// A Schmitt receiver.
    Input { low_volts: f64, high_volts: f64 },
    /// An output stage with an `on_ohms` path to the active rail and `off_ohms` to the other.
    Output {
        stage: OutputStage,
        on_ohms: f64,
        off_ohms: f64,
        initial: Logic,
    },
    /// A converter: `bits` of `full_scale_volts`, delivered `delay_ns` after the sample.
    Converter {
        bits: u8,
        full_scale_volts: f64,
        delay_ns: u64,
    },
}

/// One pin of the part and the node of the network it is connected to.
#[derive(Clone, Debug, PartialEq)]
pub struct Terminal {
    pub name: String,
    pub node: Node,
    pub pin: Pin,
}

/// Why a mapping or a timed input was refused, naming the terminal at fault.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The node is not a node of the network.
    UnknownNode {
        terminal: String,
        node: Node,
    },
    DuplicateTerminal(String),
    /// A threshold pair, a resistance, a bit count or a full scale that cannot be used.
    InvalidPin {
        terminal: String,
        reason: &'static str,
    },
    TooManyTerminals(usize),
    /// The network is not one connected group on the reference.
    NotOneGroup(usize),
    UnknownTerminal(String),
    /// The terminal exists but is not of the kind the request needs.
    WrongKind {
        terminal: String,
        needs: &'static str,
    },
    /// A timed input before the part's present time.
    Past {
        at_ns: u64,
        now_ns: u64,
    },
    Full,
    Numeric(NumericError),
}
impl From<NumericError> for Refusal {
    fn from(error: NumericError) -> Self {
        Self::Numeric(error)
    }
}

/// Two outputs on one node driving it towards opposite rails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contention {
    pub node: Node,
    /// The terminal driving towards the supply.
    pub high: String,
    /// The terminal driving towards the reference.
    pub low: String,
}

/// What a terminal reported, and when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// An input's new logic level.
    Level(Logic),
    /// A finished conversion: the code, and when its sample was taken.
    Code { code: u32, sampled_ns: u64 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sampled {
    pub at_ns: u64,
    pub terminal: usize,
    pub reading: Reading,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Event {
    Drive {
        terminal: usize,
        level: Logic,
    },
    Start {
        terminal: usize,
    },
    Deliver {
        terminal: usize,
        code: u32,
        sampled_ns: u64,
    },
}

/// The part, its network and everything due, as one restorable value.
#[derive(Clone, Debug, PartialEq)]
pub struct Checkpoint {
    state: State,
    levels: Vec<Logic>,
    commands: Vec<Logic>,
    codes: Vec<Option<u32>>,
    queue: BTreeMap<(u64, u64), Event>,
    sequence: u64,
    forecast: Option<u64>,
    fault: Option<Refusal>,
}

pub struct Mapped {
    group: Group,
    reference: Node,
    supply: Node,
    terminals: Vec<Terminal>,
    /// The two driver elements of each output terminal: to the reference, to the supply.
    paths: BTreeMap<usize, [ElementId; 2]>,
    /// Inputs: the present reading. Others: unused.
    levels: Vec<Logic>,
    /// Outputs: the present command. Others: unused.
    commands: Vec<Logic>,
    /// Timed inputs, by instant and then by the order they were given.
    queue: BTreeMap<(u64, u64), Event>,
    sequence: u64,
    /// Converters: the last code delivered. Others: unused.
    codes: Vec<Option<u32>>,
    /// The domain's ports and what each one is ([`stepping`]).
    ports: Vec<Port>,
    bindings: Vec<stepping::Binding>,
    /// The next input crossing a coupled master must stop at, located ahead of time.
    forecast: Option<u64>,
    /// What stopped the part as a coupled domain.
    fault: Option<Refusal>,
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.
}

impl Mapped {
    /// Attach `terminals` to `elements`. `supply` is the rail an output's High path goes to.
    pub fn new(
        authority: u64,
        revision: u64,
        elements: &[Element],
        reference: Node,
        supply: Node,
        terminals: Vec<Terminal>,
    ) -> Result<Self, Refusal> {
        if terminals.len() > MAX_TERMINALS {
            return Err(Refusal::TooManyTerminals(terminals.len()));
        }
        let nodes: BTreeSet<Node> = elements.iter().flat_map(|e| [e.a, e.b]).collect();
        let mut names = BTreeSet::new();
        for t in &terminals {
            if !names.insert(t.name.as_str()) {
                return Err(Refusal::DuplicateTerminal(t.name.clone()));
            }
            if !nodes.contains(&t.node) {
                return Err(Refusal::UnknownNode {
                    terminal: t.name.clone(),
                    node: t.node,
                });
            }
            let invalid = |reason| Refusal::InvalidPin {
                terminal: t.name.clone(),
                reason,
            };
            match t.pin {
                Pin::Input {
                    low_volts,
                    high_volts,
                } => {
                    if !low_volts.is_finite() || !high_volts.is_finite() || low_volts >= high_volts
                    {
                        return Err(invalid("the low threshold must lie below the high one"));
                    }
                }
                Pin::Output {
                    on_ohms,
                    off_ohms,
                    initial,
                    ..
                } => {
                    if !positive(on_ohms) || !positive(off_ohms) || off_ohms <= on_ohms {
                        return Err(invalid("the off resistance must exceed the on resistance"));
                    }
                    if initial == Logic::X {
                        return Err(invalid("an output starts at 0, 1 or Z"));
                    }
                }
                Pin::Converter {
                    bits,
                    full_scale_volts,
                    ..
                } => {
                    if !(1..=24).contains(&bits) {
                        return Err(invalid("a converter has 1 to 24 bits"));
                    }
                    if !positive(full_scale_volts) {
                        return Err(invalid("the full scale must be a positive voltage"));
                    }
                }
            }
        }
        if !nodes.contains(&supply) {
            return Err(Refusal::UnknownNode {
                terminal: String::from("supply"),
                node: supply,
            });
        }
        let mut parts = elements.to_vec();
        let mut last = elements.iter().map(|e| e.id).max().unwrap_or(0);
        let mut paths = BTreeMap::new();
        let mut commands = vec![Logic::Z; terminals.len()];
        for (i, t) in terminals.iter().enumerate() {
            if let Pin::Output { initial, .. } = t.pin {
                let low = last.checked_add(1).ok_or(Refusal::Full)?;
                let high = low.checked_add(1).ok_or(Refusal::Full)?;
                for (id, rail, level) in [(low, reference, Logic::Low), (high, supply, Logic::High)]
                {
                    parts.push(Element {
                        id,
                        a: t.node,
                        b: rail,
                        model: Self::path(t.pin, initial, level),
                    });
                }
                paths.insert(i, [low, high]);
                commands[i] = initial;
                last = high;
            }
        }
        let mut built = groups(authority, revision, &parts, &[reference])?;
        if built.len() != 1 {
            return Err(Refusal::NotOneGroup(built.len()));
        }
        let group = built.remove(0);
        let (ports, bindings) = stepping::layout(&terminals);
        let mut mapped = Self {
            group,
            reference,
            supply,
            codes: vec![None; terminals.len()],
            terminals,
            paths,
            levels: Vec::new(),
            commands,
            queue: BTreeMap::new(),
            sequence: 0,
            ports,
            bindings,
            forecast: None,
            fault: None,
        };
        mapped.levels = vec![Logic::X; mapped.terminals.len()];
        mapped.read_levels(None)?;
        mapped.predict();
        Ok(mapped)
    }

    /// The resistance of the path to `rail` for a pin commanded to `command`.
    fn path(pin: Pin, command: Logic, rail: Logic) -> Model {
        let Pin::Output {
            stage,
            on_ohms,
            off_ohms,
            ..
        } = pin
        else {
            unreachable!("only outputs have paths")
        };
        let drive = match (stage, command) {
            (OutputStage::OpenDrain, Logic::High) => Logic::Z,
            (_, level) => level,
        };
        Model::Resistor {
            ohms: if drive == rail { on_ohms } else { off_ohms },
        }
    }

    pub fn terminals(&self) -> &[Terminal] {
        &self.terminals
    }
    pub fn now(&self) -> u64 {
        self.group.time_ns()
    }
    pub fn reference(&self) -> Node {
        self.reference
    }
    pub fn supply(&self) -> Node {
        self.supply
    }
    /// The terminal's index, by name.
    pub fn terminal(&self, name: &str) -> Result<usize, Refusal> {
        self.terminals
            .iter()
            .position(|t| t.name == name)
            .ok_or_else(|| Refusal::UnknownTerminal(name.to_owned()))
    }
    /// The voltage at the terminal's node, above the reference.
    pub fn volts(&self, name: &str) -> Result<f64, Refusal> {
        let t = self.terminal(name)?;
        Ok(self.group.volts(self.terminals[t].node)?)
    }
    /// An input's present reading.
    pub fn level(&self, name: &str) -> Result<Logic, Refusal> {
        let t = self.kind(name, "an input")?;
        Ok(self.levels[t])
    }
    /// The network, for inspection.
    pub fn group(&self) -> &Group {
        &self.group
    }

    /// Every pair of outputs on one node commanded towards opposite rails as they now stand: a
    /// push-pull High against any Low. A released open-drain or a Z drives nothing, so it never
    /// contends. The network still resolves the level; this names who is fighting over it.
    pub fn contention(&self) -> Vec<Contention> {
        let driving = |i: usize| match self.terminals[i].pin {
            Pin::Output { stage, .. } => match (stage, self.commands[i]) {
                (OutputStage::OpenDrain, Logic::High) | (_, Logic::Z | Logic::X) => None,
                (_, level) => Some(level),
            },
            _ => None,
        };
        let mut out = Vec::new();
        for (h, high) in self.terminals.iter().enumerate() {
            if driving(h) != Some(Logic::High) {
                continue;
            }
            for (l, low) in self.terminals.iter().enumerate() {
                if low.node == high.node && driving(l) == Some(Logic::Low) {
                    out.push(Contention {
                        node: high.node,
                        high: high.name.clone(),
                        low: low.name.clone(),
                    });
                }
            }
        }
        out
    }

    fn kind(&self, name: &str, needs: &'static str) -> Result<usize, Refusal> {
        let t = self.terminal(name)?;
        let matches = match self.terminals[t].pin {
            Pin::Input { .. } => needs == "an input",
            Pin::Output { .. } => needs == "an output",
            Pin::Converter { .. } => needs == "a converter",
        };
        if matches {
            Ok(t)
        } else {
            Err(Refusal::WrongKind {
                terminal: name.to_owned(),
                needs,
            })
        }
    }

    fn enqueue(&mut self, at_ns: u64, event: Event) -> Result<(), Refusal> {
        if at_ns < self.now() {
            return Err(Refusal::Past {
                at_ns,
                now_ns: self.now(),
            });
        }
        if self.queue.len() >= MAX_PENDING {
            return Err(Refusal::Full);
        }
        self.queue.insert((at_ns, self.sequence), event);
        self.sequence += 1;
        Ok(())
    }

    /// A timed input: the output terminal takes `level` at `at_ns`.
    pub fn drive(&mut self, at_ns: u64, name: &str, level: Logic) -> Result<(), Refusal> {
        let terminal = self.kind(name, "an output")?;
        if level == Logic::X {
            return Err(Refusal::InvalidPin {
                terminal: name.to_owned(),
                reason: "an output is driven to 0, 1 or Z",
            });
        }
        self.enqueue(at_ns, Event::Drive { terminal, level })
    }

    /// A clock on an output terminal: High at `start_ns + k·period_ns`, Low `high_ns` later, for
    /// `cycles` periods. Refused whole when any edge would be refused.
    pub fn clock(
        &mut self,
        name: &str,
        start_ns: u64,
        period_ns: u64,
        high_ns: u64,
        cycles: u64,
    ) -> Result<(), Refusal> {
        let terminal = self.kind(name, "an output")?;
        if high_ns == 0 || high_ns >= period_ns {
            return Err(Refusal::InvalidPin {
                terminal: name.to_owned(),
                reason: "the high time must lie inside the period",
            });
        }
        let edges = usize::try_from(cycles.saturating_mul(2)).unwrap_or(usize::MAX);
        if self.queue.len().saturating_add(edges) > MAX_PENDING {
            return Err(Refusal::Full);
        }
        let last = cycles
            .checked_mul(period_ns)
            .and_then(|span| span.checked_add(start_ns));
        if last.is_none() {
            return Err(Refusal::Full);
        }
        if start_ns < self.now() {
            return Err(Refusal::Past {
                at_ns: start_ns,
                now_ns: self.now(),
            });
        }
        for k in 0..cycles {
            let rise = start_ns + k * period_ns;
            for (at_ns, level) in [(rise, Logic::High), (rise + high_ns, Logic::Low)] {
                self.enqueue(at_ns, Event::Drive { terminal, level })?;
            }
        }
        Ok(())
    }

    /// Start a conversion at `at_ns`: the node is sampled then, and the code arrives after the
    /// converter's delay.
    pub fn convert(&mut self, at_ns: u64, name: &str) -> Result<(), Refusal> {
        let terminal = self.kind(name, "a converter")?;
        self.enqueue(at_ns, Event::Start { terminal })
    }

    /// The input monitors for the present readings, and which input each belongs to.
    fn monitors(&self) -> (Vec<Monitor>, Vec<usize>) {
        let mut monitors = Vec::new();
        let mut owners = Vec::new();
        for (i, t) in self.terminals.iter().enumerate() {
            if let Pin::Input {
                low_volts,
                high_volts,
            } = t.pin
            {
                if self.levels[i] != Logic::High {
                    monitors.push(Monitor::rising(t.node, high_volts));
                    owners.push(i);
                }
                if self.levels[i] != Logic::Low {
                    monitors.push(Monitor::falling(t.node, low_volts));
                    owners.push(i);
                }
            }
        }
        (monitors, owners)
    }

    /// Re-read every input against the network as it now stands, after an instantaneous change.
    fn read_levels(&mut self, log: Option<&mut Vec<Sampled>>) -> Result<(), Refusal> {
        let mut changed = Vec::new();
        for (i, t) in self.terminals.iter().enumerate() {
            if let Pin::Input {
                low_volts,
                high_volts,
            } = t.pin
            {
                let volts = self.group.volts(t.node)?;
                let level = if volts >= high_volts {
                    Logic::High
                } else if volts <= low_volts {
                    Logic::Low
                } else {
                    self.levels[i]
                };
                if level != self.levels[i] {
                    changed.push((i, level));
                }
            }
        }
        let at_ns = self.now();
        let mut log = log;
        for (terminal, level) in changed {
            self.levels[terminal] = level;
            if let Some(log) = log.as_deref_mut() {
                log.push(Sampled {
                    at_ns,
                    terminal,
                    reading: Reading::Level(level),
                });
            }
        }
        Ok(())
    }

    fn code(&self, terminal: usize) -> Result<u32, Refusal> {
        let Pin::Converter {
            bits,
            full_scale_volts,
            ..
        } = self.terminals[terminal].pin
        else {
            unreachable!("only converters start conversions")
        };
        let volts = self.group.volts(self.terminals[terminal].node)?;
        let top = (1_u64 << bits) - 1;
        let scaled = (volts / full_scale_volts * (1_u64 << bits) as f64).floor();
        Ok(scaled.clamp(0., top as f64) as u32)
    }

    /// Run to `until_ns`, applying every timed input on the way, and return what the terminals
    /// reported, in order. Inputs given for the same instant are applied together, as one
    /// revision, before any input is read again.
    pub fn run_to(&mut self, until_ns: u64) -> Result<Vec<Sampled>, Refusal> {
        if until_ns < self.now() {
            return Err(Refusal::Past {
                at_ns: until_ns,
                now_ns: self.now(),
            });
        }
        let mut log = Vec::new();
        loop {
            let due = self.queue.keys().next().map(|&(at, _)| at);
            let target = due.map_or(until_ns, |at| at.min(until_ns));
            if self.now() < target {
                let (monitors, owners) = self.monitors();
                self.group.advance_edges(target, &monitors)?;
                let fired: Vec<_> = self.group.last_fired().to_vec();
                for f in &fired {
                    let terminal = owners[f.monitor];
                    let level = match f.edge {
                        Crossing::Rising => Logic::High,
                        Crossing::Falling => Logic::Low,
                    };
                    if self.levels[terminal] != level {
                        self.levels[terminal] = level;
                        log.push(Sampled {
                            at_ns: f.at_ns,
                            terminal,
                            reading: Reading::Level(level),
                        });
                    }
                }
                if !fired.is_empty() {
                    continue;
                }
            }
            if due != Some(self.now()) {
                break;
            }
            self.apply_due(&mut log)?;
        }
        Ok(log)
    }

    /// Apply everything due now: drives as one revision, then conversions sampled on the result.
    fn apply_due(&mut self, log: &mut Vec<Sampled>) -> Result<(), Refusal> {
        let now = self.now();
        let mut events = Vec::new();
        while let Some(entry) = self.queue.first_entry() {
            if entry.key().0 != now {
                break;
            }
            events.push(entry.remove());
        }
        let mut changes: BTreeMap<ElementId, Model> = BTreeMap::new();
        for event in &events {
            if let Event::Drive { terminal, level } = *event {
                self.commands[terminal] = level;
                let pin = self.terminals[terminal].pin;
                let [low, high] = self.paths[&terminal];
                changes.insert(low, Self::path(pin, level, Logic::Low));
                changes.insert(high, Self::path(pin, level, Logic::High));
            }
        }
        if !changes.is_empty() {
            let batch: Vec<_> = changes.into_iter().collect();
            self.group.edit_batch(self.group.revision(), &batch)?;
            self.read_levels(Some(log))?;
        }
        for event in events {
            match event {
                Event::Drive { .. } => {}
                Event::Start { terminal } => {
                    let Pin::Converter { delay_ns, .. } = self.terminals[terminal].pin else {
                        unreachable!("only converters start conversions")
                    };
                    let code = self.code(terminal)?;
                    let at_ns = now.checked_add(delay_ns).ok_or(Refusal::Full)?;
                    self.enqueue(
                        at_ns,
                        Event::Deliver {
                            terminal,
                            code,
                            sampled_ns: now,
                        },
                    )?;
                }
                Event::Deliver {
                    terminal,
                    code,
                    sampled_ns,
                } => {
                    self.codes[terminal] = Some(code);
                    log.push(Sampled {
                        at_ns: now,
                        terminal,
                        reading: Reading::Code { code, sampled_ns },
                    });
                }
            }
        }
        Ok(())
    }

    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            state: self.group.get_state(),
            levels: self.levels.clone(),
            commands: self.commands.clone(),
            codes: self.codes.clone(),
            queue: self.queue.clone(),
            sequence: self.sequence,
            forecast: self.forecast,
            fault: self.fault.clone(),
        }
    }
    /// Return to a checkpoint of this part; one of another network is refused.
    pub fn restore(&mut self, checkpoint: &Checkpoint) -> Result<(), Refusal> {
        if checkpoint.levels.len() != self.terminals.len() {
            return Err(Refusal::Numeric(NumericError::IncompatibleState));
        }
        self.group.set_state(&checkpoint.state)?;
        self.levels.clone_from(&checkpoint.levels);
        self.commands.clone_from(&checkpoint.commands);
        self.codes.clone_from(&checkpoint.codes);
        self.queue.clone_from(&checkpoint.queue);
        self.sequence = checkpoint.sequence;
        self.forecast = checkpoint.forecast;
        self.fault.clone_from(&checkpoint.fault);
        Ok(())
    }
}

/// The I²C samples the receivers `scl` and `sda` read: one at `start_ns` with their levels then
/// (`start`, as [`Mapped::level`] gave them before the run), then one at every instant either
/// reading changed in `log`. Changes at one instant are one sample, so a single revision that
/// moves both lines is never read as an edge of one before the other.
pub fn i2c_samples(
    start_ns: u64,
    start: (Logic, Logic),
    log: &[Sampled],
    scl: usize,
    sda: usize,
) -> Vec<i2c::Sample> {
    let mut samples = vec![i2c::Sample {
        ns: start_ns,
        scl: start.0,
        sda: start.1,
    }];
    for entry in log {
        let Reading::Level(level) = entry.reading else {
            continue;
        };
        if entry.terminal != scl && entry.terminal != sda {
            continue;
        }
        let last = *samples.last().expect("the first sample is always there");
        // The starting sample is kept as it was: a change at its own instant is still an edge.
        let mut next = if samples.len() > 1 && last.ns == entry.at_ns {
            samples.pop().expect("the sample just read")
        } else {
            last
        };
        next.ns = entry.at_ns;
        if entry.terminal == scl {
            next.scl = level;
        } else {
            next.sda = level;
        }
        samples.push(next);
    }
    samples
}
