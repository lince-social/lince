//! Joint loads from a measured motion (stage 179; contract 21's 21.T10 and 21.W05 subset;
//! D21.8 biomechanics): planar inverse dynamics of an upper limb mapped to an anatomical
//! reference.
//!
//! **The selected method** is [`METHOD`], `planar-arm-newton-euler/1`. One bounded case: two rigid
//! segments in the sagittal plane, the upper arm and the forearm with the hand, held as stage
//! 142's [`Chain`] of links (mass, centre of mass and inertia each with a source). The shoulder is
//! fixed and the hand carries a measured external force. The method runs in four steps:
//!
//! 1. Inverse kinematics from shoulder, elbow and wrist markers.
//! 2. Quadratic Savitzky–Golay smoothing and differentiation of the absolute segment angles and
//!    of the force channel, over a declared half window.
//! 3. A Newton–Euler recursion from the hand to the shoulder.
//! 4. Net joint moments and joint reaction forces at the elbow and the shoulder.
//!
//! **Coordinate frames.** x points forward, y up and z out of the plane (right-handed). The origin
//! is the shoulder's joint centre. Gravity is −9.81 m/s² along y. Segment angles are absolute,
//! counter-clockwise from +x; the elbow angle is the forearm's angle relative to the upper arm.
//! A moment is positive counter-clockwise (about +z) and acts on the distal segment.
//!
//! **The independent reference** is the closed-form Lagrangian equations of motion of the same
//! two-link model, `τ = M(q)·q̈ + h(q, q̇) + G(q) − Jᵀ·F`. They are evaluated with the exact
//! analytic angles, rates and accelerations of the authored motion and the exact external force.
//! They share no code with the recursion.
//!
//! **The measured inputs are synthetic.** Markers and force are generated in code from the
//! authored motion with stated Gaussian noise ([`synthetic`]); no measurement is downloaded.
//! **Uncertainty** comes from noise replicas, and the segment parameters' declared ±10 %
//! uncertainty is reported as a separate sensitivity. **Underdetermined** quantities are listed
//! in every [`Estimate`]: how each net moment splits between muscles and ligaments, and the hand
//! load when no force channel is given.

use std::f64::consts::PI;

use crate::articulation::{Chain, GRAVITY, Link, Motor, Provenance};

/// A method's published card: version, covered inputs and conditions, the independent
/// reference, and the error and resource bounds it was validated within.
#[derive(Clone, Copy, Debug)]
pub struct Card {
    pub id: &'static str,
    pub version: u32,
    pub inputs: &'static str,
    pub conditions: &'static str,
    pub reference: &'static str,
    pub error: &'static str,
    pub resources: &'static str,
    pub unsupported: &'static [&'static str],
}

/// Stage 179's selected method.
pub const METHOD: Card = Card {
    id: "planar-arm-newton-euler",
    version: 1,
    inputs: "shoulder, elbow and wrist markers in the sagittal plane at 50–1000 Hz, marker noise \
             up to 2 mm; a hand force channel (N) at a declared grip distance; two segments from a \
             stage-142 chain with table masses, centres and inertias",
    conditions: "fixed shoulder (its marker within 6 mm of its mean); planar motion; rigid \
                 segments; motion slow against the smoothing window (half window 15 samples at \
                 100 Hz for motion up to 1 Hz)",
    reference: "closed-form Lagrangian equations of motion of the same two-link model with the \
                exact authored motion and force",
    error: "with 1 mm marker noise and 0.2 N force noise at 100 Hz: net moments within 0.25 N·m \
            RMS and 1 N·m at every estimated sample at the shoulder and the elbow; the noise \
            replicas' mean within 0.3 N·m",
    resources: "at most 100 000 samples a run and 64 noise replicas; one pass a replica, linear in \
                the samples",
    unsupported: &[
        "muscle, tendon and ligament forces (net moments only)",
        "a moving shoulder or trunk",
        "out-of-plane motion",
        "segment parameters identified from the motion",
        "clinical interpretation",
    ],
};

/// A source for each segment parameter of the arm chain.
pub const SEGMENT_SOURCE: &str = "Winter, Biomechanics and Motor Control of Human Movement, \
    Table 4.1: upper arm 0.028 M, centre 0.436, radius of gyration 0.322; forearm and hand \
    0.022 M, centre 0.682, radius of gyration 0.468 (fractions of segment length)";

