use crate::time::Ns;
use serde::Serialize;

pub use lince_wire::InputSeq;

pub use crate::input::InputClass;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct InputRec {
    pub seq: InputSeq,
    pub class: InputClass,
    pub t_dev: Ns,
    pub t_stage: Ns,
    pub t_routed: Ns,
    pub t_completed: Ns,
    pub t_flip: Ns,
    pub output: u8,
    pub frame: u64,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct TurnCounts {
    pub events: u32,
    pub items_encoded: u32,
    pub glyphs_shaped: u32,
    pub prims_encoded: u32,
    pub bytes_written: u32,
    pub deferred_units: u32,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct TurnRec {
    pub turn: u64,
    pub covers_input: InputSeq,
    pub t_begin: Ns,
    pub t_handlers: Ns,
    pub t_layout: Ns,
    pub t_paint: Ns,
    pub t_commit: Ns,
    pub n: TurnCounts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum MissReason {
    #[default]
    None,
    CpuLate,
    GpuLate,
    ContentLate,
    KernelLate,
    ClientNotReady,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct LocalLatch {
    pub decided_ns: Ns,
    pub original_ns: Ns,
    pub requested_ns: Ns,
    pub gpu_wait_ns: u32,
    pub pacing_wait_ns: u32,
    pub gpu_hint_ns: u32,
    pub waiting: bool,
    pub answered: bool,
    pub first_upload: bool,
    pub repeat: bool,
    pub damaged: bool,
    pub eligible: bool,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct FrameCounts {
    pub txns_applied: u32,
    pub nodes_written: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub single_table: Option<u8>,
    pub commands: u32,
    pub prims_drawn: u32,
    pub list_edges: u32,
    pub damage_px: u32,
    pub upload_bytes: u32,
    pub passes: u32,
    pub table_regions: u32,
    pub list_rebuilds: u32,
    pub view_updates: u32,
    pub poses_sampled: u32,
    pub image_bytes: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_latch: Option<LocalLatch>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct FrameRec {
    pub output: u8,
    pub serial: u64,
    pub covers_input: InputSeq,
    pub covers_turn: u64,
    pub target_vblank: Ns,
    pub t_scheduled: Ns,
    pub armed_class: u8,
    pub class: u8,
    pub tier: u8,
    pub target_age: u8,
    pub t_latch: Ns,
    pub t_inputs: Ns,
    pub t_built: Ns,
    pub t_recorded: Ns,
    pub t_submitted: Ns,
    pub t_committed: Ns,
    pub t_gpu_done: Ns,
    pub t_flip: Ns,
    pub t_presented: Ns,
    pub gpu_ns: [u32; 6],
    pub gpu_total_ns: u32,
    pub fragments: u64,
    pub gpu_req_mhz: u16,
    pub gpu_act_mhz: u16,
    pub gpu_throttled: bool,
    pub cpu_ns: u32,
    pub n: FrameCounts,
    pub late: bool,
    pub continuous: bool,
    pub why: MissReason,
}

impl FrameRec {
    pub(crate) fn miss_reason(&self, cpu_budget: Ns) -> MissReason {
        if self.t_gpu_done != 0 && self.t_gpu_done <= self.target_vblank {
            MissReason::KernelLate
        } else if self.t_submitted > self.target_vblank
            || self.t_submitted.saturating_sub(self.t_latch) > cpu_budget
        {
            MissReason::CpuLate
        } else {
            MissReason::GpuLate
        }
    }
}

#[derive(Clone, Debug)]
pub struct Ring<T> {
    buf: Vec<T>,
    cap: usize,
    next: usize,
    total: u64,
}

impl<T: Clone> Ring<T> {
    pub fn new(cap: usize) -> Self {
        Ring {
            buf: Vec::with_capacity(cap),
            cap,
            next: 0,
            total: 0,
        }
    }

    #[inline]
    pub fn push(&mut self, v: T) {
        if self.buf.len() < self.cap {
            self.buf.push(v);
        } else {
            self.buf[self.next] = v;
        }
        self.next = (self.next + 1) % self.cap;
        self.total += 1;
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        let split = if self.buf.len() < self.cap {
            0
        } else {
            self.next
        };
        self.buf[split..].iter().chain(self.buf[..split].iter())
    }

    pub fn find_recent_mut(&mut self, depth: usize, pred: impl Fn(&T) -> bool) -> Option<&mut T> {
        let len = self.buf.len();
        let mut idx = None;
        for back in 1..=depth.min(len) {
            let i = (self.next + self.cap - back) % self.cap;
            if i < len && pred(&self.buf[i]) {
                idx = Some(i);
                break;
            }
        }
        idx.map(move |i| &mut self.buf[i])
    }

    pub fn to_vec(&self) -> Vec<T> {
        self.iter().cloned().collect()
    }
}

#[derive(Clone, Debug)]
pub struct Hist {
    buckets: [u32; 256],
    count: u64,
    sum_ns: u64,
    max_ns: u64,
}

impl Default for Hist {
    fn default() -> Self {
        Hist {
            buckets: [0; 256],
            count: 0,
            sum_ns: 0,
            max_ns: 0,
        }
    }
}

impl Hist {
    #[inline]
    fn bucket(ns: u64) -> usize {
        let us = ns / 1000;
        if us < 8 {
            return us as usize;
        }
        let e = 63 - us.leading_zeros() as u64;
        let sub = (us >> (e - 3)) & 7;
        (((e - 2) * 8 + sub) as usize).min(255)
    }

    fn bucket_upper_ns(b: usize) -> u64 {
        if b < 8 {
            return (b as u64 + 1) * 1000;
        }
        let e = (b / 8) as u64 + 2;
        let sub = (b % 8) as u64;
        ((8 + sub + 1) << (e - 3)) * 1000
    }

    #[inline]
    pub fn add(&mut self, ns: u64) {
        self.buckets[Self::bucket(ns)] += 1;
        self.count += 1;
        self.sum_ns += ns;
        self.max_ns = self.max_ns.max(ns);
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    pub fn max_ns(&self) -> u64 {
        self.max_ns
    }

    pub fn mean_ns(&self) -> u64 {
        self.sum_ns.checked_div(self.count).unwrap_or(0)
    }

    pub fn quantile_ns(&self, p: f64) -> u64 {
        if self.count == 0 {
            return 0;
        }
        let want = ((self.count as f64 * p).ceil() as u64).clamp(1, self.count);
        let mut seen = 0u64;
        for (b, &n) in self.buckets.iter().enumerate() {
            seen += n as u64;
            if seen >= want {
                return Self::bucket_upper_ns(b).min(self.max_ns.max(1000));
            }
        }
        self.max_ns
    }
}

pub fn quantile(samples: &mut [u64], p: f64) -> u64 {
    if samples.is_empty() {
        return 0;
    }
    samples.sort_unstable();
    let k = ((samples.len() as f64 * p).ceil() as usize).clamp(1, samples.len());
    samples[k - 1]
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Summary {
    pub n: u64,
    pub mean_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
}

impl Summary {
    pub fn of(mut samples: Vec<u64>) -> Summary {
        if samples.is_empty() {
            return Summary::default();
        }
        let n = samples.len() as u64;
        let mean = samples.iter().sum::<u64>() as f64 / n as f64;
        let ms = |v: u64| (v as f64 / 1e6 * 10_000.0).round() / 10_000.0;
        Summary {
            n,
            mean_ms: (mean / 1e6 * 10_000.0).round() / 10_000.0,
            p50_ms: ms(quantile(&mut samples, 0.50)),
            p95_ms: ms(quantile(&mut samples, 0.95)),
            p99_ms: ms(quantile(&mut samples, 0.99)),
            max_ms: ms(*samples.last().unwrap_or(&0)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_the_target_before_submission_is_not_a_gpu_delay() {
        let mut frame = FrameRec {
            target_vblank: 100,
            t_scheduled: 80,
            t_latch: 105,
            t_submitted: 106,
            t_gpu_done: 107,
            ..FrameRec::default()
        };
        assert_eq!(frame.miss_reason(10), MissReason::CpuLate);
        frame.t_latch = 80;
        frame.t_submitted = 95;
        assert_eq!(frame.miss_reason(10), MissReason::CpuLate);
        frame.t_submitted = 90;
        assert_eq!(frame.miss_reason(10), MissReason::GpuLate);
        frame.t_gpu_done = 100;
        assert_eq!(frame.miss_reason(10), MissReason::KernelLate);
    }

    #[test]
    fn ring_overwrites_the_oldest() {
        let mut r = Ring::new(4);
        for v in 0..10u32 {
            r.push(v);
        }
        assert_eq!(r.to_vec(), vec![6, 7, 8, 9]);
        assert_eq!(r.total(), 10);
        *r.find_recent_mut(4, |&v| v == 7).unwrap() = 70;
        assert_eq!(r.to_vec(), vec![6, 70, 8, 9]);
        assert!(
            r.find_recent_mut(2, |&v| v == 6).is_none(),
            "beyond the search depth"
        );
        let mut short = Ring::new(8);
        short.push(1u32);
        short.push(2);
        assert_eq!(short.to_vec(), vec![1, 2]);
        assert_eq!(*short.find_recent_mut(8, |&v| v == 1).unwrap(), 1);
    }

    #[test]
    fn histogram_quantiles_are_within_an_eighth() {
        let mut h = Hist::default();
        for us in 1..=10_000u64 {
            h.add(us * 1000);
        }
        for p in [0.5, 0.95, 0.99] {
            let exact = (10_000.0 * p) as u64 * 1000;
            let got = h.quantile_ns(p);
            assert!(
                got >= exact && got as f64 <= exact as f64 * 1.13,
                "p{p}: {got} vs {exact}"
            );
        }
        assert_eq!(h.count(), 10_000);
        assert_eq!(h.max_ns(), 10_000_000);
    }

    #[test]
    fn histogram_buckets_are_monotonic() {
        let mut last = 0;
        for us in [
            0u64, 1, 7, 8, 9, 15, 16, 100, 1_000, 16_667, 1_000_000, 10_000_000,
        ] {
            let b = Hist::bucket(us * 1000);
            assert!(b >= last, "{us} µs");
            assert!(
                Hist::bucket_upper_ns(b) >= us * 1000,
                "{us} µs: upper bound"
            );
            last = b;
        }
    }

    #[test]
    fn exact_quantile_is_nearest_rank() {
        let mut v: Vec<u64> = (1..=100).collect();
        assert_eq!(quantile(&mut v, 0.95), 95);
        assert_eq!(quantile(&mut v, 0.5), 50);
        assert_eq!(quantile(&mut v, 1.0), 100);
        assert_eq!(quantile(&mut [], 0.5), 0);
    }
}
