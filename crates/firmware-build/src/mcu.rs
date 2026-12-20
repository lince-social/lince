//! RV32I execution and the Laboratory peripherals, as a domain library.
//!
//! This is the instruction set, memory rules and register map that the Laboratory's ESP32-C3
//! profile (`crates/laboratory/src/firmware_mcu.rs`) and the project bench both execute. What
//! belongs to one caller stays with it: the worker invocation, the GPIO2 pin circuit and the I²C
//! fixture. The caller owns the circuit. It sets what the converter sees ([`Mcu::set_adc`]) and
//! the input levels ([`Mcu::set_inputs`]), and it reads back every peripheral access as an
//! [`Event`] carrying the time, the instruction and its address, so a pad, a load or a bus can
//! respond on the same timeline.
//!
//! What is simulated is labelled ([`LABELS`]): one retired instruction is one 25 ns Laboratory
//! quantum, the converter is the Laboratory's own, and nothing here is C3 timing, the C3 SAR
//! converter or a C3 pad. Every device is its own value: [`Mcu`] owns its memory and its reset
//! history, and a clone is a checkpoint. A caller that keeps a device's [`State`] itself lends it
//! to an [`Mcu`] for each access ([`Mcu::state_mut`], [`Mcu::step`]).

use std::sync::Arc;

/// One retired instruction advances the device clock by this much. A Laboratory quantum, not a
/// C3 cycle count.
pub const QUANTUM_NS: u64 = 25;
/// The Laboratory extension page, deliberately outside the chip register map: two converter
/// results, the timer interval, the tick counter, the PWM compare and the PWM level.
pub const LAB_IO: u32 = 0x7ff0_0000;
/// GPIO, at the C3's register addresses.
pub const GPIO: u32 = 0x6000_4000;
/// UART0's transmit FIFO, at the C3's register address.
pub const UART: u32 = 0x6000_0000;
/// The system timer's latch and value registers, at the C3's addresses.
pub const SYSTIMER: u32 = 0x6002_3000;
/// Everything from here up is peripheral space: no image segment may reach it.
pub const PERIPHERALS: u32 = 0x6000_0000;
/// The converter's full scale: `round(V × 4095 / 3.3)`.
pub const ADC_FULL_SCALE: u32 = 4095;
/// The converter's reference.
pub const ADC_REFERENCE_VOLTS: f64 = 3.3;
/// What a converter register reads when its input is not determined by the circuit. It is above
/// any 12-bit count, so a program can never mistake it for a reading.
pub const ADC_UNAVAILABLE: u32 = u32::MAX;
/// The largest image and the largest total of loaded segments.
pub const IMAGE_LIMIT: usize = 256 * 1024;
/// The UART capture, and the event log a caller has not drained yet, are bounded.
pub const UART_LIMIT: usize = 1024;
pub const EVENT_LIMIT: usize = 65_536;

/// What this run simulates, and what it does not claim.
pub const LABELS: [&str; 5] = [
    "time: one retired instruction is one 25 ns Laboratory quantum, not C3 timing",
    "converter: the Laboratory's 12-bit round(V × 4095 / 3.3) at 0x7ff00000 and 0x7ff00004, not the C3 SAR converter",
    "timer and PWM: Laboratory registers at 0x7ff00008 to 0x7ff00014, not C3 peripherals",
    "GPIO and UART0: C3 register addresses, modelled as output registers and a capture; the caller's circuit decides the pad",
    "no installation, physical output, board calibration or C3 timing belongs to this run",
];

/// Every register address a program may read or write. Anything else in peripheral space is an
/// unsupported peripheral, refused with its address.
pub const REGISTERS: [u32; 17] = [
    LAB_IO,
    LAB_IO + 4,
    LAB_IO + 8,
    LAB_IO + 12,
    LAB_IO + 16,
    LAB_IO + 20,
    GPIO + 4,
    GPIO + 8,
    GPIO + 12,
    GPIO + 0x20,
    GPIO + 0x24,
    GPIO + 0x28,
    GPIO + 0x3c,
    UART,
    SYSTIMER + 4,
    SYSTIMER + 0x40,
    SYSTIMER + 0x44,
];

/// Whether `address` is a register this emulator models.
pub fn admitted(address: u32) -> bool {
    REGISTERS.contains(&address)
}

/// The converter's counts for an input voltage: `round(V × 4095 / 3.3)`.
pub fn counts(volts: f64) -> u32 {
    (volts * ADC_FULL_SCALE as f64 / ADC_REFERENCE_VOLTS).round() as u32
}

