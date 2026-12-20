//! RV32I datapath. Decode directly from instruction fields independently
//! of the firmware interpreter. All architectural side effects wait for commit.
use super::*;
#[derive(Clone, Copy)]
pub(super) struct Decoded {
    pub word: u32,
    pub rd: u8,
    pub rs1: u8,
    pub a: u32,
    pub b: u32,
    pub op: u32,
    pub f: u32,
    pub top: u32,
}
pub(super) struct Access {
    pub bus: Memory,
    pub signed: bool,
}
pub(super) struct ResultBus {
    pub next: u32,
    pub register: Option<(u8, u32)>,
    pub access: Option<Access>,
    pub system: Status,
}
#[derive(Debug)]
pub(super) struct Fault(pub u32, pub u32);
impl Decoded {
    pub fn latch(word: u32, registers: &[u32; 32]) -> Self {
        let rs1 = ((word >> 15) & 31) as u8;
        Self {
            word,
            rd: ((word >> 7) & 31) as u8,
            rs1,
            a: registers[rs1 as usize],
            b: registers[((word >> 20) & 31) as usize],
            op: word & 127,
            f: (word >> 12) & 7,
            top: word >> 25,
        }
    }
    pub fn illegal(&self) -> Fault {
        Fault(2, self.word)
    }
    fn alu(&self, other: u32) -> Result<u32, Fault> {
        let alternate = self.top == 32;
        let reg = self.op == 0x33;
        if (reg || matches!(self.f, 1 | 5))
            && self.top != 0
            && !(alternate && (self.f == 5 || reg && self.f == 0))
        {
            return Err(self.illegal());
        }
        let shift = other & 31;
        Ok(match self.f {
            0 if reg && alternate => self.a.wrapping_sub(other),
            0 => self.a.wrapping_add(other),
            1 => self.a << shift,
            2 => u32::from((self.a as i32) < (other as i32)),
            3 => u32::from(self.a < other),
            4 => self.a ^ other,
            5 if alternate => ((self.a as i32) >> shift) as u32,
            5 => self.a >> shift,
            6 => self.a | other,
            _ => self.a & other,
        })
    }
    fn branch(&self) -> Result<bool, Fault> {
        let test = match self.f >> 1 {
            0 => self.a == self.b,
            2 => (self.a as i32) < (self.b as i32),
            3 => self.a < self.b,
            _ => return Err(self.illegal()),
        };
        Ok(test ^ (self.f & 1 != 0))
    }
    pub fn execute(&self, pc: u32, system: Status) -> Result<ResultBus, Fault> {
        let w = self.word;
        let upper = w & 0xfffff000;
        let i = ((w as i32) >> 20) as u32;
        let sign = ((w as i32) >> 31) as u32;
        let mut out = ResultBus {
            next: pc.wrapping_add(4),
            register: None,
            access: None,
            system,
        };
        let result = match self.op {
            0x37 => Some(upper),
            0x17 => Some(pc.wrapping_add(upper)),
            0x13 => Some(self.alu(i)?),
            0x33 => Some(self.alu(self.b)?),
            0x63 => {
                let offset =
                    (sign << 12) | ((w & 0x80) << 4) | ((w >> 20) & 0x7e0) | ((w >> 7) & 0x1e);
                if self.branch()? {
                    out.next = pc.wrapping_add(offset)
                }
                None
            }
            0x6f => {
                let delta = (sign << 20) | (w & 0xff000) | ((w >> 9) & 0x800) | ((w >> 20) & 0x7fe);
                out.next = pc.wrapping_add(delta);
                Some(pc.wrapping_add(4))
            }
            0x67 if self.f == 0 => {
                out.next = self.a.wrapping_add(i) & !1;
                Some(pc.wrapping_add(4))
            }
            0x03 | 0x23 => {
                let write = self.op == 0x23;
                if self.f > (if write { 2 } else { 5 }) || self.f == 3 {
                    return Err(self.illegal());
                }
                let offset = if write {
                    (i & !31) | u32::from(self.rd)
                } else {
                    i
                };
                let bytes = 1u8 << (self.f & 3);
                let address = self.a.wrapping_add(offset);
                let cause = if write { 6 } else { 4 };
                if address & u32::from(bytes - 1) != 0 {
                    return Err(Fault(cause, address));
                }
                if address >= END || write && address < RAM {
                    return Err(Fault(cause + 1, address));
                }
                let mask = u32::MAX >> (32 - 8 * bytes);
                let data = if write { self.b & mask } else { 0 };
                out.access = Some(Access {
                    bus: Memory {
                        write,
                        bytes,
                        address,
                        data,
                    },
                    signed: self.f < 4,
                });
                None
            }
            0x0f if self.f == 0 => None, // No outstanding issue crosses a fence.
            0x73 => machine::system(self, &mut out, pc)?,
            _ => return Err(self.illegal()),
        };
        if out.next & 3 != 0 {
            return Err(Fault(0, out.next));
        }
        out.register = result
            .filter(|_| self.rd != 0)
            .map(|value| (self.rd, value));
        Ok(out)
    }
}