/// The two segments of an arm of `body_mass` kg with upper arm and forearm lengths in metres, as
/// a stage-142 chain whose masses and inertias are authored from [`SEGMENT_SOURCE`].
pub fn arm(body_mass: f64, upper: f64, forearm: f64) -> Chain {
    let segment = |name: &str, length: f64, fraction: f64, com: f64, gyration: f64| {
        let mass = fraction * body_mass;
        let radius = gyration * length;
        Link {
            name: name.to_string(),
            length,
            mass,
            mass_from: Provenance::Authored,
            com,
            inertia: mass * radius * radius,
            inertia_from: Provenance::Authored,
            limits: [-PI, PI],
            motor: Motor {
                stiffness: 0.,
                damping: 0.,
                max_torque: 0.,
            },
        }
    };
    Chain {
        links: vec![
            segment("upper-arm", upper, 0.028, 0.436, 0.322),
            segment("forearm", forearm, 0.022, 0.682, 0.468),
        ],
        floor: -10.,
    }
}

/// Which rig joints the estimate's moments belong to, the segments, the anatomical structures
/// each joint moves and the reference anatomy they come from (stage 040's map).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct JointMap {
    pub joints: [String; 2],
    pub segments: [String; 2],
    pub structures: [Vec<String>; 2],
    pub anatomy: String,
}

/// The authored motion: absolute upper-arm angle and relative elbow angle, each a sinusoid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub hertz: f64,
    /// The upper arm: `shoulder_mean + shoulder_swing·sin(ωt)`, radians.
    pub shoulder_mean: f64,
    pub shoulder_swing: f64,
    /// The elbow: `elbow_mean + elbow_swing·(1 − cos ωt)`, radians.
    pub elbow_mean: f64,
    pub elbow_swing: f64,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            hertz: 0.5,
            shoulder_mean: -PI / 2.,
            shoulder_swing: 0.6,
            elbow_mean: 0.4,
            elbow_swing: 0.5,
        }
    }
}

/// Angles, rates and accelerations of the two joint coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kinematics {
    pub q: [f64; 2],
    pub rate: [f64; 2],
    pub acceleration: [f64; 2],
}

impl Motion {
    pub fn at(&self, t: f64) -> Kinematics {
        let w = 2. * PI * self.hertz;
        let (s, c) = (w * t).sin_cos();
        Kinematics {
            q: [
                self.shoulder_mean + self.shoulder_swing * s,
                self.elbow_mean + self.elbow_swing * (1. - c),
            ],
            rate: [self.shoulder_swing * w * c, self.elbow_swing * w * s],
            acceleration: [
                -self.shoulder_swing * w * w * s,
                self.elbow_swing * w * w * c,
            ],
        }
    }
}

/// A held load: a mass gripped `grip` metres along the forearm from the elbow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Load {
    pub mass: f64,
    pub grip: f64,
}

type V2 = [f64; 2];

fn cross(r: V2, f: V2) -> f64 {
    r[0] * f[1] - r[1] * f[0]
}

/// Unit vectors along and across a segment at absolute angle `a`.
fn axes(a: f64) -> (V2, V2) {
    let (s, c) = a.sin_cos();
    ([c, s], [-s, c])
}

/// The acceleration of the point `r` metres along a segment, relative to its hinge.
fn along(r: f64, e: V2, n: V2, rate: f64, acceleration: f64) -> V2 {
    [
        r * (acceleration * n[0] - rate * rate * e[0]),
        r * (acceleration * n[1] - rate * rate * e[1]),
    ]
}

/// The force the load exerts on the hand: its weight less its mass times the grip's acceleration.
pub fn hand_force(chain: &Chain, load: &Load, k: &Kinematics) -> V2 {
    let (l1, _) = lengths(chain);
    let a2 = k.q[0] + k.q[1];
    let (e1, n1) = axes(k.q[0]);
    let (e2, n2) = axes(a2);
    let elbow = along(l1, e1, n1, k.rate[0], k.acceleration[0]);
    let grip = along(
        load.grip,
        e2,
        n2,
        k.rate[0] + k.rate[1],
        k.acceleration[0] + k.acceleration[1],
    );
    [
        -load.mass * (elbow[0] + grip[0]),
        -load.mass * (GRAVITY + elbow[1] + grip[1]),
    ]
}