/// Why a device stopped with an error. Each fault names its object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The image is not a little-endian RV32I ELF32 executable this emulator can load.
    Image(&'static str),
    /// An instruction outside the supported RV32I subset.
    Instruction { word: u32, address: u32 },
    /// An access to peripheral space that is not a modelled register.
    Peripheral { address: u32 },
    /// A read or store outside every loaded segment, or a store into one that is not writable.
    Memory { address: u32 },
    /// A misaligned access or jump target.
    Unaligned { address: u32 },
    /// A value a register refuses, or a converter input outside its range.
    Value(&'static str),
    /// A bounded capture is full.
    Limit(&'static str),
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Image(detail) => write!(f, "unsupported image: {detail}"),
            Self::Instruction { word, address } => {
                write!(f, "unsupported instruction {word:#010x} at {address:#010x}")
            }
            Self::Peripheral { address } => {
                write!(f, "unsupported peripheral access at {address:#010x}")
            }
            Self::Memory { address } => {
                write!(f, "unmapped or read-only access at {address:#010x}")
            }
            Self::Unaligned { address } => write!(f, "misaligned access at {address:#010x}"),
            Self::Value(detail) | Self::Limit(detail) => f.write_str(detail),
        }
    }
}

/// One loaded segment: its address, its bytes and its ELF permission flags (1 X, 2 W, 4 R).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub address: u32,
    pub flags: u32,
    pub data: Vec<u8>,
}

impl Segment {
    pub fn executable(&self) -> bool {
        self.flags & 1 != 0
    }
    fn contains(&self, address: u32, width: usize) -> bool {
        address >= self.address
            && self.data.len() >= width
            && (address - self.address) as usize <= self.data.len() - width
    }
}

fn header_word(bytes: &[u8], at: usize) -> Result<u32, Fault> {
    bytes
        .get(at..at + 4)
        .and_then(|slice| slice.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or(Fault::Image("truncated ELF header"))
}

/// Load an image: its entry point and its segments. The rules are the Laboratory's: one to
/// sixteen load segments below peripheral space, none both writable and executable, none
/// overlapping, and an aligned entry inside executable storage. Compressed (RVC) images are
/// refused here, before anything runs.
pub fn load(elf: &[u8]) -> Result<(u32, Vec<Segment>), Fault> {
    load_with(elf, true)
}

/// [`load`] without the RVC check, as the Laboratory has always loaded: it never read the ELF
/// flags, so an RVC-flagged image loads and faults at its first compressed instruction instead.
pub fn load_ignoring_flags(elf: &[u8]) -> Result<(u32, Vec<Segment>), Fault> {
    load_with(elf, false)
}

fn load_with(elf: &[u8], refuse_compressed: bool) -> Result<(u32, Vec<Segment>), Fault> {
    if elf.len() > IMAGE_LIMIT
        || elf.get(..7) != Some(&b"\x7fELF\x01\x01\x01"[..])
        || elf.get(16..20) != Some(&[2, 0, 243, 0][..])
        || elf.get(42..44) != Some(&[32, 0][..])
    {
        return Err(Fault::Image(
            "expected a little-endian RV32 ELF32 executable",
        ));
    }
    if refuse_compressed && header_word(elf, 36)? & 1 != 0 {
        return Err(Fault::Image(
            "the image uses compressed (RVC) instructions, outside the RV32I subset",
        ));
    }
    let entry = header_word(elf, 24)?;
    let table = header_word(elf, 28)? as usize;
    let count = elf.get(44..46).ok_or(Fault::Image("missing header"))?;
    let count = usize::from(u16::from_le_bytes([count[0], count[1]]));
    if !(1..=16).contains(&count) || table > elf.len() {
        return Err(Fault::Image("invalid program-header table"));
    }
    let mut segments = Vec::<Segment>::new();
    let mut total = 0;
    for index in 0..count {
        let at = table + index * 32;
        if header_word(elf, at)? != 1 {
            continue;
        }
        let offset = header_word(elf, at + 4)? as usize;
        let address = header_word(elf, at + 8)?;
        let length = header_word(elf, at + 16)? as usize;
        let size = header_word(elf, at + 20)? as usize;
        let flags = header_word(elf, at + 24)?;
        if length > size
            || size > IMAGE_LIMIT - total
            || offset > elf.len()
            || length > elf.len() - offset
        {
            return Err(Fault::Image("invalid load segment extent"));
        }
        if size == 0 {
            continue;
        }
        let end = address
            .checked_add(size as u32)
            .ok_or(Fault::Image("segment wraps"))?;
        if end > PERIPHERALS
            || flags & 3 == 3
            || segments
                .iter()
                .any(|s| s.address < end && address < s.address + s.data.len() as u32)
        {
            return Err(Fault::Image("unadmitted segment permissions or address"));
        }
        let mut data = vec![0; size];
        data[..length].copy_from_slice(&elf[offset..offset + length]);
        segments.push(Segment {
            address,
            flags,
            data,
        });
        total += size;
    }
    if entry % 4 != 0
        || !segments
            .iter()
            .any(|s| s.executable() && s.contains(entry, 4))
    {
        return Err(Fault::Image("entry outside executable storage"));
    }
    Ok((entry, segments))
}

/// The name of an instruction this emulator executes, or `None` for anything outside the
/// supported RV32I subset (the M, A, F, C and Zicsr extensions, `ecall`, and every reserved
/// encoding). [`Mcu`] refuses exactly the words this refuses.
pub fn mnemonic(word: u32) -> Option<&'static str> {
    let funct3 = (word >> 12) & 7;
    let top = word >> 25;
    Some(match word & 0x7f {
        0x37 => "lui",
        0x17 => "auipc",
        0x6f => "jal",
        0x67 if funct3 == 0 => "jalr",
        0x63 => match funct3 {
            0 => "beq",
            1 => "bne",
            4 => "blt",
            5 => "bge",
            6 => "bltu",
            7 => "bgeu",
            _ => return None,
        },
        0x03 => match funct3 {
            0 => "lb",
            1 => "lh",
            2 => "lw",
            4 => "lbu",
            5 => "lhu",
            _ => return None,
        },
        0x23 => match funct3 {
            0 => "sb",
            1 => "sh",
            2 => "sw",
            _ => return None,
        },
        0x13 => match (funct3, top) {
            (0, _) => "addi",
            (2, _) => "slti",
            (3, _) => "sltiu",
            (4, _) => "xori",
            (6, _) => "ori",
            (7, _) => "andi",
            (1, 0) => "slli",
            (5, 0) => "srli",
            (5, 0x20) => "srai",
            _ => return None,
        },
        0x33 => match (funct3, top) {
            (0, 0) => "add",
            (0, 0x20) => "sub",
            (1, 0) => "sll",
            (2, 0) => "slt",
            (3, 0) => "sltu",
            (4, 0) => "xor",
            (5, 0) => "srl",
            (5, 0x20) => "sra",
            (6, 0) => "or",
            (7, 0) => "and",
            _ => return None,
        },
        0x0f if funct3 == 0 => "fence",
        0x73 if word == 0x1050_0073 => "wfi",
        0x73 if word == 0x0010_0073 => "ebreak",
        _ => return None,
    })
}

