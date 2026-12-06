//! ATmega328P GPIO instruction profile. Every run starts at the reset vector.
pub const METHOD: &str = "avr-gpio/1";
pub const PROGRAM: &str = "sbi DDRB,0\nsbi PORTB,0\nnop\ncbi PORTB,0\nbreak";
const REFERENCE: [u16; 5] = [0x9a20, 0x9a28, 0x0000, 0x9828, 0x9598];
const MAX_WORDS: usize = 16_384;

fn number(s: &str) -> Option<u16> {
    if let Some(hex) = s.strip_prefix("0x") {
        u16::from_str_radix(hex, 16).ok()
    } else {
        s.parse().ok()
    }
}

fn assemble(source: &str) -> Result<Vec<u16>, String> {
    let mut code = Vec::new();
    for (i, line) in source.lines().enumerate() {
        let line = line
            .split(';')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let fields: Vec<_> = line
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .collect();
        let instruction = match fields.as_slice() {
            [] => continue,
            ["nop"] => 0,
            ["break"] => 0x9598,
            [op @ ("sbi" | "cbi"), register, bit] => {
                let address = match *register {
                    "ddrb" => 4,
                    "portb" => 5,
                    name => number(name)
                        .filter(|a| *a < 32)
                        .ok_or_else(|| format!("Line {}: unsupported peripheral {name}", i + 1))?,
                };
                let bit = number(bit)
                    .filter(|b| *b < 8)
                    .ok_or_else(|| format!("Line {}: bit must be 0–7", i + 1))?;
                (if *op == "sbi" { 0x9a00 } else { 0x9800 }) | address << 3 | bit
            }
            ["rjmp", offset] => {
                let n = offset
                    .parse::<i16>()
                    .ok()
                    .filter(|n| (-2048..=2047).contains(n))
                    .ok_or("RJMP requires a signed 12-bit word offset")?;
                0xc000 | ((n as u16) & 0x0fff)
            }
            _ => {
                return Err(format!(
                    "Line {}: unsupported AVR instruction or operands",
                    i + 1
                ));
            }
        };
        if code.len() >= MAX_WORDS {
            return Err("AVR flash exceeds 32 KiB".into());
        }
        code.push(instruction);
    }
    Ok(code)
}

// ELF32 AVR, little endian, one flash PT_LOAD at physical address zero. Executable
// segment only: the selected subset has no initialized SRAM or interrupt vectors.
fn elf_words(file: &[u8]) -> Result<Vec<u16>, String> {
    fn read16(b: &[u8], i: usize) -> Result<u16, String> {
        Ok(u16::from_le_bytes(
            b.get(i..i + 2)
                .ok_or("Truncated ELF")?
                .try_into()
                .map_err(|_| "Truncated ELF")?,
        ))
    }
    fn read32(b: &[u8], i: usize) -> Result<u32, String> {
        Ok(u32::from_le_bytes(
            b.get(i..i + 4)
                .ok_or("Truncated ELF")?
                .try_into()
                .map_err(|_| "Truncated ELF")?,
        ))
    }
    if file.get(..7) != Some(b"\x7fELF\x01\x01\x01")
        || read16(file, 16)? != 2
        || read16(file, 18)? != 83
        || read32(file, 24)? != 0
    {
        return Err("Expected little-endian ELF32 AVR executable with reset entry zero".into());
    }
    let table = read32(file, 28)? as usize;
    let stride = usize::from(read16(file, 42)?);
    let count = usize::from(read16(file, 44)?);
    if stride < 32
        || count > 32
        || table
            .checked_add(stride * count)
            .is_none_or(|end| end > file.len())
    {
        return Err("Invalid AVR program headers".into());
    }
    let mut image = None;
    for i in 0..count {
        let p = table + i * stride;
        if read32(file, p)? != 1 || read32(file, p + 20)? == 0 {
            continue;
        }
        let size = read32(file, p + 16)? as usize;
        let offset = read32(file, p + 4)? as usize;
        if image.is_some()
            || read32(file, p + 8)? != 0
            || read32(file, p + 12)? != 0
            || read32(file, p + 20)? as usize != size
            || read32(file, p + 24)? & 1 == 0
            || size > MAX_WORDS * 2
            || size % 2 != 0
        {
            return Err("Only one executable flash segment at zero is supported".into());
        }
        let bytes = file
            .get(offset..offset.checked_add(size).ok_or("ELF offset overflow")?)
            .ok_or("Truncated flash image")?;
        image = Some(
            bytes
                .chunks_exact(2)
                .map(|w| u16::from_le_bytes([w[0], w[1]]))
                .collect(),
        );
    }
    image.ok_or_else(|| "Missing AVR flash image".into())
}