fn lengths(chain: &Chain) -> (f64, f64) {
    (chain.links[0].length, chain.links[1].length)
}

/// The independent reference: the Lagrangian moments `[shoulder, elbow]` (N·m) of the two-link
/// chain at `k` with the force `f` applied `grip` metres along the forearm.
pub fn reference(chain: &Chain, k: &Kinematics, f: V2, grip: f64) -> [f64; 2] {
    let (u, v) = (&chain.links[0], &chain.links[1]);
    let (l1, a1, a2) = (u.length, u.com * u.length, v.com * v.length);
    let (m1, m2, i1, i2) = (u.mass, v.mass, u.inertia, v.inertia);
    let [q1, q2] = k.q;
    let [d1, d2] = k.rate;
    let (s2, c2) = q2.sin_cos();
    let m11 = i1 + i2 + m1 * a1 * a1 + m2 * (l1 * l1 + a2 * a2 + 2. * l1 * a2 * c2);
    let m12 = i2 + m2 * (a2 * a2 + l1 * a2 * c2);
    let m22 = i2 + m2 * a2 * a2;
    let h1 = -m2 * l1 * a2 * s2 * (2. * d1 * d2 + d2 * d2);
    let h2 = m2 * l1 * a2 * s2 * d1 * d1;
    let g1 = (m1 * a1 + m2 * l1) * GRAVITY * q1.cos() + m2 * a2 * GRAVITY * (q1 + q2).cos();
    let g2 = m2 * a2 * GRAVITY * (q1 + q2).cos();
    let p = q1 + q2;
    let j1 = [
        -l1 * q1.sin() - grip * p.sin(),
        l1 * q1.cos() + grip * p.cos(),
    ];
    let j2 = [-grip * p.sin(), grip * p.cos()];
    let [qa, qb] = k.acceleration;
    [
        m11 * qa + m12 * qb + h1 + g1 - (j1[0] * f[0] + j1[1] * f[1]),
        m12 * qa + m22 * qb + h2 + g2 - (j2[0] * f[0] + j2[1] * f[1]),
    ]
}

/// One estimated instant: net moments (N·m) and the reaction forces (N) the proximal body
/// exerts on each segment, at the shoulder and at the elbow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loads {
    pub time_s: f64,
    pub shoulder_nm: f64,
    pub elbow_nm: f64,
    pub shoulder_n: V2,
    pub elbow_n: V2,
}

/// The Newton–Euler recursion, hand to shoulder, at one instant.
pub fn recursion(chain: &Chain, k: &Kinematics, f: V2, grip: f64, time_s: f64) -> Loads {
    let (u, v) = (&chain.links[0], &chain.links[1]);
    let (a1, a2) = (k.q[0], k.q[0] + k.q[1]);
    let (w1, w2) = (k.rate[0], k.rate[0] + k.rate[1]);
    let (al1, al2) = (k.acceleration[0], k.acceleration[0] + k.acceleration[1]);
    let (e1, n1) = axes(a1);
    let (e2, n2) = axes(a2);
    let elbow = [u.length * e1[0], u.length * e1[1]];
    let c1 = [u.com * u.length * e1[0], u.com * u.length * e1[1]];
    let c2 = [
        elbow[0] + v.com * v.length * e2[0],
        elbow[1] + v.com * v.length * e2[1],
    ];
    let hand = [elbow[0] + grip * e2[0], elbow[1] + grip * e2[1]];
    let acc_c1 = along(u.com * u.length, e1, n1, w1, al1);
    let acc_elbow = along(u.length, e1, n1, w1, al1);
    let acc_c2 = {
        let r = along(v.com * v.length, e2, n2, w2, al2);
        [acc_elbow[0] + r[0], acc_elbow[1] + r[1]]
    };
    let weight = |m: f64| [0., -m * GRAVITY];
    let (g1, g2) = (weight(u.mass), weight(v.mass));
    let rel = |p: V2, c: V2| [p[0] - c[0], p[1] - c[1]];
    // The forearm: m·a = F_elbow + weight + F_hand.
    let fe = [
        v.mass * acc_c2[0] - g2[0] - f[0],
        v.mass * acc_c2[1] - g2[1] - f[1],
    ];
    let me = v.inertia * al2 - cross(rel(elbow, c2), fe) - cross(rel(hand, c2), f);
    // The upper arm: m·a = F_shoulder + weight − F_elbow.
    let fs = [
        u.mass * acc_c1[0] - g1[0] + fe[0],
        u.mass * acc_c1[1] - g1[1] + fe[1],
    ];
    let ms = u.inertia * al1 + me - cross(rel([0., 0.], c1), fs) + cross(rel(elbow, c1), fe);
    Loads {
        time_s,
        shoulder_nm: ms,
        elbow_nm: me,
        shoulder_n: fs,
        elbow_n: fe,
    }
}

