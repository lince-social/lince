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
