#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Dynamic,
    Kinematic,
    Fixed,
}

const ITERATIONS: usize = 4;
const TIME_TO_SLEEP: f64 = 0.5;
const MAX_RECOVERY_SPEED: f64 = 300.0;
pub const SLOP: f64 = 0.5;
const RECOVERY_RATE: f64 = 0.5;
const MAX_RECOVERY_AWAKE: f64 = 0.5;
const RECOVERY_PASSES: usize = 4;
const SKIN: f64 = 0.25;

#[derive(Clone, Debug)]
pub struct Plane {
    dt: f64,
    damping: f64,
    sleep_speed: f64,
    friction: f64,
    iterations: usize,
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
    recovering: Vec<f64>,
    extra_damping: Vec<f64>,
    growing: Vec<bool>,
    alive: Vec<bool>,
    generation: Vec<u32>,
    free: Vec<u32>,
    pairs: Vec<(u32, u32)>,
    built_at: Vec<[f64; 2]>,
    built_half: Vec<[f64; 2]>,
    skin: f64,
    pairs_valid: bool,
    builds: u64,
    prev: Vec<Contact>,
    awake: Vec<u32>,
    cells: Vec<(i64, u32)>,
    contacts: Vec<Contact>,
    pv: Vec<[f64; 2]>,
    v0: Vec<[f64; 2]>,
    x0: Vec<[f64; 2]>,
    kin: Vec<(u32, [f64; 2])>,
    #[cfg(feature = "measure")]
    seen: Seen,
    woke: Vec<u32>,
    restless: Vec<bool>,
    island: Vec<u32>,
    deep: Vec<u32>,
    overlap: Vec<f64>,
}

#[cfg(feature = "measure")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen {
    pub deep: u32,
    pub deepest: f64,
    pub fastest: f64,
    pub restless: u32,
    pub broad_ns: u64,
    pub contacts_ns: u64,
    pub solve_ns: u64,
    pub sleep_ns: u64,
}

