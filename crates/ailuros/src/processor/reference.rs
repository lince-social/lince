//! The laboratory interpreter executes RV32I instructions atomically.
//! A separate platform wrapper replaces C3 peripherals and implements the
//! selected privileged behavior from architectural state, without using
//! the proposed core's latches, control logic or transfer helpers.
use super::*;
use lince_firmware_build::mcu::{self, Fault, Mcu};
pub(super) struct Interpreter {
    cpu: Mcu,
    csr: [u32; 8],
}
const BOOT: [u32; 8] = [0x1800, 0, 0x80, 0, 0, 0, 0, 0];
const NUMBERS: [u32; 8] = [0x300, 0x304, 0x305, 0x340, 0x341, 0x342, 0x343, 0x344];
impl Interpreter {
    pub fn new(image: &Image) -> Result<Self, String> {
        let cpu = Mcu::laboratory_words(&image.rom, RAM, &image.ram).map_err(|f| f.to_string())?;
        Ok(Self { cpu, csr: BOOT })
    }
    pub fn registers(&self) -> [u32; 32] {
        self.cpu.state().r
    }
    pub fn ram(&self) -> &[u8] {
        &self.cpu.state().memory[1].data
    }
    fn status(&self) -> Status {
        let [mstatus, mie, mtvec, mscratch, mepc, mcause, mtval, mip] = self.csr;
        Status {
            mstatus,
            mie,
            mtvec,
            mscratch,
            mepc,
            mcause,
            mtval,
            mip,
        }
    }
    fn trap(&mut self, word: Option<u32>, cause: u32, value: u32) -> Outcome {
        let pc = self.cpu.pc();
        let enabled = self.csr[0] & 8 != 0;
        self.csr[0] = if enabled { 0x1880 } else { 0x1800 };
        self.csr[4] = pc & 0xffff_fffc;
        self.csr[5] = cause;
        self.csr[6] = value;
        let event = if cause == 0x8000_000b {
            self.csr[7] = 0;
            Event::Interrupt
        } else {
            Event::Exception(cause)
        };
        self.cpu.state_mut().pc = self.csr[2];
        Outcome {
            pc,
            instruction: word,
            next_pc: self.cpu.pc(),
            event,
            register: None,
            memory: None,
            system: self.status(),
        }
    }
    fn privileged(&mut self, w: u32) -> Outcome {
        let pc = self.cpu.pc();
        let mut next_pc = pc.wrapping_add(4);
        let mut register = None;
        match w {
            0x73 => return self.trap(Some(w), 11, 0),
            0x00100073 => return self.trap(Some(w), 3, pc),
            0x10500073 => (),
            0x30200073 => {
                next_pc = self.csr[4];
                self.csr[0] = if self.csr[0] & 128 != 0 {
                    0x1888
                } else {
                    0x1880
                }
            }
            _ => {
                let Some(slot) = NUMBERS.iter().position(|&n| n == w >> 20) else {
                    return self.trap(Some(w), 2, w);
                };
                let function = (w >> 12) & 7;
                let rs = ((w >> 15) % 32) as usize;
                let operand = if function < 4 {
                    self.cpu.register(rs)
                } else {
                    rs as u32
                };
                let old = self.csr[slot];
                let value = match function {
                    1 | 5 => operand,
                    2 | 6 => old | operand,
                    3 | 7 => old & !operand,
                    _ => return self.trap(Some(w), 2, w),
                };
                if matches!(function, 1 | 5) || rs != 0 {
                    self.csr[slot] = match slot {
                        0 => 0x1800 | (value & 0x88),
                        1 => value & 0x800,
                        2 | 4 => value & 0xffff_fffc,
                        7 => old,
                        _ => value,
                    }
                }
                let rd = ((w >> 7) % 32) as u8;
                if rd != 0 {
                    self.cpu.state_mut().r[rd as usize] = old;
                    register = Some((rd, old))
                }
            }
        }
        self.cpu.state_mut().pc = next_pc;
        Outcome {
            pc,
            instruction: Some(w),
            next_pc,
            event: Event::Retire,
            register,
            memory: None,
            system: self.status(),
        }
    }
    pub fn step(&mut self, irq: bool, warm: bool) -> Result<Outcome, String> {
        let pc = self.cpu.pc();
        if warm {
            self.cpu.reset();
            self.csr = BOOT;
            return Ok(Outcome {
                pc,
                instruction: None,
                next_pc: self.cpu.pc(),
                event: Event::Reset,
                register: None,
                memory: None,
                system: self.status(),
            });
        }
        if irq {
            self.csr[7] = 0x800
        }
        if self.csr[7] != 0 && self.csr[1] != 0 && self.csr[0] & 8 != 0 {
            return Ok(self.trap(None, 0x8000_000b, 0));
        }
        let w = match self.cpu.fetch(pc) {
            Ok(w) => w,
            Err(Fault::Unaligned { address }) => return Ok(self.trap(None, 0, address)),
            Err(_) => return Ok(self.trap(None, 1, pc)),
        };
        if w & 127 == 115 {
            return Ok(self.privileged(w));
        }
        let Some(name) = mcu::mnemonic(w) else {
            return Ok(self.trap(Some(w), 2, w));
        };
        let bytes = match name {
            "lb" | "lbu" | "sb" => 1,
            "lh" | "lhu" | "sh" => 2,
            "lw" | "sw" => 4,
            _ => 0,
        };
        let write = matches!(name, "sb" | "sh" | "sw");
        let mut memory = None;
        if bytes != 0 {
            let base = self.cpu.register(((w >> 15) & 31) as usize);
            let address = base.wrapping_add(if write {
                mcu::s_immediate(w)
            } else {
                mcu::i_immediate(w)
            });
            // The lab controller has MMIO above PERIPHERALS. The proposed
            // platform never forwards requests into that address space.
            if address >= mcu::PERIPHERALS {
                let code = if write { 6 } else { 4 };
                let aligned = address % u32::from(bytes) == 0;
                return Ok(self.trap(Some(w), code + u32::from(aligned), address));
            }
            memory = Some(Memory {
                address,
                bytes,
                write,
                data: 0,
            });
        }
        if let Err(f) = self.cpu.step() {
            let cause = if bytes == 0 {
                0
            } else if write {
                6
            } else {
                4
            };
            return Ok(match f {
                Fault::Unaligned { address } => self.trap(Some(w), cause, address),
                Fault::Memory { address } => self.trap(Some(w), cause + 1, address),
                _ => return Err(format!("Reference execution halted at {pc:#x} · {f}")),
            });
        }
        if let Some(bus) = &mut memory {
            bus.data = self
                .cpu
                .read(bus.address, bus.bytes as usize)
                .map_err(|f| f.to_string())?;
        }
        let rd = ((w >> 7) & 31) as u8;
        let destination = rd != 0
            && !write
            && !matches!(
                name,
                "beq" | "bne" | "blt" | "bge" | "bltu" | "bgeu" | "fence"
            );
        let register = destination.then(|| (rd, self.cpu.register(rd as usize)));
        Ok(Outcome {
            pc,
            instruction: Some(w),
            next_pc: self.cpu.pc(),
            event: Event::Retire,
            register,
            memory,
            system: self.status(),
        })
    }
}
