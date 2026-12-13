//! A rolling broad phase for a moving physical Area. The initial index is
//! paid once. Changes update two ordered keys per moving point. The query
//! includes both boundary positions and every moved point, even one that
//! crossed completely between observations.

use super::{Candidate, Change, Revisions, Selection, Slot, Status, Subject, Tracker, Volume};
use std::collections::{BTreeMap, BTreeSet};

fn key(x: f64) -> u64 {
    // Order every finite coordinate numerically and coalesce signed zeros.
    if x < 0.0 {
        !x.to_bits()
    } else {
        x.abs().to_bits() ^ (1 << 63)
    }
}

fn extent(volume: Volume) -> [f64; 2] {
    let frame = volume.frame;
    let half = frame.cos.abs() * (volume.half_m[0] + volume.margin_m)
        + frame.sin.abs() * (volume.half_m[1] + volume.margin_m);
    [frame.centre[0] - half, frame.centre[0] + half]
}

#[derive(Default)]
pub struct Index {
    tracker: Tracker,
    by_id: BTreeMap<Subject, Candidate>,
    by_x: BTreeSet<(u64, Subject)>,
    listed: BTreeSet<Subject>,
    /// First state before edits since the last committed geometry revision.
    changed: BTreeMap<Subject, Option<Candidate>>,
}

impl Index {
    pub fn tracker(&self) -> &Tracker {
        &self.tracker
    }

    pub fn upsert(&mut self, point: Candidate) -> Result<(), &'static str> {
        if !point.point_m.into_iter().all(f64::is_finite) {
            return Err("non-finite position");
        }
        let id = point.subject;
        let old = self.by_id.insert(id, point);
        if self.tracker.previous.is_some() {
            self.changed.entry(id).or_insert(old);
        }
        if let Some(previous) = old {
            self.by_x.remove(&(key(previous.point_m[0]), id));
        }
        self.by_x.insert((key(point.point_m[0]), id));
        if point.listed {
            self.listed.insert(id);
        } else {
            self.listed.remove(&id);
        }
        Ok(())
    }

    pub fn remove(&mut self, id: Subject) {
        if let Some(old) = self.by_id.remove(&id) {
            if self.tracker.previous.is_some() {
                self.changed.entry(id).or_insert(Some(old));
            }
            self.by_x.remove(&(key(old.point_m[0]), id));
            self.listed.remove(&id);
        }
    }

    pub fn update(
        &mut self,
        now: u64,
        revisions: Revisions,
        area: Volume,
        mode: Selection,
    ) -> Result<Vec<Change>, &'static str> {
        if !area.valid() {
            return Err("invalid volume");
        }
        let old = self.tracker.previous;
        if let Some((then, rev, last, selection)) = old {
            if now < then {
                return Err("geometry clock reversed");
            }
            if (rev, last, selection) == (revisions, area, mode) {
                if !self.changed.is_empty() {
                    return Err("edited geometry needs a new revision");
                }
                self.tracker.previous = Some((now, revisions, area, mode));
                self.tracker.visited = 0;
                return Ok(Vec::new());
            }
        }
        let previous = old.map_or(area, |p| p.2);
        let [left, right] = extent(area);
        let [a, b] = extent(previous);
        let min = (
            key(left.min(a)),
            Subject {
                id: 0,
                incarnation: 0,
            },
        );
        let max = (
            key(right.max(b)),
            Subject {
                id: u128::MAX,
                incarnation: u64::MAX,
            },
        );
        let mut ids = BTreeSet::new();
        let mut add = |id| {
            ids.insert(id);
            if ids.len() > 65_536 {
                Err("Area candidate budget")
            } else {
                Ok(())
            }
        };
        for &(_, id) in self.by_x.range(min..=max) {
            add(id)?;
        }
        if mode != Selection::Inside {
            for &id in &self.listed {
                add(id)?;
            }
        }
        for (&id, slot) in &self.tracker.slots {
            if slot.inside || slot.status == Status::Included {
                add(id)?;
            }
        }
        for &id in self.changed.keys() {
            add(id)?;
        }
        let candidates: Vec<_> = ids
            .into_iter()
            .filter_map(|id| self.by_id.get(&id).copied())
            .collect();

        // A point may have started outside the previous query, or the
        // boundary may have moved over a stationary point. Recover its
        // previous relative position unless this is a new incarnation.
        let mut seeded = Vec::new();
        for &point in &candidates {
            let id = point.subject;
            if old.is_none() || self.tracker.slots.contains_key(&id) {
                continue;
            }
            let Some(c) = self.changed.get(&id).copied().unwrap_or(Some(point)) else {
                continue;
            };
            self.tracker.slots.insert(
                id,
                Slot {
                    local: previous.local(c.point_m),
                    inside: false,
                    status: Status::Outside,
                    generation: 0,
                    listed: c.listed,
                    excluded: c.excluded,
                    permission: c.permission,
                },
            );
            seeded.push(id);
        }
        match self.tracker.update(now, revisions, area, mode, &candidates) {
            Ok(changes) => {
                self.changed.clear();
                Ok(changes)
            }
            Err(why) => {
                for id in seeded {
                    self.tracker.slots.remove(&id);
                }
                Err(why)
            }
        }
    }
}