fn sign(value: u32, bits: u32) -> u32 {
    (((value << (32 - bits)) as i32) >> (32 - bits)) as u32
}

/// The immediate of a load, an `addi`-class instruction or a `jalr`.
pub fn i_immediate(word: u32) -> u32 {
    ((word as i32) >> 20) as u32
}

/// The immediate of a store.
pub fn s_immediate(word: u32) -> u32 {
    sign(((word >> 25) << 5) | ((word >> 7) & 31), 12)
}

/// The offset of a conditional branch.
pub fn b_offset(word: u32) -> u32 {
    sign(
        ((word >> 31) << 12)
            | (((word >> 7) & 1) << 11)
            | (((word >> 25) & 63) << 5)
            | (((word >> 8) & 15) << 1),
        13,
    )
}

/// The offset of a `jal`.
pub fn j_offset(word: u32) -> u32 {
    sign(
        ((word >> 31) << 20)
            | (word & 0xff000)
            | (((word >> 20) & 1) << 11)
            | (((word >> 21) & 1023) << 1),
        21,
    )
}

/// What a peripheral access did. The converter reports the voltage it was given and the counts
/// it returned; GPIO reports the registers after the write.
#[derive(Clone, Debug, PartialEq)]
pub enum Access {
    Adc {
        channel: u8,
        volts: Option<f64>,
        counts: u32,
    },
    Gpio {
        enable: u32,
        output: u32,
    },
    Uart {
        byte: u8,
    },
}

/// One peripheral access: when, by which instruction, and what it did. An access a caller makes
/// through [`Mcu::read`] or [`Mcu::write`] carries the current pc and the word fetched last.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub ns: u64,
    pub pc: u32,
    pub word: u32,
    pub access: Access,
}

/// Why [`Mcu::run`] returned without a fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The program executed `wfi` and waits for the caller: a request, or the timer alarm
    /// ([`Mcu::wake_at_alarm`]).
    Wait,
    /// The program executed `ebreak`.
    Halt,
    /// The instruction budget ran out.
    Budget,
}

/// A reset in a device's history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
    /// Registers and peripherals return to their reset values; SRAM keeps its contents.
    Warm { ns: u64 },
    /// Everything, SRAM included, returns to the image.
    Power { ns: u64 },
}

/// Everything a program changes: the registers, the device clock, the memory and the peripheral
/// registers. What the circuit presents (the converter's voltages and the input levels) is not
/// part of it. A caller that keeps this state itself lends it to an [`Mcu`] for each access
/// ([`Mcu::state_mut`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub pc: u32,
    /// x0 to x31. The program never writes x0.
    pub r: [u32; 32],
    /// The device clock: one [`QUANTUM_NS`] per retired instruction, plus the waits at `wfi`.
    pub ns: u64,
    pub memory: Vec<Segment>,
    /// `GPIO_ENABLE` and `GPIO_OUT`.
    pub enable: u32,
    pub output: u32,
    /// The system timer's latched value, while the latch is valid.
    pub timer_latch: Option<u64>,
    /// The Laboratory timer: its next alarm, and its interval in ticks.
    pub alarm_ns: u64,
    pub period_ticks: u32,
    /// The PWM compare, in ticks of the 4096-tick carrier.
    pub duty: u32,
    /// What UART0 transmitted.
    pub uart: Vec<u8>,
}

/// One simulated device. It owns its state, what its circuit presents, its event log and its
/// reset history; a clone is an independent checkpoint of all of them.
#[derive(Clone, Debug)]
pub struct Mcu {
    entry: u32,
    image: Arc<[Segment]>,
    state: State,
    retired: u64,
    adc: [Option<f64>; 2],
    inputs: u32,
    events: Vec<Event>,
    resets: Vec<Reset>,
    current: u32,
}

