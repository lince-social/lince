//! ESP32-C3 bare-metal integer/GPIO profile. ELF load segments, architectural registers
//! and peripherals belong to one occurrence. Every instruction retires at a declared
//! 25 ns quantum on its circuit timebase. Unknown instructions and registers trap.
//!
//! The instructions, the memory rules and the peripheral registers are the shared core's
//! ([`lince_firmware_build::mcu`]), which the project bench executes too. What stays here is
//! the Laboratory's own: the worker invocation, the GPIO2 pad circuit, the GPIO3 input, the I²C
//! fixture, the converter counts of the last sample, and the Laboratory's words for a fault.
mod board;
mod drive;
pub use board::{Action, Device, Frame, Slice, bus_capture, execute};
pub(crate) use board::{BOARD, board};
pub use drive::{
    ControlLoop, DEVICE_STEPS, DrivePlan, Mode, PortCost, Sample, SignalNets, Switch, drive,
    drive_plan,
};

use lince_firmware_build::mcu::{self, Access, Event, Fault, GPIO, Mcu, Segment, State, Stop};
pub use lince_firmware_build::mcu::{LAB_IO, QUANTUM_NS};
use lince_mixed_signal::{Logic, firmware_pin::Pin, i2c_fixture::Bus};
use serde::{Deserialize, Serialize};
use std::mem::take;

pub const METHOD: &str = "electronics.esp32c3-rv32-gpio/1";
pub const TARGET: &str = "ESP32-C3 RV32I subset · Laboratory peripherals · no Xtensa/S3";
/// Same bytes and pin addresses can be inspected in a RISC-V disassembler.
/// The fixture drives GPIO2 from GPIO3 and emits 'A' or 'E' through UART0.
pub fn fixture() -> Vec<u8> {
    let words = [
        0x600040b7u32,
        0x00400113,
        0x0220a023,
        0x03c0a183,
        0x0011d193,
        0x0030a223,
        0x60000237,
        0x04118293,
        0x00522023,
        0x00100073,
    ];
    elf(&words)
}

/// A second fixture increments an SRAM word and stores one ADC sample.
/// Its ebreak lets reset and power-cycle be compared on the same flash.
pub fn state_fixture() -> Vec<u8> {
    let mut image = elf(&[
        0x3fc80137,    // lui x2, 0x3fc80
        0x00012183,    // lw x3, 0(x2)
        0x00118193,    // addi x3, x3, 1
        0x00312023,    // sw x3, 0(x2)
        LAB_IO | 0xb7, // lui x1, LAB_IO
        0x0000a203,    // lw x4, 0(x1)
        0x00412223,    // sw x4, 4(x2)
        0x0040a823,    // sw x4, 16(x1)
        0x00100073,    // ebreak
    ]);
    image[44] = 2;
    image[56..60].copy_from_slice(&116u32.to_le_bytes());
    image.splice(
        84..84,
        [1u32, 0, 0x3fc80000, 0x3fc80000, 0, 8, 6, 4]
            .into_iter()
            .flat_map(u32::to_le_bytes),
    );
    image
}

