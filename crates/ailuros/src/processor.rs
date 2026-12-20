//! Ailuros 22. The clocked datapath and the firmware laboratory interpreter
//! share image bytes and a retirement format. They do not share decoders,
//! ALUs, memory or trap controllers.
//!
//! Ratified ISA v20260120, RV32I 2.1, Zicsr 2.0 and machine 1.13.
//! https://docs.riscv.org/reference/isa/v20260120/unpriv/rv32.html
//! https://docs.riscv.org/reference/isa/v20260120/unpriv/zicsr.html
//! https://docs.riscv.org/reference/isa/v20260120/priv/machine.html
mod clock;
mod decode;
mod image;
mod machine;
pub mod parallel;
mod reference;
mod waveform;

use image::{END, RAM};
pub use image::{EXAMPLE, Image};
use serde::{Deserialize, Serialize};
use waveform::Wave;

pub const CONTRACT: &str = "RV32I 2.1 · little endian · ILP32 bare metal raw words · IALIGN 32 · no C, M or floating point. Two register reads and one write, x0 hardwired. Fetch, decode, execute, optional bus wait, commit. ALU, shifter and branch target use wrapping 32-bit values. FENCE drains an already serialized bus. ROM 0x0000–0x0fff RX, SRAM 0x1000–0x1fff RW. Misaligned accesses trap. Warm reset clears the core and preserves SRAM. Machine-only experiment with direct mtvec at 0x80, one latched external IRQ, MRET, WFI as a hint and Zicsr access to mstatus, mie, mtvec, mscratch, mepc, mcause, mtval and mip. Other system instructions and CSRs trap. Independent of the C3 and host ABI.";
const IRQ: u32 = 0x8000_000b;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Experiment {
    pub retire: u32,
    pub interrupt_after: Option<u32>,
    pub reset_after: Option<u32>,
    /// Count successful load transfers from one across warm resets.
    pub load: u32,
    pub delay: u8,
    pub flip_bit: Option<u8>,
    pub period_ns: u32,
}
impl Default for Experiment {
    fn default() -> Self {
        Self {
            retire: 22,
            interrupt_after: Some(5),
            reset_after: Some(12),
            load: 1,
            delay: 1,
            flip_bit: None,
            period_ns: 10,
        }
    }
}
impl Experiment {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=4096).contains(&self.retire)
            || self.load == 0
            || self.delay > 64
            || self.period_ns == 0
            || self.flip_bit.is_some_and(|n| n >= 32)
        {
            return Err("Use 1–4096 retirements, a load ordinal from 1, up to 64 wait cycles, bit 0–31 and a positive clock period.".into());
        }
        if self.interrupt_after.is_some_and(|n| n >= self.retire)
            || self.reset_after.is_some_and(|n| n >= self.retire)
            || self.interrupt_after.is_some() && self.interrupt_after == self.reset_after
        {
            return Err(
                "Choose distinct interrupt and reset boundaries before the last retirement.".into(),
            );
        }
        Ok(())
    }
}
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    pub address: u32,
    pub bytes: u8,
    pub write: bool,
    /// Data on the bus, before any signed load extension.
    pub data: u32,
}
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub mstatus: u32,
    pub mie: u32,
    pub mtvec: u32,
    pub mscratch: u32,
    pub mepc: u32,
    pub mcause: u32,
    pub mtval: u32,
    pub mip: u32,
}
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    Retire,
    Reset,
    Interrupt,
    Exception(u32),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub pc: u32,
    pub instruction: Option<u32>,
    pub next_pc: u32,
    pub event: Event,
    pub register: Option<(u8, u32)>,
    pub memory: Option<Memory>,
    pub system: Status,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Boundary {
    pub retired_before: u32,
    pub cycle: u64,
    pub line: Option<usize>,
    pub actual: Outcome,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Difference {
    pub index: usize,
    pub expected: Outcome,
    pub reason: String,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    pub boundaries: Vec<Boundary>,
    pub retired: u32,
    pub cycles: u64,
    pub loads: u32,
    pub wait_cycles: u32,
    pub first: Option<Difference>,
    pub incomplete: Vec<String>,
}
impl Report {
    pub fn agrees(&self) -> bool {
        self.first.is_none() && self.incomplete.is_empty()
    }
}
pub struct Run {
    pub report: Report,
    pub vcd: Vec<u8>,
}
pub fn compare(image: &Image, e: &Experiment) -> Result<Run, String> {
    e.validate()?;
    let mut core = clock::Core::reset(image);
    let mut oracle = reference::Interpreter::new(image)?;
    let mut report = Report {
        boundaries: vec![],
        retired: 0,
        cycles: 0,
        loads: 0,
        wait_cycles: 0,
        first: None,
        incomplete: vec![],
    };
    let mut wave = Wave::new(e.period_ns);
    let (mut sent, mut serviced, mut reset) = (false, false, false);
    while report.retired < e.retire {
        if report.boundaries.len() >= e.retire as usize + 64 {
            report
                .incomplete
                .push("Exceeded 64 non-retiring events. Inspect the trap handler.".into());
            break;
        }
        let count = report.retired;
        let irq = !sent && e.interrupt_after == Some(count);
        let warm = !reset && e.reset_after == Some(count);
        sent |= irq;
        reset |= warm;
        let expected = oracle.step(irq, warm)?;
        let actual = core.step(image, e, irq, warm, &mut wave)?;
        let event = actual.event;
        let index = report.boundaries.len();
        let reason = if expected != actual {
            Some(
                if expected.pc != actual.pc || expected.instruction != actual.instruction {
                    "fetch"
                } else if expected.event != actual.event {
                    "exception or retirement"
                } else if expected.memory != actual.memory {
                    "memory transfer"
                } else if expected.register != actual.register {
                    "register writeback"
                } else if expected.next_pc != actual.next_pc {
                    "control transfer"
                } else {
                    "machine state"
                },
            )
        } else if core.registers != oracle.registers() {
            Some("register file")
        } else if core.ram.as_slice() != oracle.ram() {
            Some("stored SRAM bytes")
        } else {
            None
        };
        report.boundaries.push(Boundary {
            retired_before: count,
            cycle: wave.cycles(),
            line: image.locations.get(&actual.pc).copied(),
            actual,
        });
        if let Some(reason) = reason {
            report.first = Some(Difference {
                index,
                expected,
                reason: reason.into(),
            });
            break;
        }
        if event == Event::Retire {
            report.retired += 1
        }
        serviced |= event == Event::Interrupt;
    }
    report.loads = core.loads;
    report.wait_cycles = core.wait_cycles;
    report.cycles = wave.cycles();
    if report.first.is_none() {
        if e.interrupt_after.is_some() && !serviced {
            report
                .incomplete
                .push("External interrupt was never accepted.".into())
        }
        if e.reset_after.is_some() && !reset {
            report
                .incomplete
                .push("Warm reset was never reached.".into())
        }
        if (e.delay != 0 || e.flip_bit.is_some()) && report.loads < e.load {
            report
                .incomplete
                .push("Chosen load was never reached.".into())
        }
    }
    Ok(Run {
        report,
        vcd: wave.write()?,
    })
}
