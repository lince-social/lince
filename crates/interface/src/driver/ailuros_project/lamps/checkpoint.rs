//! Validate the entire saved schedule before constructing any live timer or solver.
use super::{Circuit, LOWER, RoomCheckpoint, SavedModel, TRACE, UPPER};
use std::collections::BTreeSet;

pub(super) const MAX_GAP: u64 = 60_000_000_000;

pub(super) fn check_half(ns: f64) -> Result<(), String> {
    if !(1e6..=MAX_GAP as f64).contains(&ns) {
        return Err("Choose a lamp half-period from 1 ms through 60 s".into());
    }
    Ok(())
}

impl RoomCheckpoint {
    pub(super) fn validate(&self, circuit: Circuit, t0: u64) -> Result<(), String> {
        self.lens.validate()?;
        check_half(circuit.half_ns())?;
        if ![circuit.r1_ohms, circuit.c1_farads, circuit.r2_ohms]
            .iter()
            .all(|x| x.is_finite() && *x > 0.)
        {
            return Err("Invalid component values in the saved circuit".into());
        }
        if t0.checked_add(MAX_GAP).is_none() || self.at_ns.checked_add(MAX_GAP).is_none() {
            return Err("The checkpoint clock has no room for the next deadline".into());
        }
        let mut placements = BTreeSet::new();
        for (i, c) in self.copies.iter().enumerate() {
            c.lens.validate()?;
            let invalid = |why: &str| format!("Invalid saved copy {} · {why}", i + 1);
            if c.placement.is_empty() || !placements.insert(&c.placement) {
                return Err(invalid("missing or duplicate placement"));
            }
            if let Some(fork) = &c.fork {
                check_half(fork.circuit.half_ns())?;
                check_half(fork.half_ns as f64)?;
                if fork.circuit.c1_farads != circuit.c1_farads
                    || fork.circuit.r2_ohms != circuit.r2_ohms
                    || fork.revision.is_empty()
                    || fork.source.is_empty()
                {
                    return Err(invalid("the timing fork must retain C1 and R2"));
                }
            } else if c.assumed {
                return Err(invalid("missing assumed half-period"));
            }
            match c.model {
                SavedModel::Timed { remaining_ns } if !(1..=MAX_GAP).contains(&remaining_ns) => {
                    return Err(invalid("deadline outside the powered cycle"));
                }
                SavedModel::Detailed { sense_v, high }
                    if !(LOWER - 1e-5..=UPPER + 1e-5).contains(&sense_v) || high != c.on =>
                {
                    return Err(invalid("inconsistent capacitor or trigger state"));
                }
                SavedModel::Unpowered if c.on => return Err(invalid("lit without power")),
                _ => (),
            }
            if let Some((intervals, next)) = &c.replay
                && (!matches!(c.model, SavedModel::Timed { .. })
                    || intervals.len() >= TRACE
                    || *next >= intervals.len()
                    || intervals.iter().any(|d| !(1_000_000..=MAX_GAP).contains(d)))
            {
                return Err(invalid("invalid replay intervals or position"));
            }
            if let Some(k) = &c.comparison {
                k.review()?;
                if k.inputs == c.inputs
                    && k.accepted
                    && k.timer_ns[0]
                        != c.fork
                            .as_ref()
                            .map_or_else(|| super::rounded_half(&circuit), |f| f.half_ns)
                {
                    return Err(invalid("the accepted timer uses a different half-period"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Lamps, typed_fork};
    use super::*;
    #[test]
    fn restored_room_delivers_one_deadline_and_rejects_an_inconsistent_peer() {
        let mut room = Lamps::new(Circuit::BLINK);
        room.propose().unwrap();
        room.accept_proposal().unwrap();
        room.add_timed(0);
        room.add_timed(50_000_000);
        room.advance(1_100_000_000).unwrap();
        room.replay(0, true).unwrap();
        let entries = [("a".into(), 0, false), ("b".into(), 0, false)];
        let checkpoint = room
            .checkpoint(1_200_000_000, None, true, &entries)
            .unwrap();
        let restore = |saved: &RoomCheckpoint| {
            Lamps::from_checkpoint(Circuit::BLINK, saved, saved.at_ns, false, &|_| {
                Err("unexpected strip".into())
            })
        };
        let mut back = restore(&RoomCheckpoint::read(&checkpoint.write()).unwrap()).unwrap();
        assert!(back.timing_basis().is_some());
        assert_eq!(back.replaying(0), Some(true));
        assert_eq!(back.advance(1_500_000_000).unwrap(), 1);
        assert_eq!(back.advance(1_500_000_000).unwrap(), 0);
        assert_eq!(back.steps(), 0);
        assert_eq!(back.solvers(), 0);
        back.cut(1, 1_500_000_000).unwrap();
        assert_eq!(back.advance(1_550_000_000).unwrap(), 0);
        assert_eq!(back.live_timers(), 1);
        assert!(back.advance(1_499_999_999).is_err());
        assert!(typed_fork("0.01 Ω", Circuit::BLINK).is_err());
        let mut bad = checkpoint.clone();
        bad.copies[1].model = SavedModel::Timed { remaining_ns: 0 };
        assert!(restore(&bad).is_err());
        bad = checkpoint.clone();
        bad.copies[1].placement = "a".into();
        assert!(restore(&bad).is_err());
        bad = checkpoint;
        bad.copies[0].replay = Some((vec![0], 0));
        assert!(restore(&bad).is_err());
    }
}
