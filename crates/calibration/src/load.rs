//! CPU-heavy background threads, used to expose how much GPU throughput is lost when the CPU and the GPU
//! compete for the laptop's shared power envelope.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;

pub struct Spinners {
    stop: Arc<AtomicBool>,
    iterations: Arc<AtomicU64>,
    handles: Vec<JoinHandle<()>>,
}

impl Spinners {
    /// Start `threads` threads that each keep one hardware thread fully busy with floating-point and integer
    /// arithmetic on a working set that fits the first-level cache (the kind of load a simulation thread is).
    ///
    /// With `mem_mib` > 0 each thread also walks a private buffer of that many MiB in a scattered order, so it
    /// competes for the last-level cache (which this GPU shares with the CPU) as well as for power.
    pub fn start_with_memory(threads: usize, mem_mib: usize) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let iterations = Arc::new(AtomicU64::new(0));
        let mut handles = Vec::new();
        for t in 0..threads {
            let stop = stop.clone();
            let iterations = iterations.clone();
            handles.push(
                std::thread::Builder::new()
                    .name(format!("spinner-{t}"))
                    .spawn(move || spin(t as u64, mem_mib, &stop, &iterations))
                    .expect("spawn spinner"),
            );
        }
        Self { stop, iterations, handles }
    }

    pub fn stop(mut self) -> u64 {
        self.stop.store(true, Ordering::Relaxed);
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
        self.iterations.load(Ordering::Relaxed)
    }
}

impl Drop for Spinners {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

fn spin(seed: u64, mem_mib: usize, stop: &AtomicBool, iterations: &AtomicU64) {
    let mut big = vec![1u64; mem_mib * (1 << 20) / 8];
    let mut cursor = seed as usize;
    // 512 bodies of 6 doubles: 24 KiB, inside the 48 KiB first-level data cache.
    let mut state = vec![0.0f64; 512 * 6];
    let mut x = 0x9E37_79B9_7F4A_7C15u64 ^ (seed.wrapping_mul(0xD1B5_4A32_D192_ED03));
    for v in state.iter_mut() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *v = (x >> 11) as f64 / (1u64 << 53) as f64;
    }
    let mut local = 0u64;
    while !stop.load(Ordering::Relaxed) {
        // One "step": a spring toward the centre and an explicit integration, with a square root per body.
        for _ in 0..64 {
            for b in state.chunks_exact_mut(6) {
                let (p, v) = b.split_at_mut(3);
                let r2 = p[0] * p[0] + p[1] * p[1] + p[2] * p[2] + 1e-9;
                let inv = 1.0 / r2.sqrt();
                for k in 0..3 {
                    v[k] = v[k] * 0.999 - p[k] * inv * 0.01;
                    p[k] += v[k] * 0.008;
                }
            }
        }
        if !big.is_empty() {
            // 16,384 scattered read-modify-writes per round: one cache line each, over the whole buffer.
            for _ in 0..16_384 {
                cursor = cursor.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let i = (cursor >> 20) % big.len();
                big[i] = big[i].wrapping_add(cursor as u64);
            }
        }
        local += 64;
        if local % 1024 == 0 {
            iterations.fetch_add(1024, Ordering::Relaxed);
        }
        std::hint::black_box(&state);
    }
}
