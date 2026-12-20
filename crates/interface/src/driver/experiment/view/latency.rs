//! From an accepted input to the reading presented on screen (Workbench, "For the small knob
//! circuit target a 95th percentile below 100 ms from accepted input to a visibly updated reading
//! over 100 changes on a recorded reference machine").
//!
//! - **Accepted.** Each input the builder gives the run ([`super::clock::Run`]) is noted with the
//!   wall instant the clock accepted it.
//! - **Drawn.** The bench reads its meter again after the input and writes the reading: every
//!   input accepted before that reading is now in it. The bench then asks the Stage when an output
//!   showing the bench presents that transaction (`World::watch_presentation`).
//! - **Presented.** Only a real presentation whose frame covers that update
//!   supplies its time. A superseded reading or missing flip is not a sample.
//! - **Compared.** The 95th percentile is the sorted latency at rank `ceil(0.95 × n)`, counted from
//!   one (Performance, "For latency use the sorted observation at rank `ceil(0.95 × n)` starting at
//!   one"). Fewer than [`CHANGES`] changes leave the question open; a percentile at or above
//!   [`TARGET_NS`] is refused. Every raw latency is kept.
//!
//! The figure counts only on a recorded reference machine: the timing case
//! (`ailuros-bench-timing.case`) takes its `cost` marks so the run states the installation it was
//! measured on, and the measurement itself is a trial (`Trials.lingua`). The deterministic tests
//! here check the arithmetic and the refusal, never a machine's speed.

/// The target: a 95th percentile below 100 ms.
pub(crate) const TARGET_NS: u64 = 100_000_000;
/// The changes the target is measured over.
pub(crate) const CHANGES: usize = 100;

// Preserve every sample in a normal trial, including bursts. Keep the
// desktop bounded even if a hidden bench never flips or runs indefinitely.
const MAX_IN_FLIGHT: usize = 32;
const MAX_OBSERVATIONS: usize = 4096;

/// Accepted inputs on their way to a presented reading, and the latencies measured so far.
#[derive(Debug, Default)]
pub(crate) struct Latency {
    /// Accepted, wall ns, not yet in a reading written to the screen.
    waiting: Option<u64>,
    /// Accepted time, written time and the identity of the reading on its way to the output.
    drawn: Vec<(u64, u64, u64)>,
    superseded: usize,
    overflow: bool,
    /// Every latency measured, ns, in the order the inputs were accepted.
    samples: Vec<u64>,
}

impl Latency {
    /// An input the clock accepted at wall instant `at`.
    pub(crate) fn accepted(&mut self, at: u64) {
        if self.waiting.replace(at).is_some() {
            self.superseded += 1;
        }
        crate::driver::ailuros_project::workload::meter::accepted(at);
    }

    /// Only the last accepted change can have a distinct visible reading.
    pub(super) fn pending(&self) -> Option<u64> {
        self.waiting
    }

    /// A reading has one identity, even if several inputs contributed to
    /// it. Only its last input has a separately visible answer.
    pub(crate) fn drawn(&mut self, at: u64) -> Option<u64> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let accepted = self.waiting.take()?;
        if self.drawn.len() == MAX_IN_FLIGHT {
            self.drawn.remove(0);
            self.superseded += 1;
        }
        let stamp = NEXT.fetch_add(1, Ordering::Relaxed);
        self.drawn.push((accepted, at, stamp));
        Some(stamp)
    }

    /// A later update may still be in flight. Do not credit it with an
    /// earlier frame, or turn an intervening pacing tick into a result.
    pub(crate) fn presented(&mut self, stamp: u64, time: u64) {
        let Some(i) = self.drawn.iter().position(|&(_, _, id)| id == stamp) else {
            return;
        };
        let (accepted, written, _) = self.drawn[i];
        if time < written || written < accepted {
            return;
        }
        self.superseded += i;
        self.drawn.drain(..=i);
        if self.samples.len() < MAX_OBSERVATIONS {
            self.samples.push(time - accepted);
        } else {
            self.overflow = true;
        }
        crate::driver::ailuros_project::workload::meter::presented(accepted, written, time);
    }

    /// The raw latencies, ns, in input order.
    #[cfg(test)]
    pub(crate) fn samples(&self) -> &[u64] {
        &self.samples
    }

    /// The 95th percentile: the sorted latency at rank `ceil(0.95 × n)` from one, with that rank
    /// and `n`. `None` before any measurement.
    pub(crate) fn p95(&self) -> Option<(u64, usize, usize)> {
        let n = self.samples.len();
        if n == 0 {
            return None;
        }
        let mut sorted = self.samples.clone();
        sorted.sort_unstable();
        let rank = (n * 95).div_ceil(100).max(1);
        Some((sorted[rank - 1], rank, n))
    }

    /// The verdict on the target: `Ok` with the figures when at least [`CHANGES`] changes were
    /// measured and the 95th percentile is below [`TARGET_NS`]; else `Err` with why it is open or
    /// refused.
    pub(crate) fn verdict(&self) -> Result<String, String> {
        let Some((p95, rank, n)) = self.p95() else {
            return Err(format!(
                "open: no change measured yet; the target needs {CHANGES} changes"
            ));
        };
        let worst = self.samples.iter().copied().max().unwrap_or(0);
        let figures = format!(
            "{n} change(s) from accepted input to presented reading · p95 {} (rank {rank} of {n}) · \
             worst {}",
            ms(p95),
            ms(worst)
        );
        if self.overflow {
            return Err(format!("{figures} · open: the sample buffer filled"));
        }
        if self.waiting.is_some() || !self.drawn.is_empty() {
            return Err(format!("{figures} · open: waiting for a presentation"));
        }
        if self.superseded != 0 {
            return Err(format!("{figures} · {} superseded reading(s)", self.superseded));
        }
        if p95 >= TARGET_NS {
            return Err(format!(
                "{figures} · refused: over the {} target",
                ms(TARGET_NS)
            ));
        }
        if n < CHANGES {
            return Err(format!(
                "{figures} · open: {n} of the {CHANGES} changes the target is measured over"
            ));
        }
        Ok(format!("{figures} · within the {} target", ms(TARGET_NS)))
    }

    /// The verdict in one line, with the inputs still on their way.
    pub(crate) fn line(&self) -> String {
        let verdict = match self.verdict() {
            Ok(text) | Err(text) => text,
        };
        let pending = usize::from(self.waiting.is_some()) + self.drawn.len();
        if pending == 0 {
            verdict
        } else {
            format!("{verdict} · {pending} input(s) awaiting a presented reading")
        }
    }
}

