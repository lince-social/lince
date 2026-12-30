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
}

const STEPS: usize = 64;

struct Curve {
    control: [Ground; 4],
    arc: [f32; STEPS + 1],
}

impl Curve {
    fn new(control: [Ground; 4]) -> Self {
        let mut curve = Self {
            control,
            arc: [0.; STEPS + 1],
        };
        let mut last = control[0];
        for i in 1..=STEPS {
            let p = curve.at(i as f32 / STEPS as f32).0;
            curve.arc[i] = curve.arc[i - 1] + length(sub(p, last));
            last = p;
        }
        curve
    }

    fn at(&self, t: f32) -> (Ground, f32) {
        let [a, b, c, d] = self.control;
        let middle = mix(b, c, t);
        let p = mix(mix(a, b, t), middle, t);
        let q = mix(middle, mix(c, d, t), t);
        (mix(p, q, t), bearing(sub(q, p)))
    }

    fn sample(&self, distance: f32) -> (Ground, f32) {
        let i = self.arc.partition_point(|&d| d < distance).clamp(1, STEPS);
        let t = (distance - self.arc[i - 1]) / (self.arc[i] - self.arc[i - 1]).max(1e-6);
        self.at(((i - 1) as f32 + t.clamp(0., 1.)) / STEPS as f32)
    }
}

pub struct Walk {
    curve: Curve,
    to: f32,
    cut: f32,
    skip: f32,
    distance: f32,
    leave: f32,
    arrive: f32,
    heading: f32,
    pub duration: f32,
}

impl Walk {
    pub fn new(
        score: &Score,
        start: Ground,
        heading: f32,
        goal: Ground,
        direction: f32,
        radius: Option<f32>,
    ) -> Self {
        let delta = sub(goal, start);
        let chord = length(delta).max(0.1);
        let travel = bearing(delta);
        let steer = |angle: f32| travel + turn(travel, angle).clamp(-1.17, 1.17);
        let hand = (chord * 0.42).min(2.9);
        let limit = |p| {
            if let Some(r) = radius {
                scale(p, (r / length(p).max(1e-5)).min(1.))
            } else {
                p
            }
        };
        let a = limit(add(start, scale(facing(steer(heading)), hand)));
        let b = limit(sub(goal, scale(facing(steer(direction)), hand)));
        let curve = Curve::new([start, a, b, goal]);
        let available = score.distance(score.starts[10] as f32) - score.distance(score.end as f32);
        let target = curve.arc[STEPS];
        let mut cut = score.begin as f32;
        let mut distance = 0.;
        for &contact in &score.contacts {
            let fr = score.begin as f32 + contact;
            let d = score.distance(fr) + available;
            if distance == 0. || (d - target).abs() < (distance - target).abs() {
                cut = fr;
                distance = d;
            }
        }
        let skip = score.end as f32 - cut;
        let duration = (score.starts[10] as f32 - skip - score.starts[9] as f32) / score.fps as f32;
        let leave = turn(heading, curve.at(0.).1);
        let arrive = turn(curve.at(1.).1, direction);
        Self {
            curve,
            cut,
            skip,
            distance,
            leave,
            arrive,
            heading,
            duration,
            to: target,
        }
    }

    pub fn at(&self, score: &Score, elapsed: f32) -> (Sample, Ground, f32) {
        let t = score.starts[9] as f32 + elapsed * score.fps as f32;
        let distance = if t < self.cut {
            score.distance(t)
        } else {
            score.distance(self.cut) + score.distance(t + self.skip)
                - score.distance(score.end as f32)
        };
        let blend = if self.skip > 0. {
            smooth((t - self.cut + 6.) / 12.)
        } else {
            0.
        };
        let sample = if blend >= 1. {
            Sample {
                frame: t + self.skip,
                ..Sample::default()
            }
        } else {
            Sample {
                frame: t,
                blend_frame: t + self.skip,
                blend,
            }
        };
        let (pos, mut heading) = self
            .curve
            .sample(self.to * (distance / self.distance).clamp(0., 1.));
        heading -= self.leave * (1. - smooth(elapsed / 0.93));
        heading += self.arrive * (1. - smooth((self.duration - elapsed) / 1.18));
        (sample, pos, self.heading + turn(self.heading, heading))
    }
}
