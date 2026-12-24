// non-lean-yet

use lince_firmware_build::mcu::{self, Access, Mcu, Stop};
use lince_mixed_signal::{
    behavior::{self, Analysis, Definition, Inputs, OccurrenceKey, Origin, Supplied},
    firmware_pin::Pin,
};
use lince_network_solver::{Element, Model, Node};

use crate::Result;

pub const ELF: &[u8] = include_bytes!("../../firmware/bench/bench_firmware.elf");
pub const SOURCE: &str = include_str!("../../firmware/bench/main.rs");
pub const LINKER_SCRIPT: &str = include_str!("../../firmware/bench/link.x");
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

pub const SUPPLY_VOLTS: f64 = 3.3;
pub const TRACK_OHMS: f64 = 10_000.;
pub const OUTPUT_PIN: u32 = 1 << 2;
pub const HIGH_VOLTS: f64 = 2.0;
pub const LOAD_OHMS: f64 = 100_000.;
pub const BUDGET: u32 = 10_000;

pub const LABELS: [&str; 5] = mcu::LABELS;
pub const QUANTUM_NS: u64 = mcu::QUANTUM_NS;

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

const OCCURRENCE: u64 = 14;
const RET: Node = 0;
const VIN: Node = 1;
const SENSE: Node = 2;
const DETACHED: Node = 3;
const BIAS: Node = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Low,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    Counts(u16),
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bias {
    pub volts: f64,
    pub ohms: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub ns: u64,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Input { position: f64 },
    Wiper { attached: bool, bias: Option<Bias> },
    Request,
    Sampled {
        pc: u32,
        instruction: &'static str,
        volts: Option<f64>,
    },
    Conversion { register: u32, counts: Option<u16> },
    Transmitted { pc: u32, byte: u8 },
    Output {
        pc: u32,
        instruction: &'static str,
        level: Option<Level>,
    },
    Pad { volts: f64, load_amps: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub volts: Option<f64>,
    pub reading: Reading,
    pub bytes: Option<[u8; 4]>,
    pub output: Level,
    pub pad_volts: f64,
    pub load_amps: f64,
}

impl Step {
    pub fn sequence(&self) -> Option<u16> {
        self.bytes.map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
}

#[derive(Clone, Debug)]
pub struct Checkpoint {
    mcu: Mcu,
    position: f64,
    attached: bool,
    bias: Option<Bias>,
    pad_command: Option<bool>,
    timeline: usize,
}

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
    pub fn new() -> Result<Self> {
        Self::with_image(ELF)
    }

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
    pub fn attached(&self) -> bool {
        self.attached
    }
    pub fn bias(&self) -> Option<Bias> {
        self.bias
    }

    fn note(&mut self, ns: u64, what: What) {
        self.timeline.push(Entry { ns, what });
    }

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
        assert!(bench.turn(1.).is_err());
        assert_eq!(bench.position(), 0.5);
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
