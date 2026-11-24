//! A purpose-built planar engine for flat workspaces (`04d` §8 #7, the second fallback: "a
//! purpose-built planar solver for flat workspaces behind the same snapshot interface").
//!
//! In a flat workspace whose cards do not turn, every body is an axis-aligned box in the plane:
//! contact is the overlap of two intervals per axis and its normal is the axis of least overlap.
//! That is all the geometry; no general shape, no rotation, no manifold.
//!
//! ```text
//! step:
//!    integrate awake dynamic bodies: v += F/m·dt; v /= 1 + damping·dt; x' = x + v·dt
//!    kinematic bodies move to their target; fixed bodies stay
//!    broad phase: cells of a uniform grid, sorted by key; each awake body meets the bodies of
//!       the cells its box covers (sleeping and fixed ones included); a sleeping body that an
//!       awake one touches wakes
//!    contacts, in a fixed order: K passes of position correction along the axis of least
//!       overlap, shared by inverse mass; Coulomb friction on the tangential displacement
//!    v = (x' − x)/dt; x = x'
//!    sleep: a body slower than the sleep speed for half a second may sleep; an island (bodies
//!       joined by contacts this step) sleeps when all of it may
//! ```
//!
//! Deterministic: bodies by slot, contacts sorted, no clock, no hashing order.

/// What drives a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Dynamic,
    /// Moves to its target each step; pushes, is never pushed.
    Kinematic,
    /// Never moves.
    Fixed,
}

/// Passes of contact correction per step.
const ITERATIONS: usize = 4;
/// Time a body must stay slow before it may sleep, seconds.
const TIME_TO_SLEEP: f64 = 0.5;
const FRICTION: f64 = 0.3;
/// Penetration that existed before a step is recovered at most this fast, units per second (as
/// rapier's corrective velocity at `length_unit` 100): an overlap that a command created does not
/// throw the cards apart. Overlap made by the step's own motion is resolved at once.
const MAX_RECOVERY_SPEED: f64 = 300.0;

/// The planar engine.
#[derive(Clone, Debug)]
pub struct Plane {
    dt: f64,
    damping: f64,
    sleep_speed: f64,
    x: Vec<[f64; 2]>,
    v: Vec<[f64; 2]>,
    half: Vec<[f64; 2]>,
    inv_mass: Vec<f64>,
    mass: Vec<f64>,
    kind: Vec<Kind>,
    group: Vec<u32>,
    force: Vec<[f64; 2]>,
    target: Vec<Option<[f64; 2]>>,
    sleeping: Vec<bool>,
    still: Vec<f64>,
    alive: Vec<bool>,
    generation: Vec<u32>,
    free: Vec<u32>,
    // ── per step ──
    awake: Vec<u32>,
    x0: Vec<[f64; 2]>,
    cells: Vec<(i64, u32)>,
    contacts: Vec<(u32, u32)>,
    /// Per contact: the overlap along x and y that may remain after this step.
    allowed: Vec<[f64; 2]>,
    stamp: Vec<u32>,
    stamp_now: u32,
    island: Vec<u32>,
}

/// A body's handle: its slot and the slot's generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Handle {
    pub slot: u32,
    pub generation: u32,
}

#[inline]
fn key(cx: i64, cy: i64) -> i64 {
    (cx << 32) | ((cy as i32 as u32) ^ 0x8000_0000) as i64
}

fn find(parent: &mut [u32], mut a: u32) -> u32 {
    while parent[a as usize] != a {
        let p = parent[parent[a as usize] as usize];
        parent[a as usize] = p;
        a = p;
    }
    a
}

impl Plane {
    pub fn new(dt: f64, damping: f64, sleep_speed: f64) -> Plane {
        Plane {
            dt,
            damping,
            sleep_speed,
            x: Vec::new(),
            v: Vec::new(),
            half: Vec::new(),
            inv_mass: Vec::new(),
            mass: Vec::new(),
            kind: Vec::new(),
            group: Vec::new(),
            force: Vec::new(),
            target: Vec::new(),
            sleeping: Vec::new(),
            still: Vec::new(),
            alive: Vec::new(),
            generation: Vec::new(),
            free: Vec::new(),
            awake: Vec::new(),
            x0: Vec::new(),
            cells: Vec::new(),
            contacts: Vec::new(),
            allowed: Vec::new(),
            stamp: Vec::new(),
            stamp_now: 0,
            island: Vec::new(),
        }
    }

