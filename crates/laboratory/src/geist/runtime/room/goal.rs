//! Score receiver measurements together with the exogenous cause of each
//! response. A successful dispatch by itself says nothing about the result.

use super::{Command, Event, MS, Room, Sample, Visit, Will, greeting};
use std::collections::BTreeSet;

impl Visit {
    fn sample_at(&self, at: u64) -> Option<&Sample> {
        self.samples
            .binary_search_by_key(&at, |s| s.at_ns)
            .ok()
            .map(|i| &self.samples[i])
    }

    fn flashed(&self, start: u64) -> bool {
        let Some((edges, end)) = greeting(start) else {
            return false;
        };
        if end > self.plan.end_ns || self.released.is_some_and(|s| s.at_ns < end) {
            return false;
        }
        let first = self.override_edges.partition_point(|&(t, _)| t < start);
        if self.override_edges.get(first..first + edges.len()) != Some(edges.as_slice()) {
            return false;
        }
        // Require four distinct visible pulses. Inspect intermediate power,
        // glow, manual edits and all edges through the end of the last low.
        let rises = self.driver_rises_ns.partition_point(|&t| t < start);
        let mut expected = [0; 4];
        for (i, (t, _)) in edges.iter().step_by(2).enumerate() {
            expected[i] = *t;
        }
        if self.driver_rises_ns.get(rises..rises + 4) != Some(expected.as_slice())
            || self
                .driver_rises_ns
                .get(rises + 4)
                .is_some_and(|&t| t < end)
            || !edges.iter().all(|&(t, _)| self.sample_at(t).is_some())
        {
            return false;
        }
        let first = self.samples.partition_point(|s| s.at_ns < start);
        self.samples[first..]
            .iter()
            .take_while(|s| s.at_ns < end)
            .all(|s| {
                let high = ((s.at_ns - start) / (100 * MS)).is_multiple_of(2);
                s.delivered == high && s.visible == high && (s.current_a > 0.0) == high
            })
    }

    fn response(&self) -> bool {
        let mut present = BTreeSet::new();
        let mut events = self.plan.events.as_slice();
        let mut impulses = self
            .log
            .iter()
            .filter_map(|r| match r.applied {
                Some(Command::Impulse(j)) if r.accepted => Some((r, j)),
                _ => None,
            })
            .peekable();
        let mut answered = false;
        while let Some(&(at, _)) = events.first() {
            let count = events.partition_point(|&(t, _)| t == at);
            let mut entered = false;
            let mut left = false;
            let mut pushed = 0.0;
            for &(_, event) in &events[..count] {
                match event {
                    Event::Enter(id) => entered |= present.insert(id),
                    Event::Exit(id) => left |= present.remove(&id),
                    Event::RightImpulse(j) => pushed += j,
                    _ => {}
                }
            }
            events = &events[count..];
            let Some((r, j)) = impulses.next_if(|(r, _)| r.at_ns == at) else {
                continue;
            };
            let Some(s) = self.sample_at(at) else {
                return false;
            };
            if j == 0.0 || r.measured != Some(s.left.rate) || r.natural == r.measured {
                return false;
            }
            match self.will {
                Will::Welcome if entered => {}
                Will::Shy if left && present.is_empty() => {}
                Will::Playful
                    if pushed != 0.0
                        && (s.left.rate - s.right.rate).abs() <= 0.001
                        && (s.left.angle - s.right.angle).abs() <= 0.001 => {}
                _ => return false,
            }
            answered = true;
        }
        answered && impulses.next().is_none()
    }
}

impl Room {
    pub fn goal_met(&self) -> bool {
        let v = &self.visit;
        let mut greetings = v
            .log
            .iter()
            .filter(|r| r.accepted && r.applied == Some(Command::Greet));
        match v.will {
            Will::Ordinary => v.log.is_empty() && v.override_edges.is_empty(),
            Will::Welcome => {
                v.response()
                    && greetings.next().is_some_and(|r| {
                        v.flashed(r.at_ns) && greetings.all(|r| v.flashed(r.at_ns))
                    })
            }
            Will::Shy | Will::Playful => v.response(),
            Will::Careful => self.synchronous && self.matched_cycles >= 3,
            Will::Communicating => {
                self.synchronous
                    && self.matched_cycles >= 3
                    && greetings.next().is_some_and(|r| {
                        v.sample_at(r.at_ns).is_some_and(|s| s.matched_cycles >= 3)
                            && v.flashed(r.at_ns)
                    })
                    && greetings.next().is_none()
            }
        }
    }
}