/// Nanoseconds as milliseconds, to the microsecond.
pub(crate) fn ms(ns: u64) -> String {
    format!("{}.{:03} ms", ns / 1_000_000, ns % 1_000_000 / 1_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    #[test]
    fn missing_or_superseded_frames_keep_a_complete_sample_set_open() {
        let mut latency = Latency::default();
        for t in 0..CHANGES as u64 {
            latency.accepted(t);
            let stamp = latency.drawn(t).unwrap();
            latency.presented(stamp, t);
        }
        assert!(latency.verdict().is_ok());
        let mut last = 0;
        for t in 200..400 {
            latency.accepted(t);
            last = latency.drawn(t).unwrap();
            assert!(latency.drawn.len() <= MAX_IN_FLIGHT);
        }
        assert!(latency.verdict().is_err());
        latency.presented(last, 400);
        assert!(latency.verdict().unwrap_err().contains("199 superseded"));
    }

    /// Workbench, "target a 95th percentile below 100 ms from accepted input to a visibly updated
    /// reading over 100 changes": the rank, the presentation instant and the refusal, by hand.
    #[test]
    fn the_95th_percentile_is_taken_at_its_rank_and_refused_over_the_target() {
        let mut latency = Latency::default();
        assert!(latency.verdict().unwrap_err().starts_with("open: no change"));

        // A pacing vblank before the write cannot predict whether a
        // frame makes its deadline. Only the confirmed flip at 23 ms counts.
        latency.accepted(0);
        let first = latency.drawn(10 * MS).unwrap();
        latency.presented(first, 5 * MS);
        assert!(latency.samples().is_empty());
        latency.presented(first, 23 * MS);
        latency.accepted(30 * MS);
        let second = latency.drawn(31 * MS).unwrap();
        latency.presented(first, 35 * MS);
        assert_eq!(latency.samples(), &[23 * MS]);
        latency.presented(second, 37 * MS);
        assert_eq!(latency.samples(), &[23 * MS, 7 * MS]);
        latency.accepted(40 * MS);
        assert!(latency.line().ends_with("1 input(s) awaiting a presented reading"));
        latency.presented(second, 41 * MS);
        assert_eq!(latency.samples().len(), 2, "an input not drawn is not measured");

        // 100 changes: 1 ms to 100 ms. Rank ceil(0.95 × 100) = 95: 95 ms, below the target.
        let mut latency = Latency::default();
        for k in 1..=100u64 {
            latency.accepted(k * 1000 * MS);
            let stamp = latency.drawn(k * 1000 * MS + k * MS).unwrap();
            latency.presented(stamp, k * 1000 * MS + k * MS);
        }
        assert_eq!(latency.p95(), Some((95 * MS, 95, 100)));
        let within = latency.verdict().expect("95 ms is below 100 ms");
        assert!(within.contains("p95 95.000 ms (rank 95 of 100)"), "{within}");
        assert!(within.contains("worst 100.000 ms"), "{within}");

        // Six more at 200 ms: n = 106, rank ceil(100.7) = 101, the sorted 101st is 200 ms.
        for k in 0..6u64 {
            let at = 500_000 * MS + k * 1000 * MS;
            latency.accepted(at);
            let stamp = latency.drawn(at + 200 * MS).unwrap();
            latency.presented(stamp, at + 200 * MS);
        }
        assert_eq!(latency.p95(), Some((200 * MS, 101, 106)));
        let refused = latency.verdict().expect_err("200 ms is over the target");
        assert!(refused.ends_with("refused: over the 100.000 ms target"), "{refused}");

        // Fewer than 100 changes, all fast: still open.
        let mut few = Latency::default();
        few.accepted(0);
        let stamp = few.drawn(MS).unwrap();
        few.presented(stamp, MS);
        let open = few.verdict().expect_err("one change answers nothing");
        assert!(open.ends_with("open: 1 of the 100 changes the target is measured over"), "{open}");
    }
}
