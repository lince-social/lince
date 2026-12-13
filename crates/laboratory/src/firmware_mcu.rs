//! ESP32-C3 bare-metal integer/GPIO profile. ELF load segments, architectural registers
//! and peripherals belong to one occurrence. Every instruction retires at a declared
//! 25 ns quantum on its circuit timebase. Unknown instructions and registers trap.
mod board;
mod drive;
pub use board::{Action, Device, Frame, Slice, bus_capture, execute};
pub(crate) use board::{BOARD, board};
pub use drive::{
    ControlLoop, DEVICE_STEPS, DrivePlan, Mode, PortCost, Sample, SignalNets, Switch, drive,
    drive_plan,
};

use lince_mixed_signal::{Logic, firmware_pin::Pin, i2c_fixture::Bus};
use serde::{Deserialize, Serialize};

pub const METHOD: &str = "electronics.esp32c3-rv32-gpio/1";
const GPIO: u32 = 0x60004000;
const UART: u32 = 0x60000000;
const SYSTIMER: u32 = 0x60023000;
/// Laboratory extension page, deliberately outside the chip register map.
/// This is a simulated ADC, timer and PWM interface, not a vendor HAL.
pub const LAB_IO: u32 = 0x7ff0_0000;
pub const QUANTUM_NS: u64 = 25;
pub const TARGET: &str = "ESP32-C3 RV32I subset · Laboratory peripherals · no Xtensa/S3";
const LIMIT: usize = 256 * 1024;
#[derive(Clone)]
struct Segment {
    addr: u32,
    data: Vec<u8>,
    flags: u32,
}
fn word(b: &[u8], n: usize) -> Result<u32, String> {
    b.get(n..n + 4)
        .and_then(|v| v.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| "truncated ELF word".into())
}
fn load(b: &[u8]) -> Result<(u32, Vec<Segment>), String> {
    if b.len() > LIMIT
        || b.get(..7) != Some(&b"\x7fELF\x01\x01\x01"[..])
        || b.get(16..20) != Some(&[2, 0, 243, 0][..])
        || b.get(42..44) != Some(&[32, 0][..])
    {
        return Err("expected little-endian ELF32 RV32 executable".into());
    }
    let ph = word(b, 28)? as usize;
    let entry = word(b, 24)?;
    let count = b.get(44..46).ok_or("missing header")?;
    let count = u16::from_le_bytes([count[0], count[1]]) as usize;
    if !(1..=16).contains(&count) || ph > b.len() {
        return Err("invalid program-header table".into());
    }
    let mut parts = Vec::<Segment>::new();
    let mut total = 0;
    for i in 0..count {
        let p = ph + i * 32;
        if word(b, p)? != 1 {
            continue;
        }
        let off = word(b, p + 4)? as usize;
        let addr = word(b, p + 8)?;
        let len = word(b, p + 16)? as usize;
        let mem = word(b, p + 20)? as usize;
        let flags = word(b, p + 24)?;
        if len > mem || mem > LIMIT - total || off > b.len() || len > b.len() - off {
            return Err("invalid load segment extent".into());
        }
        if mem == 0 {
            continue;
        }
        let end = addr.checked_add(mem as u32).ok_or("segment wraps")?;
        if end > 0x60000000
            || flags & 3 == 3
            || parts
                .iter()
                .any(|s| s.addr < end && addr < s.addr + s.data.len() as u32)
        {
            return Err("unadmitted segment permissions or address".into());
        }
        let mut data = vec![0; mem];
        data[..len].copy_from_slice(&b[off..off + len]);
        parts.push(Segment { addr, data, flags });
        total += mem;
    }
    if entry % 4 != 0
        || !parts.iter().any(|s| {
            s.flags & 1 != 0
                && entry
                    .checked_sub(s.addr)
                    .and_then(|n| n.checked_add(4))
                    .is_some_and(|end| end <= s.data.len() as u32)
        })
    {
        return Err("entry outside executable storage".into());
    }
    Ok((entry, parts))
}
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
struct Cpu {
    pc: u32,
    r: [u32; 32],
    memory: Vec<Segment>,
    pin: Pin,
    pin3: bool,
    timer_latch: Option<u64>,
    enable: u32,
    output: u32,
    pad: f64,
    uart: Vec<u8>,
    edges: Vec<Edge>,
    ns: u64,
    adc: [u32; 2],
    duty: u32,
    period_ticks: u32,
    alarm_ns: u64,
    bus: Option<Bus>,
}
impl Cpu {
    fn boot(image: &[u8], pin3: bool, occurrence: u64) -> Result<Self, String> {
        let (pc, memory) = load(image)?;
        Ok(Self {
            pc,
            r: [0; 32],
            memory,
            pin: Pin::new(occurrence)?,
            pin3,
            enable: 0,
            timer_latch: None,
            output: 0,
            pad: 0.,
            uart: Vec::new(),
            edges: Vec::new(),
            ns: 0,
            adc: [0; 2],
            duty: 0,
            period_ticks: 0,
            alarm_ns: 0,
            bus: None,
        })
    }
    fn retire(&mut self) -> Result<bool, String> {
        self.ns = self
            .ns
            .checked_add(QUANTUM_NS)
            .ok_or("device clock overflow")?;
        self.step()
    }
    fn sample(&mut self, inputs: [f64; 2]) -> Result<(), String> {
        if inputs.iter().any(|v| !(0.0..=3.3).contains(v)) {
            return Err("ADC input outside 0–3.3 V".into());
        }
        self.adc = inputs.map(|v| (v * 4095. / 3.3).round() as u32);
        Ok(())
    }
    fn drive_pad(&mut self) -> Result<(), String> {
        self.pad = self.pin.set(
            self.ns,
            (self.enable & 4 != 0).then_some(self.output & 4 != 0),
        )?;
        let circuit_ns = self.pin.time_ns();
        if circuit_ns.abs_diff(self.ns) > QUANTUM_NS {
            return Err("GPIO2 receiver more than one instruction from retirement".into());
        }
        self.edges.push(Edge {
            ns: self.ns,
            circuit_ns,
            volts: self.pad,
        });
        Ok(())
    }