/// Measured markers (m) and the hand force channel (N), sampled at `rate_hz`.
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    pub rate_hz: f64,
    pub shoulder: Vec<V2>,
    pub elbow: Vec<V2>,
    pub wrist: Vec<V2>,
    /// `None`: no force was measured; the hand load is then underdetermined.
    pub force: Option<Vec<V2>>,
    /// Where the force acts, metres along the forearm from the elbow.
    pub grip: f64,
    /// Where the measurement comes from.
    pub source: String,
}

/// The noise of a synthetic measurement: marker σ (m) and force σ (N).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Noise {
    pub marker: f64,
    pub force: f64,
}

/// A deterministic Gaussian stream: SplitMix64 and Box–Muller.
struct Gauss {
    state: u64,
    spare: Option<f64>,
}

impl Gauss {
    fn new(seed: u64) -> Self {
        Self {
            state: seed,
            spare: None,
        }
    }
    fn uniform(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        // 53 bits in (0, 1].
        ((z >> 11) as f64 + 1.) / (1_u64 << 53) as f64
    }
    fn next(&mut self, sigma: f64) -> f64 {
        if let Some(z) = self.spare.take() {
            return sigma * z;
        }
        let (u, v) = (self.uniform(), self.uniform());
        let r = (-2. * u.ln()).sqrt();
        let (s, c) = (2. * PI * v).sin_cos();
        self.spare = Some(r * s);
        sigma * r * c
    }
}

/// A measurement of `motion` with `load`, generated in code: `samples` samples at `rate_hz`, the
/// markers and the force each with Gaussian noise from `seed`. `shoulder_sway` (m) moves the
/// shoulder marker sideways to test the fixed-base condition.
#[allow(
    clippy::too_many_arguments,
    reason = "the synthetic measurement's declared inputs"
)]
pub fn synthetic(
    chain: &Chain,
    motion: &Motion,
    load: &Load,
    noise: Noise,
    rate_hz: f64,
    samples: usize,
    seed: u64,
    shoulder_sway: f64,
) -> Measurement {
    let mut gauss = Gauss::new(seed);
    let (l1, l2) = lengths(chain);
    let mut m = Measurement {
        rate_hz,
        shoulder: Vec::with_capacity(samples),
        elbow: Vec::with_capacity(samples),
        wrist: Vec::with_capacity(samples),
        force: Some(Vec::with_capacity(samples)),
        grip: load.grip,
        source: format!(
            "synthetic: {} Hz, {:.1} mm marker and {:.2} N force noise, seed {seed}",
            rate_hz,
            noise.marker * 1e3,
            noise.force
        ),
    };
    for i in 0..samples {
        let t = i as f64 / rate_hz;
        let k = motion.at(t);
        let (e1, _) = axes(k.q[0]);
        let (e2, _) = axes(k.q[0] + k.q[1]);
        let elbow = [l1 * e1[0], l1 * e1[1]];
        let wrist = [elbow[0] + l2 * e2[0], elbow[1] + l2 * e2[1]];
        let mut noisy = |p: V2, sigma: f64| [p[0] + gauss.next(sigma), p[1] + gauss.next(sigma)];
        let sway = shoulder_sway * (2. * PI * motion.hertz * t).sin();
        m.shoulder.push(noisy([sway, 0.], noise.marker));
        m.elbow.push(noisy(elbow, noise.marker));
        m.wrist.push(noisy(wrist, noise.marker));
        let f = hand_force(chain, load, &k);
        let measured = noisy(f, noise.force);
        if let Some(force) = m.force.as_mut() {
            force.push(measured);
        }
    }
    m
}

/// What the method is set to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Samples each side of the smoothing window's centre.
    pub half_window: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self { half_window: 15 }
    }
}

/// A run's admitted resources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quota {
    pub samples: usize,
    pub replicas: usize,
}

