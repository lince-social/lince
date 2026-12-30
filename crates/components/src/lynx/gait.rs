use super::skeleton::Rig;
pub type Ground = [f32; 2];

pub struct Score {
    pub fps: usize,
    pub starts: [usize; 11],
    pub begin: usize,
    pub end: usize,
    pub contacts: Vec<f32>,
    pub travel: Vec<f32>,
}

impl Score {
    pub fn read(bytes: &[u8]) -> (Self, usize) {
        assert_eq!(&bytes[..4], b"LXF1");
        let mut header = bytes[4..40]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| u16::from_le_bytes(*v) as usize);
        let fps = header.next().unwrap();
        let _joints = header.next();
        assert_eq!(header.next(), Some(3));
        assert_eq!(header.next(), Some(11));
        let begin = header.next().unwrap();
        let end = header.next().unwrap();
        let steps = header.next().unwrap();
        let starts = std::array::from_fn(|_| header.next().unwrap());
        let count = starts[10] - starts[9] + 1;
        let offset = 40 + (steps + count) * 4;
        let mut floats = bytes[40..offset]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|v| f32::from_le_bytes(*v));
        let contacts = floats.by_ref().take(steps).collect();
        let travel = floats.collect();
        (
            Self {
                fps,
                starts,
                begin,
                end,
                contacts,
                travel,
            },
            offset,
        )
    }

    fn distance(&self, frame: f32) -> f32 {
        let slot = (frame - self.starts[9] as f32).clamp(0., (self.travel.len() - 1) as f32);
        let low = (slot as usize).min(self.travel.len() - 2);
        self.travel[low] + (slot - low as f32) * (self.travel[low + 1] - self.travel[low])
    }
}

pub fn add(a: Ground, b: Ground) -> Ground {
    [a[0] + b[0], a[1] + b[1]]
}

pub fn sub(a: Ground, b: Ground) -> Ground {
    [a[0] - b[0], a[1] - b[1]]
}

pub fn scale(a: Ground, n: f32) -> Ground {
    [n * a[0], n * a[1]]
}

pub fn mix(a: Ground, b: Ground, t: f32) -> Ground {
    add(a, scale(sub(b, a), t))
}

pub fn length(a: Ground) -> f32 {
    a[0].hypot(a[1])
}

pub fn facing(angle: f32) -> Ground {
    [angle.sin(), -angle.cos()]
}

pub fn bearing(a: Ground) -> f32 {
    a[0].atan2(-a[1])
}

pub fn turn(a: f32, b: f32) -> f32 {
    (b - a).sin().atan2((b - a).cos())
}