impl Mcu {
    /// Harvard laboratory board for instruction-by-instruction comparison.
    /// This consumes raw little-endian words, without interpreting them as
    /// an ELF or as an image for a purchased board.
    pub fn laboratory_words(rom: &[u32], ram_address: u32, ram: &[u8]) -> Result<Self, Fault> {
        if rom.is_empty() || rom.len() > IMAGE_LIMIT / 4 || ram.is_empty()
            || ram.len() > IMAGE_LIMIT - rom.len() * 4
            || (ram_address as usize) < rom.len() * 4
            || ram_address.checked_add(ram.len() as u32).is_none_or(|top| top > PERIPHERALS)
        {
            return Err(Fault::Image("choose separate bounded ROM and SRAM banks"));
        }
        Ok(Self::loaded((0, vec![
            Segment { address: 0, flags: 5, data: rom.iter().flat_map(|w| w.to_le_bytes()).collect() },
            Segment { address: ram_address, flags: 6, data: ram.to_vec() },
        ])))
    }

    /// Load an image into a new device at its reset state.
    pub fn boot(elf: &[u8]) -> Result<Self, Fault> {
        Ok(Self::loaded(load(elf)?))
    }

    /// [`Mcu::boot`] through [`load_ignoring_flags`]: an RVC-flagged image boots, and faults at
    /// its first compressed instruction.
    pub fn boot_ignoring_flags(elf: &[u8]) -> Result<Self, Fault> {
        Ok(Self::loaded(load_ignoring_flags(elf)?))
    }

    fn loaded((entry, segments): (u32, Vec<Segment>)) -> Self {
        Self {
            entry,
            image: segments.clone().into(),
            state: State {
                pc: entry,
                memory: segments,
                ..State::default()
            },
            retired: 0,
            adc: [None; 2],
            inputs: 0,
            events: Vec::new(),
            resets: Vec::new(),
            current: 0,
        }
    }

    fn reset_core(&mut self) {
        let state = &mut self.state;
        state.pc = self.entry;
        state.r = [0; 32];
        state.enable = 0;
        state.output = 0;
        state.period_ticks = 0;
        state.alarm_ns = 0;
        state.duty = 0;
        state.timer_latch = None;
    }

    /// A warm reset: registers and peripherals return to reset, SRAM keeps its contents, and the
    /// device clock keeps running.
    pub fn reset(&mut self) {
        self.reset_core();
        self.resets.push(Reset::Warm { ns: self.state.ns });
    }

    /// A power cycle: SRAM returns to the image as well.
    pub fn power_cycle(&mut self) {
        self.reset_core();
        self.state.memory = self.image.to_vec();
        self.resets.push(Reset::Power { ns: self.state.ns });
    }

    /// This device's resets, oldest first.
    pub fn resets(&self) -> &[Reset] {
        &self.resets
    }

    /// What converter channel 0 or 1 sees: a voltage, or `None` when the circuit does not
    /// determine one. The conversion itself happens when the program reads the register.
    pub fn set_adc(&mut self, channel: usize, volts: Option<f64>) -> Result<(), Fault> {
        let slot = self
            .adc
            .get_mut(channel)
            .ok_or(Fault::Value("the converter has two channels"))?;
        if volts.is_some_and(|v| !(0.0..=ADC_REFERENCE_VOLTS).contains(&v)) {
            return Err(Fault::Value("converter input outside 0–3.3 V"));
        }
        *slot = volts;
        Ok(())
    }

    /// The levels `GPIO_IN` reads, one bit per pin, as the caller's circuit decides them.
    pub fn set_inputs(&mut self, levels: u32) {
        self.inputs = levels;
    }

    pub fn state(&self) -> &State {
        &self.state
    }
    /// This device's state, to set as a debugger or a snapshot restore would, or to lend to this
    /// device for one access. Nothing checks it here: a pc outside executable storage faults at
    /// the next fetch.
    pub fn state_mut(&mut self) -> &mut State {
        &mut self.state
    }
    pub fn pc(&self) -> u32 {
        self.state.pc
    }
    pub fn ns(&self) -> u64 {
        self.state.ns
    }
    pub fn retired(&self) -> u64 {
        self.retired
    }
    pub fn register(&self, index: usize) -> u32 {
        self.state.r.get(index).copied().unwrap_or(0)
    }
    /// `GPIO_OUT` and `GPIO_ENABLE`.
    pub fn gpio(&self) -> (u32, u32) {
        (self.state.output, self.state.enable)
    }
    pub fn uart(&self) -> &[u8] {
        &self.state.uart
    }
    /// Read a word of this device's memory, as a debugger would.
    pub fn peek(&self, address: u32) -> Result<u32, Fault> {
        self.memory_read(address, 4, false)
    }

    /// Take the peripheral accesses since the last call, oldest first.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Run until `wfi`, `ebreak`, a fault, or `budget` retired instructions.
    pub fn run(&mut self, budget: u32) -> Result<Stop, Fault> {
        for _ in 0..budget {
            if let Some(stop) = self.step()? {
                return Ok(stop);
            }
        }
        Ok(Stop::Budget)
    }

