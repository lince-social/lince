//! Fit only four complete cycles. Compare the proposal on the remaining
//! six as well as on the full trace. Both simulations start with independent
//! state. A camera or a display is never part of this calculation.
use super::{COMPARE_EDGES, COMPARE_TOLERANCE_NS, Cause, Circuit, Comparison, LOWER, Lamps, Level};
use lince_ailuros_project::session::sha256_hex;

const FIT: usize = 8;
const MS: u64 = 1_000_000;

fn rounded_halves(edges: &[u64]) -> Result<[u64; 2], String> {
    if edges.len() < FIT {
        return Err("The solver did not deliver four complete cycles".into());
    }
    let mut totals = [0u64; 2];
    let mut previous = 0;
    for (i, &edge) in edges.iter().take(FIT).enumerate() {
        if edge <= previous {
            return Err("The circuit delivered unordered crossings".into());
        }
        totals[i % 2] += edge - previous;
        previous = edge;
    }
    Ok(totals.map(|n| ((n + 2 * MS) / (4 * MS)) * MS))
}

impl Comparison {
    pub(super) fn measure(c: Circuit, half: u64, inputs: String) -> Result<Self, String> {
        let exact = c.half_ns();
        if !(1e6..=60e9).contains(&exact) || !(MS..=60_000 * MS).contains(&half) {
            return Err("Compare a half-period from 1 ms through 60 s.".into());
        }
        let target = (exact * (COMPARE_EDGES as f64 + 0.5)).ceil() as u64;
        let (mut group, mut trigger) = c.group(LOWER, true, 13)?;
        let reference = trigger
            .run_to(&mut group, target)
            .map_err(|e| format!("Circuit comparison stopped · {e:?}"))?;
        let mut circuit_ns = Vec::new();
        for (i, edge) in reference.edges.iter().enumerate() {
            let want = if i % 2 == 0 { Level::Low } else { Level::High };
            if edge.cause != Cause::Crossing || edge.output != Some(want) {
                return Err(format!("Unexpected trigger transition at edge {}", i + 1));
            }
            circuit_ns.push(edge.at_ns);
        }
        if circuit_ns.len() != COMPARE_EDGES {
            return Err(format!(
                "Expected {COMPARE_EDGES} alternating edges, got {}",
                circuit_ns.len()
            ));
        }
        let fitted_ns = rounded_halves(&circuit_ns)?;
        let mut timed = Lamps::new(c);
        timed.half_ns = half;
        let lamp = timed.add_timed(0);
        let mut timer_ns = Vec::with_capacity(COMPARE_EDGES);
        for i in 1..=COMPARE_EDGES {
            let deadline = timed.due(lamp).ok_or("Missing timer edge")?;
            if timed.advance(deadline)? != 1
                || timed.on(lamp) != Some(i % 2 == 0)
                || timed.solvers() != 0
                || timed.steps() != 0
            {
                return Err(format!("Unexpected timed transition at edge {i}"));
            }
            timer_ns.push(deadline);
        }
        // Verify the explicit power-loss policy separately. The synthetic
        // timer's off-and-reset contract says nothing about residual charge.
        let cut = timer_ns[COMPARE_EDGES - 1] + half / 2;
        timed.cut(lamp, cut)?;
        let off = timed.on(lamp) == Some(false)
            && timed.due(lamp).is_none()
            && timed.advance(cut + half)? == 0;
        let restored = cut + half;
        timed.restore(lamp, restored)?;
        let reset = off
            && timed.on(lamp) == Some(true)
            && timed.due(lamp) == Some(restored + half)
            && timed.advance(restored + half)? == 1
            && timed.on(lamp) == Some(false)
            && timed.solvers() == 0;
        let worst_ns = circuit_ns
            .iter()
            .zip(&timer_ns)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0) as f64;
        let passed = fitted_ns == [half; 2] && reset && worst_ns <= COMPARE_TOLERANCE_NS;
        let result = Self {
            digest: sha256_hex(inputs.as_bytes()),
            inputs,
            edges: circuit_ns.len(),
            circuit_ns,
            timer_ns,
            fitted_ns,
            reset,
            worst_ns,
            passed,
            accepted: false,
        };
        result.review()?;
        Ok(result)
    }

    /// Check the saved evidence arithmetically, even on a recipient without a solver.
    pub(super) fn review(&self) -> Result<(), String> {
        let valid = |trace: &[u64]| {
            trace.len() == COMPARE_EDGES
                && trace[0] > 0
                && trace.windows(2).all(|p| p[1] > p[0])
                && trace[COMPARE_EDGES - 1] <= 1_230_000 * MS
        };
        if self.digest != sha256_hex(self.inputs.as_bytes())
            || self.edges != COMPARE_EDGES
            || !valid(&self.circuit_ns)
            || !valid(&self.timer_ns)
            || self.fitted_ns != rounded_halves(&self.circuit_ns)?
        {
            return Err("Invalid lamp comparison, timing inputs or fit".into());
        }
        let half = self.timer_ns[0];
        let worst = self
            .circuit_ns
            .iter()
            .zip(&self.timer_ns)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or_default() as f64;
        if self
            .timer_ns
            .iter()
            .enumerate()
            .any(|(i, t)| *t != (i + 1) as u64 * half)
            || worst != self.worst_ns
            || self.passed
                != (self.fitted_ns == [half; 2] && self.reset && worst <= COMPARE_TOLERANCE_NS)
            || (self.accepted && !self.passed)
        {
            return Err("Saved lamp verdict disagrees with its trace".into());
        }
        Ok(())
    }

    pub(crate) fn summary(&self) -> String {
        let held = self
            .circuit_ns
            .iter()
            .zip(&self.timer_ns)
            .skip(FIT)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or_default();
        format!(
            "{} · four fit cycles · {} ms on · {} ms off · six held-out cycles · worst {:.3} ms · all {} edges {:.3} ms · through {:.3} s · power reset {} · {}",
            if self.passed { "passed" } else { "failed" },
            self.fitted_ns[0] / MS,
            self.fitted_ns[1] / MS,
            held as f64 / 1e6,
            self.edges,
            self.worst_ns / 1e6,
            self.circuit_ns.last().copied().unwrap_or_default() as f64 / 1e9,
            if self.reset { "passed" } else { "failed" },
            if self.accepted {
                "accepted for light timing only"
            } else {
                "awaiting decision"
            }
        )
    }
}