pub fn smooth(t: f32) -> f32 {
    let x = t.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub frame: f32,
    pub blend_frame: f32,
    pub blend: f32,
    pub(crate) paws: Option<[Paw; 4]>,
    pub(crate) bend: f32,
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub(crate) struct Paw {
    pub shift: [f32; 3],
    pub yaw: f32,
    pub pivot: Ground,
}

pub fn rotate([x, y]: Ground, heading: f32) -> Ground {
    let (s, c) = heading.sin_cos();
    [c * x - s * y, s * x + c * y]
}

#[derive(Clone, Copy)]
struct Knot {
    point: Ground,
    yaw: f32,
}

impl Knot {
    fn follow(self, d: f32, curvature: f32) -> Self {
        let yaw = self.yaw + d * curvature;
        let delta = if curvature == 0. {
            scale(facing(yaw), d)
        } else {
            scale(
                [self.yaw.cos() - yaw.cos(), self.yaw.sin() - yaw.sin()],
                1. / curvature,
            )
        };
        Self {
            point: add(self.point, delta),
            yaw,
        }
    }

    fn blend(self, b: Self, t: f32) -> Self {
        Self {
            point: mix(self.point, b.point, t),
            yaw: self.yaw + turn(self.yaw, b.yaw) * t,
        }
    }

    fn to_world(self, p: Ground) -> Ground {
        add(self.point, rotate(p, self.yaw))
    }
    fn local(self, p: Ground) -> Ground {
        rotate(sub(p, self.point), -self.yaw)
    }
}

#[derive(Clone, Copy)]
struct Bends {
    start: Knot,
    left: f32,
    right: f32,
    first: f32,
    middle: f32,
    length: f32,
}

impl Bends {
    fn route(start: Knot, goal: Knot, left: f32, right: f32) -> Option<Self> {
        let center = |at: Knot, r: f32| add(at.point, rotate([r, 0.], at.yaw));
        let delta = sub(center(goal, right), center(start, left));
        let gap = length(delta);
        if gap <= (right - left).abs() {
            return None;
        }
        let angle = bearing(delta) - ((right - left) / gap).asin();
        let arc = |a, b, r: f32| {
            let dyaw = turn(a, b) * r.signum();
            if dyaw.abs() < 0.0001 {
                0.
            } else {
                dyaw.rem_euclid(std::f32::consts::TAU) * r.abs()
            }
        };
        let first = arc(start.yaw, angle, left);
        let middle = (gap * gap - (right - left).powi(2)).max(0.).sqrt();
        let length = first + middle + arc(angle, goal.yaw, right);
        Some(Self {
            start,
            left,
            right,
            first,
            middle,
            length,
        })
    }

    fn at(self, d: f32) -> Knot {
        let first = d.min(self.first);
        let middle = (d - first).min(self.middle);
        self.start
            .follow(first, 1. / self.left)
            .follow(middle, 0.)
            .follow(d - first - middle, 1. / self.right)
    }
}

struct Curve {
    tempo: f32,
    path: Vec<Knot>,
    length: f32,
}

impl Curve {
    fn step_around(start: Knot, goal: Knot) -> Self {
        let delta = sub(goal.point, start.point);
        let stride = length(delta);
        let bearing = if stride < 0.05 {
            goal.yaw
        } else {
            bearing(delta)
        };
        let enter = turn(start.yaw, bearing);
        let exit = turn(bearing, goal.yaw);
        let a = enter.abs() * 0.99;
        let b = exit.abs() * 0.99;
        let length = (stride + a + b).max(0.5);
        let n = (length * 24.).ceil() as usize;
        let roll = |d: f32| {
            let x = d / 0.15;
            if x <= -1. {
                0.
            } else if x >= 1. {
                d
            } else {
                0.0375 * (1. + x).powi(2)
            }
        };
        let ramp = |q: f32, span: f32| roll(q) - roll(q - span);
        let path = (0..=n)
            .map(|i| {
                let s = length * i as f32 / n as f32;
                let progress = |offset: f32, d: f32| {
                    let t = ramp(-offset, d);
                    (ramp(s - offset, d) - t) / (ramp(length - offset, d) - t).max(1e-6)
                };
                Knot {
                    point: mix(start.point, goal.point, progress(a, stride)),
                    yaw: start.yaw + enter * progress(0., a) + exit * progress(a + stride, b),
                }
            })
            .collect();
        Self {
            path,
            length,
            tempo: 1. + 0.21 * smooth((a + b) / 1.94),
        }
    }

    fn new(start: Knot, goal: Knot, radius: Option<f32>) -> Self {
        let mut best = None;
        let mut cost = f32::INFINITY;
        for r in [1.02, 0.83, 0.68] {
            for a in [-r, r] {
                for b in [-r, r] {
                    let Some(path) = Bends::route(start, goal, a, b) else {
                        continue;
                    };
                    let outside = if let Some(home) = radius {
                        (1..20)
                            .map(|i| {
                                let p = path.at(path.length * i as f32 / 20.).point;
                                (length(p) - home.max(length(start.point))).max(0.)
                            })
                            .fold(0., f32::max)
                    } else {
                        0.
                    };
                    if outside > 0.042 {
                        continue;
                    }
                    let c = path.length + outside * 14. + (1.02 - r) * 1.35;
                    if c < cost {
                        cost = c;
                        best = Some(path);
                    }
                }
            }
        }
        let route = best.unwrap_or(Bends {
            start,
            left: 1.,
            right: 1.,
            first: 0.,
            middle: 0.,
            length: 0.,
        });
        let direct = length(sub(goal.point, start.point));
        if route.length < 0.05 || route.length > direct * 1.74 + 1.25 {
            return Self::step_around(start, goal);
        }
        let n = ((route.length * 24.).ceil() as usize).clamp(24, 1024);
        let mut path = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let d = t * route.length;
            let span = d.min(route.length - d).min(0.36);
            let mut k = route.at(d);
            let mut weight = 1.;
            for j in 1..9 {
                let t = j as f32 / 9.;
                let w = 1. + (std::f32::consts::PI * t).cos();
                weight += w;
                k = k.blend(
                    route.at(d - span * t).blend(route.at(d + span * t), 0.5),
                    w / weight,
                );
            }
            if let Some(r) = radius {
                let limit = r.max(length(start.point) - d * 0.53);
                k.point = scale(k.point, (limit / length(k.point).max(1e-4)).min(1.));
            }
            path.push(k);
        }
        path[0] = start;
        path[n] = goal;
        Self {
            tempo: 1.,
            path,
            length: route.length,
        }
    }

    fn sample(&self, u: f32) -> Knot {
        let end = self.path.len() - 1;
        let f = u.clamp(0., 1.) * end as f32;
        let i = (f as usize).min(end - 1);
        self.path[i].blend(self.path[i + 1], f - i as f32)
    }
}