    /// Retire one instruction: advance the device clock one quantum, then execute it. `Some`
    /// when the instruction stops the program: [`Stop::Wait`] past a `wfi`, [`Stop::Halt`] at an
    /// `ebreak`. A fault leaves the pc and the memory as they were.
    pub fn step(&mut self) -> Result<Option<Stop>, Fault> {
        self.state.ns = self
            .state
            .ns
            .checked_add(QUANTUM_NS)
            .ok_or(Fault::Limit("device clock overflow"))?;
        self.retired += 1;
        self.execute()
    }

    /// The Laboratory's `wfi`: wait for the periodic timer compare. A missed alarm is serviced
    /// at once, without iterating through the skipped periods.
    pub fn wake_at_alarm(&mut self) -> Result<(), Fault> {
        let state = &mut self.state;
        let period = u64::from(state.period_ticks) * QUANTUM_NS;
        if period == 0 {
            return Err(Fault::Value(
                "waking at the alarm requires a configured timer",
            ));
        }
        state.ns = state.ns.max(state.alarm_ns);
        let remaining = period - (state.ns - state.alarm_ns) % period;
        state.alarm_ns = state
            .ns
            .checked_add(remaining)
            .ok_or(Fault::Limit("timer overflow"))?;
        Ok(())
    }

    fn record(&mut self, access: Access) -> Result<(), Fault> {
        if self.events.len() >= EVENT_LIMIT {
            return Err(Fault::Limit("event log full; drain it with take_events"));
        }
        self.events.push(Event {
            ns: self.state.ns,
            pc: self.state.pc,
            word: self.current,
            access,
        });
        Ok(())
    }

    fn memory_read(&self, address: u32, width: usize, execute: bool) -> Result<u32, Fault> {
        let segment = self
            .state
            .memory
            .iter()
            .find(|s| s.contains(address, width) && s.flags & if execute { 1 } else { 4 } != 0)
            .ok_or(Fault::Memory { address })?;
        let offset = (address - segment.address) as usize;
        let mut bytes = [0; 4];
        bytes[..width].copy_from_slice(&segment.data[offset..offset + width]);
        Ok(u32::from_le_bytes(bytes))
    }

    fn convert(&mut self, channel: u8) -> Result<u32, Fault> {
        let volts = self.adc[usize::from(channel)];
        let counts = volts.map_or(ADC_UNAVAILABLE, counts);
        self.record(Access::Adc {
            channel,
            volts,
            counts,
        })?;
        Ok(counts)
    }

    /// Fetch the instruction word at `address`, from executable storage.
    pub fn fetch(&self, address: u32) -> Result<u32, Fault> {
        if !address.is_multiple_of(4) {
            return Err(Fault::Unaligned { address });
        }
        self.memory_read(address, 4, true)
    }

    /// One read of `width` bytes (1, 2 or 4) as the program makes it, at the device's current
    /// time: memory below [`PERIPHERALS`], a modelled register above. A converter read converts
    /// and records an [`Event`].
    pub fn read(&mut self, address: u32, width: usize) -> Result<u32, Fault> {
        check_width(width)?;
        if !(address as usize).is_multiple_of(width) {
            return Err(Fault::Unaligned { address });
        }
        if address < PERIPHERALS {
            return self.memory_read(address, width, false);
        }
        if width != 4 {
            return Err(Fault::Peripheral { address });
        }
        let ticks = (self.state.ns / QUANTUM_NS) as u32;
        let latch = self.state.timer_latch;
        Ok(match address {
            LAB_IO => self.convert(0)?,
            a if a == LAB_IO + 4 => self.convert(1)?,
            a if a == LAB_IO + 8 => self.state.period_ticks,
            a if a == LAB_IO + 12 => ticks,
            a if a == LAB_IO + 16 => self.state.duty,
            a if a == LAB_IO + 20 => {
                u32::from(u64::from(ticks) % 4096 < u64::from(self.state.duty))
            }
            a if a == GPIO + 4 => self.state.output,
            a if a == GPIO + 0x20 => self.state.enable,
            a if a == GPIO + 0x3c => self.inputs,
            a if a == SYSTIMER + 4 => u32::from(latch.is_some()) << 29,
            a if a == SYSTIMER + 0x40 => (latch.unwrap_or(0) >> 32) as u32,
            a if a == SYSTIMER + 0x44 => latch.unwrap_or(0) as u32,
            _ => return Err(Fault::Peripheral { address }),
        })
    }