impl Default for Quota {
    fn default() -> Self {
        Self {
            samples: 100_000,
            replicas: 64,
        }
    }
}

/// Why an estimate is refused.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The segments are not a usable two-link chain.
    Segments(&'static str),
    /// The markers, the force or the rate are malformed or too few.
    Measurement(&'static str),
    /// The shoulder marker moved: the fixed-base model does not apply.
    BaseMoved {
        metres: f64,
    },
    Quota(&'static str),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Segments(why) => write!(f, "segments: {why}"),
            Refusal::Measurement(why) => write!(f, "measurement: {why}"),
            Refusal::BaseMoved { metres } => write!(
                f,
                "the shoulder moved {:.1} mm: the fixed-shoulder model does not apply",
                metres * 1e3
            ),
            Refusal::Quota(why) => write!(f, "quota: {why}"),
        }
    }
}

impl std::error::Error for Refusal {}

/// The native result: the loads at every estimated sample, with what they rest on.
#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    pub loads: Vec<Loads>,
    /// Samples left unestimated at each end (the smoothing window's half).
    pub excluded: usize,
    pub map: JointMap,
    /// The measurement's source and the segment parameters' source.
    pub sources: [String; 2],
    /// What these net loads cannot tell apart.
    pub underdetermined: Vec<&'static str>,
}

/// The fixed-base threshold on the shoulder marker, m.
pub const BASE_TOLERANCE: f64 = 0.006;

/// Quadratic Savitzky–Golay value, first and second derivative at each centre.
fn smooth(y: &[f64], m: usize, dt: f64) -> Vec<[f64; 3]> {
    let n = y.len();
    let width = 2 * m + 1;
    if n < width {
        return Vec::new();
    }
    let ks: Vec<f64> = (0..width).map(|k| k as f64 - m as f64).collect();
    let s2: f64 = ks.iter().map(|k| k * k).sum();
    let s4: f64 = ks.iter().map(|k| k.powi(4)).sum();
    let count = width as f64;
    let det = count * s4 - s2 * s2;
    (m..n - m)
        .map(|i| {
            let w = &y[i - m..=i + m];
            let (mut t0, mut t1, mut t2) = (0_f64, 0_f64, 0_f64);
            for (k, v) in ks.iter().zip(w) {
                t0 += v;
                t1 += k * v;
                t2 += k * k * v;
            }
            let c = (s4 * t0 - s2 * t2) / det;
            let b = t1 / s2;
            let a = (count * t2 - s2 * t0) / det;
            [c, b / dt, 2. * a / (dt * dt)]
        })
        .collect()
}

fn unwrap(angles: &mut [f64]) {
    for i in 1..angles.len() {
        let mut a = angles[i];
        while a - angles[i - 1] > PI {
            a -= 2. * PI;
        }
        while a - angles[i - 1] < -PI {
            a += 2. * PI;
        }
        angles[i] = a;
    }
}

