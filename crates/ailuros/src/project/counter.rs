// non-lean-yet

//! `bench_firmware` (Ailuros 14, "Turn a virtual knob and watch Rust respond").
//!
//! A separate simulated circuit: a 3.3 V supply across the 10 kΩ linear track of
//! Potentiometer.lingua, expanded by `lince-mixed-signal` from the builder's `linear-track`
//! document and solved by `lince-network-solver`. Its ideal, unloaded wiper is the Laboratory
//! converter's channel 0. A small Rust program built for the RV32I subset
//! ([`ELF`], from `firmware/bench/main.rs`, which compiles the same `sample.rs` as the C3
//! project) runs on the shared emulator, [`lince_firmware_build::mcu`]. It waits for a request,
//! reads the converter, calls `sample` and drives GPIO2 high for counts of at least 2048. GPIO2 is
//! a `lince-mixed-signal` pad: a 20 Ω push-pull stage into a 100 kΩ load
//! ([`lince_mixed_signal::firmware_pin::Pin`]), so the pad voltage and the load current are
//! probed beside the register.
//!
//! Every input event, sampled voltage, conversion, instruction, output edge and circuit response
//! lands on one [`Entry`] timeline in device nanoseconds. A [`Checkpoint`] holds the device and
//! the circuit together, and [`Bench::restore`] puts both back.
//!
//! Everything here is a simulation. It starts no device, performs no installation, does no board
//! calibration and makes no claim about C3 timing ([`lince_firmware_build::mcu::LABELS`]). The
//! Laboratory RV32I loop cannot certify a C3 image or its peripherals; compare against the wired
//! target separately.

use lince_firmware_build::mcu::{self, Access, Mcu, Stop};
use lince_mixed_signal::{
    behavior::{self, Analysis, Definition, Inputs, OccurrenceKey, Origin, Supplied},
    firmware_pin::Pin,
};
use lince_network_solver::{Element, Model, Node};

use crate::Result;

/// The program, built for `riscv32i-unknown-none-elf` from [`SOURCE`] and [`LINKER_SCRIPT`]
/// with [`BUILD`]. `bench_firmware_rebuilds_from_its_rust_source` rebuilds it and compares.
pub const ELF: &[u8] = include_bytes!("../../firmware/bench/bench_firmware.elf");
pub const SOURCE: &str = include_str!("../../firmware/bench/main.rs");
pub const LINKER_SCRIPT: &str = include_str!("../../firmware/bench/link.x");
/// The toolchain [`ELF`] was built with, and the arguments after `rustc`, run in
/// `firmware/bench/` with `-o bench_firmware.elf main.rs` appended.
pub const TOOLCHAIN: &str = "rustc 1.100.0";
pub const BUILD: [&str; 22] = [
    "--edition",
    "2024",
    "--crate-type",
    "bin",
    "--crate-name",
    "bench_firmware",
    "--target",
    "riscv32i-unknown-none-elf",
    "-C",
    "opt-level=s",
    "-C",
    "panic=abort",
    "-C",
    "debuginfo=0",
    "-C",
    "strip=debuginfo",
    "-C",
    "link-arg=-Tlink.x",
    "-C",
    "link-arg=--build-id=none",
    "--remap-path-prefix",
    "<firmware/bench>=.",
];

/// The `linear-track` document of Potentiometer.lingua, "What the builder saves", verbatim.
pub const LINEAR_TRACK: &str = r#"{
  "schema": "ailuros.behavior/1",
  "id": "linear-track",
  "revision": "1",
  "interface": "track/1",
  "evaluator": "lince-network-solver/0.1.0",
  "ports": ["VIN", "SENSE", "RET"],
  "parameters": {
    "track": {"unit": "ohm", "min": 100, "max": 1000000}
  },
  "controls": {
    "position": {"unit": "1", "min": 0.01, "max": 0.99, "initial": 0.5}
  },
  "elements": [
    {"id": "upper", "kind": "resistor", "pins": ["VIN", "SENSE"],
     "ohms": ["mul", "track", ["sub", 1, "position"]]},
    {"id": "lower", "kind": "resistor", "pins": ["SENSE", "RET"],
     "ohms": ["mul", "track", "position"]}
  ],
  "analyses": ["dc", "transient"],
  "limits": {"taper": "linear", "wiper": "ideal", "temperature": "unmodeled"},
  "provenance": {"origin": "synthetic Ailuros test", "validation": "analytic only"}
}"#;

