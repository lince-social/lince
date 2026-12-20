use std::collections::BTreeMap;
pub(super) const RAM: u32 = 0x1000;
pub(super) const END: u32 = 0x2000;

pub const EXAMPLE: &str = r#"# RV32I little endian words. @ sets a byte address in hex.
@00000000
000010b7  # lui x1, 1            SRAM base
80000113  # addi x2, x0, -2048
30411073  # csrrw zero, mie, x2  allow external interrupts
30046073  # csrrsi zero, mstatus, 8
0000a183  # lw x3, 0(x1)         first response
00118213  # addi x4, x3, 1       dependent on x3
00021463  # bne x4, x0, +8
00100073  # ebreak
0040a223  # sw x4, 4(x1)
0040a283  # lw x5, 4(x1)
0000006f  # jal zero, 0
@00000080
00130313  # addi x6, x6, 1       machine trap handler
30200073  # mret
@00001000
00000029  # decimal 41
"#;
pub struct Image {
    pub(super) rom: Vec<u32>,
    pub(super) ram: Vec<u8>,
    pub(super) locations: BTreeMap<u32, usize>,
}
impl Image {
    pub fn read(source: &str) -> Result<Self, String> {
        if source.len() > 128 * 1024 || !source.is_ascii() {
            return Err("Use an ASCII word image up to 128 KiB.".into());
        }
        let mut image = Self {
            rom: vec![0; RAM as usize / 4],
            ram: vec![0; (END - RAM) as usize],
            locations: BTreeMap::new(),
        };
        let mut address = 0;
        for (index, row) in source.lines().enumerate() {
            let line = index + 1;
            for token in row.split('#').next().unwrap_or_default().split_whitespace() {
                let digits = token.strip_prefix('@').unwrap_or(token);
                let n = u32::from_str_radix(digits, 16).map_err(|_| {
                    format!("Line {line} · expected a hexadecimal word or @byte_address.")
                })?;
                if token.starts_with('@') {
                    if n >= END || n % 4 != 0 {
                        return Err(format!(
                            "Line {line} · choose a word address in 0x0000–0x1ffc."
                        ));
                    }
                    address = n;
                    continue;
                }
                if token.len() != 8
                    || address >= END
                    || image.locations.insert(address, line).is_some()
                {
                    return Err(format!(
                        "Line {line} · use eight digits and initialize address {address:#x} only once."
                    ));
                }
                if address < RAM {
                    image.rom[address as usize / 4] = n
                } else {
                    let start = (address - RAM) as usize;
                    image.ram[start..start + 4].copy_from_slice(&n.to_le_bytes());
                }
                address += 4;
            }
        }
        if !image.locations.contains_key(&0) {
            return Err("Supply a reset instruction at 0.".into());
        }
        Ok(image)
    }
}