#[derive(Clone, Copy, Debug)]
struct Contact {
    a: u32,
    b: u32,
    axis: u8,
    sign: f64,
    sep: f64,
    mass: f64,
    wa: f64,
    wb: f64,
    normal: f64,
    tangent: f64,
    recover: f64,
}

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
            friction: crate::engine::FLAT_FRICTION,
            iterations: ITERATIONS,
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
            recovering: Vec::new(),
            extra_damping: Vec::new(),
            growing: Vec::new(),
            alive: Vec::new(),
            generation: Vec::new(),
            free: Vec::new(),
            pairs: Vec::new(),
            built_at: Vec::new(),
            built_half: Vec::new(),
            skin: 0.0,
            pairs_valid: false,
            builds: 0,
            prev: Vec::new(),
            awake: Vec::new(),
            cells: Vec::new(),
            contacts: Vec::new(),
            pv: Vec::new(),
            v0: Vec::new(),
            x0: Vec::new(),
            kin: Vec::new(),
            #[cfg(feature = "measure")]
            seen: Seen::default(),
            woke: Vec::new(),
            restless: Vec::new(),
            island: Vec::new(),
            deep: Vec::new(),
            overlap: Vec::new(),
        }
    }

    pub fn set_damping(&mut self, damping: f64) {
        self.damping = damping;
    }

    pub fn set_sleep_speed(&mut self, speed: f64) {
        self.sleep_speed = speed;
    }

    pub fn set_friction(&mut self, friction: f64) {
        self.friction = friction;
    }

    pub fn set_iterations(&mut self, n: u8) {
        self.iterations = usize::from(n.max(1));
    }

    fn ok(&self, h: Handle) -> bool {
        (h.slot as usize) < self.alive.len()
            && self.alive[h.slot as usize]
            && self.generation[h.slot as usize] == h.generation
    }

    pub fn insert(
        &mut self,
        pos: [f64; 2],
        half: [f64; 2],
        kind: Kind,
        group: u32,
        sleeping: bool,
    ) -> Handle {
        let mass = (4.0 * half[0] * half[1]).max(1e-9);
        let inv = if kind == Kind::Dynamic {
            1.0 / mass
        } else {
            0.0
        };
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
                self.recovering[i] = 0.0;
                self.extra_damping[i] = 0.0;
                self.growing[i] = false;
                self.alive[i] = true;
                self.pv[i] = [0.0; 2];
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
                self.recovering.push(0.0);
                self.extra_damping.push(0.0);
                self.growing.push(false);
                self.alive.push(true);
                self.pv.push([0.0; 2]);
                self.generation.push(0);
                (self.x.len() - 1) as u32
            }
        };
        self.pairs_valid = false;
        Handle {
            slot,
            generation: self.generation[slot as usize],
        }
    }

    pub fn remove(&mut self, h: Handle) {
        if !self.ok(h) {
            return;
        }
        let i = h.slot as usize;
        self.wake_touching(i);
        self.alive[i] = false;
        self.free.push(h.slot);
        self.pairs_valid = false;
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
        (self.x[a][0] - self.x[b][0]).abs() < self.half[a][0] + self.half[b][0] + margin
            && (self.x[a][1] - self.x[b][1]).abs() < self.half[a][1] + self.half[b][1] + margin
    }

    pub fn position(&self, h: Handle) -> [f64; 2] {
        self.x[h.slot as usize]
    }

    pub fn velocity(&self, h: Handle) -> [f64; 2] {
        let i = h.slot as usize;
        if self.sleeping[i] || self.kind[i] == Kind::Fixed {
            [0.0; 2]
        } else {
            self.v[i]
        }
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
        self.pairs_valid = false;
        self.inv_mass[i] = if kind == Kind::Dynamic {
            1.0 / self.mass[i]
        } else {
            0.0
        };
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

    pub fn set_target(&mut self, h: Handle, p: [f64; 2]) {
        self.target[h.slot as usize] = Some(p);
        self.wake(h);
    }

    pub fn set_mass(&mut self, h: Handle, mass: f64) {
        let i = h.slot as usize;
        self.mass[i] = mass;
        if self.kind[i] == Kind::Dynamic {
            self.inv_mass[i] = 1. / mass;
        }
    }

    pub fn set_half(&mut self, h: Handle, half: [f64; 2]) {
        let i = h.slot as usize;
        if half[0] > self.half[i][0] || half[1] > self.half[i][1] {
            self.growing[i] = true;
        }
        let old_area = (4. * self.half[i][0] * self.half[i][1]).max(1e-9);
        let new_area = (4. * half[0] * half[1]).max(1e-9);
        self.mass[i] = (self.mass[i] / old_area) * new_area;
        self.half[i] = half;
        if self.kind[i] == Kind::Dynamic {
            self.inv_mass[i] = 1.0 / self.mass[i];
        }
        self.wake(h);
    }

    pub fn set_extra_damping(&mut self, h: Handle, extra: f64) {
        self.extra_damping[h.slot as usize] = extra.max(0.0);
    }

    pub fn set_group(&mut self, h: Handle, group: u32) {
        self.group[h.slot as usize] = group;
        self.pairs_valid = false;
        self.wake(h);
        self.wake_touching(h.slot as usize);
    }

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
        Handle {
            slot,
            generation: self.generation[slot as usize],
        }
    }

    pub fn contact_count(&self) -> usize {
        self.contacts.len()
    }

    pub fn broad_phase(&self) -> (usize, u64) {
        (self.pairs.len(), self.builds)
    }

    #[cfg(feature = "measure")]
    pub fn seen(&self) -> Seen {
        self.seen
    }

    pub fn overlap(&self, h: Handle) -> f64 {
        self.overlap.get(h.slot as usize).copied().unwrap_or(0.0)
    }

    fn pairs_hold(&self) -> bool {
        if !self.pairs_valid
            || self.built_at.len() != self.x.len()
            || self.built_half.len() != self.x.len()
        {
            return false;
        }
        let dt = self.dt;
        let (mut m1, mut m2) = (0.0f64, 0.0f64);
        for i in 0..self.x.len() {
            if !self.alive[i] {
                continue;
            }
            let ahead = if self.sleeping[i] || self.kind[i] == Kind::Fixed {
                0.0
            } else {
                self.v[i][0].abs().max(self.v[i][1].abs()) * dt
            };
            let grown = (self.half[i][0] - self.built_half[i][0])
                .max(self.half[i][1] - self.built_half[i][1])
                .max(0.0);
            let m = (self.x[i][0] - self.built_at[i][0])
                .abs()
                .max((self.x[i][1] - self.built_at[i][1]).abs())
                + grown
                + ahead;
            if m > m2 {
                if m > m1 {
                    m2 = m1;
                    m1 = m;
                } else {
                    m2 = m;
                }
            }
        }
        m1 + m2 + SLOP < self.skin
    }

    fn build_pairs(&mut self) {
        let n = self.x.len();
        let max_half = (0..n)
            .filter(|&i| self.alive[i])
            .fold(1.0f64, |m, i| m.max(self.half[i][0]).max(self.half[i][1]));
        self.skin = SKIN * max_half;
        let cell = 2.0 * max_half + self.skin;
        let inv = 1.0 / cell;
        self.cells.clear();
        for i in 0..n {
            if self.alive[i] {
                self.cells.push((
                    key(
                        (self.x[i][0] * inv).floor() as i64,
                        (self.x[i][1] * inv).floor() as i64,
                    ),
                    i as u32,
                ));
            }
        }
        self.cells.sort_unstable();
        self.pairs.clear();
        let m = self.cells.len();
        let mut run = 0;
        while run < m {
            let k0 = self.cells[run].0;
            let mut run_end = run + 1;
            while run_end < m && self.cells[run_end].0 == k0 {
                run_end += 1;
            }
            let (cx, cy) = (
                k0 >> 32,
                (((k0 & 0xffff_ffff) as u32) ^ 0x8000_0000) as i32 as i64,
            );
            let mut ranges = [(0usize, 0usize); 3];
            for (r, dx) in (-1..=1).enumerate() {
                let lo = self.cells.partition_point(|e| e.0 < key(cx + dx, cy - 1));
                let hi = self.cells.partition_point(|e| e.0 <= key(cx + dx, cy + 1));
                ranges[r] = (lo, hi);
            }
            for e in run..run_end {
                let a = self.cells[e].1 as usize;
                for &(lo, hi) in &ranges {
                    for f in lo.max(e + 1)..hi.max(e + 1) {
                        let b = self.cells[f].1 as usize;
                        if self.may_touch(a, b) && self.touching(a, b, self.skin) {
                            self.pairs.push((a.min(b) as u32, a.max(b) as u32));
                        }
                    }
                }
            }
            run = run_end;
        }
        self.pairs.sort_unstable();
        self.built_at.clear();
        self.built_at.extend_from_slice(&self.x);
        self.built_half.clear();
        self.built_half.extend_from_slice(&self.half);
        self.pairs_valid = true;
        self.builds += 1;
    }

    #[inline]
    fn may_touch(&self, a: usize, b: usize) -> bool {
        let g = self.group[a];
        if g != 0 && g == self.group[b] {
            return false;
        }
        self.kind[a] == Kind::Dynamic || self.kind[b] == Kind::Dynamic
    }

    fn limit_trapped_pushes(&mut self) {
        for (index, target) in &mut self.kin {
            let i = *index as usize;
            for &(a, b) in &self.pairs {
                let middle = if a == *index {
                    b
                } else if b == *index {
                    a
                } else {
                    continue;
                };
                let j = middle as usize;
                if self.kind[j] != Kind::Dynamic {
                    continue;
                }
                for axis in 0..2 {
                    let cross = 1 - axis;
                    let travel = target[axis] - self.x[i][axis];
                    let sign = travel.signum();
                    if travel == 0.0
                        || (self.x[j][axis] - self.x[i][axis]) * sign <= 0.0
                        || (self.x[j][cross] - self.x[i][cross]).abs()
                            >= self.half[i][cross] + self.half[j][cross]
                    {
                        continue;
                    }
                    let gap = (self.x[j][axis] - target[axis]) * sign
                        - self.half[i][axis]
                        - self.half[j][axis];
                    if gap >= 0.0 {
                        continue;
                    }
                    for &(c, d) in &self.pairs {
                        let k = if c == middle {
                            d
                        } else if d == middle {
                            c
                        } else {
                            continue;
                        } as usize;
                        if self.kind[k] != Kind::Fixed
                            || (self.x[k][axis] - self.x[j][axis]) * sign <= 0.0
                            || (self.x[k][cross] - self.x[j][cross]).abs()
                                >= self.half[j][cross] + self.half[k][cross]
                        {
                            continue;
                        }
                        let room = (self.x[k][axis] - self.x[i][axis]) * sign
                            - self.half[i][axis]
                            - 2.0 * self.half[j][axis]
                            - self.half[k][axis];
                        if room < travel.abs() {
                            let delta = sign * room.max(0.0);
                            if delta.abs() < (target[axis] - self.x[i][axis]).abs() {
                                target[axis] = self.x[i][axis] + delta;
                                self.v[i][axis] = delta / self.dt;
                            }
                        }
                    }
                }
            }
        }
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
        self.v0.clear();
        self.v0.extend_from_slice(&self.v);
        self.kin.clear();
        for &a in &self.awake {
            let i = a as usize;
            match self.kind[i] {
                Kind::Dynamic => {
                    let im = self.inv_mass[i];
                    let damp = 1.0 / (1.0 + (self.damping + self.extra_damping[i]) * dt);
                    for k in 0..2 {
                        self.v[i][k] = (self.v[i][k] + self.force[i][k] * im * dt) * damp;
                    }
                }
                Kind::Kinematic => {
                    let t = self.target[i].take().unwrap_or(self.x[i]);
                    self.v[i] = [(t[0] - self.x[i][0]) / dt, (t[1] - self.x[i][1]) / dt];
                    self.kin.push((a, t));
                }
                Kind::Fixed => {}
            }
        }
        #[cfg(feature = "measure")]
        let t0 = std::time::Instant::now();
        if !self.pairs_hold() {
            self.build_pairs();
        }
        self.limit_trapped_pushes();
        #[cfg(feature = "measure")]
        let t1 = std::time::Instant::now();
        self.contacts.clear();
        self.woke.clear();
        let mut p = 0;
        for &(a, b) in &self.pairs {
            while p < self.prev.len() && (self.prev[p].a, self.prev[p].b) < (a, b) {
                p += 1;
            }
            let before = (p < self.prev.len() && (self.prev[p].a, self.prev[p].b) == (a, b))
                .then(|| self.prev[p]);
            let (a, b) = (a as usize, b as usize);
            let a_awake = (!self.sleeping[a] && self.kind[a] != Kind::Fixed) || self.growing[a];
            let b_awake = (!self.sleeping[b] && self.kind[b] != Kind::Fixed) || self.growing[b];
            if !(a_awake || b_awake) {
                continue;
            }
            let d = [self.x[b][0] - self.x[a][0], self.x[b][1] - self.x[a][1]];
            let o = [
                self.half[a][0] + self.half[b][0] - d[0].abs(),
                self.half[a][1] + self.half[b][1] - d[1].abs(),
            ];
            if o[0] + (self.v[b][0] - self.v[a][0]).abs() * dt + SLOP <= 0.0
                || o[1] + (self.v[b][1] - self.v[a][1]).abs() * dt + SLOP <= 0.0
            {
                continue;
            }
            let (axis, sign) = match before {
                Some(c) if o[0] > 0.0 && o[1] > 0.0 && c.sign * d[c.axis as usize] >= 0.0 => {
                    (c.axis as usize, c.sign)
                }
                _ => {
                    let axis = if o[0] < o[1] || (o[0] == o[1] && d[0].abs() >= d[1].abs()) {
                        0
                    } else {
                        1
                    };
                    (
                        axis,
                        if d[axis] > 0.0 || (d[axis] == 0.0 && a < b) {
                            1.0
                        } else {
                            -1.0
                        },
                    )
                }
            };
            let moving = |k: usize| {
                self.growing[k]
                    || (!self.sleeping[k]
                        && self.kind[k] != Kind::Fixed
                        && self.v[k][0].abs().max(self.v[k][1].abs()) >= self.sleep_speed)
            };
            let (mut wa, mut wb) = (self.inv_mass[a], self.inv_mass[b]);
            if self.sleeping[a] {
                if moving(b) {
                    self.woke.push(a as u32);
                } else {
                    wa = 0.0;
                }
            }
            if self.sleeping[b] {
                if moving(a) {
                    self.woke.push(b as u32);
                } else {
                    wb = 0.0;
                }
            }
            let w = wa + wb;
            let mass = if w > 0.0 { 1.0 / w } else { 0.0 };
            self.contacts.push(Contact {
                a: a as u32,
                b: b as u32,
                axis: axis as u8,
                sign,
                sep: -o[axis],
                mass,
                wa,
                wb,
                normal: 0.0,
                tangent: 0.0,
                recover: 0.0,
            });
        }
        for k in 0..self.woke.len() {
            let i = self.woke[k] as usize;
            if self.sleeping[i] {
                self.sleeping[i] = false;
                self.still[i] = 0.0;
                self.v[i] = [0.0; 2];
                self.awake.push(i as u32);
            }
        }
        #[cfg(feature = "measure")]
        let t2 = std::time::Instant::now();
        let parts = self.iterations.max(1);
        let h = dt / parts as f64;
        let damp_h = 1.0 / (1.0 + self.damping * h);
        self.x0.clear();
        self.x0.extend_from_slice(&self.x);
        for &a in &self.awake {
            let i = a as usize;
            if self.kind[i] == Kind::Dynamic {
                self.v[i] = self.v0[i];
            }
        }
        let mut p = 0;
        for c in 0..self.contacts.len() {
            let ct = self.contacts[c];
            while p < self.prev.len() && (self.prev[p].a, self.prev[p].b) < (ct.a, ct.b) {
                p += 1;
            }
            if p < self.prev.len()
                && (self.prev[p].a, self.prev[p].b) == (ct.a, ct.b)
                && self.prev[p].axis == ct.axis
                && self.prev[p].sign == ct.sign
            {
                self.contacts[c].normal = self.prev[p].normal;
                self.contacts[c].tangent = self.prev[p].tangent;
            }
        }
        for _ in 0..parts {
            for &a in &self.awake {
                let i = a as usize;
                if self.kind[i] == Kind::Dynamic {
                    let im = self.inv_mass[i];
                    let extra = self.extra_damping[i];
                    let d = if extra == 0.0 {
                        damp_h
                    } else {
                        1.0 / (1.0 + (self.damping + extra) * h)
                    };
                    for k in 0..2 {
                        self.v[i][k] = (self.v[i][k] + self.force[i][k] * im * h) * d;
                    }
                }
            }
            self.deep.clear();
            for c in 0..self.contacts.len() {
                let ct = self.contacts[c];
                let (a, b, k) = (ct.a as usize, ct.b as usize, ct.axis as usize);
                let t = 1 - k;
                let side = self.half[a][t] + self.half[b][t] - (self.x[b][t] - self.x[a][t]).abs();
                if side <= 0.0 || ct.mass == 0.0 {
                    self.contacts[c].sep = f64::INFINITY;
                    self.contacts[c].normal = 0.0;
                    self.contacts[c].tangent = 0.0;
                    continue;
                }
                let sep =
                    ct.sign * (self.x[b][k] - self.x[a][k]) - (self.half[a][k] + self.half[b][k]);
                self.contacts[c].sep = sep;
                if sep < -SLOP {
                    self.contacts[c].recover = 0.0;
                    self.deep.push(c as u32);
                }
                let (wa, wb) = (ct.wa, ct.wb);
                self.v[a][k] -= ct.sign * ct.normal * wa;
                self.v[b][k] += ct.sign * ct.normal * wb;
                self.v[a][t] -= ct.tangent * wa;
                self.v[b][t] += ct.tangent * wb;
            }
            for c in 0..self.contacts.len() {
                let ct = self.contacts[c];
                if ct.sep == f64::INFINITY {
                    continue;
                }
                let (a, b, k) = (ct.a as usize, ct.b as usize, ct.axis as usize);
                let t = 1 - k;
                let (wa, wb) = (ct.wa, ct.wb);
                let vn = ct.sign * (self.v[b][k] - self.v[a][k]);
                let target = if ct.sep > 0.0 { -ct.sep / h } else { 0.0 };
                let jn = (ct.normal + (target - vn) * ct.mass).max(0.0);
                let dj = jn - ct.normal;
                self.v[a][k] -= ct.sign * dj * wa;
                self.v[b][k] += ct.sign * dj * wb;
                let vt = self.v[b][t] - self.v[a][t];
                let limit = self.friction * jn;
                let jt = (ct.tangent - vt * ct.mass).clamp(-limit, limit);
                let djt = jt - ct.tangent;
                self.v[a][t] -= djt * wa;
                self.v[b][t] += djt * wb;
                self.contacts[c].normal = jn;
                self.contacts[c].tangent = jt;
            }
            for &a in &self.awake {
                self.pv[a as usize] = [0.0; 2];
            }
            for _ in 0..RECOVERY_PASSES {
                for &c in &self.deep {
                    let c = c as usize;
                    let ct = self.contacts[c];
                    let (a, b, k) = (ct.a as usize, ct.b as usize, ct.axis as usize);
                    let (wa, wb) = (ct.wa, ct.wb);
                    let target = (RECOVERY_RATE * (-ct.sep - SLOP) / h).min(MAX_RECOVERY_SPEED);
                    let vn = ct.sign * (self.pv[b][k] - self.pv[a][k]);
                    let j = (ct.recover + (target - vn) * ct.mass).max(0.0);
                    let dj = j - ct.recover;
                    self.pv[a][k] -= ct.sign * dj * wa;
                    self.pv[b][k] += ct.sign * dj * wb;
                    self.contacts[c].recover = j;
                }
            }
            for &a in &self.awake {
                let i = a as usize;
                if self.kind[i] != Kind::Fixed {
                    for k in 0..2 {
                        self.x[i][k] += (self.v[i][k] + self.pv[i][k]) * h;
                    }
                }
            }
        }
        for &(a, t) in &self.kin {
            self.x[a as usize] = t;
        }
        #[cfg(feature = "measure")]
        let t3 = std::time::Instant::now();
        for c in &self.contacts {
            for (k, w) in [(c.a as usize, c.wa), (c.b as usize, c.wb)] {
                if w == 0.0
                    && self.sleeping[k]
                    && self.kind[k] == Kind::Dynamic
                    && c.normal * self.inv_mass[k] >= self.sleep_speed
                {
                    self.sleeping[k] = false;
                    self.still[k] = 0.0;
                }
            }
        }
        self.prev.clear();
        self.prev.extend_from_slice(&self.contacts);
        #[cfg(feature = "measure")]
        {
            self.seen = Seen::default();
        }
        self.overlap.clear();
        self.overlap.resize(n, 0.0);
        for c in &self.contacts {
            let o = self.half[c.a as usize][c.axis as usize]
                + self.half[c.b as usize][c.axis as usize]
                - (self.x[c.b as usize][c.axis as usize] - self.x[c.a as usize][c.axis as usize])
                    .abs();
            if c.sep != f64::INFINITY && o > SLOP {
                #[cfg(feature = "measure")]
                {
                    self.seen.deep += 1;
                    self.seen.deepest = self.seen.deepest.max(o);
                }
                for k in [c.a as usize, c.b as usize] {
                    self.overlap[k] = self.overlap[k].max(o);
                }
            }
        }
        for i in 0..n {
            if self.alive[i] && !self.sleeping[i] && self.kind[i] == Kind::Dynamic {
                let real = (self.v[i][0] * self.v[i][0] + self.v[i][1] * self.v[i][1]).sqrt();
                let (vx, vy) = (
                    (self.x[i][0] - self.x0[i][0]) / dt,
                    (self.x[i][1] - self.x0[i][1]) / dt,
                );
                let net = (vx * vx + vy * vy).sqrt();
                if real >= self.sleep_speed || self.growing[i] {
                    self.still[i] = 0.0;
                    self.recovering[i] = 0.0;
                } else if net >= self.sleep_speed {
                    self.recovering[i] += dt;
                    self.still[i] = if self.recovering[i] > MAX_RECOVERY_AWAKE {
                        self.still[i] + dt
                    } else {
                        0.0
                    };
                } else {
                    self.still[i] += dt;
                }
                #[cfg(feature = "measure")]
                {
                    self.seen.fastest = self.seen.fastest.max(net);
                    self.seen.restless += u32::from(self.still[i] < TIME_TO_SLEEP);
                }
            }
        }
        self.island.clear();
        self.island.extend(0..n as u32);
        for c in &self.contacts {
            let (a, b) = (c.a as usize, c.b as usize);
            if self.kind[a] == Kind::Dynamic && self.kind[b] == Kind::Dynamic {
                let (ra, rb) = (
                    find(&mut self.island, a as u32),
                    find(&mut self.island, b as u32),
                );
                if ra != rb {
                    let (lo, hi) = (ra.min(rb), ra.max(rb));
                    self.island[hi as usize] = lo;
                }
            }
        }
        self.restless.clear();
        self.restless.resize(n, false);
        for i in 0..n {
            if self.alive[i]
                && !self.sleeping[i]
                && self.kind[i] == Kind::Dynamic
                && self.still[i] < TIME_TO_SLEEP
            {
                let r = find(&mut self.island, i as u32) as usize;
                self.restless[r] = true;
            }
        }
        for c in &self.contacts {
            for (k, other) in [(c.a as usize, c.b as usize), (c.b as usize, c.a as usize)] {
                if self.kind[k] == Kind::Kinematic
                    && self.kind[other] == Kind::Dynamic
                    && (self.v[k][0] != 0.0 || self.v[k][1] != 0.0)
                {
                    let r = find(&mut self.island, other as u32) as usize;
                    self.restless[r] = true;
                }
            }
        }
        for i in 0..n {
            if self.alive[i] && !self.sleeping[i] && self.kind[i] == Kind::Dynamic {
                let r = find(&mut self.island, i as u32) as usize;
                if !self.restless[r] {
                    self.sleeping[i] = true;
                    self.v[i] = [0.0; 2];
                }
            }
        }
        self.growing.fill(false);
        #[cfg(feature = "measure")]
        let t4 = std::time::Instant::now();
        #[cfg(feature = "measure")]
        {
            self.seen.broad_ns = (t1 - t0).as_nanos() as u64;
            self.seen.contacts_ns = (t2 - t1).as_nanos() as u64;
            self.seen.solve_ns = (t3 - t2).as_nanos() as u64;
            self.seen.sleep_ns = (t4 - t3).as_nanos() as u64;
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
        for _ in 0..120 {
            p.step();
        }
        let (pa, pb) = (p.position(a), p.position(b));
        assert!(pb[0] - pa[0] >= 280.0 - SLOP - 1e-6, "{pa:?} {pb:?}");
        assert!(
            (pa[1] - 0.0).abs() < 1.0 && (pb[1] - 10.0).abs() < 1.0,
            "separated along x only"
        );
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
        assert!(
            p.position(c)[0] <= 1_200.0 + SLOP + 1e-3,
            "pushed out of the fixed box: {:?}",
            p.position(c)
        );
    }

    #[test]
    fn dragging_into_a_pin_cannot_store_a_throw_in_the_trapped_card() {
        let mut p = plane();
        let hand = p.insert([-280., 0.], [140., 56.], Kind::Kinematic, 0, false);
        let middle = p.insert([0., 0.], [140., 56.], Kind::Dynamic, 0, false);
        let pin = p.insert([280., 0.], [140., 56.], Kind::Fixed, 0, false);
        for _ in 0..120 {
            p.set_target(hand, [-120., 0.]);
            p.step();
        }
        p.remove(pin);
        p.set_target(hand, [-280., 0.]);
        p.step();
        assert!(p.velocity(middle)[0].abs() < 1.);
        assert!(p.position(middle)[0].abs() <= SLOP);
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
        assert!(
            p.position(near)[0] > 100.0 + 280.0 - 1.0,
            "{:?}",
            p.position(near)
        );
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
        assert!(
            steps < 240 && (p.position(a)[0] - 75.0).abs() < 5.0,
            "{steps} {:?}",
            p.position(a)
        );
    }

    #[test]
    fn the_same_inputs_give_the_same_motion() {
        let run = || {
            let mut p = plane();
            let hs: Vec<Handle> = (0..50)
                .map(|i| {
                    p.insert(
                        [(i % 7) as f64 * 150.0, (i / 7) as f64 * 60.0],
                        [80.0, 40.0],
                        Kind::Dynamic,
                        0,
                        false,
                    )
                })
                .collect();
            for s in 0..200 {
                for (i, h) in hs.iter().enumerate() {
                    let f = [
                        ((i * 31 + s) % 17) as f64 - 8.0,
                        ((i * 13 + s) % 11) as f64 - 5.0,
                    ];
                    let m = p.mass(*h);
                    p.add_force(*h, [f[0] * m * 50.0, f[1] * m * 50.0], false);
                }
                p.step();
                for h in &hs {
                    p.reset_force(*h);
                }
            }
            hs.iter()
                .map(|h| p.position(*h).map(f64::to_bits))
                .collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn the_kept_pair_list_holds_every_touching_pair() {
        let mut p = plane();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut hs = Vec::new();
        for i in 0..150 {
            let kind = if i % 25 == 0 {
                Kind::Fixed
            } else {
                Kind::Dynamic
            };
            let group = if i % 7 == 0 { 2 } else { 0 };
            hs.push(p.insert(
                [rnd() * 3_000.0, rnd() * 2_000.0],
                [20.0 + rnd() * 120.0, 15.0 + rnd() * 50.0],
                kind,
                group,
                false,
            ));
        }
        let mut built = 0;
        for step in 0..360 {
            for (k, &h) in hs.iter().enumerate() {
                let strong = if step % 40 == 0 && k == (step / 40 * 37) % 150 {
                    100.0
                } else {
                    1.0
                };
                let m = p.mass(h);
                p.add_force(
                    h,
                    [
                        (rnd() - 0.5) * 2_000.0 * m * strong,
                        (rnd() - 0.5) * 2_000.0 * m * strong,
                    ],
                    step < 300,
                );
            }
            let before = p.builds;
            p.step();
            built += usize::from(p.builds != before);
            for &h in &hs {
                p.reset_force(h);
            }
            if p.pairs_hold() {
                for a in 0..hs.len() {
                    for b in (a + 1)..hs.len() {
                        if p.may_touch(a, b) && p.touching(a, b, 0.0) {
                            assert!(
                                p.pairs.binary_search(&(a as u32, b as u32)).is_ok(),
                                "step {step}: {a}–{b} touch but are not listed"
                            );
                        }
                    }
                }
            }
        }
        assert!(
            built < 180,
            "the list was kept across steps ({built} builds in 360 steps)"
        );
    }
}