/// The bench supply and the track.
pub const SUPPLY_VOLTS: f64 = 3.3;
pub const TRACK_OHMS: f64 = 10_000.;
/// GPIO2, the pad the program drives.
pub const OUTPUT_PIN: u32 = 1 << 2;
/// The pad's high threshold, as the Laboratory reads it back into `GPIO_IN`.
pub const HIGH_VOLTS: f64 = 2.0;
/// The pad's load, from [`Pin`].
pub const LOAD_OHMS: f64 = 100_000.;
/// Instructions one request may take before the bench calls the program stuck.
pub const BUDGET: u32 = 10_000;

/// What this run is not, as the emulator states it: Laboratory time, converter and peripherals,
/// and no installation, physical output, board calibration or C3 timing.
pub const LABELS: [&str; 5] = mcu::LABELS;
/// The Laboratory time quantum: one retired instruction, in device nanoseconds.
pub const QUANTUM_NS: u64 = mcu::QUANTUM_NS;

/// Whether `elf` may be bound to the bench, decided before it runs: every word is an instruction
/// of the supported RV32I subset and every register it reaches is one the Laboratory models. Says
/// the image's instruction words, the instructions it uses and the registers it reaches; refuses
/// with the instruction or the register's address.
pub fn bindable(elf: &[u8]) -> Result<String> {
    let needs = lince_firmware_build::inspect(elf).map_err(|refused| refused.reason())?;
    if let Some(address) = needs.peripherals.iter().find(|a| !mcu::admitted(**a)) {
        return Err(lince_firmware_build::Unsupported::Peripheral { address: *address }.reason());
    }
    Ok(format!(
        "{} instruction words · uses {} · registers {}",
        needs.words,
        needs.instructions.iter().copied().collect::<Vec<_>>().join(" "),
        needs
            .peripherals
            .iter()
            .map(|address| format!("{address:#010x}"))
            .collect::<Vec<_>>()
            .join(" ")
    ))
}

/// The circuit's own occurrence, apart from any project sheet.
const OCCURRENCE: u64 = 14;
const RET: Node = 0;
const VIN: Node = 1;
const SENSE: Node = 2;
/// The converter terminal when the wiper is detached, and the bias source behind it.
const DETACHED: Node = 3;
const BIAS: Node = 4;

/// The level the program put on GPIO2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Low,
    High,
}

/// What the converter reported. A detached wiper is not zero counts: it is not determined at all
/// unless an explicit bias model says otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    Counts(u16),
    Unavailable,
}

/// An explicit bias model for a detached converter input: a source of `volts` behind `ohms`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bias {
    pub volts: f64,
    pub ohms: f64,
}

/// One thing that happened, in device nanoseconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub ns: u64,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// The knob moved to this fraction of travel.
    Input { position: f64 },
    /// The wiper was detached or attached, with the bias model in force.
    Wiper { attached: bool, bias: Option<Bias> },
    /// The bench asked the program for a sample.
    Request,
    /// The instruction that read the converter, and the voltage at the converter's input.
    Sampled {
        pc: u32,
        instruction: &'static str,
        volts: Option<f64>,
    },
    /// The converter's result: the register value, and the counts when it is a reading.
    Conversion { register: u32, counts: Option<u16> },
    /// A byte the program wrote to UART0.
    Transmitted { pc: u32, byte: u8 },
    /// An output edge: the instruction that changed GPIO2, and the level it set.
    Output {
        pc: u32,
        instruction: &'static str,
        level: Option<Level>,
    },
    /// The circuit's response at the pad, at the circuit's own time.
    Pad { volts: f64, load_amps: f64 },
}

/// Everything observable from one request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// The voltage at the converter's input, or `None` when the circuit does not determine it.
    pub volts: Option<f64>,
    pub reading: Reading,
    /// The four bytes the program transmitted, or `None` when it transmitted nothing.
    pub bytes: Option<[u8; 4]>,
    /// GPIO2 as the program's register holds it.
    pub output: Level,
    /// The pad and its load, from the circuit.
    pub pad_volts: f64,
    pub load_amps: f64,
}