    fn read(&self, addr: u32, width: usize, execute: bool) -> Result<u32, String> {
        if addr as usize % width != 0 {
            return Err("unaligned read".into());
        }
        if !execute && width == 4 {
            match addr {
                LAB_IO => return Ok(self.adc[0]),
                a if a == LAB_IO + 4 => return Ok(self.adc[1]),
                a if a == LAB_IO + 8 => return Ok(self.period_ticks),
                a if a == LAB_IO + 12 => return Ok((self.ns / QUANTUM_NS) as u32),
                a if a == LAB_IO + 16 => return Ok(self.duty),
                a if a == LAB_IO + 20 => {
                    return Ok(u32::from(
                        (self.ns / QUANTUM_NS) % 4096 < u64::from(self.duty),
                    ));
                }
                a if a == SYSTIMER + 4 => return Ok(u32::from(self.timer_latch.is_some()) << 29),
                a if a == SYSTIMER + 0x40 => {
                    return Ok((self.timer_latch.unwrap_or(0) >> 32) as u32);
                }
                a if a == SYSTIMER + 0x44 => return Ok(self.timer_latch.unwrap_or(0) as u32),
                a if a == GPIO + 0x3c => {
                    let mut value = (u32::from(self.pin3) << 3) | (u32::from(self.pad >= 2.) << 2);
                    if let Some(bus) = &self.bus {
                        let (clock, data) = bus.levels();
                        // A floating or unknown SDA cannot acknowledge a write.
                        value |= u32::from(clock == Logic::High) << 4;
                        value |= u32::from(data != Logic::Low) << 5;
                    }
                    return Ok(value);
                }
                a if a == GPIO + 4 => return Ok(self.output),
                a if a == GPIO + 0x20 => return Ok(self.enable),
                _ => {}
            }
        }
        let s = self
            .memory
            .iter()
            .find(|s| {
                addr >= s.addr
                    && (addr - s.addr) as usize <= s.data.len().saturating_sub(width)
                    && s.data.len() >= width
                    && s.flags & if execute { 1 } else { 4 } != 0
            })
            .ok_or("unmapped instruction or data read")?;
        let off = (addr - s.addr) as usize;
        let mut bytes = [0; 4];
        bytes[..width].copy_from_slice(&s.data[off..off + width]);
        Ok(u32::from_le_bytes(bytes))
    }
    fn write(&mut self, addr: u32, width: usize, value: u32) -> Result<(), String> {
        if addr as usize % width != 0 {
            return Err("unaligned store".into());
        }
        if addr == LAB_IO + 8 && width == 4 {
            if value > 4_000_000 {
                return Err("timer interval exceeds 100 ms".into());
            }
            self.period_ticks = value;
            self.alarm_ns = self
                .ns
                .checked_add(u64::from(value) * QUANTUM_NS)
                .ok_or("timer deadline overflow")?;
            return Ok(());
        }
        if addr == LAB_IO + 16 && width == 4 {
            if value > 4096 {
                return Err("PWM compare above the 4096 tick carrier".into());
            }
            self.duty = value;
            return Ok(());
        }
        if addr == SYSTIMER + 4 && width == 4 {
            if value & (1 << 29) != 0 {
                self.timer_latch = None;
            }
            if value & (1 << 30) != 0 {
                self.timer_latch = Some(((self.ns as u128 * 16) / 1000) as u64);
            }
            return Ok(());
        }
        if addr == UART && (width == 1 || width == 4) {
            if self.uart.len() >= 1024 {
                return Err("UART capture full".into());
            }
            self.uart.push(value as u8);
            return Ok(());
        }
        if width == 4 && (GPIO..GPIO + 0x30).contains(&addr) {
            let before = (self.enable & 4, self.output & 4);
            match addr - GPIO {
                4 => self.output = value,
                8 => self.output |= value,
                12 => self.output &= !value,
                32 => self.enable = value,
                36 => self.enable |= value,
                40 => self.enable &= !value,
                _ => return Err("unsupported GPIO register".into()),
            }
            if before != (self.enable & 4, self.output & 4) {
                self.drive_pad()?;
            }
            if let Some(bus) = self.bus.as_mut()
                && self.enable & 48 != 0
            {
                let released = self.output | !self.enable;
                bus.drive(self.ns, released & 16 != 0, released & 32 != 0)?;
            }
            return Ok(());
        }
        let s = self
            .memory
            .iter_mut()
            .find(|s| {
                s.flags & 2 != 0
                    && addr >= s.addr
                    && s.data.len() >= width
                    && (addr - s.addr) as usize <= s.data.len() - width
            })
            .ok_or("unmapped or read-only store")?;
        let off = (addr - s.addr) as usize;
        s.data[off..off + width].copy_from_slice(&value.to_le_bytes()[..width]);
        Ok(())
    }
    fn step(&mut self) -> Result<bool, String> {
        let w = self.read(self.pc, 4, true)?;
        let old = self.pc;
        let mut next = old.wrapping_add(4);
        let d = ((w >> 7) & 31) as usize;
        let a = self.r[((w >> 15) & 31) as usize];
        let b = self.r[((w >> 20) & 31) as usize];
        let f = (w >> 12) & 7;
        let imm = ((w as i32) >> 20) as u32;
        let sign = |x: u32, bits: u32| (((x << (32 - bits)) as i32) >> (32 - bits)) as u32;
        let mut result = None;
        let bad = || format!("unsupported instruction 0x{w:08x} at 0x{old:08x}");
        match w & 127 {
            0x37 => result = Some(w & 0xfffff000),
            0x17 => result = Some(old.wrapping_add(w & 0xfffff000)),
            0x13 | 0x33 => {
                let reg = w & 127 == 0x33;
                let arg = if reg { b } else { imm };
                let top = w >> 25;
                if reg && top != 0 && !(top == 32 && matches!(f, 0 | 5)) {
                    return Err(bad());
                }
                result = Some(match f {
                    0 if reg && top == 32 => a.wrapping_sub(arg),
                    0 => a.wrapping_add(arg),
                    1 if reg || top == 0 => a << (arg & 31),
                    2 => u32::from((a as i32) < (arg as i32)),
                    3 => u32::from(a < arg),
                    4 => a ^ arg,
                    5 if top == 0 => a >> (arg & 31),
                    5 if top == 32 => ((a as i32) >> (arg & 31)) as u32,
                    6 => a | arg,
                    7 => a & arg,
                    _ => return Err(bad()),
                });
            }
            0x03 => {
                let width = match f {
                    0 | 4 => 1,
                    1 | 5 => 2,
                    2 => 4,
                    _ => return Err(bad()),
                };
                let v = self.read(a.wrapping_add(imm), width, false)?;
                result = Some(if f < 2 { sign(v, width as u32 * 8) } else { v })
            }
            0x23 => {
                let off = sign((w >> 25) << 5 | (w >> 7) & 31, 12);
                let width = match f {
                    0 => 1,
                    1 => 2,
                    2 => 4,
                    _ => return Err(bad()),
                };
                self.write(a.wrapping_add(off), width, b)?
            }
            0x63 => {
                let offset = sign(
                    ((w >> 31) << 12)
                        | (((w >> 7) & 1) << 11)
                        | (((w >> 25) & 63) << 5)
                        | (((w >> 8) & 15) << 1),
                    13,
                );
                let take = match f {
                    0 => a == b,
                    1 => a != b,
                    4 => (a as i32) < (b as i32),
                    5 => (a as i32) >= (b as i32),
                    6 => a < b,
                    7 => a >= b,
                    _ => return Err(bad()),
                };
                if take {
                    next = old.wrapping_add(offset)
                }
            }
            0x6f => {
                let off = sign(
                    ((w >> 31) << 20)
                        | (w & 0xff000)
                        | (((w >> 20) & 1) << 11)
                        | (((w >> 21) & 1023) << 1),
                    21,
                );
                result = Some(next);
                next = old.wrapping_add(off)
            }
            0x67 if f == 0 => {
                result = Some(next);
                next = a.wrapping_add(imm) & !1
            }
            0x0f if f == 0 => {}
            // WFI waits on the fixture's periodic compare. A missed alarm is
            // serviced immediately, without iterating through skipped periods.
            0x73 if w == 0x10500073 => {
                let period = u64::from(self.period_ticks) * QUANTUM_NS;
                if period == 0 {
                    return Err("WFI requires a configured timer".into());
                }
                self.ns = self.ns.max(self.alarm_ns);
                let remaining = period - (self.ns - self.alarm_ns) % period;
                self.alarm_ns = self.ns.checked_add(remaining).ok_or("timer overflow")?;
            }
            0x73 if w == 0x00100073 => return Ok(true),
            _ => return Err(bad()),
        }
        if next & 3 != 0 {
            return Err("compressed or unaligned next instruction".into());
        }
        if let Some(v) = result
            && d != 0
        {
            self.r[d] = v
        }
        self.pc = next;
        Ok(false)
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
    if image.len() > LIMIT || q.image_hash != blake3::hash(image).to_hex().as_str() {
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
}
pub fn image_hash(image: &[u8]) -> String {
    blake3::hash(image).to_hex().to_string()
}
/// Read immutable executable bytes for a debugger disassembly window.
pub fn code_bytes(image: &[u8], addr: u32, len: usize) -> Result<Vec<u8>, String> {
    if len > 2048 {
        return Err("debugger read limit".into());
    }
    let (_, segs) = load(image)?;
    let seg = segs
        .into_iter()
        .find(|s| {
            s.flags & 1 != 0
                && addr >= s.addr
                && s.data.len() >= len
                && (addr - s.addr) as usize <= s.data.len() - len
        })
        .ok_or("unmapped code")?;
    let offset = (addr - seg.addr) as usize;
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