impl Lamps {
    pub(crate) fn propose(&mut self) -> Result<String, String> {
        self.fresh()?;
        self.refuse_without_solver()?;
        let trial = Comparison::measure(self.circuit, self.half_ns, self.inputs_of_room())?;
        let said = trial.summary();
        self.proposal = Some(trial);
        Ok(said)
    }

    pub(crate) fn accept_proposal(&mut self) -> Result<String, String> {
        self.fresh()?;
        let inputs = self.inputs_of_room();
        let trial = self
            .proposal
            .as_mut()
            .ok_or("Compare the sheet light first")?;
        trial.review()?;
        if !trial.passed || trial.inputs != inputs {
            return Err("The proposed timer has no passing comparison for this circuit".into());
        }
        trial.accepted = true;
        let report = trial.summary();
        for lamp in &mut self.lamps {
            if lamp.fork.is_none() {
                lamp.comparison = Some(trial.clone())
            }
        }
        Ok(report)
    }
    pub(crate) fn timing_basis(&self) -> Option<String> {
        self.basis_at(None)
    }

    pub(crate) fn basis_at(&self, index: Option<usize>) -> Option<String> {
        self.fresh().ok()?;
        let p = if let Some(i) = index {
            let lamp = self.lamps.get(i)?;
            if lamp.replay.is_some() || lamp.assumed {
                return None;
            }
            lamp.comparison
                .as_ref()
                .filter(|c| c.inputs == self.inputs(i))?
        } else {
            self.proposal
                .as_ref()
                .filter(|p| p.inputs == self.inputs_of_room())?
        };
        if !p.accepted || !p.passed {
            return None;
        }
        Some(format!(
            "validated for light timing only · {} · 2 ms maximum error · inputs {}",
            p.summary(),
            p.digest
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_before_placing_carries_only_the_accepted_inputs() {
        let mut lamps = Lamps::new(Circuit::BLINK);
        let report = lamps.propose().unwrap();
        assert!(report.contains("500 ms on · 500 ms off"), "{report}");
        assert!(lamps.timing_basis().is_none());
        lamps.accept_proposal().unwrap();
        assert!(lamps.timing_basis().is_some());
        let n = lamps.add_timed(0);
        assert_eq!(lamps.solvers(), 0);
        assert!(lamps.fork_text(n).contains("accepted"));
        let proof = lamps.proposal.clone().unwrap();
        assert_eq!(proof.circuit_ns.len(), 20);
        assert_eq!(proof.fitted_ns, [500 * MS; 2]);
        let mut edited = proof.clone();
        edited.circuit_ns[17] += 3 * MS;
        assert!(edited.review().is_err());
        assert_eq!(rounded_halves(&edited.circuit_ns).unwrap(), proof.fitted_ns);
        let mut changed = Lamps::new(Circuit {
            r1_ohms: Circuit::BLINK.r1_ohms * 2.,
            ..Circuit::BLINK
        });
        changed.proposal = Some(proof);
        assert!(changed.accept_proposal().is_err());
        assert!(
            changed
                .propose()
                .unwrap()
                .contains("1000 ms on · 1000 ms off")
        );
    }
}