impl Step {
    /// The sequence number the program put in front of its counts.
    pub fn sequence(&self) -> Option<u16> {
        self.bytes.map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
}

/// The device and the circuit, together.
#[derive(Clone, Debug)]
pub struct Checkpoint {
    mcu: Mcu,
    position: f64,
    attached: bool,
    bias: Option<Bias>,
    pad_command: Option<bool>,
    timeline: usize,
}

/// The virtual bench: the track, the converter, the program and the pad.
pub struct Bench {
    mcu: Mcu,
    track: Definition,
    revision: u64,
    position: f64,
    attached: bool,
    bias: Option<Bias>,
    pad: Pin,
    pad_command: Option<bool>,
    pad_volts: f64,
    timeline: Vec<Entry>,
}

fn level(on: bool) -> Level {
    if on { Level::High } else { Level::Low }
}

impl Bench {
    /// Boot the program and run it to its first wait. The knob starts at the track's declared
    /// initial position.
    pub fn new() -> Result<Self> {
        Self::with_image(ELF)
    }

    /// The same bench around another image, which must speak the same registers.
    pub fn with_image(elf: &[u8]) -> Result<Self> {
        let track = behavior::parse(LINEAR_TRACK.as_bytes()).map_err(|e| format!("{e:?}"))?;
        let mut bench = Self {
            mcu: Mcu::boot(elf).map_err(|fault| fault.to_string())?,
            track,
            revision: 1,
            position: 0.5,
            attached: true,
            bias: None,
            pad: Pin::new(OCCURRENCE)?,
            pad_command: None,
            pad_volts: 0.,
            timeline: Vec::new(),
        };
        bench.run()?;
        Ok(bench)
    }

    pub fn timeline(&self) -> &[Entry] {
        &self.timeline
    }
    pub fn mcu(&self) -> &Mcu {
        &self.mcu
    }
    pub fn position(&self) -> f64 {
        self.position
    }
    /// Whether the wiper reaches the converter.
    pub fn attached(&self) -> bool {
        self.attached
    }
    /// The bias model in force for a detached input, if one was declared.
    pub fn bias(&self) -> Option<Bias> {
        self.bias
    }

    fn note(&mut self, ns: u64, what: What) {
        self.timeline.push(Entry { ns, what });
    }

    /// Turn the knob. A position the track does not admit is refused, never clamped.
    pub fn turn(&mut self, position: f64) -> Result<()> {
        let previous = self.position;
        self.position = position;
        if let Err(refused) = self.solve() {
            self.position = previous;
            return Err(refused);
        }
        self.note(self.mcu.ns(), What::Input { position });
        Ok(())
    }

    /// Detach the wiper from the converter. Its input is then undetermined unless a
    /// [`Bench::bias_model`] says otherwise.
    pub fn detach_wiper(&mut self) {
        self.attached = false;
        self.note(
            self.mcu.ns(),
            What::Wiper {
                attached: false,
                bias: self.bias,
            },
        );
    }

    pub fn attach_wiper(&mut self) {
        self.attached = true;
        self.bias = None;
        self.note(
            self.mcu.ns(),
            What::Wiper {
                attached: true,
                bias: None,
            },
        );
    }

    /// Declare what a detached input settles to: a source behind a resistance.
    pub fn bias_model(&mut self, bias: Bias) -> Result<()> {
        if !bias.volts.is_finite() || !bias.ohms.is_finite() || bias.ohms <= 0. {
            return Err("A bias model needs a finite voltage and a positive resistance".into());
        }
        self.bias = Some(bias);
        self.note(
            self.mcu.ns(),
            What::Wiper {
                attached: self.attached,
                bias: self.bias,
            },
        );
        Ok(())
    }