struct Steps {
    cut: f32,
    skip: f32,
    gap: f32,
    distance: f32,
    repeats: f32,
    duration: f32,
}

impl Steps {
    fn new(score: &Score, target: f32) -> Self {
        let start = score.starts[9] as f32;
        let finish = score.starts[10] as f32;
        let length = score.distance(finish);
        let cycle = score.distance(score.end as f32) - score.distance(score.begin as f32);
        let repeats = ((target - length) / cycle).ceil().max(0.);
        let extra = repeats * cycle;
        let mut best = f32::INFINITY;
        let mut result = None;
        let short = [(start + 30., 349.), (start + 43., 320.)];
        let normal = score.contacts.iter().map(|contact| {
            let cut = score.begin as f32 + contact;
            (cut, score.end as f32 - cut)
        });
        for (cut, skip) in short.into_iter().chain(normal) {
            let gap = score.distance(cut + skip) - score.distance(cut);
            let distance = length + extra - gap;
            let error = if distance >= target {
                distance - target
            } else {
                (target - distance) * 1.86
            };
            if error < best {
                best = error;
                let duration = (finish - skip - start + repeats * (score.end - score.begin) as f32)
                    / score.fps as f32;
                result = Some(Self {
                    cut,
                    skip,
                    gap,
                    distance,
                    repeats,
                    duration,
                });
            }
        }
        result.unwrap()
    }

    fn sample(&self, score: &Score, elapsed: f32) -> (Sample, f32) {
        let mut t = score.starts[9] as f32 + elapsed * score.fps as f32;
        let cycle = (score.end - score.begin) as f32;
        let cycles = ((t - score.begin as f32) / cycle)
            .floor()
            .max(0.)
            .min(self.repeats);
        let extra =
            cycles * (score.distance(score.end as f32) - score.distance(score.begin as f32));
        t -= cycles * cycle;
        let u = if self.skip > 0. && cycles == self.repeats {
            smooth((t - self.cut + 6.) / 12.)
        } else {
            0.
        };
        let mut sample = Sample::default();
        let mut distance = score.distance(t);
        if u >= 1. {
            sample.frame = t + self.skip;
            distance = score.distance(sample.frame) - self.gap;
        } else {
            sample.frame = t;
            if u > 0. {
                sample.blend_frame = t + self.skip;
                sample.blend = u;
                distance += u * (score.distance(sample.blend_frame) - self.gap - distance);
            }
        }
        (sample, extra + distance)
    }
}

pub struct Walk {
    curve: Curve,
    steps: Steps,
    neutral: [[f32; 3]; 4],
    pub duration: f32,
}

