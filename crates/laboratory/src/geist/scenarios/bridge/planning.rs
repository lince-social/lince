//! One-pass placement from a survey of the bank and the payload brief.
//! Neither planner can consult a reference layout or the traversal result.
//! The mechanics here are a conservative screen. The owner independently
//! integrates the actual moving wheel loads, drift, clearance and flow.
use super::{G, Policy, Stone, Stream, discharge, distance};

const RADIUS_M: f64 = 3.;
const MAX_CONTACTS: usize = 4;
const LAST_SIGNAL_TICK: u16 = 8;
const EPS: f64 = 1e-9;

#[derive(Clone, Copy)]
struct Brief {
    track_m: f64,
    cart_n: f64,
    // Cover a continuous strip centred on the approaches. This permits
    // every lateral displacement up to the largest one requested.
    cover_m: f64,
}

impl Brief {
    fn new(stream: &Stream, offsets: &[f64]) -> Result<Self, String> {
        if offsets.is_empty()
            || offsets.len() > 8
            || offsets.iter().any(|d| !d.is_finite() || d.abs() > 10_000.)
        {
            return Err("Select one to eight finite crossing offsets".into());
        }
        Ok(Self {
            track_m: stream.track_m,
            cart_n: stream.cart_kg * G,
            cover_m: stream.track_m + 2. * offsets.iter().map(|x| x.abs()).fold(0., f64::max),
        })
    }
}

/// Readings in the stone's local frame. No peer coordinates or catalogue
/// of usable parts are passed to the neighbour controller.
#[derive(Clone, Copy)]
struct Survey {
    toward_bank: f64,
    near_contact_m: f64,
    far_contact_m: f64,
    approach_m: f64,
    freeboard_m: f64,
    flow_m3_s: f64,
}

impl Survey {
    fn at(stream: &Stream, stone: Stone) -> Self {
        let toward_bank = if stone.initial[0] > 0. { -1. } else { 1. };
        let range = -stone.initial[0] * toward_bank;
        let half = stream.width_m * 0.5;
        Self {
            toward_bank,
            near_contact_m: range - half,
            far_contact_m: range + half,
            approach_m: stream.approach_m,
            freeboard_m: stream.bank_height_m - stream.water_depth_m,
            flow_m3_s: discharge(
                stream.width_m,
                stream.water_depth_m,
                stream.slope,
                stream.roughness,
            ),
        }
    }
}

#[derive(Clone, Copy)]
struct Offer {
    stone: Stone,
    quarter_turn: bool,
    width_m: f64,
    centre_x: f64,
}

impl Offer {
    fn survey(stone: Stone, bank: Survey, brief: Brief) -> Option<Self> {
        let [a, b, height] = stone.size;
        if bank.freeboard_m < 0.1 || bank.flow_m3_s <= 0. || (height - bank.approach_m).abs() > 0.01
        {
            return None;
        }
        let opening = bank.far_contact_m - bank.near_contact_m;
        let advance = (bank.far_contact_m + bank.near_contact_m) * 0.5;
        let centre_x = stone.initial[0] + bank.toward_bank * advance;
        let weight = stone.kg() * G;
        // Prefer the broader usable face, then the original orientation.
        [(false, b, a), (true, a, b)]
            .into_iter()
            .filter_map(|(turn, length, width)| {
                let bearing = (length - opening) * 0.5;
                if bearing < 0.15 {
                    return None;
                }
                // If the tread is narrower than the track, at most one wheel
                // per axle can load it. Demand enough friction even at this load.
                let cart = if width < brief.track_m {
                    brief.cart_n * 0.5
                } else {
                    brief.cart_n
                };
                if stone.friction * (weight + cart) < 0.025 * cart {
                    return None;
                }
                // Symmetric overhangs. Under self-weight the moment extrema
                // occur at a bearing or at midspan. Each wheel can add at most
                // P*opening/4. This bounds stress without sampling the scorer.
                let end = bearing * bearing / 2.;
                let mid = opening * opening / 8. - end;
                let moment = weight / length * end.max(mid.abs()) + cart * opening / 4.;
                if 6. * moment > stone.tensile_pa * width * height * height {
                    return None;
                }
                Some(Self {
                    stone,
                    quarter_turn: turn,
                    width_m: width,
                    centre_x,
                })
            })
            .max_by(|a, b| {
                a.width_m
                    .total_cmp(&b.width_m)
                    .then(b.quarter_turn.cmp(&a.quarter_turn))
            })
    }

    fn work(self, y: f64) -> f64 {
        let movement = distance(self.stone.initial, [self.centre_x, y]);
        (movement * self.stone.friction + 0.2) * self.stone.kg() * G
    }

    fn claim(self, y: f64) -> Claim {
        Claim {
            id: self.stone.id,
            centre: [self.centre_x, y],
            quarter_turn: self.quarter_turn,
            width_m: self.width_m,
        }
    }
}

pub(super) struct Claim {
    pub id: u64,
    pub centre: [f64; 2],
    pub quarter_turn: bool,
    width_m: f64,
}

