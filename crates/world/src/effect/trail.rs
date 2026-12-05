//! A sampled trail of supplied mesh instances. Lifetime and sampling use the
//! caller's clock. Render rows retire through the World's normal frame fence.
use crate::{
    math::DVec3,
    mesh::{MeshId, Meshes},
    world::{Object, ObjectId, ObjectKind, Pose, World},
};
use std::collections::VecDeque;
pub const MAX_SAMPLES: usize = 1024;
#[derive(Clone, Copy, Debug)]
pub struct TrailStyle {
    pub mesh: MeshId,
    pub material: u16,
    pub tint: u32,
    pub capacity: usize,
    pub lifetime_ns: u64,
    pub sample_ns: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Emitted,
    TooSoon,
    Full,
    Budget,
    Stale,
    Invalid,
}
pub struct Trail {
    style: TrailStyle,
    rows: VecDeque<(u64, ObjectId)>,
    last: Option<u64>,
    clock: u64,
}
impl Trail {
    pub fn new(style: TrailStyle) -> Option<Self> {
        if !(1..=MAX_SAMPLES).contains(&style.capacity)
            || style.lifetime_ns == 0
            || style.sample_ns == 0
        {
            return None;
        }
        Some(Self {
            style,
            rows: VecDeque::with_capacity(style.capacity),
            last: None,
            clock: 0,
        })
    }
    pub fn live(&self) -> usize {
        self.rows.len()
    }
    pub fn next_expiry(&self) -> Option<u64> {
        self.rows.front().map(|r| r.0)
    }
    pub fn expire(&mut self, now: u64, world: &mut World, serial: u64) {
        self.clock = self.clock.max(now);
        while self.rows.front().is_some_and(|r| r.0 <= self.clock) {
            if let Some((_, id)) = self.rows.pop_front() {
                world.remove(id, serial);
            }
        }
    }
    /// Applies a captured value to this occurrence only. Missing samples are never backfilled.
    pub fn sample(
        &mut self,
        now: u64,
        point: DVec3,
        budget: &mut usize,
        world: &mut World,
        meshes: &Meshes,
        serial: u64,
    ) -> Outcome {
        if now < self.clock {
            return Outcome::Stale;
        }
        self.expire(now, world, serial);
        let Some(end) = now.checked_add(self.style.lifetime_ns) else {
            return Outcome::Invalid;
        };
        if ![point.x, point.y, point.z].into_iter().all(f64::is_finite)
            || meshes.get(self.style.mesh).is_none()
        {
            return Outcome::Invalid;
        }
        if self.last.is_some_and(|n| now - n < self.style.sample_ns) {
            return Outcome::TooSoon;
        }
        if self.live() == self.style.capacity {
            return Outcome::Full;
        }
        if *budget == 0 {
            return Outcome::Budget;
        }
        let id = world.add(
            Object {
                kind: ObjectKind::ShaderMesh,
                pose: Pose::at(point),
                mesh: self.style.mesh,
                material: self.style.material,
                tint: self.style.tint,
                flags: 0,
                hidden: false,
            },
            meshes,
        );
        self.rows.push_back((end, id));
        self.last = Some(now);
        *budget -= 1;
        Outcome::Emitted
    }
    /// Call when detaching the occurrence or changing to an inactive representation.
    pub fn cancel(&mut self, world: &mut World, serial: u64) {
        for (_, id) in self.rows.drain(..) {
            world.remove(id, serial);
        }
        self.last = None;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_capacity_shared_budget_and_expiry_for_ten_occurrences() {
        let mut meshes = Meshes::default();
        let mesh = meshes.add_unit_box();
        let mut world = World::new();
        let style = TrailStyle {
            mesh,
            material: 0,
            tint: u32::MAX,
            capacity: 2,
            lifetime_ns: 20,
            sample_ns: 1,
        };
        let mut trails: Vec<_> = (0..10).map(|_| Trail::new(style).unwrap()).collect();
        let mut budget = 19;
        for now in 0..2 {
            for (i, t) in trails.iter_mut().enumerate() {
                let outcome = t.sample(
                    now,
                    DVec3::new(i as f64, 0., 0.),
                    &mut budget,
                    &mut world,
                    &meshes,
                    0,
                );
                assert_eq!(
                    outcome,
                    if now == 1 && i == 9 {
                        Outcome::Budget
                    } else {
                        Outcome::Emitted
                    }
                );
            }
        }
        assert_eq!(
            trails[0].sample(2, DVec3::ZERO, &mut budget, &mut world, &meshes, 0),
            Outcome::Full
        );
        for t in trails.iter_mut() {
            t.expire(21, &mut world, 1);
            assert_eq!(t.live(), 0);
        }
        world.frames_completed(1);
    }
}