fn elf(words: &[u32]) -> Vec<u8> {
    let bytes = 4 * words.len() as u32;
    let mut b = vec![0; 84];
    b[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
    b[16..20].copy_from_slice(&[2, 0, 243, 0]);
    b[40..46].copy_from_slice(&[52, 0, 32, 0, 1, 0]);
    for (off, v) in [
        (20, 1u32),
        (24, 0x42000000),
        (28, 52),
        (52, 1),
        (56, 84),
        (60, 0x42000000),
        (64, 0x42000000),
        (68, bytes),
        (72, bytes),
        (76, 5),
        (80, 4),
    ] {
        b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    for w in words {
        b.extend_from_slice(&w.to_le_bytes());
    }
    b
}
#[derive(Serialize, Deserialize)]
pub struct Request {
    pub image_hash: String,
    pub pin3: bool,
    pub instructions: u32,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Edge {
    pub ns: u64,
    pub circuit_ns: u64,
    pub volts: f64,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Capture {
    pub pc: u32,
    pub retired: u32,
    pub halted: bool,
    pub uart: Vec<u8>,
    pub edges: Vec<Edge>,
    pub registers: [u32; 32],
    pub wall_ns: u64,
}
/// One Laboratory device. Its state is the shared core's [`State`], kept here field by field
/// because the board snapshot reads, restores and moves these fields one by one; `core` holds it
/// only while it executes one access ([`Cpu::lend`]). The fields after `core` are the
/// Laboratory's own.
struct Cpu {
    pc: u32,
    r: [u32; 32],
    ns: u64,
    memory: Vec<Segment>,
    enable: u32,
    output: u32,
    timer_latch: Option<u64>,
    alarm_ns: u64,
    period_ticks: u32,
    duty: u32,
    uart: Vec<u8>,
    /// The shared core. Between accesses it keeps what the converter sees and nothing else.
    core: Mcu,
    pin: Pin,
    pin3: bool,
    pad: f64,
    edges: Vec<Edge>,
    /// The converter counts of the last sample.
    adc: [u32; 2],
    bus: Option<Bus>,
}
impl Cpu {
    fn boot(image: &[u8], pin3: bool, occurrence: u64) -> Result<Self, String> {
        // The Laboratory never read the ELF flags: an RVC-flagged image boots, and faults at
        // its first compressed instruction.
        let mut core = Mcu::boot_ignoring_flags(image).map_err(words)?;
        let State {
            pc,
            r,
            ns,
            memory,
            enable,
            output,
            timer_latch,
            alarm_ns,
            period_ticks,
            duty,
            uart,
        } = take(core.state_mut());
        let mut cpu = Self {
            pc,
            r,
            ns,
            memory,
            enable,
            output,
            timer_latch,
            alarm_ns,
            period_ticks,
            duty,
            uart,
            core,
            pin: Pin::new(occurrence)?,
            pin3,
            pad: 0.,
            edges: Vec::new(),
            adc: [0; 2],
            bus: None,
        };
        // The converter reads zero counts until the first sample.
        cpu.sample([0.; 2])?;
        Ok(cpu)
    }
    fn retire(&mut self) -> Result<bool, String> {
        self.lend(|core| {
            let stop = core.step().map_err(|fault| retire_words(core, fault))?;
            if stop == Some(Stop::Wait) {
                // The Laboratory's wfi waits on the timer compare.
                core.wake_at_alarm().map_err(words)?;
            }
            Ok(stop == Some(Stop::Halt))
        })
    }
    fn sample(&mut self, inputs: [f64; 2]) -> Result<(), String> {
        for (channel, volts) in inputs.into_iter().enumerate() {
            self.core.set_adc(channel, Some(volts)).map_err(words)?;
        }
        self.adc = inputs.map(mcu::counts);
        Ok(())
    }
    fn drive_pad(&mut self) -> Result<(), String> {
        self.drive_pad_at(self.ns, self.enable, self.output)
    }
    fn drive_pad_at(&mut self, ns: u64, enable: u32, output: u32) -> Result<(), String> {
        self.pad = self
            .pin
            .set(ns, (enable & 4 != 0).then_some(output & 4 != 0))?;
        let circuit_ns = self.pin.time_ns();
        if circuit_ns.abs_diff(ns) > QUANTUM_NS {
            return Err("GPIO2 receiver more than one instruction from retirement".into());
        }
        self.edges.push(Edge {
            ns,
            circuit_ns,
            volts: self.pad,
        });
        Ok(())
    }
    /// What `GPIO_IN` reads: GPIO3 as set, GPIO2's pad (high from 2 V), and with the I²C
    /// fixture its clock on GPIO4 and its data on GPIO5.
    fn levels(&self) -> u32 {
        let mut value = (u32::from(self.pin3) << 3) | (u32::from(self.pad >= 2.) << 2);
        if let Some(bus) = &self.bus {
            let (clock, data) = bus.levels();
            // A floating or unknown SDA cannot acknowledge a write.
            value |= u32::from(clock == Logic::High) << 4;
            value |= u32::from(data != Logic::Low) << 5;
        }
        value
    }
    /// Lend this device's state to the shared core for one access, and take it back. `GPIO_IN`
    /// reads the levels as they stand before the access; every GPIO write the access made then
    /// drives the pad and the bus at its own time ([`Cpu::respond`]).
    fn lend<T>(&mut self, access: impl FnOnce(&mut Mcu) -> Result<T, String>) -> Result<T, String> {
        let before = (self.enable, self.output);
        let levels = self.levels();
        self.core.set_inputs(levels);
        *self.core.state_mut() = State {
            pc: self.pc,
            r: self.r,
            ns: self.ns,
            memory: take(&mut self.memory),
            enable: self.enable,
            output: self.output,
            timer_latch: self.timer_latch,
            alarm_ns: self.alarm_ns,
            period_ticks: self.period_ticks,
            duty: self.duty,
            uart: take(&mut self.uart),
        };
        let answer = access(&mut self.core);
        State {
            pc: self.pc,
            r: self.r,
            ns: self.ns,
            memory: self.memory,
            enable: self.enable,
            output: self.output,
            timer_latch: self.timer_latch,
            alarm_ns: self.alarm_ns,
            period_ticks: self.period_ticks,
            duty: self.duty,
            uart: self.uart,
        } = take(self.core.state_mut());
        let events = self.core.take_events();
        let answer = answer?;
        self.respond(before, events)?;
        Ok(answer)
    }
    /// Answer the GPIO writes of one access, in order and at their own time: the pad when
    /// GPIO2's enable or level changed, and the I²C fixture whenever GPIO4 or GPIO5 is enabled.
    fn respond(&mut self, mut before: (u32, u32), events: Vec<Event>) -> Result<(), String> {
        for event in events {
            let Access::Gpio { enable, output } = event.access else {
                continue;
            };
            if (before.0 & 4, before.1 & 4) != (enable & 4, output & 4) {
                self.drive_pad_at(event.ns, enable, output)?;
            }
            if let Some(bus) = self.bus.as_mut()
                && enable & 48 != 0
            {
                let released = output | !enable;
                bus.drive(event.ns, released & 16 != 0, released & 32 != 0)?;
            }
            before = (enable, output);
        }
        Ok(())
    }
    /// An instruction fetch when `execute` (always one word), else a data read of `width` bytes.
    fn read(&mut self, addr: u32, width: usize, execute: bool) -> Result<u32, String> {
        self.lend(|core| {
            let value = match (execute, width) {
                (true, 4) => core.fetch(addr),
                (true, _) => return Err("an instruction fetch reads one word".into()),
                (false, _) => core.read(addr, width),
            };
            value.map_err(|fault| access_words(fault, Attempt::Read))
        })
    }
    #[cfg(test)]
    fn write(&mut self, addr: u32, width: usize, value: u32) -> Result<(), String> {
        self.lend(|core| {
            core.write(addr, width, value)
                .map_err(|fault| access_words(fault, Attempt::Store { width }))
        })
    }
}

/// What a failed access tried: a read (an instruction fetch included), a store of `width`
/// bytes, or reaching the next instruction.
#[derive(Clone, Copy)]
enum Attempt {
    Read,
    Store { width: usize },
    Next,
}

/// The Laboratory's words for a fault while retiring the instruction at the core's pc. A fault
/// leaves the pc and the memory as they were, so fetching again tells a failed fetch from a
/// failed load, store or jump, by the shared decoder's name for the instruction.
fn retire_words(core: &Mcu, fault: Fault) -> String {
    let attempt = match core.fetch(core.pc()).ok().and_then(mcu::mnemonic) {
        Some("sb") => Attempt::Store { width: 1 },
        Some("sh") => Attempt::Store { width: 2 },
        Some("sw") => Attempt::Store { width: 4 },
        Some("lb" | "lh" | "lw" | "lbu" | "lhu") | None => Attempt::Read,
        Some(_) => Attempt::Next,
    };
    access_words(fault, attempt)
}

/// The Laboratory's words for a failed access. They never named the address; they said whether
/// a read, a store or the next instruction failed.
fn access_words(fault: Fault, attempt: Attempt) -> String {
    use Attempt::{Next, Read, Store};
    match (fault, attempt) {
        (Fault::Unaligned { .. }, Next) => "compressed or unaligned next instruction".into(),
        (Fault::Unaligned { .. }, Store { .. }) => "unaligned store".into(),
        (Fault::Unaligned { .. }, Read) => "unaligned read".into(),
        // A word store inside the GPIO block that is not one of its six registers.
        (Fault::Peripheral { address }, Store { width: 4 })
            if (GPIO..GPIO + 0x30).contains(&address) =>
        {
            "unsupported GPIO register".into()
        }
        (Fault::Memory { .. } | Fault::Peripheral { .. }, Store { .. }) => {
            "unmapped or read-only store".into()
        }
        (Fault::Memory { .. } | Fault::Peripheral { .. }, _) => {
            "unmapped instruction or data read".into()
        }
        (fault, _) => words(fault),
    }
}

/// The Laboratory's words for every other fault. The timer, PWM, UART and clock limits read the
/// same in both.
fn words(fault: Fault) -> String {
    match fault {
        Fault::Image("expected a little-endian RV32 ELF32 executable") => {
            "expected little-endian ELF32 RV32 executable".into()
        }
        Fault::Image("truncated ELF header") => "truncated ELF word".into(),
        Fault::Image(detail) => detail.into(),
        Fault::Instruction { word, address } => {
            format!("unsupported instruction 0x{word:08x} at 0x{address:08x}")
        }
        Fault::Value("waking at the alarm requires a configured timer") => {
            "WFI requires a configured timer".into()
        }
        Fault::Value("converter input outside 0–3.3 V") => "ADC input outside 0–3.3 V".into(),
        fault => fault.to_string(),
    }
}
#[derive(Serialize, Deserialize)]
struct DebugRequest {
    #[serde(flatten)]
    request: Request,
    #[serde(default)]
    stop: Vec<u32>,
    #[serde(default)]
    after: u32,
}

pub fn run(image: &[u8], args: &[u8]) -> Result<Vec<u8>, String> {
    let DebugRequest {
        request: q,
        stop,
        after,
    } = serde_json::from_slice(args).map_err(|e| e.to_string())?;
    if stop.len() > 32 || after > 4096 {
        return Err("debug breakpoint limit".into());
    }
    if image.len() > mcu::IMAGE_LIMIT || q.image_hash != blake3::hash(image).to_hex().as_str() {
        return Err("firmware image digest mismatch or image limit".into());
    }
    if q.instructions > 4096 {
        return Err("expected at most 4096 instructions per run".into());
    }
    let mut c = Cpu::boot(image, q.pin3, 1)?;
    let started = std::time::Instant::now();
    let mut n = 0;
    let mut halted = false;
    while n < q.instructions {
        if n >= after && stop.contains(&c.pc) {
            break;
        }
        n += 1;
        halted = c.retire()?;
        if halted {
            break;
        }
    }
    let out = Capture {
        pc: c.pc,
        retired: n,
        halted,
        uart: c.uart,
        edges: c.edges,
        registers: c.r,
        wall_ns: started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
    };
    serde_json::to_vec(&out).map_err(|e| e.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_devices_and_restart() {
        let elf = fixture();
        for (input, expected) in [(true, b'E'), (false, b'A'), (true, b'E')] {
            let q = Request {
                image_hash: blake3::hash(&elf).to_hex().to_string(),
                pin3: input,
                instructions: 20,
            };
            let a: Capture =
                serde_json::from_slice(&run(&elf, &serde_json::to_vec(&q).unwrap()).unwrap())
                    .unwrap();
            assert!(a.halted);
            assert_eq!((a.pc, a.retired), (0x42000024, 10));
            assert_eq!(a.registers[5], u32::from(expected));
            assert_eq!(a.uart, [expected]);
            let retirements: &[u64] = if input { &[3, 6] } else { &[3] };
            assert_eq!(a.edges.len(), retirements.len());
            for (edge, &n) in a.edges.iter().zip(retirements) {
                assert_eq!(edge.ns, n * 25);
                assert!(edge.circuit_ns.abs_diff(edge.ns) <= QUANTUM_NS);
            }
            assert_eq!(a.edges.last().unwrap().volts > 2., input);
        }
    }

    #[test]
    fn timer_pwm_and_adc_share_the_retirement_clock() {
        let mut cpu = Cpu::boot(&elf(&[0x10500073, 0x10500073]), false, 122).unwrap();
        cpu.sample([1.1, 2.2]).unwrap();
        assert_eq!(cpu.read(LAB_IO, 4, false).unwrap(), 1365);
        assert_eq!(cpu.read(LAB_IO + 4, 4, false).unwrap(), 2730);
        cpu.write(LAB_IO + 8, 4, 2048).unwrap();
        cpu.write(LAB_IO + 16, 4, 2048).unwrap();
        for (tick, level) in [(2048, 0), (4096, 1)] {
            assert!(!cpu.retire().unwrap());
            assert_eq!(cpu.ns, u64::from(tick) * 25);
            assert_eq!(cpu.read(LAB_IO + 12, 4, false).unwrap(), tick);
            assert_eq!(cpu.read(LAB_IO + 20, 4, false).unwrap(), level);
            cpu.write(GPIO + 0x20, 4, 4).unwrap();
            cpu.write(GPIO + 4, 4, level << 2).unwrap();
            assert_eq!(cpu.pin.time_ns(), cpu.ns);
            assert_eq!(cpu.read(GPIO + 0x3c, 4, false).unwrap(), level << 2);
        }
    }

    /// The first error retiring `program` after `lui x1, GPIO`.
    fn first_fault(program: &[u32]) -> String {
        let image = elf(&[&[GPIO | 0xb7][..], program].concat());
        let mut cpu = Cpu::boot(&image, false, 7).unwrap();
        for _ in 0..program.len() + 2 {
            match cpu.retire() {
                Err(words) => return words,
                Ok(halted) => assert!(!halted, "{program:08x?} halted"),
            }
        }
        panic!("{program:08x?} retired without a fault")
    }

    #[test]
    fn faults_read_in_the_laboratory_words() {
        for (program, expected) in [
            // sw x2, 16(x1): inside the GPIO block, but not one of its registers.
            (&[0x0020_a823][..], "unsupported GPIO register"),
            // sw x2, 1(x1) and lw x3, 1(x1).
            (&[0x0020_a0a3], "unaligned store"),
            (&[0x0010_a183], "unaligned read"),
            // lw x3, 8(x1): GPIO_OUT_W1TS is write-only. lw x3, 0(x0): nothing is mapped there.
            (&[0x0080_a183], "unmapped instruction or data read"),
            (&[0x0000_2183], "unmapped instruction or data read"),
            // sw x2, 0(x0).
            (&[0x0020_2023], "unmapped or read-only store"),
            // jalr x0, 2(x0).
            (&[0x0020_0067], "compressed or unaligned next instruction"),
            (&[0x1050_0073], "WFI requires a configured timer"),
            // mul x1, x1, x1 is M, not RV32I.
            (
                &[0x0210_80b3],
                "unsupported instruction 0x021080b3 at 0x42000004",
            ),
            // addi x0, x0, 0, then the fetch past the end of flash.
            (&[0x0000_0013], "unmapped instruction or data read"),
        ] {
            assert_eq!(first_fault(program), expected, "{program:08x?}");
        }
        assert_eq!(
            Cpu::boot(b"not an image", false, 7).err().as_deref(),
            Some("expected little-endian ELF32 RV32 executable")
        );
        let mut cpu = Cpu::boot(&fixture(), false, 7).unwrap();
        assert_eq!(
            cpu.sample([3.4, 0.]).unwrap_err(),
            "ADC input outside 0–3.3 V"
        );
        assert_eq!(
            cpu.write(LAB_IO + 8, 4, 4_000_001).unwrap_err(),
            "timer interval exceeds 100 ms"
        );
        // The Laboratory never read the ELF flags: an RVC-flagged image of RV32I words runs.
        let mut flagged = fixture();
        flagged[36] = 1;
        let q = Request {
            image_hash: image_hash(&flagged),
            pin3: false,
            instructions: 20,
        };
        let a: Capture =
            serde_json::from_slice(&run(&flagged, &serde_json::to_vec(&q).unwrap()).unwrap())
                .unwrap();
        assert_eq!((a.halted, a.uart), (true, b"A".to_vec()));
    }
}
pub fn image_hash(image: &[u8]) -> String {
    blake3::hash(image).to_hex().to_string()
}
/// Read immutable executable bytes for a debugger disassembly window.
pub fn code_bytes(image: &[u8], addr: u32, len: usize) -> Result<Vec<u8>, String> {
    if len > 2048 {
        return Err("debugger read limit".into());
    }
    let (_, segs) = mcu::load_ignoring_flags(image).map_err(words)?;
    let seg = segs
        .into_iter()
        .find(|s| {
            s.executable()
                && addr >= s.address
                && s.data.len() >= len
                && (addr - s.address) as usize <= s.data.len() - len
        })
        .ok_or("unmapped code")?;
    let offset = (addr - seg.address) as usize;
    Ok(seg.data[offset..offset + len].to_vec())
}
pub fn capture(scratch: &std::path::Path, image: &[u8], q: &Request) -> Result<Capture, String> {
    invoke(
        scratch,
        image,
        METHOD,
        q,
        &lince_worker::Cancel::new().map_err(|e| e.to_string())?,
    )
}

/// Recreate the same confined execution up to the next instruction
/// breakpoint. Debug points never patch shared flash or alter the digest.
pub fn debug_continue(
    scratch: &std::path::Path,
    image: &[u8],
    pin3: bool,
    stop: Vec<u32>,
    after: u32,
) -> Result<Capture, String> {
    invoke(
        scratch,
        image,
        METHOD,
        &DebugRequest {
            request: Request {
                image_hash: image_hash(image),
                pin3,
                instructions: 4096,
            },
            stop,
            after,
        },
        &lince_worker::Cancel::new().map_err(|e| e.to_string())?,
    )
}

pub(crate) fn invoke<Q: Serialize, R: serde::de::DeserializeOwned>(
    scratch: &std::path::Path,
    image: &[u8],
    method: &str,
    q: &Q,
    cancel: &lince_worker::Cancel,
) -> Result<R, String> {
    use lince_worker::{
        Budget, Discard, Input, Job, JobResult, Launcher, Limits, Outcome, Request as JobRequest,
        Requirement, SealedBlob,
    };
    let s3 = method == crate::esp32s3::METHOD;
    let launcher = if s3 {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let program = exe.with_file_name("lince-mcu-esp32s3");
        if !program.is_file() {
            return Err("Install the optional lince-mcu-esp32s3 worker beside Lince".into());
        }
        Launcher::new(program, vec![lince_worker::CHILD_COMMAND.into()], scratch)
    } else {
        Launcher::this_program(scratch).map_err(|e| e.to_string())?
    };
    let limits = Limits {
        wall: Limits::IMPORTER.wall,
        ..Limits::EMULATOR
    };
    static BUDGET: std::sync::OnceLock<Budget> = std::sync::OnceLock::new();
    let lease = BUDGET
        .get_or_init(|| Budget::new(limits.memory * 2, limits.cores * 2))
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
    let request = JobRequest {
        name: if s3 {
            "esp32s3-xtensa"
        } else {
            "esp32c3-bare-metal"
        }
        .into(),
        job: Job::Method {
            name: method.into(),
            input: 0,
            parameters: serde_json::to_vec(q).map_err(|e| e.to_string())?,
        },
        inputs: vec![Input::Sealed(
            SealedBlob::from_bytes("firmware-elf", image).map_err(|e| e.to_string())?,
        )],
        limits,
        readable: vec![],
        requirement: Requirement::Confined,
    };
    let report = launcher.run(request, lease, cancel, &mut Discard);
    match report.outcome {
        Outcome::Completed(JobResult::Method { name, answer, .. })
            if name == method && !cancel.is_cancelled() =>
        {
            serde_json::from_slice(&answer).map_err(|e| e.to_string())
        }
        other => Err(other.words()),
    }
}