impl Walk {
    pub fn new(
        rig: &Rig,
        start: Ground,
        heading: f32,
        goal: Ground,
        direction: f32,
        radius: Option<f32>,
    ) -> Self {
        let curve = Curve::new(
            Knot {
                point: start,
                yaw: heading,
            },
            Knot {
                point: goal,
                yaw: direction,
            },
            radius,
        );
        let steps = Steps::new(rig, curve.length);
        let neutral = rig.pads(Sample::default());
        Self {
            duration: steps.duration / curve.tempo,
            steps,
            curve,
            neutral,
        }
    }

    pub fn at(&self, rig: &Rig, elapsed: f32) -> (Sample, Ground, f32) {
        let (mut sample, d) = self
            .steps
            .sample(rig, elapsed * self.steps.duration / self.duration);
        let total = self.steps.distance;
        let body = self.curve.sample(d / total);
        let pads = rig.pads(sample);
        let bend = |q: f32| {
            let span = 0.405;
            let before = self.curve.sample((q - span) / total);
            let after = self.curve.sample((q + span) / total);
            let fade = smooth(q.min(total - q) / 0.44);
            let k = (turn(before.yaw, after.yaw) / (2. * span)).clamp(-1.39, 1.39);
            let forward = length(sub(after.point, before.point)) / (2. * span);
            let pivot = smooth((0.93 - forward) / 0.61)
                * smooth(k.abs() / 0.38)
                * smooth(q.min(total - q) / 0.27);
            (k * fade, pivot)
        };
        sample.bend = bend(d).0 * 0.71;
        let mut paws: [Paw; 4] = std::array::from_fn(|i| {
            let [x, y, z] = pads[i];
            let home = self.neutral[i][1];
            let q = d + home - y;
            let fade = smooth(q.min(total - q) / 0.46);
            let center = home + ((if i < 2 { -0.30 } else { 0.314 }) - home) * fade;
            let offset = d + center - y;
            let anchor = self.curve.sample(offset / total);
            let (k, pivoting) = bend(offset);
            let side = if i % 2 == 0 { 1. } else { -1. };
            let normal = x + side * k.abs() * 0.024;
            let entry = 1. - smooth((offset - 0.32) / 0.32);
            let exit = 1. - smooth((total - offset - 0.32) / 0.32);
            let widen = (entry + exit) * 0.022;
            let lane = normal + ((0.151 + widen) * side - normal) * pivoting;
            let yaw = -(0.71 - 0.66 * pivoting) * k * center;
            let pivot = [0., center * 0.5];
            let mut point = anchor.to_world(add(pivot, rotate([lane, center * 0.5], yaw)));
            let [ox, oy, _] = self.neutral[i ^ 1];
            for (base, t) in [
                (self.curve.path[0], offset),
                (*self.curve.path.last().unwrap(), total - offset),
            ] {
                if t >= 0.67 {
                    continue;
                }
                let [px, py] = base.local(point);
                let weight = smooth((0.67 - t) / 0.22) * smooth((0.21 - (py - oy).abs()) / 0.11);
                let spacing = (0.14 - (px - ox) * side).max(0.);
                point = base.to_world([px + side * weight * spacing, py]);
            }
            let mut target = body.local(point);
            let adduct = smooth((z - 0.048) / 0.052);
            let centered = target[0] * side;
            let excess = (centered - 0.14).max(0.);
            target[0] -= side * 0.72 * excess * smooth(excess / 0.09) * adduct;
            let height = ((self.curve.length / total).min(1.) - 1.) * (z - 0.045).max(0.) * 0.69;
            Paw {
                pivot: [x, y],
                shift: [target[0] - x, target[1] - y, height],
                yaw: turn(body.yaw, anchor.yaw + yaw),
            }
        });
        for i in 0..2 {
            let j = i + 2;
            let at = |k: usize| pads[k][1] + paws[k].shift[1];
            let gap = at(j) - at(i);
            if gap < 0.19 {
                let free = |k: usize| smooth((pads[k][2] - 0.048) / 0.041);
                let (front, hind) = (free(i), free(j));
                let needed =
                    (0.19 - gap) * smooth((0.19 - gap) / 0.11) * 0.84 / (front + hind).max(1.);
                paws[i].shift[1] -= needed * front;
                paws[j].shift[1] += needed * hind;
            }
        }
        sample.paws = Some(paws);
        (sample, body.point, body.yaw)
    }
}
