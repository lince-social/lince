//! Selected machine-level platform. Trap entry is a separate transaction,
//! never a partial retirement. Only machine mode exists, so MPP reads 3.
use super::{
    decode::{Decoded, Fault, ResultBus},
    *,
};
const MPP: u32 = 3 << 11;
const MIE: u32 = 1 << 3;
const MPIE: u32 = 1 << 7;
const EXTERNAL: u32 = 1 << 11;
impl Status {
    pub(super) fn reset() -> Self {
        Self {
            mstatus: MPP,
            mie: 0,
            mtvec: 0x80,
            mscratch: 0,
            mepc: 0,
            mcause: 0,
            mtval: 0,
            mip: 0,
        }
    }
    pub(super) fn sample(&mut self, irq: bool) -> bool {
        if irq {
            self.mip |= EXTERNAL
        }
        self.mstatus & MIE != 0 && self.mie & self.mip & EXTERNAL != 0
    }
    pub(super) fn enter(&mut self, pc: u32, Fault(cause, value): Fault) -> u32 {
        self.mepc = pc & !3;
        self.mcause = cause;
        self.mtval = value;
        self.mstatus = MPP | ((self.mstatus & MIE) << 4);
        if cause == IRQ {
            self.mip &= !EXTERNAL
        }
        self.mtvec
    }
    fn csr(&mut self, n: u32) -> Option<(&mut u32, u32)> {
        Some(match n {
            0x300 => (&mut self.mstatus, MIE | MPIE),
            0x304 => (&mut self.mie, EXTERNAL),
            0x305 => (&mut self.mtvec, !3),
            0x340 => (&mut self.mscratch, u32::MAX),
            0x341 => (&mut self.mepc, !3),
            0x342 => (&mut self.mcause, u32::MAX),
            0x343 => (&mut self.mtval, u32::MAX),
            0x344 => (&mut self.mip, 0),
            _ => return None,
        })
    }
}
pub(super) fn system(d: &Decoded, out: &mut ResultBus, pc: u32) -> Result<Option<u32>, Fault> {
    match d.word {
        0x00000073 => return Err(Fault(11, 0)),
        0x00100073 => return Err(Fault(3, pc)),
        0x10500073 => return Ok(None),
        0x30200073 => {
            out.next = out.system.mepc;
            out.system.mstatus = MPP | MPIE | ((out.system.mstatus & MPIE) >> 4);
            return Ok(None);
        }
        _ => (),
    }
    let (slot, mask) = out.system.csr(d.word >> 20).ok_or_else(|| d.illegal())?;
    let old = *slot;
    let arg = if d.f & 4 != 0 { u32::from(d.rs1) } else { d.a };
    let new = match d.f & 3 {
        1 => arg,
        2 => old | arg,
        3 => old & !arg,
        _ => return Err(d.illegal()),
    };
    if d.f & 3 == 1 || d.rs1 != 0 {
        *slot = (new & mask) | (old & !mask)
    }
    Ok(Some(old))
}