    /// Solve the separate circuit: the voltage at the converter's input, or `None` when nothing
    /// connects that terminal to the reference.
    pub fn solve(&self) -> Result<Option<f64>> {
        let inputs = Inputs::new(&self.track, self.revision, Analysis::Dc)
            .with("track", Supplied::number(TRACK_OHMS, Origin::Component))
            .with(
                "position",
                Supplied::number(self.position, Origin::Stimulus),
            );
        let expansion = self
            .track
            .expand(
                &OccurrenceKey {
                    occurrence: "RV1".into(),
                    ports: vec![VIN, SENSE, RET],
                    first_private_node: 10,
                    first_element: 100,
                },
                &inputs,
            )
            .map_err(|e| format!("The track refused the knob: {e:?}"))?;
        if let Some(refusal) = expansion.refusals.first() {
            return Err(format!("The track refused an input: {refusal:?}"));
        }
        let mut elements = expansion.elements;
        elements.push(Element {
            id: 1,
            a: VIN,
            b: RET,
            model: Model::Voltage {
                volts: SUPPLY_VOLTS,
            },
        });
        let terminal = if self.attached { SENSE } else { DETACHED };
        if let (false, Some(bias)) = (self.attached, self.bias) {
            elements.push(Element {
                id: 2,
                a: DETACHED,
                b: BIAS,
                model: Model::Resistor { ohms: bias.ohms },
            });
            elements.push(Element {
                id: 3,
                a: BIAS,
                b: RET,
                model: Model::Voltage { volts: bias.volts },
            });
        }
        let groups = lince_network_solver::groups(OCCURRENCE, self.revision, &elements, &[RET])
            .map_err(|e| format!("The bench circuit did not solve: {e:?}"))?;
        Ok(groups.iter().find_map(|group| group.volts(terminal).ok()))
    }

    /// Ask the program for a sample and run it until it waits again.
    pub fn request(&mut self) -> Result<Step> {
        let volts = self.solve()?;
        self.mcu
            .set_adc(0, volts)
            .map_err(|fault| fault.to_string())?;
        self.note(self.mcu.ns(), What::Request);
        let transmitted = self.mcu.uart().len();
        let mut reading = None;
        for event in self.run()? {
            if let Access::Adc { counts, .. } = event.access {
                reading = Some(counts);
            }
        }
        let register = reading.ok_or("The program did not read the converter")?;
        let sent = &self.mcu.uart()[transmitted..];
        let bytes = match sent.len() {
            0 => None,
            4 => Some([sent[0], sent[1], sent[2], sent[3]]),
            n => return Err(format!("The program transmitted {n} bytes for one sample")),
        };
        let (output, enable) = self.mcu.gpio();
        Ok(Step {
            volts,
            reading: u16::try_from(register)
                .ok()
                .filter(|counts| u32::from(*counts) <= mcu::ADC_FULL_SCALE)
                .map_or(Reading::Unavailable, Reading::Counts),
            bytes,
            output: level(output & enable & OUTPUT_PIN != 0),
            pad_volts: self.pad_volts,
            load_amps: self.pad_volts / LOAD_OHMS,
        })
    }

    /// Run the program to its next wait and put what it did on the timeline.
    fn run(&mut self) -> Result<Vec<mcu::Event>> {
        let stop = self.mcu.run(BUDGET).map_err(|fault| fault.to_string())?;
        if stop != Stop::Wait {
            return Err(format!(
                "The program stopped ({stop:?}) instead of waiting for the next request"
            ));
        }
        let events = self.mcu.take_events();
        for event in &events {
            let instruction = mcu::mnemonic(event.word).unwrap_or("?");
            match event.access {
                Access::Adc { volts, counts, .. } => {
                    self.note(
                        event.ns,
                        What::Sampled {
                            pc: event.pc,
                            instruction,
                            volts,
                        },
                    );
                    self.note(
                        event.ns,
                        What::Conversion {
                            register: counts,
                            counts: u16::try_from(counts)
                                .ok()
                                .filter(|c| u32::from(*c) <= mcu::ADC_FULL_SCALE),
                        },
                    );
                }
                Access::Uart { byte } => {
                    self.note(event.ns, What::Transmitted { pc: event.pc, byte })
                }
                Access::Gpio { enable, output } => {
                    let command = (enable & OUTPUT_PIN != 0).then_some(output & OUTPUT_PIN != 0);
                    if command != self.pad_command {
                        self.pad_command = command;
                        self.pad_volts = self.pad.set(event.ns, command)?;
                        self.mcu
                            .set_inputs(u32::from(self.pad_volts >= HIGH_VOLTS) * OUTPUT_PIN);
                        self.note(
                            event.ns,
                            What::Output {
                                pc: event.pc,
                                instruction,
                                level: command.map(level),
                            },
                        );
                        self.note(
                            self.pad.time_ns(),
                            What::Pad {
                                volts: self.pad_volts,
                                load_amps: self.pad_volts / LOAD_OHMS,
                            },
                        );
                    }
                }
            }
        }
        Ok(events)
    }

