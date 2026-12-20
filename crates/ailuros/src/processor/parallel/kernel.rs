//! Selected RVV 1.0 kernel, SEW=8 LMUL=1, unmasked and tail undisturbed.
//! https://docs.riscv.org/reference/isa/v20260120/unpriv/v-st-ext.html
//! Each resident group holds an independent vector context or SIMT warp.
//! Interleaved input pairs occupy a 16-bit shared word. The result replaces
//! the first byte only after both source operands have been read.
use super::*;
pub(super) struct Context {
    engine: Engine,
    stride: usize,
    shared: Vec<[u8; 2]>,
    left: Vec<u8>,
    right: Vec<u8>,
    result: Vec<u8>,
    active: usize,
    pub vxsat: bool,
}
impl Context {
    pub(super) fn new(width: usize, d: Device) -> Self {
        Self {
            engine: d.engine,
            stride: d.stride as usize,
            shared: vec![[0, 0]; width * d.stride as usize],
            left: vec![0; width],
            right: vec![0; width],
            result: vec![0; width],
            active: 0,
            vxsat: false,
        }
    }
    pub(super) fn receive(&mut self, data: &[Vector]) {
        for (i, s) in data.iter().enumerate() {
            self.shared[i * self.stride] = [s.pixel, s.bias]
        }
    }
    pub(super) fn dispatch(&mut self, remaining: usize) {
        self.active = match self.engine {
            // vsetvli t0,a0,e8,m1,tu,mu, choosing the maximum legal vl.
            Engine::Vector { vlen_bits } => remaining.min(vlen_bits as usize / 8),
            Engine::Array { warp } => remaining.min(warp as usize),
        }
    }
    pub(super) fn load(&mut self) {
        // Packed staging is banked. Each context presents contiguous
        // logical addresses to vlseg2e8.v v8,(a1) or a pair load per thread.
        for i in 0..self.active {
            [self.left[i], self.right[i]] = self.shared[i * self.stride]
        }
    }
    pub(super) fn execute(&mut self, lanes: usize) -> usize {
        let mut clipped = 0;
        for base in (0..self.active).step_by(lanes) {
            for i in base..self.active.min(base + lanes) {
                let (a, b) = (self.left[i], self.right[i]);
                self.result[i] = match self.engine {
                    Engine::Vector { .. } => {
                        // vsaddu.vv v10,v8,v9. vxsat accrues across strips.
                        let (low, carry) = a.overflowing_add(b);
                        self.vxsat |= carry;
                        clipped += usize::from(carry);
                        if carry { u8::MAX } else { low }
                    }
                    Engine::Array { .. } => {
                        let sum = u16::from(a) + u16::from(b);
                        clipped += usize::from(sum > 255);
                        sum.min(255) as u8
                    }
                }
            }
        }
        clipped
    }
    pub(super) fn store(&mut self) {
        // vse8.v v10,(a2) or one byte store per active thread.
        for i in 0..self.active {
            self.shared[i * self.stride][0] = self.result[i]
        }
    }
    pub(super) fn send(&self, out: &mut [u8]) {
        for (i, v) in out.iter_mut().enumerate() {
            *v = self.shared[i * self.stride][0]
        }
    }
}
