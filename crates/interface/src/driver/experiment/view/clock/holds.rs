//! A momentary input also promises a future release. Validate that
//! transition against changes to any other control of the same model.

use super::{Control, Live, Run, Time, Value};

impl Run {
    /// A queued release belongs to a specific placement and rest value.
    /// Never let a new control with the same display name consume it.
    pub(super) fn check_releases(&self, live: &Live) -> Result<(), String> {
        if self.authority.pending().next().is_none() {
            return Ok(());
        }
        let mut held = self.timed();
        for (_, release) in self.authority.pending() {
            let (name, (_, old)) = self
                .knobs
                .iter()
                .find(|(_, (id, _))| *id == release.domain)
                .ok_or("A scheduled control is gone. Reset bench run to start again.")?;
            let Some(c) = live
                .controls
                .iter()
                .find(|c| c.name == *name && c.retains(old))
            else {
                return Err(format!(
                    "{name} changed during a momentary press. Undo the edit or use Reset bench run."
                ));
            };
            if let Some(turn) = &c.turn {
                (turn.expand.0)(&held)
                    .map_err(|e| format!("{name} cannot stay pressed after this edit · {e}"))?;
                held.insert(name.clone(), release.value);
                (turn.expand.0)(&held)
                    .map_err(|e| format!("{name} cannot be released after this edit · {e}"))?;
            }
        }
        Ok(())
    }

    pub(super) fn allow_while_held(
        &self,
        c: &Control,
        value: Value,
        release: Option<(Time, Value)>,
    ) -> Result<(), String> {
        let Some(turn) = &c.turn else { return Ok(()) };
        let mut releases = Vec::new();
        for (stamp, event) in self.authority.pending() {
            if let Some((name, _)) = self
                .knobs
                .iter()
                .find(|(_, (domain, control))| *domain == event.domain && control.owner == c.owner)
            {
                releases.push((stamp.time, name, event.value));
            }
        }
        if releases.is_empty() {
            return Ok(());
        }
        if let Some((due, before)) = release {
            releases.push((due, &c.name, before));
            releases.sort_by_key(|(t, _, _)| *t);
        }
        let mut held = self.timed();
        held.insert(c.name.clone(), value);
        for (time, name, rest) in releases {
            held.insert(name.clone(), rest);
            (turn.expand.0)(&held).map_err(|e| {
                format!(
                    "{} would prevent releasing {name} at {time} ns · {e}",
                    c.name
                )
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::super::{
        circuit::Which,
        selected::{part_value_edit, typed_part_value},
    };
    use super::super::super::live::{
        Rewired,
        tests::{apply, divider, sense, values},
    };
    use super::super::{Run, SUPPLY_SETPOINT, TYPED};
    use super::{Live, Value};
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn a_press_survives_a_compatible_edit_and_releases_before_the_next_input() {
        let mut session = divider();
        let wall = Rc::new(Cell::new(0));
        let tick = wall.clone();
        let mut run = Run::new(Box::new(move || tick.get()));
        let first = Live::build(&session, Which::AsWired, &values()).unwrap();
        run.follow(&first, false);
        let name = SUPPLY_SETPOINT;
        run.apply(name, Value::Real(3.), TYPED).unwrap();
        run.momentary(name, Some(Value::Real(0.)), 100_000).unwrap();
        assert_eq!(run.setting(name), Some(Value::Real(0.)));
        assert!(run.status().contains("Supply setpoint 0 V"));

        wall.set(25_000);
        run.catch_up().unwrap();
        let (_, _, text) = typed_part_value(&session, "R2", "2000 Ω").unwrap();
        let change = part_value_edit(&session, "R2", &text).unwrap();
        apply(&mut session, change);
        let mut next = Live::build(&session, Which::AsWired, &values()).unwrap();
        assert!(matches!(next.carry(&first), Rewired::InPlace { .. }));
        run.follow(&next, true);
        next.observe(sense(&next, &session), None).unwrap();
        let meter = || next.meter().unwrap().unwrap();
        assert!(meter().abs() < 1e-9);
        assert_eq!(run.setting(name), Some(Value::Real(0.)));
        assert_eq!(run.authority.pending().count(), 1);
        wall.set(100_000);
        let new = run.apply(name, Value::Real(6.), TYPED).unwrap();
        assert_eq!(new.stamp.micro, 1);
        assert!((meter() - 4.).abs() < 1e-9);
        let events = run.authority.journal().collect::<Vec<_>>();
        let release = events[events.len() - 2];
        assert_eq!(release.stamp.time, 100_000);
        assert_eq!(release.value, Value::Real(3.));
        assert!(
            run.inputs(&next).is_err(),
            "one replay cannot mix revisions"
        );
    }

    #[test]
    fn changed_rest_cannot_receive_an_earlier_release() {
        let s = divider();
        let first = Live::build(&s, Which::AsDrawn, &values()).unwrap();
        let mut run = Run::new(Box::new(|| 0));
        run.follow(&first, false);
        run.momentary(SUPPLY_SETPOINT, Some(Value::Real(0.)), 100)
            .unwrap();
        let mut voltage = values();
        voltage.insert(super::super::super::live::SUPPLY_V.into(), 12.);
        let mut edited = Live::build(&s, Which::AsDrawn, &voltage).unwrap();
        assert!(matches!(edited.carry(&first), Rewired::InPlace { .. }));
        assert!(
            run.follow(&edited, true)
                .contains("during a momentary press")
        );
        assert!(run.transfer(&mut edited).is_err());
        assert!(run.authority.pending().next().is_some());
        run.reset(&edited);
        assert_eq!(run.setting(SUPPLY_SETPOINT), Some(Value::Real(12.)));
        assert!(run.authority.pending().next().is_none());
    }
}