    /// The device and the circuit as they are now.
    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            mcu: self.mcu.clone(),
            position: self.position,
            attached: self.attached,
            bias: self.bias,
            pad_command: self.pad_command,
            timeline: self.timeline.len(),
        }
    }

    /// Put the device and the circuit back together. The pad circuit is rebuilt and driven with
    /// the checkpoint's command at the checkpoint's time; the track is solved from the
    /// checkpoint's knob and wiper; the timeline returns to the checkpoint.
    pub fn restore(&mut self, checkpoint: &Checkpoint) -> Result<()> {
        let mut pad = Pin::new(OCCURRENCE)?;
        let pad_volts = pad.set(checkpoint.mcu.ns(), checkpoint.pad_command)?;
        self.mcu = checkpoint.mcu.clone();
        self.position = checkpoint.position;
        self.attached = checkpoint.attached;
        self.bias = checkpoint.bias;
        self.pad = pad;
        self.pad_command = checkpoint.pad_command;
        self.pad_volts = pad_volts;
        self.mcu
            .set_inputs(u32::from(pad_volts >= HIGH_VOLTS) * OUTPUT_PIN);
        self.timeline.truncate(checkpoint.timeline);
        Ok(())
    }

    pub fn pad_volts(&self) -> f64 {
        self.pad_volts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_third_and_two_thirds_travel_give_1365_then_2730() {
        let mut bench = Bench::new().unwrap();
        bench.turn(1. / 3.).unwrap();
        let first = bench.request().unwrap();
        assert!((first.volts.unwrap() - 1.1).abs() < 1e-9);
        assert_eq!(first.reading, Reading::Counts(1365));
        assert_eq!(first.bytes, Some([0x01, 0x00, 0x55, 0x05]));
        assert_eq!(first.output, Level::Low);
        bench.turn(2. / 3.).unwrap();
        let second = bench.request().unwrap();
        assert!((second.volts.unwrap() - 2.2).abs() < 1e-9);
        assert_eq!(second.reading, Reading::Counts(2730));
        assert_eq!(second.bytes, Some([0x02, 0x00, 0xaa, 0x0a]));
        assert_eq!(second.output, Level::High);
    }

    #[test]
    fn a_detached_wiper_is_unavailable_and_an_unknown_register_names_its_address() {
        let mut bench = Bench::new().unwrap();
        bench.detach_wiper();
        let step = bench.request().unwrap();
        assert_eq!(step.volts, None);
        assert_eq!(step.reading, Reading::Unavailable);
        assert_eq!(step.bytes, None);
        // A 100 kΩ pull-down determines it: 0 V, zero counts, sequence 1.
        bench
            .bias_model(Bias {
                volts: 0.,
                ohms: 100_000.,
            })
            .unwrap();
        let biased = bench.request().unwrap();
        assert!(biased.volts.unwrap().abs() < 1e-12);
        assert_eq!(biased.reading, Reading::Counts(0));
        assert_eq!(biased.bytes, Some([0x01, 0x00, 0x00, 0x00]));
        assert!(
            bench
                .bias_model(Bias {
                    volts: 0.,
                    ohms: 0.
                })
                .is_err()
        );
        // A bias above the converter's range is refused by the converter, not clamped.
        bench
            .bias_model(Bias {
                volts: 5.,
                ohms: 100_000.,
            })
            .unwrap();
        assert!(
            bench
                .request()
                .unwrap_err()
                .contains("converter input outside 0–3.3 V")
        );
        // The track refuses its endpoints rather than clamping them.
        assert!(bench.turn(1.).is_err());
        assert_eq!(bench.position(), 0.5);
        // A program that reaches for the C3's own converter is refused with that address.
        // lui x1, 0x60040 ; wfi ; lw x2, 0(x1)
        let mut image = ELF.to_vec();
        let text = 0x1000;
        image[text..text + 12].copy_from_slice(
            &[0x6004_00b7_u32, 0x1050_0073, 0x0000_a103]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<u8>>(),
        );
        let mut foreign = Bench::with_image(&image).unwrap();
        assert_eq!(
            foreign.request().unwrap_err(),
            "unsupported peripheral access at 0x60040000"
        );
    }
}