    /// One store of `width` bytes (1, 2 or 4) as the program makes it. A GPIO or UART store
    /// records an [`Event`].
    pub fn write(&mut self, address: u32, width: usize, value: u32) -> Result<(), Fault> {
        check_width(width)?;
        if !(address as usize).is_multiple_of(width) {
            return Err(Fault::Unaligned { address });
        }
        let state = &mut self.state;
        if address < PERIPHERALS {
            let segment = state
                .memory
                .iter_mut()
                .find(|s| s.flags & 2 != 0 && s.contains(address, width))
                .ok_or(Fault::Memory { address })?;
            let offset = (address - segment.address) as usize;
            segment.data[offset..offset + width].copy_from_slice(&value.to_le_bytes()[..width]);
            return Ok(());
        }
        if address == UART && (width == 1 || width == 4) {
            if state.uart.len() >= UART_LIMIT {
                return Err(Fault::Limit("UART capture full"));
            }
            state.uart.push(value as u8);
            return self.record(Access::Uart { byte: value as u8 });
        }
        if width != 4 {
            return Err(Fault::Peripheral { address });
        }
        match address {
            a if a == LAB_IO + 8 => {
                if value > 4_000_000 {
                    return Err(Fault::Value("timer interval exceeds 100 ms"));
                }
                state.period_ticks = value;
                state.alarm_ns = state
                    .ns
                    .checked_add(u64::from(value) * QUANTUM_NS)
                    .ok_or(Fault::Limit("timer deadline overflow"))?;
            }
            a if a == LAB_IO + 16 => {
                if value > 4096 {
                    return Err(Fault::Value("PWM compare above the 4096 tick carrier"));
                }
                state.duty = value;
            }
            a if a == SYSTIMER + 4 => {
                if value & (1 << 29) != 0 {
                    state.timer_latch = None;
                }
                if value & (1 << 30) != 0 {
                    state.timer_latch = Some(((u128::from(state.ns) * 16) / 1000) as u64);
                }
            }
            a if (GPIO + 4..GPIO + 0x2c).contains(&a) => {
                match a - GPIO {
                    4 => state.output = value,
                    8 => state.output |= value,
                    12 => state.output &= !value,
                    0x20 => state.enable = value,
                    0x24 => state.enable |= value,
                    0x28 => state.enable &= !value,
                    _ => return Err(Fault::Peripheral { address }),
                }
                let (enable, output) = (state.enable, state.output);
                return self.record(Access::Gpio { enable, output });
            }
            _ => return Err(Fault::Peripheral { address }),
        }
        Ok(())
    }

    fn execute(&mut self) -> Result<Option<Stop>, Fault> {
        let old = self.state.pc;
        let w = self.fetch(old)?;
        self.current = w;
        let name = mnemonic(w).ok_or(Fault::Instruction {
            word: w,
            address: old,
        })?;
        let mut next = old.wrapping_add(4);
        let d = ((w >> 7) & 31) as usize;
        let a = self.state.r[((w >> 15) & 31) as usize];
        let b = self.state.r[((w >> 20) & 31) as usize];
        let imm = i_immediate(w);
        let mut result = None;
        match w & 0x7f {
            0x37 => result = Some(w & 0xffff_f000),
            0x17 => result = Some(old.wrapping_add(w & 0xffff_f000)),
            0x13 | 0x33 => {
                let register = w & 0x7f == 0x33;
                let arg = if register { b } else { imm };
                result = Some(match name {
                    "add" | "addi" => a.wrapping_add(arg),
                    "sub" => a.wrapping_sub(arg),
                    "sll" | "slli" => a << (arg & 31),
                    "slt" | "slti" => u32::from((a as i32) < (arg as i32)),
                    "sltu" | "sltiu" => u32::from(a < arg),
                    "xor" | "xori" => a ^ arg,
                    "srl" | "srli" => a >> (arg & 31),
                    "sra" | "srai" => ((a as i32) >> (arg & 31)) as u32,
                    "or" | "ori" => a | arg,
                    _ => a & arg,
                });
            }
            0x03 => {
                let (width, signed) = match name {
                    "lb" => (1, true),
                    "lh" => (2, true),
                    "lbu" => (1, false),
                    "lhu" => (2, false),
                    _ => (4, false),
                };
                let value = self.read(a.wrapping_add(imm), width)?;
                result = Some(if signed {
                    sign(value, width as u32 * 8)
                } else {
                    value
                });
            }
            0x23 => {
                let width = match name {
                    "sb" => 1,
                    "sh" => 2,
                    _ => 4,
                };
                self.write(a.wrapping_add(s_immediate(w)), width, b)?;
            }
            0x63 => {
                let take = match name {
                    "beq" => a == b,
                    "bne" => a != b,
                    "blt" => (a as i32) < (b as i32),
                    "bge" => (a as i32) >= (b as i32),
                    "bltu" => a < b,
                    _ => a >= b,
                };
                if take {
                    next = old.wrapping_add(b_offset(w));
                }
            }
            0x6f => {
                result = Some(next);
                next = old.wrapping_add(j_offset(w));
            }
            0x67 => {
                result = Some(next);
                next = a.wrapping_add(imm) & !1;
            }
            _ => match name {
                "wfi" => {
                    self.state.pc = next;
                    return Ok(Some(Stop::Wait));
                }
                "ebreak" => return Ok(Some(Stop::Halt)),
                _ => {}
            },
        }
        if next & 3 != 0 {
            return Err(Fault::Unaligned { address: next });
        }
        if let Some(value) = result
            && d != 0
        {
            self.state.r[d] = value;
        }
        self.state.pc = next;
        Ok(None)
    }
}

