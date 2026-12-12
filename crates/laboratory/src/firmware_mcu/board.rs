//! Serializable device state across confined worker slices. Flash is always
//! reloaded by digest and only writable ELF segments cross a snapshot boundary.
use super::{Cpu, Edge, GPIO, LAB_IO, QUANTUM_NS, drive, elf, image_hash, invoke};
use lince_mixed_signal::i2c_fixture::Bus;
use lince_worker::Cancel;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub(crate) const BOARD: &str = "electronics.rv32-laboratory-board/1";
const RAM_LIMIT: usize = 64 * 1024;

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Action {
    PowerCycle,
    Reset,
    Resume,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Device {
    pub occurrence: u64,
    pub flash: String,
    pub pc: u32,
    pub registers: [u32; 32],
    pub ns: u64,
    pub halted: bool,
    pub duty: u32,
    pub period_ticks: u32,
    alarm_ns: u64,
    timer_latch: Option<u64>,
    enable: u32,
    output: u32,
    ram: Vec<Vec<u8>>,
}

impl Device {
    pub fn ram_hash(&self) -> String {
        let mut hash = blake3::Hasher::new();
        for s in &self.ram {
            hash.update(s);
        }
        hash.finalize().to_hex().to_string()
    }

    fn restore(&self, cpu: &mut Cpu, action: Action) -> Result<(), String> {
        let mut ram = self.ram.iter();
        for segment in cpu.memory.iter_mut().filter(|p| p.flags & 2 != 0) {
            let bytes = ram.next().ok_or("snapshot lacks a RAM segment")?;
            if bytes.len() != segment.data.len() {
                return Err("snapshot RAM layout differs".into());
            }
            segment.data.copy_from_slice(bytes);
        }
        if ram.next().is_some() {
            return Err("snapshot has extra RAM segments".into());
        }
        // A warm reset retains SRAM but starts execution and peripheral time
        // over at the entry point. A cold boot never calls restore.
        if matches!(action, Action::Reset) {
            return Ok(());
        }
        if self.registers[0] != 0
            || self.ns % QUANTUM_NS != 0
            || self.duty > 4096
            || self.period_ticks > 4_000_000
            || self.alarm_ns % QUANTUM_NS != 0
            || self.alarm_ns.saturating_sub(self.ns) > u64::from(self.period_ticks) * QUANTUM_NS
        {
            return Err("invalid CPU or timer snapshot".into());
        }
        cpu.read(self.pc, 4, true)?;
        cpu.pc = self.pc;
        cpu.r = self.registers;
        cpu.ns = self.ns;
        cpu.enable = self.enable;
        cpu.output = self.output;
        cpu.timer_latch = self.timer_latch;
        cpu.alarm_ns = self.alarm_ns;
        cpu.period_ticks = self.period_ticks;
        cpu.duty = self.duty;
        // GPIO2's load is purely resistive. Restore its electrical boundary
        // without reporting the reconstruction as a new instruction edge.
        cpu.drive_pad()?;
        cpu.edges.clear();
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub struct Frame {
    pub device: Device,
    pub retired: u32,
    pub wall_ns: u64,
    pub adc: [u32; 2],
    pub edges: Vec<Edge>,
    pub uart: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
pub(super) enum Job {
    Slice {
        occurrence: u64,
        flash: String,
        action: Action,
        snapshot: Option<Box<Device>>,
        instructions: u32,
        pin3: bool,
        adc: [f64; 2],
    },
    Bus {
        address: u8,
        pull: bool,
    },
    Motor {
        input: Vec<f64>,
    },
    SwitchedMotor {
        plan: drive::DrivePlan,
    },
}

/// A slice may be resumed only on the same device and exact flash image.
pub struct Slice<'a> {
    pub occurrence: u64,
    pub action: Action,
    pub snapshot: Option<&'a Device>,
    pub instructions: u32,
    pub pin3: bool,
    pub adc: [f64; 2],
}
pub fn execute(
    scratch: &Path,
    image: &[u8],
    slice: Slice<'_>,
    cancel: &Cancel,
) -> Result<Frame, String> {
    let job = Job::Slice {
        occurrence: slice.occurrence,
        flash: image_hash(image),
        action: slice.action,
        snapshot: slice.snapshot.cloned().map(Box::new),
        instructions: slice.instructions,
        pin3: slice.pin3,
        adc: slice.adc,
    };
    invoke(scratch, image, BOARD, &job, cancel)
}

pub(crate) fn board(image: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    let request = serde_json::from_slice(parameters).map_err(|e| e.to_string())?;
    let Job::Slice {
        occurrence,
        flash,
        action,
        snapshot,
        instructions,
        pin3,
        adc,
    } = request
    else {
        return match request {
            Job::Bus { address, pull } => bus(image, address, pull),
            Job::Motor { input } => drive::solve(image, input),
            Job::SwitchedMotor { plan } => drive::switched(image, plan),
            Job::Slice { .. } => unreachable!(),
        };
    };
    if occurrence == 0 || flash != image_hash(image) || instructions > 4096 {
        return Err("invalid device identity, flash revision or instruction limit".into());
    }
    let mut cpu = Cpu::boot(image, pin3, occurrence)?;
    if cpu
        .memory
        .iter()
        .filter(|p| p.flags & 2 != 0)
        .map(|p| p.data.len())
        .sum::<usize>()
        > RAM_LIMIT
    {
        return Err("writable storage exceeds 64 KiB snapshot allowance".into());
    }
    let mut halted = false;
    if !matches!(action, Action::PowerCycle) {
        let state = snapshot
            .as_deref()
            .ok_or("power-cycle this occurrence first")?;
        if state.occurrence != occurrence || state.flash != flash {
            return Err("snapshot belongs to another device or image".into());
        }
        state.restore(&mut cpu, action)?;
        halted = matches!(action, Action::Resume) && state.halted;
    }
    cpu.sample(adc)?;
    let started = std::time::Instant::now();
    let mut retired = 0;
    while retired < instructions && !halted {
        halted = cpu.retire()?;
        retired += 1;
    }
    let frame = Frame {
        retired,
        wall_ns: started.elapsed().as_nanos().min(u64::MAX as u128) as u64,
        edges: cpu.edges,
        uart: cpu.uart,
        adc: cpu.adc,
        device: Device {
            occurrence,
            flash,
            pc: cpu.pc,
            registers: cpu.r,
            ns: cpu.ns,
            halted,
            duty: cpu.duty,
            period_ticks: cpu.period_ticks,
            alarm_ns: cpu.alarm_ns,
            timer_latch: cpu.timer_latch,
            enable: cpu.enable,
            output: cpu.output,
            ram: cpu
                .memory
                .into_iter()
                .filter(|p| p.flags & 2 != 0)
                .map(|p| p.data)
                .collect(),
        },
    };
    serde_json::to_vec(&frame).map_err(|e| e.to_string())
}

// Build a bare-metal RV32I controller. GPIO4 and GPIO5 are open-drain
// clock and data. A periodic interrupt spaces output stores by 2.5 µs.
fn bus_image(address: u8) -> Result<Vec<u8>, String> {
    if address > 127 {
        return Err("expected a seven-bit I²C address".into());
    }
    let mut code = vec![
        GPIO | 0xb7,    // lui x1, GPIO
        LAB_IO | 0x1b7, // lui x3, LAB_IO
        0x06400213,     // addi x4, x0, 100
        0x03000113,     // addi x2, x0, 48
        0x0020a223,     // sw x2, 4(x1)
        0x0041a423,     // sw x4, 8(x3)  (timer)
        0x0220a023,     // sw x2, 32(x1) (enable)
    ];
    fn edge(code: &mut Vec<u32>, clk: bool, data: bool) {
        let pads = (u32::from(clk) << 4) | (u32::from(data) << 5);
        code.extend([0x113 | (pads << 20), 0x10500073, 0x0020a223]); // addi, wfi, sw
    }
    edge(&mut code, true, false);
    let mut nack = 0;
    for (n, byte) in [address << 1, 0xa5].into_iter().enumerate() {
        for (bit, b) in (0..8)
            .rev()
            .map(|i| byte & (1 << i) != 0)
            .chain([true])
            .enumerate()
        {
            edge(&mut code, false, b);
            edge(&mut code, true, b);
            edge(&mut code, true, b);
            if bit == 8 {
                code.extend([0x03c0a283, 0x0202f293]); // lw x5,GPIO_IN / andi x5,x5,32
            }
            edge(&mut code, false, b);
        }
        if n == 0 {
            nack = code.len();
            code.push(0);
        }
    }
    let jump = ((code.len() - nack) * 4) as u32;
    // bne x5,x0,stop
    code[nack] = 0x00029063 | ((jump & 0x1e) << 7) | ((jump & 0x7e0) << 20);
    edge(&mut code, false, false);
    edge(&mut code, true, false);
    edge(&mut code, true, true);
    code.push(0x00100073);
    Ok(elf(&code))
}
fn bus(image: &[u8], address: u8, pull: bool) -> Result<Vec<u8>, String> {
    if image != bus_image(address)? {
        return Err("I²C controller image mismatch".into());
    }
    let mut cpu = Cpu::boot(image, false, 131)?;
    cpu.bus = Some(Bus::new(pull)?);
    for _ in 0..4096 {
        if cpu.retire()? {
            let capture = cpu.bus.take().ok_or("missing receiver")?.finish();
            let mut bytes = Vec::new();
            capture.write_vcd(&mut bytes).map_err(|e| e.to_string())?;
            return serde_json::to_vec(&bytes).map_err(|e| e.to_string());
        }
    }
    Err("I²C program exceeded its instruction quota".into())
}
pub fn bus_capture(
    scratch: &Path,
    address: u8,
    pull: bool,
    cancel: &Cancel,
) -> Result<lince_mixed_signal::i2c::Capture, String> {
    let answer: Vec<u8> = invoke(
        scratch,
        &bus_image(address)?,
        BOARD,
        &Job::Bus { address, pull },
        cancel,
    )?;
    lince_mixed_signal::i2c::Capture::read_vcd(&answer).map_err(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::{PowerCycle, Reset, Resume};

    fn slice(
        occurrence: u64,
        action: Action,
        snapshot: Option<&Device>,
        instructions: u32,
    ) -> Result<Frame, String> {
        let image = super::super::state_fixture();
        let job = Job::Slice {
            occurrence,
            flash: image_hash(&image),
            action,
            snapshot: snapshot.cloned().map(Box::new),
            instructions,
            pin3: false,
            adc: if occurrence == 1 {
                [1.1, 0.]
            } else {
                [2.2, 3.3]
            },
        };
        let output = board(&image, &serde_json::to_vec(&job).unwrap())?;
        Ok(serde_json::from_slice(&output).unwrap())
    }

    #[test]
    fn two_devices_retain_sram_on_reset_and_clear_it_on_cold_boot() {
        let a = slice(1, PowerCycle, None, 7).unwrap().device;
        let b = slice(2, PowerCycle, None, 7).unwrap().device;
        assert_ne!(a.ram_hash(), b.ram_hash());
        assert_eq!(a.flash, b.flash);
        for (saved, code) in [(&a, 1365), (&b, 2730)] {
            let id = saved.occurrence;
            assert!(slice(3 - id, Resume, Some(saved), 2).is_err());
            let mut stale = saved.clone();
            stale.flash.clear();
            assert!(slice(id, Resume, Some(&stale), 2).is_err());
            let whole = slice(id, PowerCycle, None, 9).unwrap();
            let mut resumed = saved.clone();
            for n in 8..=9 {
                let next = slice(id, Resume, Some(&resumed), 1).unwrap();
                assert_eq!(next.retired, 1);
                resumed = next.device;
                let sequential = slice(id, PowerCycle, None, n).unwrap();
                assert_eq!(resumed.duty, code);
                assert_eq!(resumed.ns, u64::from(n) * 25);
                assert_eq!(
                    serde_json::to_vec(&resumed).unwrap(),
                    serde_json::to_vec(&sequential.device).unwrap()
                );
            }
            assert!(resumed.halted);
            let warm = slice(id, Reset, Some(&resumed), 0).unwrap().device;
            let cold = slice(id, PowerCycle, Some(&resumed), 0).unwrap().device;
            for device in [&warm, &cold] {
                assert_eq!(device.flash, saved.flash);
                assert_eq!((device.ns, device.pc, device.duty), (0, 0x42000000, 0));
                assert_eq!(device.registers, [0; 32]);
                assert!(!device.halted);
            }
            assert_eq!(warm.ram, saved.ram);
            assert_eq!(cold.ram, [vec![0; 8]]);
            assert_eq!(
                slice(id, Resume, Some(&warm), 9).unwrap().device.registers[3],
                2
            );
            let rebooted = slice(id, Resume, Some(&cold), 9).unwrap();
            assert_eq!(
                serde_json::to_vec(&rebooted.device).unwrap(),
                serde_json::to_vec(&whole.device).unwrap()
            );
        }
    }
}