    pub fn set_damping(&mut self, damping: f64) {
        self.damping = damping;
    }

    pub fn set_sleep_speed(&mut self, speed: f64) {
        self.sleep_speed = speed;
    }

    fn ok(&self, h: Handle) -> bool {
        (h.slot as usize) < self.alive.len() && self.alive[h.slot as usize] && self.generation[h.slot as usize] == h.generation
    }

    /// A new body. Mass is its area (density one per unit²).
    pub fn insert(&mut self, pos: [f64; 2], half: [f64; 2], kind: Kind, group: u32, sleeping: bool) -> Handle {
        let mass = (4.0 * half[0] * half[1]).max(1e-9);
        let inv = if kind == Kind::Dynamic { 1.0 / mass } else { 0.0 };
        let slot = match self.free.pop() {
            Some(s) => {
                let i = s as usize;
                self.x[i] = pos;
                self.v[i] = [0.0; 2];
                self.half[i] = half;
                self.inv_mass[i] = inv;
                self.mass[i] = mass;
                self.kind[i] = kind;
                self.group[i] = group;
                self.force[i] = [0.0; 2];
                self.target[i] = None;
                self.sleeping[i] = sleeping;
                self.still[i] = 0.0;
                self.alive[i] = true;
                self.generation[i] = self.generation[i].wrapping_add(1);
                s
            }
            None => {
                self.x.push(pos);
                self.v.push([0.0; 2]);
                self.half.push(half);
                self.inv_mass.push(inv);
                self.mass.push(mass);
                self.kind.push(kind);
                self.group.push(group);
                self.force.push([0.0; 2]);
                self.target.push(None);
                self.sleeping.push(sleeping);
                self.still.push(0.0);
                self.alive.push(true);
                self.generation.push(0);
                self.stamp.push(0);
                (self.x.len() - 1) as u32
            }
        };
        Handle { slot, generation: self.generation[slot as usize] }
    }

    pub fn remove(&mut self, h: Handle) {
        if !self.ok(h) {
            return;
        }
        let i = h.slot as usize;
        // What touched it wakes, as when anything leaves a pile.
        self.wake_touching(i);
        self.alive[i] = false;
        self.free.push(h.slot);
    }

    fn wake_touching(&mut self, i: usize) {
        for j in 0..self.x.len() {
            if j != i && self.alive[j] && self.sleeping[j] && self.touching(i, j, 1.0) {
                self.sleeping[j] = false;
                self.still[j] = 0.0;
            }
        }
    }

    fn touching(&self, a: usize, b: usize, margin: f64) -> bool {
        (self.x[a][0] - self.x[b][0]).abs() < self.half[a][0] + self.half[b][0] + margin && (self.x[a][1] - self.x[b][1]).abs() < self.half[a][1] + self.half[b][1] + margin
    }

    pub fn position(&self, h: Handle) -> [f64; 2] {
        self.x[h.slot as usize]
    }

    pub fn velocity(&self, h: Handle) -> [f64; 2] {
        let i = h.slot as usize;
        if self.sleeping[i] || self.kind[i] == Kind::Fixed { [0.0; 2] } else { self.v[i] }
    }

    pub fn mass(&self, h: Handle) -> f64 {
        self.mass[h.slot as usize]
    }

    pub fn is_sleeping(&self, h: Handle) -> bool {
        self.sleeping[h.slot as usize]
    }

    pub fn is_fixed(&self, h: Handle) -> bool {
        self.kind[h.slot as usize] == Kind::Fixed
    }

    pub fn half(&self, h: Handle) -> [f64; 2] {
        self.half[h.slot as usize]
    }

    pub fn wake(&mut self, h: Handle) {
        if self.ok(h) && self.kind[h.slot as usize] != Kind::Fixed {
            self.sleeping[h.slot as usize] = false;
            self.still[h.slot as usize] = 0.0;
        }
    }