fn check_width(width: usize) -> Result<(), Fault> {
    if matches!(width, 1 | 2 | 4) {
        Ok(())
    } else {
        Err(Fault::Value("an access is 1, 2 or 4 bytes wide"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Laboratory's own fixture (`firmware_mcu::fixture`): GPIO2 follows GPIO3 and UART0
    /// receives 'A' or 'E'. The same words, at the same addresses.
    fn laboratory_fixture() -> Vec<u8> {
        elf(
            0x4200_0000,
            &[
                0x6000_40b7,
                0x0040_0113,
                0x0220_a023,
                0x03c0_a183,
                0x0011_d193,
                0x0030_a223,
                0x6000_0237,
                0x0411_8293,
                0x0052_2023,
                0x0010_0073,
            ],
        )
    }

    fn elf(base: u32, words: &[u32]) -> Vec<u8> {
        let bytes = 4 * words.len() as u32;
        let mut b = vec![0; 84];
        b[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        b[16..20].copy_from_slice(&[2, 0, 243, 0]);
        b[40..46].copy_from_slice(&[52, 0, 32, 0, 1, 0]);
        for (at, value) in [
            (20, 1u32),
            (24, base),
            (28, 52),
            (52, 1),
            (56, 84),
            (60, base),
            (64, base),
            (68, bytes),
            (72, bytes),
            (76, 5),
            (80, 4),
        ] {
            b[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        for word in words {
            b.extend_from_slice(&word.to_le_bytes());
        }
        b
    }

    #[test]
    fn the_laboratory_fixture_runs_the_same_here() {
        for (pin3, expected) in [(true, b'E'), (false, b'A')] {
            let mut mcu = Mcu::boot(&laboratory_fixture()).unwrap();
            mcu.set_inputs(u32::from(pin3) << 3);
            assert_eq!(mcu.run(20).unwrap(), Stop::Halt);
            // Laboratory: pc 0x42000024 after ten retirements, x5 = the byte, one UART byte.
            assert_eq!((mcu.pc(), mcu.retired()), (0x4200_0024, 10));
            assert_eq!(mcu.register(5), u32::from(expected));
            assert_eq!(mcu.uart(), [expected]);
            let gpio: Vec<(u64, u32, u32)> = mcu
                .take_events()
                .into_iter()
                .filter_map(|e| match e.access {
                    Access::Gpio { enable, output } => Some((e.ns, enable, output)),
                    _ => None,
                })
                .collect();
            // The enable at the third retirement and the output at the sixth, as in the
            // Laboratory's `isolated_devices_and_restart`.
            assert_eq!(
                gpio,
                [(75, 4, 0), (150, 4, if pin3 { 4 } else { 0 })],
                "pin3 {pin3}"
            );
        }
    }

    #[test]
    fn an_unmodelled_peripheral_is_refused_with_its_address() {
        // lui x1, 0x60040 ; lw x2, 0(x1) — the C3's own SAR converter, which is not modelled.
        let mut mcu = Mcu::boot(&elf(0x4200_0000, &[0x6004_00b7, 0x0000_a103])).unwrap();
        let fault = mcu.run(4).unwrap_err();
        assert_eq!(
            fault,
            Fault::Peripheral {
                address: 0x6004_0000
            }
        );
        assert_eq!(
            fault.to_string(),
            "unsupported peripheral access at 0x60040000"
        );
        // mul x1, x1, x1 is M, not RV32I.
        let mut mcu = Mcu::boot(&elf(0x4200_0000, &[0x0210_80b3])).unwrap();
        assert_eq!(
            mcu.run(1).unwrap_err(),
            Fault::Instruction {
                word: 0x0210_80b3,
                address: 0x4200_0000
            }
        );
        assert_eq!(mnemonic(0x0210_80b3), None);
        // ecall and a CSR read are outside the subset too.
        assert_eq!(mnemonic(0x0000_0073), None);
        assert_eq!(mnemonic(0xc000_2573), None);
    }

    #[test]
    fn the_converter_reads_counts_or_an_unavailable_code() {
        // lui x1, 0x7ff00 ; lw x2, 0(x1) ; wfi ; lw x2, 0(x1) ; ebreak
        let image = elf(
            0x4200_0000,
            &[
                0x7ff0_00b7,
                0x0000_a103,
                0x1050_0073,
                0x0000_a103,
                0x0010_0073,
            ],
        );
        let mut mcu = Mcu::boot(&image).unwrap();
        mcu.set_adc(0, Some(1.1)).unwrap();
        assert_eq!(mcu.run(10).unwrap(), Stop::Wait);
        assert_eq!(mcu.register(2), 1365);
        mcu.set_adc(0, None).unwrap();
        assert_eq!(mcu.run(10).unwrap(), Stop::Halt);
        assert_eq!(mcu.register(2), ADC_UNAVAILABLE);
        let events = mcu.take_events();
        assert_eq!(
            events.iter().map(|e| (e.ns, e.pc)).collect::<Vec<_>>(),
            [(50, 0x4200_0004), (100, 0x4200_000c)]
        );
        assert_eq!(
            events[1].access,
            Access::Adc {
                channel: 0,
                volts: None,
                counts: ADC_UNAVAILABLE
            }
        );
        assert_eq!(
            mcu.set_adc(0, Some(3.4)).unwrap_err(),
            Fault::Value("converter input outside 0–3.3 V")
        );
    }

    #[test]
    fn two_devices_keep_their_own_memory_and_reset_history() {
        // An SRAM segment at 0x3fc80000 and code that increments its first word:
        // lui x2, 0x3fc80 ; lw x3, 0(x2) ; addi x3, x3, 1 ; sw x3, 0(x2) ; ebreak
        let mut image = elf(
            0x4200_0000,
            &[
                0x3fc8_0137,
                0x0001_2183,
                0x0011_8193,
                0x0031_2023,
                0x0010_0073,
            ],
        );
        image[44] = 2;
        image[56..60].copy_from_slice(&116u32.to_le_bytes());
        image.splice(
            84..84,
            [1u32, 0, 0x3fc8_0000, 0x3fc8_0000, 0, 8, 6, 4]
                .into_iter()
                .flat_map(u32::to_le_bytes),
        );
        let mut first = Mcu::boot(&image).unwrap();
        let mut second = Mcu::boot(&image).unwrap();
        assert_eq!(first.run(10).unwrap(), Stop::Halt);
        first.reset();
        assert_eq!(first.run(10).unwrap(), Stop::Halt);
        // A warm reset keeps SRAM: two increments. The other device never ran.
        assert_eq!(first.peek(0x3fc8_0000).unwrap(), 2);
        assert_eq!(second.peek(0x3fc8_0000).unwrap(), 0);
        assert_eq!(first.resets(), [Reset::Warm { ns: 125 }]);
        assert!(second.resets().is_empty());
        // A checkpoint is its own device too.
        let checkpoint = first.clone();
        first.power_cycle();
        assert_eq!(first.peek(0x3fc8_0000).unwrap(), 0);
        assert_eq!(checkpoint.peek(0x3fc8_0000).unwrap(), 2);
        assert_eq!(
            first.resets(),
            [Reset::Warm { ns: 125 }, Reset::Power { ns: 250 }]
        );
        assert_eq!(second.run(10).unwrap(), Stop::Halt);
        assert_eq!(second.peek(0x3fc8_0000).unwrap(), 1);
        // A store into the code is refused with its address.
        let mut code = Mcu::boot(&elf(0x4200_0000, &[0x4200_00b7, 0x0010_a023])).unwrap();
        assert_eq!(
            code.run(2).unwrap_err(),
            Fault::Memory {
                address: 0x4200_0000
            }
        );
    }

    #[test]
    fn a_lent_state_runs_one_access_at_a_time() {
        // The Laboratory keeps each device's state itself and lends it for every access.
        let mut flagged = laboratory_fixture();
        flagged[36] = 1;
        assert!(Mcu::boot(&flagged).is_err());
        let mut mcu = Mcu::boot_ignoring_flags(&flagged).unwrap();
        let kept = std::mem::take(mcu.state_mut());
        assert_eq!((kept.pc, kept.memory.len()), (0x4200_0000, 1));
        *mcu.state_mut() = kept;
        mcu.set_inputs(1 << 3);
        // lui x1, 0x60004 ; addi x2, x0, 4 ; sw x2, 32(x1): the store is an event at 75 ns.
        for _ in 0..3 {
            assert_eq!(mcu.step().unwrap(), None);
        }
        assert_eq!(mcu.state().enable, 4);
        let events = mcu.take_events();
        assert_eq!(
            events
                .iter()
                .map(|e| (e.ns, e.pc, e.word))
                .collect::<Vec<_>>(),
            [(75, 0x4200_0008, 0x0220_a023)]
        );
        // Single accesses at the device's current time.
        assert_eq!(mcu.read(GPIO + 0x3c, 4).unwrap(), 1 << 3);
        mcu.write(GPIO + 4, 4, 4).unwrap();
        assert_eq!(mcu.gpio(), (4, 4));
        assert_eq!(
            mcu.take_events()[0].access,
            Access::Gpio {
                enable: 4,
                output: 4
            }
        );
        assert_eq!(mcu.fetch(0x4200_0008).unwrap(), 0x0220_a023);
        assert_eq!(
            mcu.fetch(0x4200_0002).unwrap_err(),
            Fault::Unaligned {
                address: 0x4200_0002
            }
        );
        assert_eq!(
            mcu.read(0x4200_0000, 3).unwrap_err(),
            Fault::Value("an access is 1, 2 or 4 bytes wide")
        );
        // A faulting step leaves the pc where it was.
        mcu.state_mut().r[1] = 0x6004_0000;
        mcu.state_mut().pc = 0x4200_000c;
        assert_eq!(
            mcu.step().unwrap_err(),
            Fault::Peripheral {
                address: 0x6004_003c
            }
        );
        assert_eq!(mcu.pc(), 0x4200_000c);
    }

    #[test]
    fn an_rvc_image_is_refused_before_it_runs() {
        let mut image = laboratory_fixture();
        image[36] = 1;
        assert_eq!(
            Mcu::boot(&image).unwrap_err(),
            Fault::Image("the image uses compressed (RVC) instructions, outside the RV32I subset")
        );
    }
}
