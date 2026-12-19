//! The controller's own pins on the project's own circuit (Ailuros 14, "Connect the selected
//! terminals through `lince-mixed-signal` … on one timeline … Replaying a checkpoint must
//! restore the CPU and circuit together").
//!
//! **The terminals are the builder's.** Every signal of the controller's pin map (`pins.json`,
//! mapped in the Inspector: signal → GPIO → net) is one terminal of a
//! [`lince_mixed_signal::mapped::Mapped`] part on the project's sheet circuit ([`Wiring`], built
//! by the caller from the project's checked circuit). Its role decides what it is:
//!
//! | Role | Terminal | What the program sees |
//! | --- | --- | --- |
//! | `output`, `clock` | push-pull output, 20 Ω on | `GPIO_OUT`/`GPIO_ENABLE` drive the net; released while not enabled |
//! | `open-drain` | open-drain output, 20 Ω on, read back | low pulls the net down, high releases it; the line's level arrives in `GPIO_IN` |
//! | `input`, `reset` | Schmitt receiver, 0.8 V / 2.0 V | the level arrives in `GPIO_IN` |
//! | `analog` | converter, 12 bits of 3.3 V | the net's voltage on a Laboratory converter channel, by GPIO order (two channels) |
//!
//! The controller's own 3.3 V rail is the supply net the caller names, as an ideal 3.3 V source to
//! the reference, unless the sheet already sources that net. A signal with no net, a net the
//! circuit does not hold, or a third analog signal is refused by name before anything runs.
//!
//! **The program is the project's image, or the bench program until there is one.** Either is
//! checked first ([`super::counter::bindable`]): an image outside the RV32I subset, such as the
//! C3's own RV32IMC build, is refused with the instruction, never run.
//!
//! **Input events.** Every mapped net has a test source (1 Ω push-pull, released by default).
//! [`Coupled::stimulate`] drives it now and [`Coupled::stimulate_at`] at a later device instant,
//! each one timed input of the network; [`Coupled::wait`] lets device time pass while the program
//! waits at `wfi`, the circuit running on.
//!
//! **Contention and I²C, from the circuit.** Whenever the circuit moves, outputs on one net that
//! drive it towards opposite rails are named ([`Mapped::contention`]), one contention entry each
//! time a pair starts fighting. [`Coupled::watch_i2c`] names two signals as SCL and SDA; from then
//! on the levels their receivers actually read are decoded ([`lince_mixed_signal::i2c::decode`]
//! over [`mapped::i2c_samples`]), and each start, address, byte, stop or undetermined line lands on
//! the timeline at the instant the lines showed it.
//!
//! **One timeline, one checkpoint.** Every stimulus, request, sampling instruction with its
//! voltage, conversion, byte, output edge with its instruction, receiver level, the net's
//! response, contention and I²C event lands on one [`Entry`] timeline in device nanoseconds, each
//! naming its signal and net. [`Checkpoint`] holds the CPU, the network and its timed inputs
//! together.
//!
//! Everything here is a simulation at the Laboratory quantum on the Laboratory's converter and
//! timer ([`super::counter::LABELS`]): no installation, physical output or C3 timing.

use std::collections::BTreeMap;

use lince_firmware_build::mcu::{self, Access, Mcu, Stop};
use lince_mixed_signal::i2c;
use lince_mixed_signal::mapped::{self, Contention, Mapped, Reading, Refusal, Sampled, Terminal};
use lince_mixed_signal::{Logic, OutputStage};
use lince_network_solver::{Element, Model, Node};

use super::c3::{PinBindings, PinRole};
use super::counter;
use crate::Result;

/// The network's authority: this controller's own simulation.
const AUTHORITY: u64 = 1_400;
/// The controller's rail.
pub const RAIL_VOLTS: f64 = 3.3;
/// An output stage's on resistance, as the bench pad's ([`lince_mixed_signal::firmware_pin`]).
pub const ON_OHMS: f64 = 20.;
/// An output stage's off resistance: released, it leaves the net to the circuit.
pub const OFF_OHMS: f64 = 1e9;
/// A receiver's thresholds, as the bench pad's.
pub const LOW_VOLTS: f64 = 0.8;
pub const HIGH_VOLTS: f64 = 2.0;
/// A stimulus source's on resistance.
pub const STIMULUS_OHMS: f64 = 1.;
/// The prefix of a stimulus terminal's name.
const STIMULUS: &str = "stimulus:";
/// The suffix of an open-drain signal's read-back receiver.
const READBACK: &str = ":in";

/// The project's sheet circuit, as the caller compiled it: its elements, the reference and the
/// controller's supply node, and each named net's node.
#[derive(Clone, Debug, PartialEq)]
pub struct Wiring {
    pub elements: Vec<Element>,
    pub reference: Node,
    pub supply: Node,
    pub nets: BTreeMap<String, Node>,
}