    /// Puts the body to sleep at once, at rest.
    pub fn sleep(&mut self, h: Handle) {
        let i = h.slot as usize;
        if self.kind[i] == Kind::Dynamic {
            self.sleeping[i] = true;
            self.v[i] = [0.0; 2];
        }
    }

    pub fn set_position(&mut self, h: Handle, p: [f64; 2], wake: bool) {
        self.x[h.slot as usize] = p;
        if wake {
            self.wake(h);
        }
    }

    pub fn set_velocity(&mut self, h: Handle, v: [f64; 2], wake: bool) {
        self.v[h.slot as usize] = v;
        if wake {
            self.wake(h);
        }
    }

    pub fn set_kind(&mut self, h: Handle, kind: Kind) {
        let i = h.slot as usize;
        self.kind[i] = kind;
        self.inv_mass[i] = if kind == Kind::Dynamic { 1.0 / self.mass[i] } else { 0.0 };
        if kind != Kind::Kinematic {
            self.target[i] = None;
        }
        if kind == Kind::Fixed {
            self.v[i] = [0.0; 2];
            self.sleeping[i] = false;
        } else {
            self.wake(h);
        }
    }

    /// A kinematic body's position at the end of the next step.
    pub fn set_target(&mut self, h: Handle, p: [f64; 2]) {
        self.target[h.slot as usize] = Some(p);
        self.wake(h);
    }

    pub fn set_half(&mut self, h: Handle, half: [f64; 2]) {
        let i = h.slot as usize;
        self.half[i] = half;
        self.mass[i] = (4.0 * half[0] * half[1]).max(1e-9);
        if self.kind[i] == Kind::Dynamic {
            self.inv_mass[i] = 1.0 / self.mass[i];
        }
        self.wake(h);
        self.wake_touching(i);
    }

    pub fn set_group(&mut self, h: Handle, group: u32) {
        self.group[h.slot as usize] = group;
        self.wake(h);
        self.wake_touching(h.slot as usize);
    }

    /// Adds a force for the next step. Without `wake`, a sleeping body ignores it.
    pub fn add_force(&mut self, h: Handle, f: [f64; 2], wake: bool) {
        let i = h.slot as usize;
        if self.kind[i] != Kind::Dynamic {
            return;
        }
        if wake {
            self.wake(h);
        }
        self.force[i][0] += f[0];
        self.force[i][1] += f[1];
    }

    pub fn reset_force(&mut self, h: Handle) {
        self.force[h.slot as usize] = [0.0; 2];
    }

