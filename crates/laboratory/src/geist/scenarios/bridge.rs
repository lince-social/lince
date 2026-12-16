//! Thirty simulated stones. Planning is replaceable. The same moving-load
//! scorer examines every placement and repeats it with assistance withdrawn.
//! This simplified rectangular-section study is not a real bridge design.
use crate::geist::site::stock::{Boundary, Change, Component, Ledger, Location, Lot, Product};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const G: f64 = 9.81;
const STEP_S: f64 = 0.020;
const SIGNAL_S: f64 = 0.100;
const LANES: [f64; 3] = [-0.4, 0., 0.4];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stone {
    pub id: u64,
    /// Metres. The long axis is initially parallel to the bank.
    pub size: [f64; 3],
    pub initial: [f64; 2],
    pub density_kg_m3: f64,
    pub friction: f64,
    pub tensile_pa: f64,
}

impl Stone {
    fn kg(self) -> f64 {
        self.size.iter().product::<f64>() * self.density_kg_m3
    }

    fn eligible(self, channel_m: f64) -> bool {
        self.size[0] >= channel_m + 0.4 - 1e-9
            && (self.size[1] - 0.4).abs() < 1e-9
            && (self.size[2] - 0.16).abs() < 1e-9
            && self.friction > 0.
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stream {
    pub stones: Vec<Stone>,
    pub width_m: f64,
    pub bank_height_m: f64,
    pub water_depth_m: f64,
    pub slope: f64,
    pub roughness: f64,
    pub cart_kg: f64,
    pub track_m: f64,
    pub wheelbase_m: f64,
    pub speed_m_s: f64,
}

impl Default for Stream {
    fn default() -> Self {
        Self::reference_v1()
    }
}

impl Stream {
    // Original named study. Earlier archives included only the outcomes.
    // Preserve this definition if the editable defaults change.
    fn reference_v1() -> Self {
        let stones = (1..=30)
            .map(|id| {
                let (size, initial) = if id <= 3 {
                    ([2.4, 0.4, 0.16], [-2. - 0.6 * (id - 1) as f64, 0.])
                } else {
                    let i = id - 4;
                    (
                        [0.5, 0.3, 0.2],
                        [-8. - (i % 9) as f64, -2. + (i / 9) as f64],
                    )
                };
                Stone {
                    id,
                    size,
                    initial,
                    density_kg_m3: 2600.,
                    friction: 0.6,
                    tensile_pa: 2e6,
                }
            })
            .collect();
        Self {
            stones,
            width_m: 2.,
            bank_height_m: 0.8,
            water_depth_m: 0.5,
            slope: 0.001,
            roughness: 0.03,
            cart_kg: 240.,
            track_m: 0.6,
            wheelbase_m: 0.8,
            speed_m_s: 0.25,
        }
    }
}

impl Stream {
    fn validate(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        if self.stones.len() > 64
            || self.stones.is_empty()
            || self.stones.iter().any(|s| {
                s.id == 0
                    || s.id >= 10_000
                    || !ids.insert(s.id)
                    || !s.size.iter().all(|v| (0.01..=20.).contains(v))
                    || !s
                        .initial
                        .iter()
                        .all(|v| v.is_finite() && v.abs() <= 10_000.)
                    || !(100.0..=20_000.).contains(&s.density_kg_m3)
                    || !(0.0..=3.).contains(&s.friction)
                    || !(1.0..=1e12).contains(&s.tensile_pa)
            })
            || ![
                self.width_m,
                self.bank_height_m,
                self.water_depth_m,
                self.track_m,
                self.wheelbase_m,
                self.speed_m_s,
            ]
            .iter()
            .all(|v| (0.01..=20.).contains(v))
            || !(0.0..=1.).contains(&self.slope)
            || !(0.001..=1.).contains(&self.roughness)
            || !(1.0..=10_000.).contains(&self.cart_kg)
            || self.water_depth_m >= self.bank_height_m
        {
            return Err("invalid modeled stone, cart or channel".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Policy {
    Central,
    Neighbours {
        delay_ticks: u8,
        drop_sender: Option<u64>,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Placement {
    pub stone: u64,
    pub centre: [f64; 2],
    pub quarter_turn: bool,
    pub bottom_m: f64,
    /// Temporary vertical restraint, released for the passive trial.
    pub held: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Arrangement {
    pub policy: Policy,
    pub placements: Vec<Placement>,
    pub messages: u64,
    pub lost: u64,
    pub collisions: u64,
    pub planning_s: f64,
    pub work_j: f64,
    pub unresolved: usize,
    pub ledger: Ledger,
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The central planner searches ordered, distinct assignments. It does not
/// know any privileged slab IDs. Equal-cost matches use stable ID order.
fn central(stream: &Stream) -> Vec<(u64, usize)> {
    let mut usable: Vec<_> = stream
        .stones
        .iter()
        .filter(|s| s.eligible(stream.width_m))
        .collect();
    usable.sort_by_key(|s| s.id);
    let mut best = Vec::new();
    let mut cost = f64::INFINITY;
    for a in &usable {
        for b in &usable {
            for c in &usable {
                if a.id == b.id || a.id == c.id || b.id == c.id {
                    continue;
                }
                let trial = [a, b, c];
                let work: f64 = trial
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        (distance(s.initial, [0., LANES[i]]) * s.friction + 0.2) * s.kg() * G
                    })
                    .sum();
                if work < cost {
                    cost = work;
                    best = trial.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
                }
            }
        }
    }
    best
}

#[derive(Clone, Copy)]
struct Message {
    due: u16,
    recipient: u64,
    payload: [u8; 16],
}

/// Only the facilitator knows global positions. The controller receives a
/// direction across the channel, its own shape and the delivered 16-byte
/// beacons of at most four neighbours within three metres.
fn local(stream: &Stream, delay: u8, drop: Option<u64>) -> (Vec<(u64, usize)>, u64, u64, u16) {
    let mut neighbors = BTreeMap::new();
    let mut mail: Vec<Message> = Vec::new();
    let mut heard = BTreeMap::<u64, BTreeSet<u64>>::new();
    let mut messages = 0;
    let mut lost = 0;
    for s in &stream.stones {
        let mut nearest: Vec<_> = stream
            .stones
            .iter()
            .filter(|t| t.id != s.id)
            .map(|t| (distance(s.initial, t.initial), t.id))
            .filter(|(d, _)| *d <= 3.)
            .collect();
        nearest.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        nearest.truncate(4);
        neighbors.insert(s.id, nearest);
        if s.eligible(stream.width_m) {
            heard.insert(s.id, BTreeSet::from([s.id]));
        }
    }
    // Keep only mutual channels. Without this filter one popular transmitter
    // could have arbitrarily many recipients despite the four-neighbour limit.
    let proposed = neighbors.clone();
    for (&id, peers) in &mut neighbors {
        peers.retain(|&(_, other)| proposed[&other].iter().any(|&(_, p)| p == id));
    }
    // A delayed beacon must actually arrive before it counts.
    for tick in 0u16..=8 {
        for m in mail.iter().filter(|m| m.due == tick) {
            let id = u64::from_le_bytes(m.payload[..8].try_into().expect("message header"));
            let width = u64::from_le_bytes(m.payload[8..].try_into().expect("message body"));
            if width > 0
                && let Some(peers) = heard.get_mut(&m.recipient)
            {
                peers.insert(id);
            }
        }
        if (!heard.is_empty() && heard.values().all(|ids| ids.len() >= 3)) || tick == 8 {
            let claims = heard
                .into_iter()
                .filter_map(|(id, peers)| {
                    // Stable rank is a function of the locally heard set only.
                    let rank = peers.iter().position(|&p| p == id)?;
                    (rank < LANES.len()).then_some((id, rank))
                })
                .collect();
            return (claims, messages, lost, tick);
        }
        for (&recipient, peers) in &neighbors {
            if heard.get(&recipient).is_some_and(|peers| peers.len() >= 3) {
                continue;
            }
            for &(_, sender) in peers {
                messages += 1;
                if drop == Some(sender) {
                    lost += 1;
                    continue;
                }
                let mut payload = [0u8; 16];
                payload[..8].copy_from_slice(&sender.to_le_bytes());
                let width_mm: u64 = if heard.contains_key(&sender) { 400 } else { 0 };
                payload[8..].copy_from_slice(&width_mm.to_le_bytes());
                mail.push(Message {
                    due: tick + 1 + u16::from(delay),
                    recipient,
                    payload,
                });
            }
        }
    }
    unreachable!("bounded controller always returns at the final tick")
}

pub fn plan(stream: &Stream, policy: Policy) -> Result<Arrangement, String> {
    stream.validate()?;
    let (mut claims, messages, lost, ticks) = match policy {
        Policy::Central => (central(stream), 0, 0, 1),
        Policy::Neighbours {
            delay_ticks,
            drop_sender,
        } => {
            if drop_sender.is_some_and(|id| !stream.stones.iter().any(|s| s.id == id)) {
                return Err("Unknown signal sender".into());
            }
            local(stream, delay_ticks, drop_sender)
        }
    };
    claims.sort_by_key(|&(id, lane)| (lane, id));
    let mut locations = BTreeMap::new();
    let mut lots = Vec::new();
    for s in &stream.stones {
        locations.insert(
            s.id,
            Location {
                name: format!("Stone {} on bank", s.id),
                east_north_mm: s.initial.map(|v| (v * 1000.).round() as i64),
                custodian: 1,
                capacity_g: u64::MAX,
            },
        );
        lots.push(Lot::single(
            s.id,
            "Stone",
            s.id,
            Component::Stone,
            (s.kg() * 1000.).round() as u64,
        ));
    }
    for (i, y) in LANES.iter().enumerate() {
        locations.insert(
            10_000 + i as u64,
            Location {
                name: format!("Span {}", i + 1),
                east_north_mm: [0, (y * 1000.).round() as i64],
                custodian: 1,
                capacity_g: u64::MAX,
            },
        );
    }
    lots.sort_by_key(|l| l.id);
    let mut ledger = Ledger::new(1, 1, locations, lots)?;
    let mut placements = Vec::new();
    let mut occupied = BTreeSet::new();
    let mut collisions = 0;
    let mut work_j = 0.;
    let mut elapsed = f64::from(ticks) * SIGNAL_S;
    for (id, lane) in claims {
        if !occupied.insert(lane) {
            collisions += 1;
            continue;
        }
        let s = stream
            .stones
            .iter()
            .find(|s| s.id == id)
            .ok_or("unknown stone")?;
        let centre = [0., LANES[lane]];
        let movement = distance(s.initial, centre);
        // The synthetic mover pays sliding and a 0.2 m lift for rotation and
        // clearance. Movements are serialized so loads do not pass through peers.
        work_j += s.kg() * G * (s.friction * movement + 0.2);
        elapsed += movement / 0.5 + 2.;
        placements.push(Placement {
            stone: id,
            centre,
            quarter_turn: true,
            bottom_m: stream.bank_height_m,
            held: false,
        });
        let mut lot = ledger.lot(id).ok_or("unavailable stone")?.clone();
        lot.at = 10_000 + lane as u64;
        let out = Product::split(id, lot);
        let change = Change {
            transaction: id,
            holder: 1,
            geometry: 1,
            until_s: elapsed.ceil() as u64 + 1,
            inputs: out.from.clone(),
            outputs: vec![out],
            boundary: Boundary::Internal,
        };
        ledger.reserve(ledger.revision(), elapsed.floor() as u64, change.clone())?;
        ledger.commit(&change, 1, elapsed.ceil() as u64)?;
    }
    ledger.audit()?;
    Ok(Arrangement {
        policy,
        unresolved: LANES.len() - placements.len(),
        placements,
        messages,
        lost,
        collisions,
        planning_s: elapsed,
        work_j,
        ledger,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Outcome {
    Passive,
    Assisted,
    Incomplete,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Crossing {
    pub offset_m: f64,
    pub outcome: Outcome,
    pub steps: u64,
    pub first_failure_s: Option<f64>,
    pub open_area_m2: f64,
    pub discharge_m3_s: f64,
    pub baseline_m3_s: f64,
    pub wheel_drops: u64,
    pub min_bearing_m: f64,
    pub peak_reaction_n: f64,
    pub peak_stress_pa: f64,
    pub drift_m: f64,
    pub restraint_ns: f64,
}

fn discharge(width: f64, depth: f64, slope: f64, roughness: f64) -> f64 {
    let area = width * depth;
    let radius = area / (width + 2. * depth);
    area * radius.powf(2. / 3.) * slope.sqrt() / roughness
}

struct Span {
    x: f64,
    y: f64,
    length: f64,
    width: f64,
    thickness: f64,
    bottom: f64,
    stone: Stone,
    held: bool,
    shift: f64,
    velocity: f64,
}

fn spans(stream: &Stream, placements: &[Placement], release: bool) -> Result<Vec<Span>, String> {
    if placements.len() > stream.stones.len() {
        return Err("Too many slab placements".into());
    }
    let mut ids = BTreeSet::new();
    let mut spans = Vec::<Span>::new();
    for p in placements {
        let stone = *stream
            .stones
            .iter()
            .find(|s| s.id == p.stone)
            .ok_or("unknown slab")?;
        if !ids.insert(stone.id)
            || !p.centre.iter().all(|v| v.is_finite() && v.abs() <= 10_000.)
            || !(0.0..=10_000.).contains(&p.bottom_m)
        {
            return Err("duplicate slab or invalid pose".into());
        }
        let [a, b, t] = stone.size;
        let (length, width) = if p.quarter_turn { (a, b) } else { (b, a) };
        let [x, y] = p.centre;
        if spans.iter().any(|s| {
            (s.x - x).abs() < (s.length + length) * 0.5 - 1e-9
                && (s.y - y).abs() < (s.width + width) * 0.5 - 1e-9
                && s.bottom < p.bottom_m + t
                && p.bottom_m < s.bottom + s.thickness
        }) {
            return Err("interpenetrating stones".into());
        }
        spans.push(Span {
            x,
            y,
            length,
            width,
            thickness: t,
            bottom: p.bottom_m,
            stone,
            held: p.held && !release,
            shift: 0.,
            velocity: 0.,
        });
    }
    Ok(spans)
}

/// The normal 20 ms integration grid can step over an entire channel or a
/// gap between held stones. Split at the deck edges in travel coordinates.
/// For each axle add one interior sample wherever no regular tick lies in
/// an interval. These samples participate in the same load and drift solve.
fn traversal_times(stream: &Stream, spans: &[Span]) -> Result<Vec<(f64, f64)>, String> {
    let travel = stream.width_m + stream.wheelbase_m;
    let duration = travel / stream.speed_m_s;
    let steps = (travel / (stream.speed_m_s * STEP_S)).ceil() as u64;
    if steps > 100_000 {
        return Err("cart crossing step budget exhausted".into());
    }
    let mut extra = Vec::new();
    let mut edges = vec![0., stream.width_m];
    for span in spans {
        for edge in [span.x - span.length * 0.5, span.x + span.length * 0.5] {
            let x = edge + stream.width_m * 0.5;
            if x > 0. && x < stream.width_m {
                edges.push(x);
            }
        }
    }
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    for pair in edges.windows(2) {
        for axle in [0., stream.wheelbase_m] {
            let start = (pair[0] + axle) / stream.speed_m_s;
            let end = (pair[1] + axle) / stream.speed_m_s;
            let next = ((start / STEP_S).floor() + 1.) * STEP_S;
            if next <= start || next >= end {
                extra.push((start + end) * 0.5);
            }
        }
    }
    let regular = (0..=steps).map(|i| (i as f64 * STEP_S).min(duration));
    if extra.is_empty() {
        // Preserve the fixed-step arithmetic used by saved reference trials.
        return Ok(regular
            .map(|t| (t, (duration - t).clamp(0., STEP_S)))
            .collect());
    }
    let mut times: Vec<_> = regular.chain(extra).collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    if times.len() > 100_001 {
        return Err("cart crossing step budget exhausted".into());
    }
    Ok(times
        .iter()
        .enumerate()
        .map(|(i, &time)| (time, times.get(i + 1).map_or(0., |next| next - time)))
        .collect())
}

/// The cart is supported on flush bank approaches until each wheel enters
/// the channel. Quasi-static bearing reactions and stresses are recomputed
/// from individual wheel locations, including the two-bank transition.
pub fn cross(
    stream: &Stream,
    placements: &[Placement],
    offset_m: f64,
    release: bool,
) -> Result<Crossing, String> {
    stream.validate()?;
    if !offset_m.is_finite() || offset_m.abs() > 10_000. {
        return Err("bad traversal".into());
    }
    let mut spans = spans(stream, placements, release)?;
    let base = discharge(
        stream.width_m,
        stream.water_depth_m,
        stream.slope,
        stream.roughness,
    );
    let mut trial = Crossing {
        offset_m,
        outcome: Outcome::Passive,
        steps: 0,
        first_failure_s: None,
        open_area_m2: stream.width_m * stream.bank_height_m,
        discharge_m3_s: base,
        baseline_m3_s: base,
        wheel_drops: 0,
        min_bearing_m: stream.width_m,
        peak_reaction_n: 0.,
        peak_stress_pa: 0.,
        drift_m: 0.,
        restraint_ns: 0.,
    };
    let half = stream.width_m * 0.5;
    let mut wheels = vec![Vec::with_capacity(4); spans.len()];
    for (time, dt) in traversal_times(stream, &spans)? {
        let front = -half + time * stream.speed_m_s;
        trial.steps += 1;
        for loads in &mut wheels {
            loads.clear();
        }
        let mut supported = true;
        for x in [front, front - stream.wheelbase_m] {
            if x <= -half || x >= half {
                continue;
            }
            for y in [
                offset_m - stream.track_m * 0.5,
                offset_m + stream.track_m * 0.5,
            ] {
                let index = spans.iter().position(|s| {
                    (x - s.x - s.shift).abs() <= s.length * 0.5
                        && (y - s.y).abs() <= s.width * 0.5
                        && (s.bottom + s.thickness - stream.bank_height_m - 0.16).abs() <= 0.01
                });
                if let Some(i) = index {
                    wheels[i].push(x);
                } else {
                    trial.wheel_drops += 1;
                    supported = false;
                }
            }
        }
        for (s, loads) in spans.iter_mut().zip(&mut wheels) {
            let centre = s.x + s.shift;
            let bearing = (s.length - stream.width_m) * 0.5 - centre.abs();
            trial.min_bearing_m = trial.min_bearing_m.min(bearing);
            let submerged = (stream.water_depth_m - s.bottom).clamp(0., s.thickness);
            let wetted = (stream.water_depth_m - submerged).max(0.);
            trial.open_area_m2 = trial.open_area_m2.min(stream.width_m * s.bottom);
            trial.discharge_m3_s = trial.discharge_m3_s.min(discharge(
                stream.width_m,
                wetted,
                stream.slope,
                stream.roughness,
            ));
            let weight = s.stone.kg() * G;
            let load = stream.cart_kg * G * 0.25;
            let total = weight + load * loads.len() as f64;
            let right = (weight * (centre + half)
                + loads.iter().map(|x| load * (x + half)).sum::<f64>())
                / stream.width_m;
            let left = total - right;
            trial.peak_reaction_n = trial.peak_reaction_n.max(left).max(right);
            // Between point loads, the uniform self-weight makes moment
            // quadratic. Check both bearings, each load and every admissible
            // zero-shear point, including off-centre wheel positions.
            loads.sort_by(f64::total_cmp);
            let density = weight / s.length;
            let extrema = (0..=loads.len()).filter_map(|k| {
                let lo = if k == 0 { -half } else { loads[k - 1] };
                let hi = loads.get(k).copied().unwrap_or(half);
                let x = centre - s.length * 0.5 + (left - k as f64 * load) / density;
                (x >= lo && x <= hi).then_some(x)
            });
            let mut max_moment: f64 = 0.;
            for x in loads.iter().copied().chain([-half, half]).chain(extrema) {
                let arm = x + half;
                let moment = left * arm
                    - weight / s.length * (x - centre + s.length * 0.5).powi(2) * 0.5
                    - loads.iter().map(|u| load * (x - u).max(0.)).sum::<f64>();
                max_moment = max_moment.max(moment.abs());
            }
            let stress = max_moment * 6. / (s.width * s.thickness.powi(2));
            trial.peak_stress_pa = trial.peak_stress_pa.max(stress);
            let friction = s.stone.friction * total;
            let rolling = 0.025 * load * loads.len() as f64;
            let lost_contact = bearing < 0.15
                || (s.bottom - stream.bank_height_m).abs() > 1e-6
                || left < 0.
                || right < 0.;
            if s.held {
                trial.restraint_ns += total * dt;
            } else {
                let prior = s.velocity;
                let acceleration = (rolling - friction) / s.stone.kg();
                let sliding = if acceleration < 0. {
                    dt.min(-prior / acceleration)
                } else {
                    dt
                };
                s.velocity = (prior + acceleration * dt).max(0.);
                s.shift += 0.5 * (prior + s.velocity) * sliding;
                trial.drift_m = trial.drift_m.max(s.shift.abs());
                if lost_contact || s.shift.abs() > 0.005 {
                    supported = false;
                }
            }
            if stress > s.stone.tensile_pa || s.bottom < stream.water_depth_m + 0.1 {
                supported = false;
            }
        }
        if !supported || trial.discharge_m3_s < base * 0.99 || base <= 0. {
            trial.first_failure_s.get_or_insert(time);
        }
    }
    trial.outcome = if trial.first_failure_s.is_some() {
        Outcome::Incomplete
    } else if trial.restraint_ns > 0. {
        Outcome::Assisted
    } else {
        Outcome::Passive
    };
    Ok(trial)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Trial {
    pub arrangement: Arrangement,
    pub centered: Crossing,
    pub offset: Crossing,
    pub released: Crossing,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comparison {
    /// A missing source identifies an older capture. Keep its original bytes
    /// intact so reopening can check every product against the pinned branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<Stream>,
    pub summary: String,
    pub feasible: bool,
    pub simulated_steps: u64,
    pub trials: Vec<Trial>,
    pub missing: Crossing,
    pub assisted: Crossing,
    pub withdrawn: Crossing,
    pub assumptions: Vec<String>,
}

impl Comparison {
    /// Old captures can display the explicitly labeled reference geometry.
    /// The caller must never present that reconstruction as measured data.
    pub fn inspection_stream(&self) -> std::borrow::Cow<'_, Stream> {
        match &self.stream {
            Some(stream) => std::borrow::Cow::Borrowed(stream),
            None => std::borrow::Cow::Owned(Stream::reference_v1()),
        }
    }
}

pub fn compare() -> Result<Comparison, String> {
    let stream = Stream::reference_v1();
    let mut trials = Vec::new();
    let mut simulated_steps = 0;
    for policy in [
        Policy::Central,
        Policy::Neighbours {
            delay_ticks: 0,
            drop_sender: None,
        },
        Policy::Neighbours {
            delay_ticks: 2,
            drop_sender: None,
        },
        Policy::Neighbours {
            delay_ticks: 0,
            drop_sender: Some(3),
        },
    ] {
        let arrangement = plan(&stream, policy)?;
        let p = &arrangement.placements;
        let centered = cross(&stream, p, 0., false)?;
        let offset = cross(&stream, p, 0.15, false)?;
        let released = cross(&stream, p, 0., true)?;
        simulated_steps += centered.steps + offset.steps + released.steps;
        trials.push(Trial {
            arrangement,
            centered,
            offset,
            released,
        });
    }
    let mut removed = trials[0].arrangement.placements.clone();
    removed.retain(|p| p.stone != 3);
    let missing = cross(&stream, &removed, 0., true)?;
    let mut held = trials[0].arrangement.placements.clone();
    for placement in &mut held {
        placement.held = true;
        placement.bottom_m += 0.005;
    }
    let assisted = cross(&stream, &held, 0., false)?;
    let withdrawn = cross(&stream, &held, 0., true)?;
    simulated_steps += missing.steps + assisted.steps + withdrawn.steps;
    let passive = trials
        .iter()
        .filter(|t| {
            t.centered.outcome == Outcome::Passive
                && t.offset.outcome == Outcome::Passive
                && t.released.outcome == Outcome::Passive
        })
        .count();
    let feasible = trials.iter().take(2).all(|t| {
        t.centered.outcome == Outcome::Passive
            && t.offset.outcome == Outcome::Passive
            && t.released.outcome == Outcome::Passive
            && t.arrangement.unresolved == 0
    }) && missing.outcome == Outcome::Incomplete
        && assisted.outcome == Outcome::Assisted
        && withdrawn.outcome == Outcome::Incomplete;
    Ok(Comparison {
        stream: Some(stream),
        summary:format!("Bridge · {passive} passive traversals · {:.3} m³/s · {} wheel drops after removal",
            trials[0].released.discharge_m3_s,missing.wheel_drops),
        feasible,simulated_steps,trials,missing,assisted,withdrawn,
        assumptions:vec![
            "Rectangular channel with uniform steady flow, Manning roughness 0.03.".into(),
            "Simply supported slabs and quasi-static wheel loads every 20 ms. Flush bank approaches.".into(),
            "The modeled placement cost includes sliding and lift. No powered restraint after release.".into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_evaluator_under_load_and_after_release() {
        let result = compare().unwrap();
        assert!(result.feasible);
        assert!(result.missing.wheel_drops > 0);
        assert!(result.assisted.restraint_ns > 0.);
        assert_eq!(result.withdrawn.outcome, Outcome::Incomplete);
        assert_eq!(result.trials[1].released.outcome, Outcome::Passive);
        assert!(result.trials[2].arrangement.planning_s > result.trials[1].arrangement.planning_s);
        assert!(result.trials[3].arrangement.lost > 0);
    }

    #[test]
    fn local_messages_are_bounded_and_independent_of_storage_order() {
        let mut s = Stream::default();
        let policy = Policy::Neighbours {
            delay_ticks: 0,
            drop_sender: None,
        };
        let a = plan(&s, policy).unwrap();
        s.stones.reverse();
        let b = plan(&s, policy).unwrap();
        assert_eq!(a.messages, b.messages);
        assert!(a.messages <= 30 * 4);
        assert_eq!(a.work_j, b.work_j);
        assert_eq!(
            a.placements.iter().map(|p| p.stone).collect::<Vec<_>>(),
            b.placements.iter().map(|p| p.stone).collect::<Vec<_>>()
        );
        s.stones.retain(|t| t.id != 3);
        let short = plan(&s, policy).unwrap();
        assert_eq!(short.unresolved, 1);
        assert_eq!(
            cross(&s, &short.placements, 0., true).unwrap().outcome,
            Outcome::Incomplete
        );
    }

    #[test]
    fn submerged_or_sliding_deck_fails_even_with_a_path() {
        let mut s = Stream::default();
        let placement = plan(&s, Policy::Central).unwrap().placements;
        for stone in &mut s.stones {
            stone.friction = 0.;
        }
        let c = cross(&s, &placement, 0., true).unwrap();
        assert!(c.drift_m > 0.005);
        assert_eq!(c.outcome, Outcome::Incomplete);
        s.water_depth_m = 0.75;
        assert_eq!(
            cross(&s, &placement, 0., true).unwrap().outcome,
            Outcome::Incomplete
        );
    }
}

/// Author the geometry or supply a planner's actual placements. The same
/// independent traversal runs with and without temporary restraints.
pub fn inspect_crossing(
    stream: &Stream,
    policy: Option<Policy>,
    placements: Option<Vec<Placement>>,
    offsets_m: &[f64],
    removed: &[u64],
) -> Result<(Option<Arrangement>, Vec<[Crossing; 2]>), String> {
    if offsets_m.is_empty() || offsets_m.len() > 8 || removed.len() > stream.stones.len()
        || policy.is_some() == placements.is_some()
    {
        return Err("Supply either a planner or explicit placements and one to eight traversals".into());
    }
    stream.validate()?;
    let arrangement = policy.map(|p| plan(stream, p)).transpose()?;
    let mut selected = match &arrangement {
        Some(a) => a.placements.clone(),
        None => placements.ok_or("Missing placements")?,
    };
    if !removed.is_empty() {
        // A disturbance must start from a valid arrangement. Removing a
        // malformed, duplicate or overlapping placement cannot repair it.
        let original = spans(stream, &selected, false)?;
        let mut seen = BTreeSet::new();
        for &id in removed {
            if !seen.insert(id) || !original.iter().any(|s| s.stone.id == id) {
                return Err("Missing or duplicate removed placement".into());
            }
        }
        selected.retain(|p| !seen.contains(&p.stone));
    }
    let mut evidence = Vec::with_capacity(offsets_m.len());
    for &offset in offsets_m {
        evidence.push([
            cross(stream, &selected, offset, false)?,
            cross(stream, &selected, offset, true)?,
        ]);
    }
    Ok((arrangement, evidence))
}
