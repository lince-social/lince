use crate::geom::V2;
use lince_wire::dynamics::OrbitForces;

pub(crate) const START_TICKS: u32 = 140;
const THETA2: f64 = 0.81;

#[derive(Default, Clone, Debug)]
pub(crate) struct Motion {
    pub half_step: bool,
    pub damped: bool,
    pub drag: Option<u32>,
    pub velocity: Vec<V2>,
    pub forces: Forces,
    pub page: Option<Box<Page>>,
}

impl Motion {
    pub fn reset(&mut self) {
        self.half_step = false;
        self.drag = None;
        self.page = None;
        self.forces.invalidate();
    }

    pub fn select(
        &mut self,
        cfg: OrbitForces,
        pos: &[V2],
        links: &[(u32, u32)],
        heat: &mut [f64],
        k: usize,
    ) {
        let h = heat.iter().copied().fold(f64::EPSILON, f64::max);
        heat.fill(h);
        if cfg.wake_reach < 100.0 {
            let mut near: Vec<_> = pos
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let d = (p[0] - pos[k][0]).powi(2) + (p[1] - pos[k][1]).powi(2);
                    (i, d)
                })
                .collect();
            let limit = (pos.len() as f64 * cfg.wake_reach * 0.01).ceil() as usize;
            if limit < near.len() {
                near.select_nth_unstable_by(limit, |a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
                for &(i, d) in &near[limit..] {
                    if d > (cfg.link_distance * 1.5).powi(2) {
                        heat[i] = 0.;
                    }
                }
            }
            for &(a, b) in links {
                if a as usize == k {
                    heat[b as usize] = h;
                }
                if b as usize == k {
                    heat[a as usize] = h;
                }
            }
        }
        self.reset();
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Page {
    pub velocity: Vec<V2>,
    movable: Vec<bool>,
    position: Vec<V2>,
    previous: Vec<V2>,
    pub displayed: Vec<V2>,
    elapsed: u32,
    duration: u32,
    solved: u32,
    heat: Vec<f64>,
}

impl Page {
    pub fn new(
        position: Vec<V2>,
        velocity: Vec<V2>,
        movable: Vec<bool>,
        heat: f64,
        ms: u16,
    ) -> Self {
        Self {
            velocity,
            movable,
            heat: vec![heat; position.len()],
            previous: position.clone(),
            displayed: position.clone(),
            position,
            elapsed: 0,
            duration: (u32::from(ms) * lince_wire::TICK_HZ).div_ceil(1000).max(1),
            solved: 0,
        }
    }

    pub fn advance(
        &mut self,
        forces: &mut Forces,
        cfg: OrbitForces,
        links: &[(u32, u32)],
    ) -> (f64, bool) {
        self.elapsed += 1;
        let t = (f64::from(self.elapsed) / f64::from(self.duration)).min(1.);
        let ease = t * t * (3. - 2. * t);
        let clock = 60. * ease / (4. - 3. * ease);
        while self.solved < clock.ceil() as u32 {
            self.previous.copy_from_slice(&self.position);
            if self.heat[0] >= 0.001 {
                for h in &mut self.heat {
                    *h *= 1. - cfg.cooling_rate;
                }
                forces.apply(cfg, links, &self.position, &mut self.velocity, &self.heat);
                for (i, v) in self.velocity.iter_mut().enumerate() {
                    if self.movable[i] {
                        for (x, dx) in self.position[i].iter_mut().zip(v) {
                            *dx *= 1. - cfg.velocity_decay;
                            *x += *dx;
                        }
                    } else {
                        *v = [0.; 2];
                    }
                }
            }
            self.solved += 1;
        }
        (
            clock - f64::from(self.solved) + 1.,
            self.elapsed >= self.duration,
        )
    }

    pub fn displacement(&mut self, i: usize, fraction: f64) -> V2 {
        let at = [0, 1]
            .map(|k| self.previous[i][k] + (self.position[i][k] - self.previous[i][k]) * fraction);
        let last = std::mem::replace(&mut self.displayed[i], at);
        [at[0] - last[0], at[1] - last[1]]
    }
}

pub(crate) fn integration(decay: f64, iterations: u8, dt: f64) -> (f64, f64) {
    let steps = 2 * i32::from(iterations.max(1));
    let h = dt / f64::from(iterations.max(1));
    let retention = 1. - decay;
    let d = retention.powf(1. / f64::from(steps));
    let travel = h * (1..=steps).map(|i| d.powi(i)).sum::<f64>();
    (retention / travel, (1. / d - 1.) / h)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Forces {
    tree: Tree,
    radius: Vec<f64>,
    active: Vec<usize>,
    springs: Vec<(usize, usize, f64)>,
    background: Vec<V2>,
    predicted: Vec<V2>,
    random: u32,
}

fn jiggle(seed: &mut u32) -> f64 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (f64::from(*seed) / 4294967296. - 0.5) * 1e-6
}

fn delta(a: V2, b: V2, seed: &mut u32) -> V2 {
    [0, 1].map(|k| {
        if b[k] == a[k] {
            jiggle(seed)
        } else {
            b[k] - a[k]
        }
    })
}

impl Forces {
    pub fn invalidate(&mut self) {
        self.radius.clear();
    }