    /// Awake bodies that move: dynamic and kinematic, by slot.
    pub fn awake_slots(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.x.len() as u32).filter(|&i| {
            let i = i as usize;
            self.alive[i] && !self.sleeping[i] && self.kind[i] != Kind::Fixed
        })
    }

    pub fn num_awake(&self) -> usize {
        self.awake_slots().count()
    }

    pub fn handle_of(&self, slot: u32) -> Handle {
        Handle { slot, generation: self.generation[slot as usize] }
    }

    /// Contacts of the last step.
    pub fn contact_count(&self) -> usize {
        self.contacts.len()
    }

    /// Whether two bodies may touch: not in one group, not both unmoved by contacts.
    #[inline]
    fn may_touch(&self, a: usize, b: usize) -> bool {
        let g = self.group[a];
        if g != 0 && g == self.group[b] {
            return false;
        }
        self.kind[a] == Kind::Dynamic || self.kind[b] == Kind::Dynamic
    }

    pub fn step(&mut self) {
        let n = self.x.len();
        let dt = self.dt;
        self.awake.clear();
        for i in 0..n {
            if self.alive[i] && !self.sleeping[i] && self.kind[i] != Kind::Fixed {
                self.awake.push(i as u32);
            }
        }
        self.x0.clear();
        self.x0.extend_from_slice(&self.x);
        // Integrate.
        let damp = 1.0 / (1.0 + self.damping * dt);
        for &a in &self.awake {
            let i = a as usize;
            match self.kind[i] {
                Kind::Dynamic => {
                    let im = self.inv_mass[i];
                    for k in 0..2 {
                        self.v[i][k] = (self.v[i][k] + self.force[i][k] * im * dt) * damp;
                        self.x[i][k] += self.v[i][k] * dt;
                    }
                }
                Kind::Kinematic => {
                    if let Some(t) = self.target[i].take() {
                        self.v[i] = [(t[0] - self.x[i][0]) / dt, (t[1] - self.x[i][1]) / dt];
                        self.x[i] = t;
                    } else {
                        self.v[i] = [0.0; 2];
                    }
                }
                Kind::Fixed => {}
            }
        }
        // Broad phase: every live body in the cells its box covers.
        let max_half = (0..n).filter(|&i| self.alive[i]).fold(1.0f64, |m, i| m.max(self.half[i][0]).max(self.half[i][1]));
        let cell = 2.0 * max_half;
        let inv = 1.0 / cell;
        self.cells.clear();
        for i in 0..n {
            if !self.alive[i] {
                continue;
            }
            let (lo, hi) = (
                [((self.x[i][0] - self.half[i][0]) * inv).floor() as i64, ((self.x[i][1] - self.half[i][1]) * inv).floor() as i64],
                [((self.x[i][0] + self.half[i][0]) * inv).floor() as i64, ((self.x[i][1] + self.half[i][1]) * inv).floor() as i64],
            );
            for cx in lo[0]..=hi[0] {
                for cy in lo[1]..=hi[1] {
                    self.cells.push((key(cx, cy), i as u32));
                }
            }
        }
        self.cells.sort_unstable();
        // Narrow phase: each awake body against what shares a cell with it.
        self.contacts.clear();
        let mut woke = Vec::new();
        for k in 0..self.awake.len() {
            let a = self.awake[k] as usize;
            self.stamp_now = self.stamp_now.wrapping_add(1);
            let (lo, hi) = (
                [((self.x[a][0] - self.half[a][0]) * inv).floor() as i64, ((self.x[a][1] - self.half[a][1]) * inv).floor() as i64],
                [((self.x[a][0] + self.half[a][0]) * inv).floor() as i64, ((self.x[a][1] + self.half[a][1]) * inv).floor() as i64],
            );
            for cx in lo[0]..=hi[0] {
                let from = self.cells.partition_point(|e| e.0 < key(cx, lo[1]));
                let to = self.cells.partition_point(|e| e.0 <= key(cx, hi[1]));
                for e in from..to {
                    let b = self.cells[e].1 as usize;
                    if b == a || self.stamp[b] == self.stamp_now {
                        continue;
                    }
                    self.stamp[b] = self.stamp_now;
                    let b_awake = !self.sleeping[b] && self.kind[b] != Kind::Fixed;
                    // A pair of two awake bodies is taken once, from the lower slot.
                    if b_awake && b < a {
                        continue;
                    }
                    if !self.may_touch(a, b) || !self.touching(a, b, 0.0) {
                        continue;
                    }
                    if self.sleeping[b] {
                        woke.push(b as u32);
                    }
                    self.contacts.push((a.min(b) as u32, a.max(b) as u32));
                }
            }
        }
        for b in woke {
            let i = b as usize;
            if self.sleeping[i] {
                self.sleeping[i] = false;
                self.still[i] = 0.0;
                self.v[i] = [0.0; 2];
            }
        }
        self.contacts.sort_unstable();
        self.contacts.dedup();
        // What overlap may remain: the part that existed before the step, less what may be
        // recovered in one step.
        let recover = MAX_RECOVERY_SPEED * dt;
        self.allowed.clear();
        for &(a, b) in &self.contacts {
            let (a, b) = (a as usize, b as usize);
            let ox0 = self.half[a][0] + self.half[b][0] - (self.x0[b][0] - self.x0[a][0]).abs();
            let oy0 = self.half[a][1] + self.half[b][1] - (self.x0[b][1] - self.x0[a][1]).abs();
            let before = ox0 > 0.0 && oy0 > 0.0;
            self.allowed.push(if before { [(ox0 - recover).max(0.0), (oy0 - recover).max(0.0)] } else { [0.0, 0.0] });
        }
        // Resolve, along the axis of least overlap, shared by inverse mass.
        for _ in 0..ITERATIONS {
            for c in 0..self.contacts.len() {
                let (a, b) = (self.contacts[c].0 as usize, self.contacts[c].1 as usize);
                let (wa, wb) = (self.inv_mass[a], self.inv_mass[b]);
                let w = wa + wb;
                if w <= 0.0 {
                    continue;
                }
                let d = [self.x[b][0] - self.x[a][0], self.x[b][1] - self.x[a][1]];
                let ox = self.half[a][0] + self.half[b][0] - d[0].abs();
                let oy = self.half[a][1] + self.half[b][1] - d[1].abs();
                if ox <= 0.0 || oy <= 0.0 {
                    continue;
                }
                let axis = if ox < oy || (ox == oy && d[0].abs() >= d[1].abs()) { 0 } else { 1 };
                let depth = [ox, oy][axis] - self.allowed[c][axis];
                if depth <= 0.0 {
                    continue;
                }
                let sign = if d[axis] > 0.0 || (d[axis] == 0.0 && a < b) { 1.0 } else { -1.0 };
                let (ca, cb) = (depth * wa / w, depth * wb / w);
                self.x[a][axis] -= sign * ca;
                self.x[b][axis] += sign * cb;
                // Friction: the tangential slip of this step, bounded by μ × the correction.
                let t = 1 - axis;
                let slip = (self.x[b][t] - self.x0[b][t]) - (self.x[a][t] - self.x0[a][t]);
                let limit = FRICTION * depth;
                let s = slip.clamp(-limit, limit);
                self.x[a][t] += s * wa / w;
                self.x[b][t] -= s * wb / w;
            }
        }
        // Velocities from the corrected motion; sleep.
        for &a in &self.awake {
            let i = a as usize;
            if self.kind[i] == Kind::Dynamic {
                self.v[i] = [(self.x[i][0] - self.x0[i][0]) / dt, (self.x[i][1] - self.x0[i][1]) / dt];
            }
        }
        for i in 0..n {
            if self.alive[i] && !self.sleeping[i] && self.kind[i] == Kind::Dynamic {
                let speed = (self.v[i][0] * self.v[i][0] + self.v[i][1] * self.v[i][1]).sqrt();
                self.still[i] = if speed < self.sleep_speed { self.still[i] + dt } else { 0.0 };
            }
        }
        // Islands: awake dynamic bodies joined by this step's contacts.
        self.island.clear();
        self.island.extend(0..n as u32);
        for &(a, b) in &self.contacts {
            let (a, b) = (a as usize, b as usize);
            if self.kind[a] == Kind::Dynamic && self.kind[b] == Kind::Dynamic {
                let (ra, rb) = (find(&mut self.island, a as u32), find(&mut self.island, b as u32));
                if ra != rb {
                    let (lo, hi) = (ra.min(rb), ra.max(rb));
                    self.island[hi as usize] = lo;
                }
            }
        }
        // An island may sleep when every member may; a kinematic body touching it keeps it awake.
        let mut restless = vec![false; n];
        for i in 0..n {
            if self.alive[i] && !self.sleeping[i] && self.kind[i] == Kind::Dynamic && self.still[i] < TIME_TO_SLEEP {
                let r = find(&mut self.island, i as u32) as usize;
                restless[r] = true;
            }
        }
        for &(a, b) in &self.contacts {
            for (k, other) in [(a as usize, b as usize), (b as usize, a as usize)] {
                if self.kind[k] == Kind::Kinematic && self.kind[other] == Kind::Dynamic && (self.v[k][0] != 0.0 || self.v[k][1] != 0.0) {
                    let r = find(&mut self.island, other as u32) as usize;
                    restless[r] = true;
                }
            }
        }
        for i in 0..n {
            if self.alive[i] && !self.sleeping[i] && self.kind[i] == Kind::Dynamic {
                let r = find(&mut self.island, i as u32) as usize;
                if !restless[r] {
                    self.sleeping[i] = true;
                    self.v[i] = [0.0; 2];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane() -> Plane {
        Plane::new(1.0 / 120.0, 4.0, 2.0)
    }

    #[test]
    fn overlapping_boxes_separate_along_the_shallow_axis() {
        let mut p = plane();
        let a = p.insert([0.0, 0.0], [140.0, 56.0], Kind::Dynamic, 0, false);
        let b = p.insert([200.0, 10.0], [140.0, 56.0], Kind::Dynamic, 0, false);
        // An overlap of 80 that a command made is recovered at 300 units/s: gone in 32 steps.
        for _ in 0..120 {
            p.step();
        }
        let (pa, pb) = (p.position(a), p.position(b));
        assert!(pb[0] - pa[0] >= 280.0 - 1e-6, "{pa:?} {pb:?}");
        assert!((pa[1] - 0.0).abs() < 1.0 && (pb[1] - 10.0).abs() < 1.0, "separated along x only");
    }

    #[test]
    fn one_group_never_collides_and_fixed_never_moves() {
        let mut p = plane();
        let a = p.insert([0.0, 0.0], [100.0, 50.0], Kind::Dynamic, 3, false);
        let b = p.insert([50.0, 0.0], [100.0, 50.0], Kind::Dynamic, 3, false);
        let f = p.insert([1_400.0, 0.0], [100.0, 50.0], Kind::Fixed, 0, false);
        let c = p.insert([1_300.0, 0.0], [100.0, 50.0], Kind::Dynamic, 0, false);
        for _ in 0..60 {
            p.step();
        }
        assert_eq!(p.position(a), [0.0, 0.0]);
        assert_eq!(p.position(b), [50.0, 0.0]);
        assert_eq!(p.position(f), [1_400.0, 0.0]);
        assert!(p.position(c)[0] <= 1_200.0 + 1e-6, "pushed out of the fixed box: {:?}", p.position(c));
    }

    #[test]
    fn a_kinematic_body_pushes_and_a_sleeping_body_wakes_only_when_touched() {
        let mut p = plane();
        let k = p.insert([-500.0, 0.0], [140.0, 56.0], Kind::Kinematic, 0, false);
        let near = p.insert([0.0, 0.0], [140.0, 56.0], Kind::Dynamic, 0, true);
        let far = p.insert([0.0, 1_000.0], [140.0, 56.0], Kind::Dynamic, 0, true);
        for s in 1..=60 {
            p.set_target(k, [-500.0 + s as f64 * 10.0, 0.0]);
            p.step();
            assert!(p.is_sleeping(far), "nothing touched the far card");
        }
        assert!(p.position(near)[0] > 100.0 + 280.0 - 1.0, "{:?}", p.position(near));
    }

    #[test]
    fn a_lone_body_comes_to_rest_and_sleeps() {
        let mut p = plane();
        let a = p.insert([0.0, 0.0], [10.0, 10.0], Kind::Dynamic, 0, false);
        p.set_velocity(a, [300.0, 0.0], true);
        let mut steps = 0;
        while !p.is_sleeping(a) && steps < 1_000 {
            p.step();
            steps += 1;
        }
        // Damping 4/s: about 75 units of glide; then half a second still.
        assert!(steps < 240 && (p.position(a)[0] - 75.0).abs() < 5.0, "{steps} {:?}", p.position(a));
    }

    #[test]
    fn the_same_inputs_give_the_same_motion() {
        let run = || {
            let mut p = plane();
            let hs: Vec<Handle> = (0..50).map(|i| p.insert([(i % 7) as f64 * 150.0, (i / 7) as f64 * 60.0], [80.0, 40.0], Kind::Dynamic, 0, false)).collect();
            for s in 0..200 {
                for (i, h) in hs.iter().enumerate() {
                    let f = [((i * 31 + s) % 17) as f64 - 8.0, ((i * 13 + s) % 11) as f64 - 5.0];
                    let m = p.mass(*h);
                    p.add_force(*h, [f[0] * m * 50.0, f[1] * m * 50.0], false);
                }
                p.step();
                for h in &hs {
                    p.reset_force(*h);
                }
            }
            hs.iter().map(|h| p.position(*h).map(f64::to_bits)).collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }
}