/// Estimates the joint loads of `m` on the two segments of `chain`.
pub fn estimate(
    chain: &Chain,
    m: &Measurement,
    settings: Settings,
    map: &JointMap,
    quota: Quota,
) -> Result<Estimate, Refusal> {
    chain
        .validate()
        .map_err(|_| Refusal::Segments("a valid chain"))?;
    if chain.links.len() != 2 {
        return Err(Refusal::Segments("exactly two segments"));
    }
    let n = m.shoulder.len();
    if n > quota.samples {
        return Err(Refusal::Quota("samples a run"));
    }
    if !(m.rate_hz.is_finite() && (50.0..=1000.).contains(&m.rate_hz)) {
        return Err(Refusal::Measurement("a rate of 50 to 1000 Hz"));
    }
    if m.elbow.len() != n || m.wrist.len() != n || m.force.as_ref().is_some_and(|f| f.len() != n) {
        return Err(Refusal::Measurement("every channel has the same samples"));
    }
    let h = settings.half_window;
    if h < 2 || n < 2 * h + 3 {
        return Err(Refusal::Measurement(
            "more samples than the smoothing window",
        ));
    }
    let finite = |c: &[V2]| c.iter().flatten().all(|v| v.is_finite());
    if !finite(&m.shoulder)
        || !finite(&m.elbow)
        || !finite(&m.wrist)
        || !m.force.as_deref().is_none_or(finite)
        || !m.grip.is_finite()
    {
        return Err(Refusal::Measurement("finite markers, force and grip"));
    }
    // The fixed base: the shoulder marker stays within the tolerance of its mean.
    let mean = m
        .shoulder
        .iter()
        .fold([0., 0.], |s, p| [s[0] + p[0], s[1] + p[1]]);
    let mean = [mean[0] / n as f64, mean[1] / n as f64];
    let moved = m
        .shoulder
        .iter()
        .map(|p| ((p[0] - mean[0]).powi(2) + (p[1] - mean[1]).powi(2)).sqrt())
        .fold(0., f64::max);
    if moved > BASE_TOLERANCE {
        return Err(Refusal::BaseMoved { metres: moved });
    }
    let dt = 1. / m.rate_hz;
    let mut upper: Vec<f64> = m
        .elbow
        .iter()
        .map(|e| (e[1] - mean[1]).atan2(e[0] - mean[0]))
        .collect();
    let mut fore: Vec<f64> = m
        .elbow
        .iter()
        .zip(&m.wrist)
        .map(|(e, w)| (w[1] - e[1]).atan2(w[0] - e[0]))
        .collect();
    unwrap(&mut upper);
    unwrap(&mut fore);
    let su = smooth(&upper, h, dt);
    let sf = smooth(&fore, h, dt);
    let forces = m.force.as_ref().map(|f| {
        let fx: Vec<f64> = f.iter().map(|v| v[0]).collect();
        let fy: Vec<f64> = f.iter().map(|v| v[1]).collect();
        (smooth(&fx, h, dt), smooth(&fy, h, dt))
    });
    let loads = su
        .iter()
        .zip(&sf)
        .enumerate()
        .map(|(k, (a, b))| {
            let kin = Kinematics {
                q: [a[0], b[0] - a[0]],
                rate: [a[1], b[1] - a[1]],
                acceleration: [a[2], b[2] - a[2]],
            };
            let f = forces
                .as_ref()
                .map_or([0., 0.], |(fx, fy)| [fx[k][0], fy[k][0]]);
            recursion(chain, &kin, f, m.grip, (k + h) as f64 * dt)
        })
        .collect();
    let mut underdetermined = vec![
        "how each net moment splits between muscles, tendons and ligaments",
        "co-contraction: equal and opposite muscle moments leave the net moment unchanged",
        "segment masses and inertias: taken from the table, not identified from the motion",
    ];
    if m.force.is_none() {
        underdetermined.push("the hand load: no force was measured, the loads assume none");
    }
    Ok(Estimate {
        loads,
        excluded: h,
        map: map.clone(),
        sources: [m.source.clone(), SEGMENT_SOURCE.to_string()],
        underdetermined,
    })
}

/// An estimate against the reference: RMS and largest error `[shoulder, elbow]` (N·m), and the
/// reference's largest moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Comparison {
    pub rms: [f64; 2],
    pub max: [f64; 2],
    pub peak: f64,
}

impl Comparison {
    /// Whether the method's error bounds hold.
    pub fn within(&self) -> bool {
        self.rms.iter().all(|e| e.is_finite() && *e <= 0.25)
            && self.max.iter().all(|e| e.is_finite() && *e <= 1.0)
    }
}

/// The reference moments at every estimated sample.
pub fn reference_moments(
    chain: &Chain,
    motion: &Motion,
    load: &Load,
    e: &Estimate,
) -> Vec<[f64; 2]> {
    e.loads
        .iter()
        .map(|l| {
            let k = motion.at(l.time_s);
            reference(chain, &k, hand_force(chain, load, &k), load.grip)
        })
        .collect()
}

pub fn compare(chain: &Chain, motion: &Motion, load: &Load, e: &Estimate) -> Comparison {
    let reference = reference_moments(chain, motion, load, e);
    let mut sum = [0_f64; 2];
    let mut max = [0_f64; 2];
    let mut peak = 0_f64;
    for (l, r) in e.loads.iter().zip(&reference) {
        for (j, (est, exact)) in [l.shoulder_nm, l.elbow_nm].iter().zip(r).enumerate() {
            let d = est - exact;
            sum[j] += d * d;
            max[j] = max[j].max(d.abs());
            peak = peak.max(exact.abs());
        }
    }
    let count = e.loads.len().max(1) as f64;
    Comparison {
        rms: [(sum[0] / count).sqrt(), (sum[1] / count).sqrt()],
        max,
        peak,
    }
}