    fn prepare(&mut self, cfg: OrbitForces, pos: &[V2], links: &[(u32, u32)], heat: &[f64]) {
        self.random = 1;
        let mut degree = vec![0usize; pos.len()];
        let mut touched = vec![0usize; pos.len()];
        self.active.clear();
        self.active.extend((0..pos.len()).filter(|&i| heat[i] > 0.));
        self.springs.clear();
        for &(a, b) in links {
            let (a, b) = (a as usize, b as usize);
            degree[a] += 1;
            degree[b] += 1;
            if heat[a] > 0. || heat[b] > 0. {
                self.springs.push((a, b, 0.));
                touched[a] += 1;
                touched[b] += 1;
            }
        }
        for (a, b, bias) in &mut self.springs {
            *bias = touched[*a] as f64 / (touched[*a] + touched[*b]) as f64;
        }
        self.radius.clear();
        self.radius.extend(
            degree
                .into_iter()
                .map(|d| cfg.collision_spacing.max(OrbitForces::radius(d) + 6.)),
        );
        self.background.clear();
        if self.active.len() < pos.len() {
            self.tree
                .build(pos, (0..pos.len()).filter(|&k| heat[k] == 0.));
            self.background.resize(pos.len(), [0.; 2]);
            for &i in &self.active {
                self.tree.repel(
                    i,
                    pos[i],
                    cfg.charge,
                    &mut self.background[i],
                    &mut self.random,
                );
            }
        }
    }