#[derive(Debug, PartialEq, Eq)]
struct Edge {
    cycles: u32,
    pin: u8,
    level: char,
}
fn execute(code: &[u16]) -> Result<(Vec<Edge>, u32), String> {
    let (mut ddr, mut latch) = (0u8, 0u8);
    let mut pc = 0usize;
    let mut cycles = 0;
    let mut trace = Vec::new();
    for _ in 0..65_536 {
        let word = *code
            .get(pc)
            .ok_or_else(|| format!("PC {pc:#x} left flash without BREAK"))?;
        pc += 1;
        match word {
            0 => cycles += 1,
            0x9598 => return Ok((trace, cycles + 1)),
            _ if word & 0xf000 == 0xc000 => {
                let rel = ((word << 4) as i16) >> 4;
                pc = pc
                    .checked_add_signed(isize::from(rel))
                    .ok_or("RJMP before flash")?;
                cycles += 2;
            }
            _ if matches!(word & 0xff00, 0x9a00 | 0x9800) => {
                let addr = (word >> 3) & 31;
                let pin = (word & 7) as u8;
                let mask = 1u8 << pin;
                let level = |ddr: u8, latch: u8| {
                    if ddr & mask == 0 {
                        'Z'
                    } else if latch & mask == 0 {
                        '0'
                    } else {
                        '1'
                    }
                };
                let before = level(ddr, latch);
                let dest = match addr {
                    4 => &mut ddr,
                    5 => &mut latch,
                    _ => {
                        return Err(format!(
                            "Unsupported peripheral: I/O {addr:#04x}, PC {:#x}",
                            pc - 1
                        ));
                    }
                };
                if word & 0x0200 != 0 {
                    *dest |= mask
                } else {
                    *dest &= !mask
                }
                cycles += 2;
                let after = level(ddr, latch);
                if before != after {
                    if trace.len() >= 1024 {
                        return Err("GPIO retention quota of 1024 edges exceeded".into());
                    }
                    trace.push(Edge {
                        cycles,
                        pin,
                        level: after,
                    });
                }
            }
            _ => {
                return Err(format!(
                    "Unsupported AVR opcode {word:#06x} at word {:#x}",
                    pc - 1
                ));
            }
        }
    }
    Err("AVR instruction quota of 65536 exceeded".into())
}

pub fn run(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if !parameters.is_empty() || input.len() > 131_072 {
        return Err("Invalid AVR worker request".into());
    }
    let expected = vec![
        Edge {
            cycles: 2,
            pin: 0,
            level: '0',
        },
        Edge {
            cycles: 4,
            pin: 0,
            level: '1',
        },
        Edge {
            cycles: 7,
            pin: 0,
            level: '0',
        },
    ];
    if assemble(PROGRAM)? != REFERENCE || execute(&REFERENCE)? != (expected, 8) {
        return Err("AVR encoding or timing reference mismatch".into());
    }
    if input == b"CHECK-PERIPHERAL" {
        return match execute(&[0x9a08]) {
            Err(e) if e.contains("Unsupported peripheral") => Ok(e.into_bytes()),
            _ => Err("Peripheral refusal reference failed".into()),
        };
    }
    let code = if input.starts_with(b"\x7fELF") {
        elf_words(input)?
    } else {
        assemble(std::str::from_utf8(input).map_err(|_| "Invalid AVR assembly or ELF")?)?
    };
    let (edges, cycles) = execute(&code)?;
    let mut rows = vec![
        format!(
            "{METHOD} • ATmega328P 16 MHz • {} flash words • BREAK at cycle {cycles}",
            code.len()
        ),
        "Reset PB0–PB7 = Z. Reference PB0 at 2/4/7 cycles matched.".into(),
    ];
    for e in edges {
        let half_ns = u64::from(e.cycles) * 125;
        rows.push(format!(
            "cycle {} · {}.{} ns · PB{} = {}",
            e.cycles,
            half_ns / 2,
            (half_ns % 2) * 5,
            e.pin,
            e.level
        ));
    }
    Ok(rows.join("\n").into_bytes())
}