/// The spread of the estimate over noise replicas and its sensitivity to the segment parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Uncertainty {
    pub replicas: usize,
    /// Mean over samples of the replicas' standard deviation, `[shoulder, elbow]` (N·m).
    pub sigma: [f64; 2],
    /// The largest distance of the replicas' mean from the reference (N·m).
    pub mean_error: [f64; 2],
    /// The largest moment change when every segment mass and inertia is 10 % higher (N·m).
    pub parameters: [f64; 2],
}

/// Why a replica run ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Cancelled { replicas: usize },
}

/// Runs `replicas` noise replicas of the synthetic measurement (seeds `seed`, `seed + 1`, …),
/// within `quota`. A cancellation keeps the replicas done; at least two are needed for a spread.
#[allow(
    clippy::too_many_arguments,
    reason = "the replica study's declared inputs"
)]
pub fn uncertainty(
    chain: &Chain,
    motion: &Motion,
    load: &Load,
    noise: Noise,
    samples: usize,
    replicas: usize,
    seed: u64,
    quota: Quota,
    cancel: impl Fn() -> bool,
) -> Result<(Uncertainty, Option<Stop>), Refusal> {
    if replicas > quota.replicas {
        return Err(Refusal::Quota("replicas a run"));
    }
    if replicas < 2 {
        return Err(Refusal::Quota("at least two replicas"));
    }
    let settings = Settings::default();
    let map = JointMap::default();
    let mut runs: Vec<Estimate> = Vec::with_capacity(replicas);
    let mut stopped = None;
    for r in 0..replicas {
        if cancel() {
            stopped = Some(Stop::Cancelled { replicas: r });
            break;
        }
        let m = synthetic(
            chain,
            motion,
            load,
            noise,
            100.,
            samples,
            seed.wrapping_add(r as u64),
            0.,
        );
        runs.push(estimate(chain, &m, settings, &map, quota)?);
    }
    let done = runs.len();
    let Some(first) = runs.first() else {
        return Err(Refusal::Quota("cancelled before any replica"));
    };
    let reference = reference_moments(chain, motion, load, first);
    let count = first.loads.len();
    let (mut sigma, mut mean_error) = ([0_f64; 2], [0_f64; 2]);
    for (s, exact) in reference.iter().enumerate().take(count) {
        for j in 0..2 {
            let values: Vec<f64> = runs
                .iter()
                .map(|e| {
                    let l = e.loads[s];
                    if j == 0 { l.shoulder_nm } else { l.elbow_nm }
                })
                .collect();
            let mean = values.iter().sum::<f64>() / done as f64;
            let var = if done > 1 {
                values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (done - 1) as f64
            } else {
                0.
            };
            sigma[j] += var.sqrt() / count.max(1) as f64;
            mean_error[j] = mean_error[j].max((mean - exact[j]).abs());
        }
    }
    // Sensitivity: the same first measurement through segments 10 % heavier.
    let mut heavier = chain.clone();
    for l in &mut heavier.links {
        l.mass *= 1.1;
        l.inertia *= 1.1;
    }
    let m = synthetic(chain, motion, load, noise, 100., samples, seed, 0.);
    let base = estimate(chain, &m, settings, &map, quota)?;
    let shifted = estimate(&heavier, &m, settings, &map, quota)?;
    let mut parameters = [0_f64; 2];
    for (a, b) in base.loads.iter().zip(&shifted.loads) {
        parameters[0] = parameters[0].max((a.shoulder_nm - b.shoulder_nm).abs());
        parameters[1] = parameters[1].max((a.elbow_nm - b.elbow_nm).abs());
    }
    Ok((
        Uncertainty {
            replicas: done,
            sigma,
            mean_error,
            parameters,
        },
        stopped,
    ))
}

/// The bench's case: a 70 kg subject's arm with stage 038's fixture lengths (0.30 m and 0.25 m),
/// a 2 kg load gripped 0.33 m from the elbow, the default motion, 1 mm and 0.2 N noise.
pub fn bench_case() -> (Chain, Motion, Load, Noise) {
    (
        arm(70., 0.30, 0.25),
        Motion::default(),
        Load {
            mass: 2.,
            grip: 0.33,
        },
        Noise {
            marker: 0.001,
            force: 0.2,
        },
    )
}

#[cfg(test)]
mod tests;
