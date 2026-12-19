//! From an accepted input to the reading presented on screen (Workbench, "For the small knob
//! circuit target a 95th percentile below 100 ms from accepted input to a visibly updated reading
//! over 100 changes on a recorded reference machine").
//!
//! - **Accepted.** Each input the builder gives the run ([`super::clock::Run`]) is noted with the
//!   wall instant the clock accepted it.
//! - **Drawn.** The bench reads its meter again after the input and writes the reading: every
//!   input accepted before that reading is now in it. The bench then asks the Stage when an output
//!   showing the bench presents a frame (`World::request_frame`).
//! - **Presented.** The Stage answers with a vblank and its period. An answer at a vblank before
//!   the reading was written means the reading makes the next one; an answer at a later vblank is
//!   the flip that showed it. The latency is that instant minus the accepted one.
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

/// Accepted inputs on their way to a presented reading, and the latencies measured so far.
#[derive(Debug, Default)]
pub(crate) struct Latency {
    /// Accepted, wall ns, not yet in a reading written to the screen.
    waiting: Vec<u64>,
    /// In a reading written at the second wall instant, awaiting the frame that presents it.
    drawn: Vec<(u64, u64)>,
    /// Every latency measured, ns, in the order the inputs were accepted.
    samples: Vec<u64>,
}

impl Latency {
    /// An input the clock accepted at wall instant `at`.
    pub(crate) fn accepted(&mut self, at: u64) {
        self.waiting.push(at);
    }

    /// The bench wrote a reading at wall instant `at` that holds every input accepted so far.
    /// Whether a frame must be asked for: some input awaits its presentation.
    pub(crate) fn drawn(&mut self, at: u64) -> bool {
        self.drawn
            .extend(self.waiting.drain(..).map(|accepted| (accepted, at)));
        !self.drawn.is_empty()
    }

    /// An output showing the bench presented a frame at vblank `time`, one every `interval` ns.
    /// A reading written after `time` makes the next vblank; one written before it was shown at
    /// `time`. Whether a reading still awaits a frame (asked for again).
    pub(crate) fn presented(&mut self, time: u64, interval: u64) -> bool {
        let mut left = Vec::new();
        for (accepted, written) in self.drawn.drain(..) {
            let shown = if written <= time {
                time
            } else if interval > 0 {
                // The first vblank at or after the write: the reading cannot be shown sooner.
                time + (written - time).div_ceil(interval) * interval
            } else {
                left.push((accepted, written));
                continue;
            };
            self.samples.push(shown.saturating_sub(accepted));
        }
        self.drawn = left;
        !self.drawn.is_empty()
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
        let pending = self.waiting.len() + self.drawn.len();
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

    /// Workbench, "target a 95th percentile below 100 ms from accepted input to a visibly updated
    /// reading over 100 changes": the rank, the presentation instant and the refusal, by hand.
    #[test]
    fn the_95th_percentile_is_taken_at_its_rank_and_refused_over_the_target() {
        let mut latency = Latency::default();
        assert!(latency.verdict().unwrap_err().starts_with("open: no change"));

        // Accepted at 0, written at 10 ms; the Stage answers at once with the vblank at 5 ms and
        // a 16 ms period, so the reading makes the vblank at 21 ms.
        latency.accepted(0);
        assert!(latency.drawn(10 * MS), "a frame is asked for");
        assert!(!latency.presented(5 * MS, 16 * MS), "nothing left");
        // Accepted at 30 ms, written at 31 ms, shown by the flip at 37 ms: 7 ms.
        latency.accepted(30 * MS);
        latency.drawn(31 * MS);
        latency.presented(37 * MS, 16 * MS);
        assert_eq!(latency.samples(), &[21 * MS, 7 * MS]);
        // Not yet in a written reading: no frame is due for it.
        latency.accepted(40 * MS);
        assert!(latency.line().ends_with("1 input(s) awaiting a presented reading"));
        assert!(!latency.presented(41 * MS, 16 * MS));
        assert_eq!(latency.samples().len(), 2, "an input not drawn is not measured");

        // 100 changes: 1 ms to 100 ms. Rank ceil(0.95 × 100) = 95: 95 ms, below the target.
        let mut latency = Latency::default();
        for k in 1..=100u64 {
            latency.accepted(k * 1000 * MS);
            latency.drawn(k * 1000 * MS + k * MS);
            latency.presented(k * 1000 * MS + k * MS, 16 * MS);
        }
        assert_eq!(latency.p95(), Some((95 * MS, 95, 100)));
        let within = latency.verdict().expect("95 ms is below 100 ms");
        assert!(within.contains("p95 95.000 ms (rank 95 of 100)"), "{within}");
        assert!(within.contains("worst 100.000 ms"), "{within}");

        // Six more at 200 ms: n = 106, rank ceil(100.7) = 101, the sorted 101st is 200 ms.
        for k in 0..6u64 {
            let at = 500_000 * MS + k * 1000 * MS;
            latency.accepted(at);
            latency.drawn(at + 200 * MS);
            latency.presented(at + 200 * MS, 16 * MS);
        }
        assert_eq!(latency.p95(), Some((200 * MS, 101, 106)));
        let refused = latency.verdict().expect_err("200 ms is over the target");
        assert!(refused.ends_with("refused: over the 100.000 ms target"), "{refused}");

        // Fewer than 100 changes, all fast: still open.
        let mut few = Latency::default();
        few.accepted(0);
        few.drawn(MS);
        few.presented(MS, 16 * MS);
        let open = few.verdict().expect_err("one change answers nothing");
        assert!(open.ends_with("open: 1 of the 100 changes the target is measured over"), "{open}");
    }
}
