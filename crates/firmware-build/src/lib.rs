//! In-process, data-only RV32I assembly for the firmware editor. The adapter
//! has no filesystem, process, network, debugger or hardware privileges.
use sha2::{Digest, Sha256};
pub const TOOLCHAIN: &str = "lince-rv32i-asm/1";
pub const MAX_SOURCE: usize = 64 * 1024;
pub const MAX_WORDS: usize = 4096;
pub const TEXT: u32 = 0x10000;

#[derive(Debug, Clone)]
pub struct Image {
    pub source_hash: [u8; 32],
    pub elf_hash: [u8; 32],
    pub toolchain: &'static str,
    elf: Vec<u8>,
}
impl Image {
    pub fn elf(&self) -> &[u8] {
        &self.elf
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: usize,
    pub reason: String,
}
fn number(s: &str) -> Option<i32> {
    if let Some(n) = s.strip_prefix("0x") {
        i32::from_str_radix(n, 16).ok()
    } else {
        s.parse().ok()
    }
}
fn reg(s: &str) -> Option<u32> {
    s.strip_prefix('x')?.parse::<u32>().ok().filter(|r| *r < 32)
}
fn instruction(line: &str) -> Option<u32> {
    let tokens: Vec<_> = line
        .split(|c: char| c.is_ascii_whitespace() || c == ',' || c == '(' || c == ')')
        .filter(|s| !s.is_empty())
        .collect();
    let imm = |s: &str| {
        number(s)
            .filter(|n| (-2048..=2047).contains(n))
            .map(|n| n as u32 & 4095)
    };
    match tokens.as_slice() {
        ["addi", d, a, n] => Some(imm(n)? << 20 | reg(a)? << 15 | reg(d)? << 7 | 0x13),
        ["lui", d, n] => Some(
            (u32::try_from(number(n)?).ok().filter(|i| *i < 1 << 20)? << 12) | reg(d)? << 7 | 0x37,
        ),
        ["sw", s, n, b] => {
            let i = imm(n)?;
            Some((i >> 5) << 25 | reg(s)? << 20 | reg(b)? << 15 | 2 << 12 | (i & 31) << 7 | 0x23)
        }
        ["ebreak"] => Some(0x00100073),
        _ => None,
    }
}
/// ELF32 little-endian executable with one read/execute load segment.
pub fn compile(source: &str) -> Result<Image, Diagnostic> {
    let err = |line, reason: &str| Diagnostic {
        line,
        reason: reason.to_owned(),
    };
    if source.len() > MAX_SOURCE {
        return Err(err(0, "source byte limit"));
    }
    let mut code = Vec::new();
    for (line, raw) in source.lines().enumerate() {
        let body = raw.split('#').next().unwrap_or("").trim();
        if body.is_empty() {
            continue;
        }
        if code.len() / 4 >= MAX_WORDS {
            return Err(err(line + 1, "instruction limit"));
        }
        let word = instruction(body).ok_or_else(|| {
            err(
                line + 1,
                "expected addi, lui, sw or ebreak with RV32I registers and in-range immediate",
            )
        })?;
        code.extend(word.to_le_bytes());
    }
    if code.is_empty() {
        return Err(err(0, "empty program"));
    }
    let mut elf = vec![0; 84];
    elf[0..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
    for (offset, value) in [(16, 2u16), (18, 243), (40, 52), (42, 32), (44, 1)] {
        elf[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    for (offset, value) in [
        (20, 1),
        (24, TEXT),
        (28, 52),
        (52, 1),
        (56, 84),
        (60, TEXT),
        (64, TEXT),
        (68, code.len() as u32),
        (72, code.len() as u32),
        (76, 5),
        (80, 4),
    ] {
        elf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    elf.extend(code);
    Ok(Image {
        source_hash: Sha256::digest(source.as_bytes()).into(),
        elf_hash: Sha256::digest(&elf).into(),
        toolchain: TOOLCHAIN,
        elf,
    })
}

#[derive(Default)]
pub struct Editor {
    source: String,
    revision: u64,
    accepted: Option<Image>,
}
impl Editor {
    pub fn edit(&mut self, text: String) -> Result<u64, &'static str> {
        if text.len() > MAX_SOURCE {
            return Err("source limit");
        }
        self.revision = self.revision.checked_add(1).ok_or("revision overflow")?;
        self.source = text;
        Ok(self.revision)
    }
    pub fn build(&self) -> Result<(u64, Image), Diagnostic> {
        Ok((self.revision, compile(&self.source)?))
    }
    /// Invoke the emulator's atomic load/reset operation after checking the
    /// editor generation, source and pending domain events. A refused load
    /// preserves the editor's last accepted image.
    pub fn load(
        &mut self,
        revision: u64,
        image: Image,
        boundary_idle: bool,
        install: impl FnOnce(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let hash: [u8; 32] = Sha256::digest(self.source.as_bytes()).into();
        let binary_hash: [u8; 32] = Sha256::digest(image.elf()).into();
        if revision != self.revision
            || image.source_hash != hash
            || image.toolchain != TOOLCHAIN
            || image.elf_hash != binary_hash
            || !boundary_idle
        {
            return Err("stale build or active event".into());
        }
        install(image.elf())?;
        self.accepted = Some(image);
        Ok(())
    }
    pub fn accepted(&self) -> Option<&Image> {
        self.accepted.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn words_and_last_good_image() {
        let mut e = Editor::default();
        let r = e.edit("addi x2,x0,1\nsw x2,4(x1)\nebreak".into()).unwrap();
        let (_, image) = e.build().unwrap();
        assert_eq!(&image.elf()[84..88], &0x00100113u32.to_le_bytes());
        e.load(r, image.clone(), true, |_| Ok(())).unwrap();
        e.edit("ldi x1, 3".into()).unwrap();
        assert_eq!(e.build().unwrap_err().line, 1);
        assert!(e.load(r, image.clone(), true, |_| panic!("stale")).is_err());
        assert_eq!(e.accepted().unwrap().elf_hash, image.elf_hash);
    }
}

/// What this adapter is for, and nothing else: an in-process RV32I assembler
/// for the firmware editor and the Laboratory emulator. It cannot certify a
/// C3 image, its instruction set extensions or its peripherals.
pub const ROLE: &str = "rv32i-assembler-and-emulation";

/// The Laboratory extension page, deliberately outside the chip register map.
pub const LAB_IO: u32 = 0x7ff0_0000;
/// The simulated registers an image may reach: two converter results, the
/// timer interval, the tick counter, the PWM compare and the output level.
pub const ADMITTED_REGISTERS: [u32; 6] = [
    LAB_IO,
    LAB_IO + 4,
    LAB_IO + 8,
    LAB_IO + 12,
    LAB_IO + 16,
    LAB_IO + 20,
];
/// The window an image's own data may occupy.
pub const DATA: core::ops::Range<u32> = TEXT..TEXT + 0x10000;

/// Why an image is not offered emulation. Each reason names the object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsupported {
    /// Not a little-endian RV32 ELF32 executable with one load segment.
    Format(&'static str),
    /// An instruction outside the supported RV32I subset.
    Instruction { word: u32, address: u32 },
    /// A store to an address that is neither the image's data nor an admitted
    /// simulated register.
    Peripheral { address: u32 },
    /// A chip this adapter cannot speak for.
    Target { chip: String },
}

impl Unsupported {
    pub fn reason(&self) -> String {
        match self {
            Self::Format(detail) => format!("unsupported image format: {detail}"),
            Self::Instruction { word, address } => {
                format!("unsupported instruction {word:#010x} at {address:#010x}")
            }
            Self::Peripheral { address } => {
                format!("unsupported peripheral access at {address:#010x}")
            }
            Self::Target { chip } => {
                format!("{ROLE} cannot certify a {chip} image or its peripherals")
            }
        }
    }
}

/// What an image needs before emulation is offered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Requirements {
    pub words: usize,
    pub instructions: std::collections::BTreeSet<&'static str>,
    /// Simulated register addresses the image reaches, resolved statically.
    pub peripherals: std::collections::BTreeSet<u32>,
    /// Stores whose base register is not a known constant. They are not a
    /// refusal: the emulator traps an unmapped access at run time, which this
    /// adapter cannot decide in advance.
    pub unresolved: usize,
}

fn elf_word(bytes: &[u8], at: usize) -> Option<u32> {
    bytes
        .get(at..at + 4)
        .and_then(|slice| slice.try_into().ok())
        .map(u32::from_le_bytes)
}

/// Check an image's instruction and peripheral requirements before offering
/// emulation. A refused image names the first word or address that cannot be
/// run, so the editor can point at it instead of reporting a generic failure.
///
/// Addresses are resolved by constant propagation over `lui`/`addi`. A store
/// to a resolved address outside the image data and outside the admitted
/// registers is refused with that address. A store whose base is unknown is
/// counted as unresolved and left to the emulator, which traps an unmapped
/// access at run time.
pub fn inspect(elf: &[u8]) -> Result<Requirements, Unsupported> {
    if elf.len() < 84
        || elf.get(..7) != Some(&b"\x7fELF\x01\x01\x01"[..])
        || elf.get(16..20) != Some(&[2, 0, 243, 0][..])
    {
        return Err(Unsupported::Format(
            "expected a little-endian RV32 ELF32 executable",
        ));
    }
    let base = elf_word(elf, 60).ok_or(Unsupported::Format("missing load address"))?;
    let offset = elf_word(elf, 56).ok_or(Unsupported::Format("missing segment offset"))? as usize;
    let length = elf_word(elf, 68).ok_or(Unsupported::Format("missing segment length"))? as usize;
    if !length.is_multiple_of(4) || length == 0 || length / 4 > MAX_WORDS {
        return Err(Unsupported::Format(
            "segment is not a bounded word sequence",
        ));
    }
    let code = elf
        .get(offset..offset + length)
        .ok_or(Unsupported::Format("segment lies outside the file"))?;
    let mut requirements = Requirements {
        words: length / 4,
        ..Requirements::default()
    };
    let mut registers = [None::<i64>; 32];
    registers[0] = Some(0);
    for (index, word) in code.chunks_exact(4).enumerate() {
        let word = u32::from_le_bytes(word.try_into().unwrap_or([0; 4]));
        let address = base.wrapping_add((index * 4) as u32);
        let opcode = word & 0x7f;
        let rd = ((word >> 7) & 0x1f) as usize;
        let rs1 = ((word >> 15) & 0x1f) as usize;
        let funct3 = (word >> 12) & 7;
        match (opcode, funct3) {
            (0x37, _) => {
                requirements.instructions.insert("lui");
                let immediate = i64::from((word & 0xffff_f000) as i32);
                registers[rd] = Some(immediate);
            }
            (0x13, 0) => {
                requirements.instructions.insert("addi");
                let immediate = i64::from((word as i32) >> 20);
                registers[rd] = registers[rs1].map(|value| value.wrapping_add(immediate));
            }
            (0x23, 2) => {
                requirements.instructions.insert("sw");
                let immediate =
                    i64::from(((word >> 7) & 0x1f) as i32 | (((word as i32) >> 25) << 5));
                match registers[rs1].map(|value| (value.wrapping_add(immediate)) as u32) {
                    Some(target) if DATA.contains(&target) => {}
                    Some(target) if ADMITTED_REGISTERS.contains(&target) => {
                        requirements.peripherals.insert(target);
                    }
                    Some(target) => return Err(Unsupported::Peripheral { address: target }),
                    None => requirements.unresolved += 1,
                }
            }
            _ if word == 0x0010_0073 => {
                requirements.instructions.insert("ebreak");
            }
            _ => return Err(Unsupported::Instruction { word, address }),
        }
        registers[0] = Some(0);
    }
    Ok(requirements)
}

/// Whether this adapter speaks for a chip at all. It certifies nothing about
/// the C3: host tests and source editing stay available, but a C3 image and
/// its peripherals are validated on the board, not here.
pub fn certifies(chip: &str) -> Result<(), Unsupported> {
    match chip {
        "laboratory-rv32i" => Ok(()),
        _ => Err(Unsupported::Target {
            chip: chip.to_owned(),
        }),
    }
}

#[cfg(test)]
mod inspection_tests {
    use super::*;

    #[test]
    fn an_image_declares_its_instructions_and_simulated_registers() {
        let source = format!(
            "lui x1, {}\naddi x2,x0,1\nsw x2,16(x1)\nebreak",
            LAB_IO >> 12
        );
        let image = compile(&source).unwrap();
        let requirements = inspect(image.elf()).unwrap();
        assert_eq!(requirements.words, 4);
        assert!(requirements.instructions.contains("sw"));
        assert_eq!(requirements.unresolved, 0);
        assert_eq!(
            requirements.peripherals.iter().copied().collect::<Vec<_>>(),
            vec![LAB_IO + 16]
        );
    }

    #[test]
    fn an_unknown_register_and_another_chip_are_refused_with_their_object() {
        let image = compile(&format!(
            "lui x1, {}\nsw x0,0(x1)\nebreak",
            0x6000_4000_u32 >> 12
        ))
        .unwrap();
        assert_eq!(
            inspect(image.elf()).unwrap_err(),
            Unsupported::Peripheral {
                address: 0x6000_4000
            }
        );
        assert!(
            inspect(image.elf())
                .unwrap_err()
                .reason()
                .contains("0x60004000")
        );
        // A store through a register the adapter cannot resolve is counted,
        // not refused: the emulator decides it at run time.
        let open = compile("sw x2,4(x1)\nebreak").unwrap();
        assert_eq!(inspect(open.elf()).unwrap().unresolved, 1);
        certifies("laboratory-rv32i").unwrap();
        let refused = certifies("esp32c3").unwrap_err();
        assert!(refused.reason().contains("esp32c3"));
        assert!(matches!(
            inspect(b"not an elf").unwrap_err(),
            Unsupported::Format(_)
        ));
    }
}