/// One mapped signal as it is coupled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Coupling {
    pub signal: String,
    pub gpio: u8,
    pub net: String,
    pub role: PinRole,
    /// The Laboratory converter channel of an analog signal.
    pub channel: Option<usize>,
}

impl Coupling {
    fn bit(&self) -> u32 {
        1 << self.gpio
    }
    fn output(&self) -> bool {
        matches!(
            self.role,
            PinRole::Output | PinRole::OpenDrain | PinRole::Clock
        )
    }
    /// The receiver that reads this signal's net into `GPIO_IN`, if it has one.
    fn receiver(&self) -> Option<String> {
        match self.role {
            PinRole::Input | PinRole::Reset => Some(self.signal.clone()),
            PinRole::OpenDrain => Some(format!("{}{READBACK}", self.signal)),
            _ => None,
        }
    }
}

/// One thing that happened, in device nanoseconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub ns: u64,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// An input event: a test source drove `net` high or low, or released it (`None`).
    Stimulus { net: String, level: Option<bool> },
    /// The builder asked the program for a sample.
    Request,
    /// The instruction that read the converter, and the voltage at the signal's net.
    Sampled {
        pc: u32,
        instruction: &'static str,
        signal: String,
        net: String,
        volts: Option<f64>,
    },
    /// The converter's result for the signal.
    Conversion {
        signal: String,
        register: u32,
        counts: Option<u16>,
    },
    /// A byte the program wrote to UART0.
    Transmitted { pc: u32, byte: u8 },
    /// An output edge: the instruction that changed the signal's pin, and the level it set
    /// (`None`: released).
    Output {
        pc: u32,
        instruction: &'static str,
        signal: String,
        net: String,
        level: Option<bool>,
    },
    /// A receiver's new level, as `GPIO_IN` now reads it.
    Input {
        signal: String,
        net: String,
        level: Option<bool>,
    },
    /// The circuit's response: the net's voltage.
    Net { net: String, volts: f64 },
    /// Two drivers on `net` towards opposite rails: who drives it high and who drives it low
    /// (a signal of the pin map, or `test source`).
    Contention {
        net: String,
        high: String,
        low: String,
    },
    /// What the I²C lines showed, decoded from the levels their receivers read.
    I2c {
        scl: String,
        sda: String,
        event: i2c::Event,
    },
}

impl What {
    /// The net this entry names, when it names one (SDA for an I²C event).
    pub fn net(&self) -> Option<&str> {
        match self {
            What::Stimulus { net, .. }
            | What::Sampled { net, .. }
            | What::Output { net, .. }
            | What::Input { net, .. }
            | What::Net { net, .. }
            | What::Contention { net, .. } => Some(net),
            What::I2c { sda, .. } => Some(sda),
            What::Request | What::Conversion { .. } | What::Transmitted { .. } => None,
        }
    }
    /// The signal of the pin map this entry names, when it names one.
    pub fn signal(&self) -> Option<&str> {
        match self {
            What::Sampled { signal, .. }
            | What::Conversion { signal, .. }
            | What::Output { signal, .. }
            | What::Input { signal, .. } => Some(signal),
            _ => None,
        }
    }
}

/// The two lines being decoded (net and receiver), and what their receivers have read since
/// watching began.
#[derive(Clone, Debug)]
struct Bus {
    scl: (String, usize),
    sda: (String, usize),
    start_ns: u64,
    start: (Logic, Logic),
    log: Vec<Sampled>,
    /// Decoded events already on the timeline.
    shown: usize,
}

/// The CPU, the network and its timed inputs, together.
#[derive(Clone, Debug)]
pub struct Checkpoint {
    mcu: Mcu,
    network: mapped::Checkpoint,
    commands: BTreeMap<String, Logic>,
    inputs: u32,
    pending: Vec<(u64, What)>,
    contending: Vec<Contention>,
    bus: Option<Bus>,
    timeline: usize,
}

/// The controller running its program on the project's circuit.
pub struct Coupled {
    mcu: Mcu,
    network: Mapped,
    couplings: Vec<Coupling>,
    /// Each node's net name, for what the network reports by node.
    names: BTreeMap<Node, String>,
    /// What each output signal is commanded to now.
    commands: BTreeMap<String, Logic>,
    /// `GPIO_IN` as the receivers read the circuit.
    inputs: u32,
    /// Stimuli scheduled for later, put on the timeline when the circuit reaches them.
    pending: Vec<(u64, What)>,
    /// The pairs fighting over a net as the circuit last stood.
    contending: Vec<Contention>,
    bus: Option<Bus>,
    timeline: Vec<Entry>,
}

fn refusal(refused: Refusal) -> String {
    match refused {
        Refusal::UnknownNode { terminal, .. } => {
            format!("{terminal} is on a node the project's circuit does not hold")
        }
        Refusal::NotOneGroup(n) => format!(
            "the project's circuit is {n} separate groups; every net must reach the reference"
        ),
        Refusal::InvalidPin { terminal, reason } => format!("{terminal}: {reason}"),
        Refusal::Past { at_ns, now_ns } => {
            format!("an input at {at_ns} ns is before the circuit's present {now_ns} ns")
        }
        other => format!("the circuit refused it: {other:?}"),
    }
}