pub(super) struct Plan {
    pub claims: Vec<Claim>,
    pub messages: u64,
    pub lost: u64,
    pub ticks: u16,
    pub collisions: u64,
    pub unresolved: usize,
}

/// Sort by width, then stable identity. Use the smallest number of whole
/// strips that spans the requested track. On a shortage, reserve missing
/// strips of the widest available pitch. Partial decks stay aligned with
/// the intended layout instead of giving the last two stones new positions.
fn cover(widths: impl Iterator<Item = f64>, target: f64) -> (usize, f64) {
    let mut count = 0;
    let mut sum = 0.;
    let mut widest: f64 = 0.;
    for w in widths {
        count += 1;
        sum += w;
        widest = widest.max(w);
        if sum + EPS >= target {
            return (count, 0.);
        }
    }
    let reserve = if count == 0 {
        target
    } else {
        ((target - sum) / widest).ceil() * widest
    };
    (count, reserve)
}

fn cost(order: &[Offer], target: f64) -> f64 {
    // Avoid repeated allocation in the bounded exchange search. A strip's
    // centre is (width on its left - width on its right)/2.
    let mut right = [0.; 64];
    let mut width = 0.;
    for (i, o) in order.iter().enumerate().rev() {
        right[i] = width;
        width += o.width_m;
    }
    if width + EPS < target {
        return f64::INFINITY;
    }
    let mut left = 0.;
    let mut total = 0.;
    for (i, o) in order.iter().enumerate() {
        total += o.work((left - right[i]) * 0.5);
        left += o.width_m;
    }
    total
}

/// A greatest-width seed certifies coverage whenever the assessed stock
/// can cover the track. Improve transport by exchanges with both deployed
/// and spare strips. Bound work even for a dense 64-stone bank.
fn central(mut offers: Vec<Offer>, brief: Brief) -> Vec<Claim> {
    offers.sort_by(|a, b| {
        b.width_m
            .total_cmp(&a.width_m)
            .then(a.stone.id.cmp(&b.stone.id))
    });
    let (count, reserve) = cover(offers.iter().map(|o| o.width_m), brief.cover_m);
    if reserve == 0. {
        let mut best = cost(&offers[..count], brief.cover_m);
        for _ in 0..4 {
            let mut improved = false;
            for i in 0..count {
                for j in i + 1..offers.len() {
                    offers.swap(i, j);
                    let candidate = cost(&offers[..count], brief.cover_m);
                    if candidate < best {
                        improved = true;
                        best = candidate;
                    } else {
                        offers.swap(i, j);
                    }
                }
            }
            if !improved {
                break;
            }
        }
    }
    let chosen = &offers[..count];
    let mut left = 0.;
    chosen
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let right = chosen[i + 1..].iter().rev().map(|o| o.width_m).sum::<f64>() + reserve;
            let y = (left - right) * 0.5;
            left += o.width_m;
            o.claim(y)
        })
        .collect()
}

mod neighbours;

pub(super) fn assign(stream: &Stream, policy: Policy, offsets: &[f64]) -> Result<Plan, String> {
    let brief = Brief::new(stream, offsets)?;
    let (mut claims, messages, lost, ticks) = match policy {
        Policy::Central => {
            let offers = stream
                .stones
                .iter()
                .copied()
                .filter_map(|s| Offer::survey(s, Survey::at(stream, s), brief))
                .collect();
            (central(offers, brief), 0, 0, 1)
        }
        Policy::Neighbours {
            delay_ticks,
            drop_sender,
        } => {
            if drop_sender.is_some_and(|id| !stream.stones.iter().any(|s| s.id == id)) {
                return Err("Unknown signal sender".into());
            }
            neighbours::coordinate(stream, brief, delay_ticks, drop_sender)
        }
    };

    // Only the owner sees all the proposals. Admit no overlapping bodies,
    // even when two isolated neighbourhoods disagree on strip widths.
    claims.sort_by(|a, b| a.centre[1].total_cmp(&b.centre[1]).then(a.id.cmp(&b.id)));
    let mut edge = f64::NEG_INFINITY;
    let mut collisions = 0;
    claims.retain(|c| {
        if c.centre[1] - c.width_m * 0.5 < edge - EPS {
            collisions += 1;
            return false;
        }
        edge = c.centre[1] + c.width_m * 0.5;
        true
    });
    // Count independent gaps in the required continuous approach.
    let half = brief.cover_m * 0.5;
    let mut edge = -half;
    let mut unresolved = 0;
    for c in &claims {
        let left = c.centre[1] - c.width_m * 0.5;
        let right = left + c.width_m;
        if right <= -half || left >= half {
            continue;
        }
        if left > edge + EPS {
            unresolved += 1;
        }
        edge = right;
    }
    unresolved += usize::from(edge + EPS < half);
    Ok(Plan {
        claims,
        messages,
        lost,
        ticks,
        collisions,
        unresolved,
    })
}
