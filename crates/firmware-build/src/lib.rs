pub mod mcu;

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

pub const ROLE: &str = "rv32i-assembler-and-emulation";

pub const LAB_IO: u32 = mcu::LAB_IO;
pub const ADMITTED_REGISTERS: [u32; 6] = [
    LAB_IO,
    LAB_IO + 4,
    LAB_IO + 8,
    LAB_IO + 12,
    LAB_IO + 16,
    LAB_IO + 20,
];
pub const DATA: core::ops::Range<u32> = TEXT..TEXT + 0x10000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsupported {
    Format(&'static str),
    Instruction { word: u32, address: u32 },
    Peripheral { address: u32 },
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Requirements {
    pub words: usize,
    pub instructions: std::collections::BTreeSet<&'static str>,
    pub peripherals: std::collections::BTreeSet<u32>,
    pub unresolved: usize,
}

fn reach(
    target: Option<u32>,
    segments: &[mcu::Segment],
    requirements: &mut Requirements,
) -> Result<(), Unsupported> {
    match target {
        None => requirements.unresolved += 1,
        Some(address) if address >= mcu::PERIPHERALS => {
            if !mcu::admitted(address) {
                return Err(Unsupported::Peripheral { address });
            }
            requirements.peripherals.insert(address);
        }
        Some(address)
            if DATA.contains(&address)
                || segments
                    .iter()
                    .any(|s| address >= s.address && address - s.address < s.data.len() as u32) => {
        }
        Some(address) => return Err(Unsupported::Peripheral { address }),
    }
    Ok(())
}

pub fn inspect(elf: &[u8]) -> Result<Requirements, Unsupported> {
    let (_, segments) = mcu::load(elf).map_err(|fault| match fault {
        mcu::Fault::Image(detail) => Unsupported::Format(detail),
        _ => Unsupported::Format("the image could not be loaded"),
    })?;
    let mut requirements = Requirements::default();
    for segment in segments.iter().filter(|s| s.executable()) {
        if !segment.data.len().is_multiple_of(4) || segment.data.len() / 4 > MAX_WORDS {
            return Err(Unsupported::Format(
                "an executable segment is not a bounded word sequence",
            ));
        }
        let (chunks, _) = segment.data.as_chunks::<4>();
        let words: Vec<(u32, u32)> = chunks
            .iter()
            .enumerate()
            .map(|(index, bytes)| {
                (
                    segment.address.wrapping_add((index * 4) as u32),
                    u32::from_le_bytes(*bytes),
                )
            })
            .collect();
        let leaders: std::collections::BTreeSet<u32> = words
            .iter()
            .filter_map(|&(address, word)| match word & 0x7f {
                0x63 => Some(address.wrapping_add(mcu::b_offset(word))),
                0x6f => Some(address.wrapping_add(mcu::j_offset(word))),
                _ => None,
            })
            .collect();
        let unknown = {
            let mut registers = [None::<u32>; 32];
            registers[0] = Some(0);
            registers
        };
        let mut registers = unknown;
        for (address, word) in words {
            if leaders.contains(&address) {
                registers = unknown;
            }
            let name = mcu::mnemonic(word).ok_or(Unsupported::Instruction { word, address })?;
            requirements.words += 1;
            requirements.instructions.insert(name);
            let rd = ((word >> 7) & 31) as usize;
            let base = registers[((word >> 15) & 31) as usize];
            match word & 0x7f {
                0x37 => registers[rd] = Some(word & 0xffff_f000),
                0x17 => registers[rd] = Some(address.wrapping_add(word & 0xffff_f000)),
                0x13 if name == "addi" => {
                    registers[rd] = base.map(|value| value.wrapping_add(mcu::i_immediate(word)));
                }
                0x03 => {
                    reach(
                        base.map(|value| value.wrapping_add(mcu::i_immediate(word))),
                        &segments,
                        &mut requirements,
                    )?;
                    registers[rd] = None;
                }
                0x23 => reach(
                    base.map(|value| value.wrapping_add(mcu::s_immediate(word))),
                    &segments,
                    &mut requirements,
                )?,
                0x6f | 0x67 => registers = unknown,
                0x63 | 0x0f | 0x73 => {}
                _ => registers[rd] = None,
            }
            registers[0] = Some(0);
        }
    }
    Ok(requirements)
}

pub fn refuses(name: &str) -> Option<String> {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let project = file == "Cargo.lock"
        || matches!(
            file.rsplit_once('.').map(|(_, extension)| extension),
            Some("rs" | "toml" | "c" | "h" | "cc" | "cpp" | "hpp")
        );
    project.then(|| {
        format!(
            "{file} belongs to a Cargo or ESP-IDF project, which the Program builds as isolated \
             jobs; {ROLE} assembles RV32I sources only"
        )
    })
}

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
        let open = compile("sw x2,4(x1)\nebreak").unwrap();
        assert_eq!(inspect(open.elf()).unwrap().unresolved, 1);
        certifies("laboratory-rv32i").unwrap();
        for name in ["src/main.rs", "Cargo.toml", "firmware/head/Cargo.lock", "main.c"] {
            assert!(refuses(name).unwrap().contains(ROLE), "{name}");
        }
        assert_eq!(refuses("blink.s"), None);
        assert_eq!(refuses("bench"), None);
        let refused = certifies("esp32c3").unwrap_err();
        assert!(refused.reason().contains("esp32c3"));
        assert!(matches!(
            inspect(b"not an elf").unwrap_err(),
            Unsupported::Format(_)
        ));
    }
}