fn level_of(logic: Logic) -> Option<bool> {
    match logic {
        Logic::High => Some(true),
        Logic::Low => Some(false),
        Logic::X | Logic::Z => None,
    }
}

/// A terminal as the timeline names a driver: the signal, or the test source.
fn driver_name(terminal: &str) -> String {
    if terminal.starts_with(STIMULUS) {
        "test source".to_owned()
    } else {
        terminal.to_owned()
    }
}

/// The couplings of `pins` on `wiring`, refused by name when one cannot be made.
pub fn couplings(pins: &PinBindings, wiring: &Wiring) -> Result<Vec<Coupling>> {
    let mut couplings = Vec::new();
    for (signal, pin) in &pins.by_signal {
        let net = pin.net.clone().ok_or_else(|| {
            format!("{signal} names no net; map it to a net of the project's sheet")
        })?;
        if !wiring.nets.contains_key(&net) {
            return Err(format!(
                "{signal} is mapped to {net}, which the project's circuit does not hold"
            ));
        }
        if pin.gpio > 31 {
            return Err(format!(
                "{signal} is on GPIO{}, past the 32 GPIO bits",
                pin.gpio
            ));
        }
        couplings.push(Coupling {
            signal: signal.clone(),
            gpio: pin.gpio,
            net,
            role: pin.role,
            channel: None,
        });
    }
    let mut analog: Vec<&mut Coupling> = couplings
        .iter_mut()
        .filter(|c| c.role == PinRole::Analog)
        .collect();
    analog.sort_by_key(|c| c.gpio);
    for (channel, coupling) in analog.into_iter().enumerate() {
        if channel >= 2 {
            return Err(format!(
                "{} would be a third analog signal; the Laboratory converter has two channels",
                coupling.signal
            ));
        }
        coupling.channel = Some(channel);
    }
    Ok(couplings)
}

impl Coupled {
    /// Bind `image` to the controller whose pins are `pins` on `wiring`, boot it and run it to its
    /// first wait.
    pub fn new(wiring: &Wiring, pins: &PinBindings, image: &[u8]) -> Result<Self> {
        counter::bindable(image)?;
        let couplings = couplings(pins, wiring)?;
        let mut elements = wiring.elements.clone();
        let spans = |e: &Element| {
            (e.a, e.b) == (wiring.supply, wiring.reference)
                || (e.b, e.a) == (wiring.supply, wiring.reference)
        };
        // A sheet that already sources its supply net keeps its own source; a second ideal
        // source across the same nodes would make the network singular.
        if !elements
            .iter()
            .any(|e| matches!(e.model, Model::Voltage { .. }) && spans(e))
        {
            let rail = elements.iter().map(|e| e.id).max().unwrap_or(0) + 1;
            elements.push(Element {
                id: rail,
                a: wiring.supply,
                b: wiring.reference,
                model: Model::Voltage { volts: RAIL_VOLTS },
            });
        }
        let receiver = mapped::Pin::Input {
            low_volts: LOW_VOLTS,
            high_volts: HIGH_VOLTS,
        };
        let mut terminals = Vec::new();
        let mut sourced: Vec<String> = Vec::new();
        for c in &couplings {
            let node = wiring.nets[&c.net];
            let pin = match c.role {
                PinRole::Output | PinRole::Clock => mapped::Pin::Output {
                    stage: OutputStage::PushPull,
                    on_ohms: ON_OHMS,
                    off_ohms: OFF_OHMS,
                    initial: Logic::Z,
                },
                PinRole::OpenDrain => mapped::Pin::Output {
                    stage: OutputStage::OpenDrain,
                    on_ohms: ON_OHMS,
                    off_ohms: OFF_OHMS,
                    initial: Logic::Z,
                },
                PinRole::Input | PinRole::Reset => receiver,
                PinRole::Analog => mapped::Pin::Converter {
                    bits: 12,
                    full_scale_volts: RAIL_VOLTS,
                    delay_ns: 0,
                },
            };
            terminals.push(Terminal {
                name: c.signal.clone(),
                node,
                pin,
            });
            if c.role == PinRole::OpenDrain {
                terminals.push(Terminal {
                    name: format!("{}{READBACK}", c.signal),
                    node,
                    pin: receiver,
                });
            }
            if !sourced.contains(&c.net) {
                sourced.push(c.net.clone());
                terminals.push(Terminal {
                    name: format!("{STIMULUS}{}", c.net),
                    node,
                    pin: mapped::Pin::Output {
                        stage: OutputStage::PushPull,
                        on_ohms: STIMULUS_OHMS,
                        off_ohms: OFF_OHMS,
                        initial: Logic::Z,
                    },
                });
            }
        }
        let network = Mapped::new(
            AUTHORITY,
            1,
            &elements,
            wiring.reference,
            wiring.supply,
            terminals,
        )
        .map_err(refusal)?;
        let commands = couplings
            .iter()
            .filter(|c| c.output())
            .map(|c| (c.signal.clone(), Logic::Z))
            .collect();
        let mut names = BTreeMap::new();
        for (net, node) in &wiring.nets {
            names.entry(*node).or_insert_with(|| net.clone());
        }
        let mut coupled = Self {
            mcu: Mcu::boot(image).map_err(|fault| fault.to_string())?,
            network,
            couplings,
            names,
            commands,
            inputs: 0,
            pending: Vec::new(),
            contending: Vec::new(),
            bus: None,
            timeline: Vec::new(),
        };
        coupled.read_inputs()?;
        coupled.run()?;
        Ok(coupled)
    }