    pub fn apply(
        &mut self,
        cfg: OrbitForces,
        links: &[(u32, u32)],
        pos: &[V2],
        v: &mut [V2],
        heat: &[f64],
    ) {
        if self.radius.len() != pos.len() {
            self.prepare(cfg, pos, links, heat);
        }
        let Some(&first) = self.active.first() else {
            return;
        };
        let alpha = heat[first];
        for &(a, b, bias) in &self.springs {
            let d = [0, 1].map(|k| {
                let x = pos[b][k] + v[b][k] - pos[a][k] - v[a][k];
                if x == 0. { jiggle(&mut self.random) } else { x }
            });
            let length = (d[0] * d[0] + d[1] * d[1]).sqrt();
            let strength = (length - cfg.link_distance) / length * alpha * 0.82;
            for k in 0..2 {
                let f = d[k] * strength;
                v[b][k] -= f * bias;
                v[a][k] += f * (1. - bias);
            }
        }
        self.tree.build(pos, self.active.iter().copied());
        for &i in &self.active {
            self.tree
                .repel(i, pos[i], cfg.charge * alpha, &mut v[i], &mut self.random);
            if let Some(bg) = self.background.get(i) {
                for k in 0..2 {
                    v[i][k] += bg[k] * alpha;
                }
            }
        }
        self.predicted.resize(pos.len(), [0.; 2]);
        for _ in 0..2 {
            for &i in &self.active {
                self.predicted[i] = [pos[i][0] + v[i][0], pos[i][1] + v[i][1]];
            }
            self.tree
                .build(&self.predicted, self.active.iter().copied());
            self.tree.collision_radii(&self.radius);
            for &i in &self.active {
                let p = [pos[i][0] + v[i][0], pos[i][1] + v[i][1]];
                let r = self.radius[i];
                let mut at = 0;
                while at < self.tree.cells.len() {
                    let c = &self.tree.cells[at];
                    if c.end != at + 1 {
                        at = if c.outside(p, r + c.radius) {
                            c.end
                        } else {
                            at + 1
                        };
                        continue;
                    }
                    at += 1;
                    for &j in &self.tree.order[c.start..c.start + c.count] {
                        if i >= j {
                            continue;
                        }
                        let mut d = [0, 1].map(|k| p[k] - pos[j][k] - v[j][k]);
                        let both = r + self.radius[j];
                        if d[0] * d[0] + d[1] * d[1] >= both * both {
                            continue;
                        }
                        for component in &mut d {
                            if *component == 0. {
                                *component = jiggle(&mut self.random);
                            }
                        }
                        let length = (d[0] * d[0] + d[1] * d[1]).sqrt();
                        let m = self.radius[j].powi(2);
                        let share = m / (r * r + m);
                        for k in 0..2 {
                            let f = d[k] * ((both - length) / length);
                            v[i][k] += f * share;
                            v[j][k] -= f * (1. - share);
                        }
                    }
                }
            }
        }
        for &i in &self.active {
            for k in 0..2 {
                v[i][k] -= pos[i][k] * cfg.center_force * alpha;
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Tree {
    cells: Vec<Cell>,
    order: Vec<usize>,
    scratch: Vec<usize>,
}

#[derive(Clone, Debug)]
struct Cell {
    min: V2,
    size: f64,
    center: V2,
    radius: f64,
    start: usize,
    count: usize,
    end: usize,
}

impl Cell {
    fn outside(&self, p: V2, r: f64) -> bool {
        (0..2).any(|k| self.min[k] > p[k] + r || self.min[k] + self.size < p[k] - r)
    }
}

impl Tree {
    fn build(&mut self, pos: &[V2], indices: impl Iterator<Item = usize>) {
        self.cells.clear();
        self.order.clear();
        self.order
            .extend(indices.filter(|&i| pos[i].iter().all(|v| v.is_finite())));
        if self.order.is_empty() {
            return;
        }
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for &i in &self.order {
            for k in 0..2 {
                min[k] = min[k].min(pos[i][k]);
                max[k] = max[k].max(pos[i][k]);
            }
        }
        let min = min.map(f64::floor);
        let mut size = 1.;
        while max[0] >= min[0] + size || max[1] >= min[1] + size {
            size *= 2.;
        }
        self.scratch.resize(self.order.len(), 0);
        self.split(pos, 0, self.order.len(), min, size, 0);
    }

    fn split(
        &mut self,
        pos: &[V2],
        start: usize,
        count: usize,
        min: V2,
        size: f64,
        depth: u8,
    ) -> V2 {
        let at = self.cells.len();
        let mut center = pos[self.order[start]];
        self.cells.push(Cell {
            min,
            size,
            center,
            radius: 0.,
            start,
            count,
            end: at + 1,
        });
        if count > 1 && depth < 48 {
            let h = size * 0.5;
            let quadrant = |i: usize| {
                usize::from(pos[i][0] >= min[0] + h) + 2 * usize::from(pos[i][1] >= min[1] + h)
            };
            let mut n = [0usize; 4];
            let mut same = true;
            for &i in &self.order[start..start + count] {
                n[quadrant(i)] += 1;
                same &= pos[i] == center;
            }
            if same {
                return center;
            }
            let mut cursor = [
                start,
                start + n[0],
                start + n[0] + n[1],
                start + count - n[3],
            ];
            for &i in &self.order[start..start + count] {
                let q = quadrant(i);
                self.scratch[cursor[q]] = i;
                cursor[q] += 1;
            }
            self.order[start..start + count].copy_from_slice(&self.scratch[start..start + count]);
            center = [0.; 2];
            for q in 0..4 {
                if n[q] == 0 {
                    continue;
                }
                let corner = [min[0] + (q % 2) as f64 * h, min[1] + (q / 2) as f64 * h];
                let c = self.split(pos, cursor[q] - n[q], n[q], corner, h, depth + 1);
                for k in 0..2 {
                    center[k] += c[k] * n[q] as f64;
                }
            }
            center = center.map(|x| x / count as f64);
            self.cells[at].center = center;
            self.cells[at].end = self.cells.len();
        }
        center
    }

    fn collision_radii(&mut self, radius: &[f64]) {
        for i in (0..self.cells.len()).rev() {
            let cell = &self.cells[i];
            let mut j = i + 1;
            let mut max = radius[self.order[cell.start]];
            while j < cell.end {
                max = max.max(self.cells[j].radius);
                j = self.cells[j].end;
            }
            self.cells[i].radius = max;
        }
    }

    fn repel(&self, i: usize, p: V2, strength: f64, v: &mut V2, random: &mut u32) {
        let mut at = 0;
        while at < self.cells.len() {
            let c = &self.cells[at];
            let d2 = (c.center[0] - p[0]).powi(2) + (c.center[1] - p[1]).powi(2);
            let mut count = c.count;
            if c.end == at + 1 {
                count -= usize::from(self.order[c.start..c.start + c.count].contains(&i));
            } else if c.size * c.size >= THETA2 * d2 {
                at += 1;
                continue;
            }
            at = c.end;
            if count == 0 {
                continue;
            }
            let d = delta(p, c.center, random);
            let d2 = d[0] * d[0] + d[1] * d[1];
            let force = strength * count as f64 / if d2 < 1. { d2.sqrt() } else { d2 };
            v[0] += d[0] * force;
            v[1] += d[1] * force;
        }
    }
}