    pub fn couplings(&self) -> &[Coupling] {
        &self.couplings
    }
    pub fn timeline(&self) -> &[Entry] {
        &self.timeline
    }
    pub fn mcu(&self) -> &Mcu {
        &self.mcu
    }
    /// The device's present time, never behind the circuit's.
    pub fn now(&self) -> u64 {
        self.mcu.ns().max(self.network.now())
    }
    /// The voltage of `net` now, read at its test source.
    pub fn volts(&self, net: &str) -> Result<f64> {
        self.network
            .volts(&format!("{STIMULUS}{net}"))
            .map_err(|_| format!("no mapped signal is on {net}"))
    }

    fn note(&mut self, ns: u64, what: What) {
        self.timeline.push(Entry { ns, what });
    }

    /// Every receiver read as the circuit stands, into `GPIO_IN`, without a timeline entry.
    fn read_inputs(&mut self) -> Result<()> {
        let mut inputs = 0;
        for c in &self.couplings {
            if let Some(name) = c.receiver() {
                let high = self.network.level(&name).map_err(refusal)? == Logic::High;
                inputs |= u32::from(high) * c.bit();
            }
        }
        self.inputs = inputs;
        self.mcu.set_inputs(inputs);
        Ok(())
    }

    /// Brings the circuit to `ns`, stopping at every scheduled stimulus on the way: what the
    /// receivers read lands in `GPIO_IN` and on the timeline at its instant, with each stimulus,
    /// each newly fighting pair and each decoded I²C event, in time order.
    fn settle(&mut self, ns: u64) -> Result<()> {
        let mut stops: Vec<u64> = self
            .pending
            .iter()
            .map(|(at, _)| *at)
            .filter(|at| *at <= ns)
            .collect();
        stops.push(ns);
        stops.sort_unstable();
        stops.dedup();
        let mut fresh = Vec::new();
        for stop in stops {
            let log = self.network.run_to(stop).map_err(refusal)?;
            let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending)
                .into_iter()
                .partition(|(at, _)| *at <= stop);
            self.pending = later;
            fresh.extend(due.into_iter().map(|(ns, what)| Entry { ns, what }));
            self.receive(&log, &mut fresh);
            self.decode(&log, &mut fresh);
            self.contend(stop, &mut fresh);
        }
        fresh.sort_by_key(|e| e.ns);
        self.timeline.extend(fresh);
        Ok(())
    }

    /// Receiver changes in `log`, into `GPIO_IN` and onto `fresh`.
    fn receive(&mut self, log: &[Sampled], fresh: &mut Vec<Entry>) {
        for sampled in log {
            let Reading::Level(level) = sampled.reading else {
                continue;
            };
            let name = &self.network.terminals()[sampled.terminal].name;
            let Some(c) = self
                .couplings
                .iter()
                .find(|c| c.receiver().as_deref() == Some(name.as_str()))
            else {
                continue;
            };
            let high = level == Logic::High;
            self.inputs = (self.inputs & !c.bit()) | (u32::from(high) * c.bit());
            fresh.push(Entry {
                ns: sampled.at_ns,
                what: What::Input {
                    signal: c.signal.clone(),
                    net: c.net.clone(),
                    level: level_of(level),
                },
            });
        }
        self.mcu.set_inputs(self.inputs);
    }

    /// The I²C events the watched lines now show that are not on the timeline yet. A trailing
    /// incomplete transaction is still in progress, so it waits for the lines to say more.
    fn decode(&mut self, log: &[Sampled], fresh: &mut Vec<Entry>) {
        let Some(bus) = self.bus.as_mut() else {
            return;
        };
        bus.log.extend(
            log.iter()
                .filter(|s| s.terminal == bus.scl.1 || s.terminal == bus.sda.1)
                .copied(),
        );
        let mut events = i2c::decode(mapped::i2c_samples(
            bus.start_ns,
            bus.start,
            &bus.log,
            bus.scl.1,
            bus.sda.1,
        ));
        if matches!(events.last(), Some((_, i2c::Event::Incomplete))) {
            events.pop();
        }
        for (ns, event) in events.into_iter().skip(bus.shown) {
            bus.shown += 1;
            fresh.push(Entry {
                ns,
                what: What::I2c {
                    scl: bus.scl.0.clone(),
                    sda: bus.sda.0.clone(),
                    event,
                },
            });
        }
    }

    /// Each pair that started fighting over a net at `ns`.
    fn contend(&mut self, ns: u64, fresh: &mut Vec<Entry>) {
        let now = self.network.contention();
        for fight in now.iter().filter(|f| !self.contending.contains(f)) {
            fresh.push(Entry {
                ns,
                what: What::Contention {
                    net: self
                        .names
                        .get(&fight.node)
                        .cloned()
                        .unwrap_or_else(|| format!("node {}", fight.node)),
                    high: driver_name(&fight.high),
                    low: driver_name(&fight.low),
                },
            });
        }
        self.contending = now;
    }

    /// Decode the levels the receivers of signals `scl` and `sda` read as I²C from now on. Each
    /// must be an input or open-drain signal: those are the ones the controller reads back.
    pub fn watch_i2c(&mut self, scl: &str, sda: &str) -> Result<()> {
        let line = |signal: &str| -> Result<(String, usize, Logic)> {
            let c = self
                .couplings
                .iter()
                .find(|c| c.signal == signal)
                .ok_or_else(|| format!("{signal} is no signal of the pin map"))?;
            let receiver = c.receiver().ok_or_else(|| {
                format!("{signal} is not read back: an I²C line is an input or open-drain signal")
            })?;
            let index = self.network.terminal(&receiver).map_err(refusal)?;
            let level = self.network.level(&receiver).map_err(refusal)?;
            Ok((c.net.clone(), index, level))
        };
        let (scl_net, scl_index, scl_level) = line(scl)?;
        let (sda_net, sda_index, sda_level) = line(sda)?;
        if scl_net == sda_net {
            return Err(format!(
                "{scl} and {sda} are both on {scl_net}; I²C needs two lines"
            ));
        }
        self.bus = Some(Bus {
            scl: (scl_net, scl_index),
            sda: (sda_net, sda_index),
            start_ns: self.network.now(),
            start: (scl_level, sda_level),
            log: Vec::new(),
            shown: 0,
        });
        Ok(())
    }

    /// An input event now: the test source on `net` drives it high, low, or releases it (`None`).
    pub fn stimulate(&mut self, net: &str, level: Option<bool>) -> Result<()> {
        let ns = self.now();
        self.stimulate_at(ns, net, level)?;
        self.settle(ns)?;
        let volts = self.volts(net)?;
        self.note(
            ns,
            What::Net {
                net: net.to_owned(),
                volts,
            },
        );
        Ok(())
    }

    /// An input event at device instant `at_ns`, not before the present: the circuit applies it
    /// when it reaches that instant ([`Coupled::wait`], or the program's own time).
    pub fn stimulate_at(&mut self, at_ns: u64, net: &str, level: Option<bool>) -> Result<()> {
        let name = format!("{STIMULUS}{net}");
        if self.network.terminal(&name).is_err() {
            return Err(format!(
                "{net} carries no signal of the pin map, so no test source stands on it"
            ));
        }
        if at_ns < self.now() {
            return Err(format!(
                "an input at {at_ns} ns is before the device's present {} ns",
                self.now()
            ));
        }
        let logic = match level {
            Some(true) => Logic::High,
            Some(false) => Logic::Low,
            None => Logic::Z,
        };
        self.network.drive(at_ns, &name, logic).map_err(refusal)?;
        self.pending.push((
            at_ns,
            What::Stimulus {
                net: net.to_owned(),
                level,
            },
        ));
        Ok(())
    }

    /// Let device time pass to `until_ns` while the program waits at `wfi`: the circuit runs on,
    /// applying every scheduled input, and the CPU's clock waits with it.
    pub fn wait(&mut self, until_ns: u64) -> Result<()> {
        if until_ns < self.now() {
            return Err(format!(
                "{until_ns} ns is before the device's present {} ns",
                self.now()
            ));
        }
        self.settle(until_ns)?;
        let state = self.mcu.state_mut();
        state.ns = state.ns.max(until_ns);
        Ok(())
    }

    /// Ask the program for a sample: every analog signal's net is sampled onto its channel, and
    /// the program runs until it waits again.
    pub fn request(&mut self) -> Result<()> {
        let ns = self.now();
        self.settle(ns)?;
        let analog: Vec<(usize, String)> = self
            .couplings
            .iter()
            .filter_map(|c| c.channel.map(|ch| (ch, c.signal.clone())))
            .collect();
        for (channel, signal) in analog {
            let volts = self.network.volts(&signal).map_err(refusal)?;
            self.mcu
                .set_adc(channel, Some(volts))
                .map_err(|fault| fault.to_string())?;
        }
        self.note(self.mcu.ns(), What::Request);
        self.run()
    }

    /// Run the program to its next wait, coupling each access to the circuit as it happens.
    fn run(&mut self) -> Result<()> {
        let stop = self
            .mcu
            .run(counter::BUDGET)
            .map_err(|fault| fault.to_string())?;
        if stop != Stop::Wait {
            return Err(format!(
                "The program stopped ({stop:?}) instead of waiting for the next request"
            ));
        }
        for event in self.mcu.take_events() {
            let instruction = mcu::mnemonic(event.word).unwrap_or("?");
            match event.access {
                Access::Adc {
                    channel,
                    volts,
                    counts,
                } => {
                    let Some(c) = self
                        .couplings
                        .iter()
                        .find(|c| c.channel == Some(usize::from(channel)))
                        .cloned()
                    else {
                        return Err(format!(
                            "The program read converter channel {channel}, which no analog \
                             signal of the pin map is on"
                        ));
                    };
                    self.note(
                        event.ns,
                        What::Sampled {
                            pc: event.pc,
                            instruction,
                            signal: c.signal.clone(),
                            net: c.net.clone(),
                            volts,
                        },
                    );
                    self.note(
                        event.ns,
                        What::Conversion {
                            signal: c.signal,
                            register: counts,
                            counts: u16::try_from(counts)
                                .ok()
                                .filter(|n| u32::from(*n) <= mcu::ADC_FULL_SCALE),
                        },
                    );
                }
                Access::Uart { byte } => {
                    self.note(event.ns, What::Transmitted { pc: event.pc, byte })
                }
                Access::Gpio { enable, output } => {
                    let ns = event.ns.max(self.network.now());
                    let outputs: Vec<Coupling> = self
                        .couplings
                        .iter()
                        .filter(|c| c.output())
                        .cloned()
                        .collect();
                    let mut moved = Vec::new();
                    for c in outputs {
                        let command = if enable & c.bit() == 0 {
                            Logic::Z
                        } else if output & c.bit() != 0 {
                            Logic::High
                        } else {
                            Logic::Low
                        };
                        if self.commands.get(&c.signal) != Some(&command) {
                            self.network
                                .drive(ns, &c.signal, command)
                                .map_err(refusal)?;
                            self.commands.insert(c.signal.clone(), command);
                            moved.push((c, command));
                        }
                    }
                    if moved.is_empty() {
                        continue;
                    }
                    for (c, command) in &moved {
                        self.note(
                            ns,
                            What::Output {
                                pc: event.pc,
                                instruction,
                                signal: c.signal.clone(),
                                net: c.net.clone(),
                                level: level_of(*command),
                            },
                        );
                    }
                    self.settle(ns)?;
                    for (c, _) in moved {
                        let volts = self.volts(&c.net)?;
                        self.note(ns, What::Net { net: c.net, volts });
                    }
                }
            }
        }
        let ns = self.now();
        self.settle(ns)
    }

    /// The CPU, the network and its timed inputs as they are now.
    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            mcu: self.mcu.clone(),
            network: self.network.checkpoint(),
            commands: self.commands.clone(),
            inputs: self.inputs,
            pending: self.pending.clone(),
            contending: self.contending.clone(),
            bus: self.bus.clone(),
            timeline: self.timeline.len(),
        }
    }

    /// Put the CPU and the circuit back together, and the timeline with them.
    pub fn restore(&mut self, checkpoint: &Checkpoint) -> Result<()> {
        self.network
            .restore(&checkpoint.network)
            .map_err(refusal)?;
        self.mcu = checkpoint.mcu.clone();
        self.commands = checkpoint.commands.clone();
        self.inputs = checkpoint.inputs;
        self.mcu.set_inputs(self.inputs);
        self.pending = checkpoint.pending.clone();
        self.contending = checkpoint.contending.clone();
        self.bus = checkpoint.bus.clone();
        self.timeline.truncate(checkpoint.timeline);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::c3::Pin;

    /// A sheet's circuit as the caller compiles it: R1 10 kΩ from +3V3 to SENSE, R2 20 kΩ from
    /// SENSE to GND, and a 100 kΩ load from LED to GND.
    fn wiring() -> Wiring {
        let r = |id, a, b, ohms| Element {
            id,
            a,
            b,
            model: Model::Resistor { ohms },
        };
        Wiring {
            elements: vec![
                r(1, 1, 2, 10_000.),
                r(2, 2, 0, 20_000.),
                r(3, 3, 0, 100_000.),
            ],
            reference: 0,
            supply: 1,
            nets: BTreeMap::from([
                ("GND".to_owned(), 0),
                ("+3V3".to_owned(), 1),
                ("SENSE".to_owned(), 2),
                ("LED".to_owned(), 3),
            ]),
        }
    }

    fn pins(sense_net: Option<&str>) -> PinBindings {
        PinBindings {
            by_signal: BTreeMap::from([
                (
                    "sensor".to_owned(),
                    Pin {
                        gpio: 0,
                        net: sense_net.map(str::to_owned),
                        role: PinRole::Analog,
                    },
                ),
                (
                    "indicator".to_owned(),
                    Pin {
                        gpio: 2,
                        net: Some("LED".to_owned()),
                        role: PinRole::Output,
                    },
                ),
            ]),
        }
    }

    fn close(actual: f64, expected: f64, within: f64) {
        assert!(
            (actual - expected).abs() < within,
            "{actual} is not {expected}"
        );
    }

    fn bytes(entries: &[Entry]) -> Vec<u8> {
        entries
            .iter()
            .filter_map(|e| match e.what {
                What::Transmitted { byte, .. } => Some(byte),
                _ => None,
            })
            .collect()
    }

    /// The bench program on the builder's pin map and circuit. The divider gives
    /// 3.3 × 20k / 30k = 2.2 V on SENSE: round(2.2 × 4095 / 3.3) = 2730, bytes 01 00 aa 0a, and
    /// GPIO2 drives LED high through 20 Ω into 100 kΩ: 3.3 × 100000 / 100020 V. A stimulus that
    /// pulls SENSE low through 1 Ω against the divider's 20k/3 Ω leaves 2.2 / (20000/3 + 1) V:
    /// 0 counts, bytes 02 00 00 00, LED driven low. Restoring the checkpoint brings back the CPU
    /// and the circuit together: SENSE and LED as they were, and the program's next sample is
    /// sequence 2 at 2730 counts. A released stage still leaves its 1 GΩ paths on the net, which
    /// moves SENSE by microvolts: hence 0.1 mV there.
    #[test]
    fn the_program_samples_and_drives_the_projects_own_nets() {
        let refused = Coupled::new(&wiring(), &pins(None), counter::ELF)
            .err()
            .unwrap();
        assert!(refused.contains("sensor names no net"), "{refused}");
        let refused = Coupled::new(&wiring(), &pins(Some("VBAT")), counter::ELF)
            .err()
            .unwrap();
        assert!(refused.contains("does not hold"), "{refused}");

        let mut coupled = Coupled::new(&wiring(), &pins(Some("SENSE")), counter::ELF).unwrap();
        close(coupled.volts("SENSE").unwrap(), 2.2, 1e-4);
        coupled.request().unwrap();
        assert_eq!(bytes(coupled.timeline()), [0x01, 0x00, 0xaa, 0x0a]);
        assert!(coupled.timeline().iter().any(|e| e.what
            == What::Conversion {
                signal: "sensor".into(),
                register: 2730,
                counts: Some(2730)
            }));
        close(
            coupled.volts("LED").unwrap(),
            3.3 * 100_000. / 100_020.,
            1e-6,
        );
        let kept = coupled.checkpoint();
        let kept_len = coupled.timeline().len();

        coupled.stimulate("SENSE", Some(false)).unwrap();
        close(
            coupled.volts("SENSE").unwrap(),
            2.2 / (20_000. / 3. + 1.),
            1e-6,
        );
        coupled.request().unwrap();
        let after: Vec<&What> = coupled.timeline()[kept_len..]
            .iter()
            .map(|e| &e.what)
            .collect();
        assert!(matches!(
            after[0],
            What::Stimulus {
                level: Some(false),
                ..
            }
        ));
        assert!(after.contains(&&What::Conversion {
            signal: "sensor".into(),
            register: 0,
            counts: Some(0)
        }));
        let edge = after
            .iter()
            .find_map(|w| match w {
                What::Output {
                    signal,
                    level,
                    instruction,
                    ..
                } => Some((signal.as_str(), *level, *instruction)),
                _ => None,
            })
            .unwrap();
        assert_eq!(edge, ("indicator", Some(false), "sw"));
        assert!(coupled.volts("LED").unwrap() < 1e-6);
        assert!(
            coupled.timeline().windows(2).all(|p| p[0].ns <= p[1].ns),
            "one timeline that never goes back"
        );

        coupled.restore(&kept).unwrap();
        assert_eq!(coupled.timeline().len(), kept_len);
        close(coupled.volts("SENSE").unwrap(), 2.2, 1e-4);
        close(
            coupled.volts("LED").unwrap(),
            3.3 * 100_000. / 100_020.,
            1e-6,
        );
        coupled.request().unwrap();
        assert_eq!(
            bytes(&coupled.timeline()[kept_len..]),
            [0x02, 0x00, 0xaa, 0x0a],
            "the CPU resumed at sequence 2"
        );
        assert!(
            coupled
                .stimulate("+3V3", Some(true))
                .unwrap_err()
                .contains("no test source stands on it")
        );
    }

    fn entries_of<'a>(coupled: &'a Coupled, kind: fn(&What) -> bool) -> Vec<&'a Entry> {
        coupled.timeline().iter().filter(|e| kind(&e.what)).collect()
    }

    /// The bench program drives GPIO2 low at boot. A test source driving LED high meets it: one
    /// contention row naming LED, the test source high and `indicator` low. By hand the net sits
    /// at 3.3 × (20 ∥ 100k) / (1 + 20 ∥ 100k) ≈ 3.143 V, neither rail. Releasing the source ends
    /// the fight without a row; driving high again starts a second one. Released, it never fights.
    #[test]
    fn two_drivers_towards_opposite_rails_are_a_named_contention_row() {
        let mut coupled = Coupled::new(&wiring(), &pins(Some("SENSE")), counter::ELF).unwrap();
        let is = |w: &What| matches!(w, What::Contention { .. });
        assert!(entries_of(&coupled, is).is_empty(), "nothing fights at boot");
        coupled.stimulate("LED", Some(true)).unwrap();
        let rows = entries_of(&coupled, is);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].what,
            What::Contention {
                net: "LED".into(),
                high: "test source".into(),
                low: "indicator".into()
            }
        );
        let low_side = 20. * 100_000. / 100_020.;
        close(coupled.volts("LED").unwrap(), 3.3 * low_side / (1. + low_side), 1e-4);
        coupled.stimulate("LED", None).unwrap();
        assert_eq!(entries_of(&coupled, is).len(), 1, "a release ends it quietly");
        coupled.stimulate("LED", Some(true)).unwrap();
        assert_eq!(entries_of(&coupled, is).len(), 2, "a new fight is a new row");
    }

    /// The project's own I²C nets: 4.7 kΩ pull-ups from +3V3 to SCL and SDA, the controller's
    /// `scl` (GPIO4) and `sda` (GPIO5) open-drain and read back. The program never drives them; a
    /// test source on each line plays an external controller addressing 0x48 for a write at
    /// 100 kHz with the acknowledge held low, then a stop. Decoded from the levels the receivers
    /// read: start, address 0x48 write acknowledged, stop, at the instants of the commands that
    /// made them (the lines are resistive, so a level follows its command at once).
    #[test]
    fn an_i2c_exchange_on_the_projects_nets_decodes_on_the_timeline() {
        let r = |id, a, b| Element {
            id,
            a,
            b,
            model: Model::Resistor { ohms: 4_700. },
        };
        let wiring = Wiring {
            elements: vec![r(1, 1, 5), r(2, 1, 6)],
            reference: 0,
            supply: 1,
            nets: BTreeMap::from([
                ("GND".to_owned(), 0),
                ("+3V3".to_owned(), 1),
                ("SCL".to_owned(), 5),
                ("SDA".to_owned(), 6),
            ]),
        };
        let line = |gpio, net: &str| Pin {
            gpio,
            net: Some(net.to_owned()),
            role: PinRole::OpenDrain,
        };
        let pins = PinBindings {
            by_signal: BTreeMap::from([
                ("scl".to_owned(), line(4, "SCL")),
                ("sda".to_owned(), line(5, "SDA")),
            ]),
        };
        let mut coupled = Coupled::new(&wiring, &pins, counter::ELF).unwrap();
        assert!(coupled.watch_i2c("scl", "scl").is_err());
        assert!(coupled.watch_i2c("scl", "led").unwrap_err().contains("no signal"));
        coupled.watch_i2c("scl", "sda").unwrap();
        let t0 = coupled.now() + 10_000;
        let mut at = |ns: u64, net: &str, low: bool| {
            coupled
                .stimulate_at(t0 + ns, net, if low { Some(false) } else { None })
                .unwrap()
        };
        at(0, "SDA", true);
        at(5_000, "SCL", true);
        let byte = 0x48_u8 << 1;
        for i in 0..8_u64 {
            let base = 10_000 + i * 10_000;
            at(base, "SDA", (byte >> (7 - i)) & 1 == 0);
            at(base + 2_000, "SCL", false);
            at(base + 7_000, "SCL", true);
        }
        at(90_000, "SDA", true);
        at(92_000, "SCL", false);
        at(97_000, "SCL", true);
        at(100_000, "SCL", false);
        at(105_000, "SDA", false);
        coupled.wait(t0 + 120_000).unwrap();
        assert_eq!(coupled.mcu().ns(), t0 + 120_000, "the CPU waited with the circuit");

        let decoded: Vec<(u64, i2c::Event)> = coupled
            .timeline()
            .iter()
            .filter_map(|e| match &e.what {
                What::I2c { scl, sda, event } => {
                    assert_eq!((scl.as_str(), sda.as_str()), ("SCL", "SDA"));
                    Some((e.ns, event.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            decoded,
            [
                (t0, i2c::Event::Start),
                (
                    t0 + 92_000,
                    i2c::Event::Address {
                        address: 0x48,
                        read: false,
                        ack: true
                    }
                ),
                (t0 + 105_000, i2c::Event::Stop),
            ],
            "{decoded:?}"
        );
        assert!(
            coupled.timeline().windows(2).all(|p| p[0].ns <= p[1].ns),
            "one timeline in time order"
        );
        let is = |w: &What| matches!(w, What::Contention { .. });
        assert!(entries_of(&coupled, is).is_empty(), "open-drain lines never fight");
    }
}
