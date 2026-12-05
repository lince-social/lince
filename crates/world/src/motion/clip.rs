//! Clips: named, bounded sets of channels, each channel the authored curve of one shared pose
//! coordinate (a joint's turn about one axis of its rest frame, the coordinate
//! [`Pose::set_bend`] and [`Pose::bend`] use). A clip is document source; the run-time product is
//! a [`Sampled`] clip with a stated error bound against the authored curves (D11.3).
//!
//! **Pose from coordinates.** A joint's rotation is its X, then its Y, then its Z channel, each
//! about the axis of the joint's rest frame as already turned by the ones before (`qx · qy · qz`).
//! A joint without channels stays at rest.
//!
//! **The error bound.** A sampled clip keeps every channel's value at a uniform grid of the
//! kernel's clock *and at every key time*, so each interval between two samples lies inside one
//! segment of every curve. There a curve is a cubic (or a line), its second derivative is linear,
//! and linear interpolation between the samples is off by at most `h²/8 · max|f''|` over the
//! interval, the maximum being at one of its ends. The stated error is the largest such bound
//! plus what storing the samples as `f32` can add. It is a bound, not an estimate:
//! [`Sampled::measure`] checks it against the authored curves.

use std::fmt;

use lince_wire::stepping::{Clock, SECOND, Time};

use super::curve::{Curve, Interp, Key, MAX_KEYS, seconds};
use crate::math::{Quat, Vec3};
use crate::skin::rig::{Pose, Rig, valid_name};

/// The most channels a clip holds: three per joint of the largest rig.
pub const MAX_CHANNELS: usize = crate::skin::rig::MAX_JOINTS * 3;
/// The longest clip.
pub const MAX_DURATION: Time = 600 * SECOND;
/// The largest key value, in degrees (four turns).
pub const MAX_DEGREES: f64 = 1_440.0;
/// The sampling rates a bake tries, lowest first, in hertz.
pub const RATES: [u64; 4] = [30, 60, 120, 240];
/// The most samples one sampled clip keeps.
pub const MAX_SAMPLES: usize = 1 << 20;
/// A millisecond on the kernel's clock.
pub const MILLISECOND: Time = 1_000_000;

/// An axis of a joint's rest frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    /// The order a joint's rotations compose in.
    pub const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];

    pub fn vector(self) -> Vec3 {
        match self {
            Axis::X => Vec3::X,
            Axis::Y => Vec3::Y,
            Axis::Z => Vec3::Z,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Axis::X => "X",
            Axis::Y => "Y",
            Axis::Z => "Z",
        }
    }
}

/// One channel: the curve of joint `joint`'s turn about `axis`, in degrees.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub joint: u16,
    pub axis: Axis,
    pub curve: Curve,
}

/// An authored clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    pub duration: Time,
    /// A looping clip starts again at its end; every curve ends where it starts.
    pub looping: bool,
    pub channels: Vec<Channel>,
    /// Where it came from: each retarget adds "Name on rig XXXXXXXX".
    pub lineage: Vec<String>,
}

/// Why a clip cannot be used or sampled.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipError {
    Name,
    Duration(Time),
    Channels(usize),
    Joint { channel: usize, joint: u16 },
    Repeated { channel: usize },
    Keys { channel: usize, count: usize },
    Order { channel: usize, key: usize },
    Outside { channel: usize, key: usize },
    Value { channel: usize, key: usize },
    Loop { channel: usize },
    BadTolerance,
    Tolerance { wanted: f64, best: f64 },
}

impl fmt::Display for ClipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClipError::Name => write!(f, "a clip needs a name of letters, digits, '-' or '_'"),
            ClipError::Duration(d) => write!(
                f,
                "a clip lasts more than nothing and at most {} s, not {:.3} s",
                MAX_DURATION / SECOND,
                seconds(*d)
            ),
            ClipError::Channels(n) => {
                write!(f, "a clip has 1 to {MAX_CHANNELS} channels, not {n}")
            }
            ClipError::Joint { channel, joint } => write!(
                f,
                "channel {channel} drives joint {joint}, which the rig lacks"
            ),
            ClipError::Repeated { channel } => write!(
                f,
                "channel {channel} drives a joint and axis an earlier channel drives"
            ),
            ClipError::Keys { channel, count } => write!(
                f,
                "channel {channel} has {count} keys; a curve has 1 to {MAX_KEYS}"
            ),
            ClipError::Order { channel, key } => write!(
                f,
                "key {key} of channel {channel} is not after the key before it"
            ),
            ClipError::Outside { channel, key } => {
                write!(f, "key {key} of channel {channel} is after the clip's end")
            }
            ClipError::Value { channel, key } => write!(
                f,
                "key {key} of channel {channel} needs a finite value of at most {MAX_DEGREES}°"
            ),
            ClipError::Loop { channel } => write!(
                f,
                "channel {channel} of a looping clip must start at 0, end at the clip's end and end where it starts"
            ),
            ClipError::BadTolerance => write!(f, "the tolerance must be a positive number"),
            ClipError::Tolerance { wanted, best } => write!(
                f,
                "no rate up to {} Hz keeps the sampled clip within {wanted}° (the best is {best:.4}°)",
                RATES[RATES.len() - 1]
            ),
        }
    }
}

impl std::error::Error for ClipError {}

/// The time inside a clip of `duration` at `t` from its start: wrapped when it loops, held at its
/// end otherwise.
pub fn local(duration: Time, looping: bool, t: Time) -> Time {
    if looping {
        t.checked_rem(duration).unwrap_or(0)
    } else {
        t.min(duration)
    }
}

/// The pose of `joints` joints whose coordinates `coords` take the values `value(i)` (degrees).
pub fn compose(joints: usize, coords: &[(u16, Axis)], value: impl Fn(usize) -> f64) -> Pose {
    let mut pose = Pose::rest(joints);
    for axis in Axis::ALL {
        for (i, &(joint, a)) in coords.iter().enumerate() {
            if a != axis {
                continue;
            }
            if let Some(r) = pose.rotations.get_mut(usize::from(joint)) {
                let turn = Quat::from_axis_angle(axis.vector(), value(i).to_radians() as f32);
                *r = (*r * turn).normalize();
            }
        }
    }
    pose
}

impl Clip {
    /// Every bound and order checked against the rig it drives.
    pub fn validate(&self, rig: &Rig) -> Result<(), ClipError> {
        if !valid_name(&self.name) {
            return Err(ClipError::Name);
        }
        if self.duration == 0 || self.duration > MAX_DURATION {
            return Err(ClipError::Duration(self.duration));
        }
        if self.channels.is_empty() || self.channels.len() > MAX_CHANNELS {
            return Err(ClipError::Channels(self.channels.len()));
        }
        for (channel, ch) in self.channels.iter().enumerate() {
            if usize::from(ch.joint) >= rig.len() {
                return Err(ClipError::Joint {
                    channel,
                    joint: ch.joint,
                });
            }
            if self.channels[..channel]
                .iter()
                .any(|o| o.joint == ch.joint && o.axis == ch.axis)
            {
                return Err(ClipError::Repeated { channel });
            }
            let keys = &ch.curve.keys;
            if keys.is_empty() || keys.len() > MAX_KEYS {
                return Err(ClipError::Keys {
                    channel,
                    count: keys.len(),
                });
            }
            for (key, k) in keys.iter().enumerate() {
                if !k.value.is_finite() || k.value.abs() > MAX_DEGREES {
                    return Err(ClipError::Value { channel, key });
                }
                if k.at > self.duration {
                    return Err(ClipError::Outside { channel, key });
                }
                if key > 0 && keys[key - 1].at >= k.at {
                    return Err(ClipError::Order { channel, key });
                }
            }
            if self.looping
                && keys.len() > 1
                && let (Some(first), Some(last)) = (keys.first(), keys.last())
                && (first.at != 0
                    || last.at != self.duration
                    || (first.value - last.value).abs() > 1e-9)
            {
                return Err(ClipError::Loop { channel });
            }
        }
        Ok(())
    }

    /// The period of its curves' slopes: the duration when it loops.
    pub fn period(&self) -> Option<Time> {
        self.looping.then_some(self.duration)
    }

    /// Its channels' coordinates, in order.
    pub fn coords(&self) -> Vec<(u16, Axis)> {
        self.channels.iter().map(|c| (c.joint, c.axis)).collect()
    }

    /// The channel of `joint` about `axis`.
    pub fn channel(&self, joint: u16, axis: Axis) -> Option<usize> {
        self.channels
            .iter()
            .position(|c| c.joint == joint && c.axis == axis)
    }

    /// Channel `channel`'s authored value at `t` from the clip's start, degrees.
    pub fn value(&self, channel: usize, t: Time) -> f64 {
        let lt = local(self.duration, self.looping, t);
        self.channels
            .get(channel)
            .map_or(0.0, |c| c.curve.value(lt, self.period()))
    }

    /// The authored pose at `t` from the clip's start.
    pub fn pose(&self, joints: usize, t: Time) -> Pose {
        compose(joints, &self.coords(), |c| self.value(c, t))
    }

    /// Keys over every channel.
    pub fn key_count(&self) -> usize {
        self.channels.iter().map(|c| c.curve.keys.len()).sum()
    }
}

/// The run-time product of a clip: its channels sampled on the kernel's clock, with the error
/// bound stated against the authored curves.
#[derive(Clone, Debug, PartialEq)]
pub struct Sampled {
    pub name: String,
    pub duration: Time,
    pub looping: bool,
    /// The grid's rate, hertz (key times are samples too).
    pub rate: u64,
    pub coords: Vec<(u16, Axis)>,
    /// The sample times, ascending, from 0 to the duration.
    pub times: Vec<Time>,
    /// Sample-major: `values[sample * channels + channel]`, degrees.
    pub values: Vec<f32>,
    /// The stated error bound per channel, degrees.
    pub per_channel: Vec<f64>,
    /// The stated error bound of the clip: the largest of its channels', degrees.
    pub error: f64,
}

impl Sampled {
    /// `clip` sampled at the lowest rate of [`RATES`] whose stated error is within `tolerance`
    /// degrees. The clip should be valid for its rig ([`Clip::validate`]).
    pub fn bake(clip: &Clip, tolerance: f64) -> Result<Sampled, ClipError> {
        if !tolerance.is_finite() || tolerance <= 0.0 {
            return Err(ClipError::BadTolerance);
        }
        let mut best = f64::INFINITY;
        for rate in RATES {
            let s = Sampled::at_rate(clip, rate);
            if s.error <= tolerance {
                return Ok(s);
            }
            best = best.min(s.error);
        }
        Err(ClipError::Tolerance {
            wanted: tolerance,
            best,
        })
    }

    /// `clip` sampled on a grid of `rate` hertz plus every key time, with its stated error.
    pub fn at_rate(clip: &Clip, rate: u64) -> Sampled {
        let rate = rate.clamp(1, 1_000);
        let clock = Clock::fixed(SECOND / rate);
        let mut times: Vec<Time> = Vec::new();
        let mut k = 0u64;
        loop {
            let t = clock.time_of(k);
            if t > clip.duration || times.len() >= MAX_SAMPLES {
                break;
            }
            times.push(t);
            k = k.saturating_add(1);
        }
        times.push(clip.duration);
        for ch in &clip.channels {
            times.extend(
                ch.curve
                    .keys
                    .iter()
                    .map(|key| key.at)
                    .filter(|&at| at <= clip.duration),
            );
        }
        times.sort_unstable();
        times.dedup();

        let period = clip.period();
        let n = clip.channels.len();
        let mut values = Vec::with_capacity(times.len().saturating_mul(n));
        for &t in &times {
            for ch in &clip.channels {
                values.push(ch.curve.value(t, period) as f32);
            }
        }

        let mut per_channel = vec![0.0f64; n];
        for w in times.windows(2) {
            let (a, b) = (w[0], w[1]);
            let h = seconds(b.saturating_sub(a));
            let mid = a + b.saturating_sub(a) / 2;
            for (c, ch) in clip.channels.iter().enumerate() {
                let Some(i) = ch.curve.segment(mid) else {
                    continue;
                };
                let (_, fa) = ch.curve.on_segment(i, a, period);
                let (_, fb) = ch.curve.on_segment(i, b, period);
                let bound = h * h / 8.0 * fa.abs().max(fb.abs());
                if let Some(slot) = per_channel.get_mut(c) {
                    *slot = slot.max(bound);
                }
            }
        }
        // Storing a sample as f32 moves it by at most half an ulp of its size.
        let largest = values
            .iter()
            .fold(0.0f64, |m, &v| m.max(f64::from(v).abs()));
        let storage = largest * f64::from(f32::EPSILON) + 1e-9;
        for slot in &mut per_channel {
            *slot += storage;
        }
        let error = per_channel.iter().copied().fold(storage, f64::max);
        Sampled {
            name: clip.name.clone(),
            duration: clip.duration,
            looping: clip.looping,
            rate,
            coords: clip.coords(),
            times,
            values,
            per_channel,
            error,
        }
    }

    pub fn channels(&self) -> usize {
        self.coords.len()
    }

    /// Bytes of the samples and their times.
    pub fn bytes(&self) -> usize {
        self.times
            .len()
            .saturating_mul(8)
            .saturating_add(self.values.len().saturating_mul(4))
    }

    /// Channel `channel`'s sampled value at `t` from the clip's start: linear between samples.
    pub fn value(&self, channel: usize, t: Time) -> f64 {
        let n = self.coords.len();
        let at = |i: usize| {
            self.values
                .get(i.saturating_mul(n).saturating_add(channel))
                .map_or(0.0, |&v| f64::from(v))
        };
        let lt = local(self.duration, self.looping, t);
        let k = self.times.partition_point(|&s| s <= lt);
        if k == 0 {
            return at(0);
        }
        if k >= self.times.len() {
            return at(self.times.len().saturating_sub(1));
        }
        let (ta, tb) = (self.times[k - 1], self.times[k]);
        let u = if tb > ta {
            (lt - ta) as f64 / (tb - ta) as f64
        } else {
            0.0
        };
        let (va, vb) = (at(k - 1), at(k));
        va + (vb - va) * u
    }

    /// The sampled pose at `t` from the clip's start.
    pub fn pose(&self, joints: usize, t: Time) -> Pose {
        compose(joints, &self.coords, |c| self.value(c, t))
    }

    /// The largest difference from the authored curves of `clip` (the clip it was sampled from),
    /// degrees, over every channel: every `step` of the clip and the middle of every interval
    /// between samples.
    pub fn measure(&self, clip: &Clip, step: Time) -> f64 {
        (0..self.channels())
            .map(|c| self.measure_channel(clip, c, step))
            .fold(0.0, f64::max)
    }

    /// [`Sampled::measure`] for one channel.
    pub fn measure_channel(&self, clip: &Clip, channel: usize, step: Time) -> f64 {
        let step = step.max(1);
        let mut most = 0.0f64;
        let mut check = |t: Time| {
            let d = (self.value(channel, t) - clip.value(channel, t)).abs();
            most = most.max(d);
        };
        let mut t = 0;
        while t < self.duration {
            check(t);
            t = t.saturating_add(step);
        }
        for w in self.times.windows(2) {
            check(w[0] + w[1].saturating_sub(w[0]) / 2);
        }
        most
    }
}

/// One joint curve as an inspector shows it: its keys, the authored curve, the samples and the
/// errors.
#[derive(Clone, Debug, PartialEq)]
pub struct CurveView {
    pub clip: String,
    pub joint: String,
    pub axis: Axis,
    pub keys: Vec<Key>,
    /// The authored curve at evenly spaced times.
    pub authored: Vec<(Time, f64)>,
    /// The samples of the channel.
    pub samples: Vec<(Time, f64)>,
    pub duration: Time,
    pub rate: u64,
    /// The stated bound for this channel, degrees.
    pub stated: f64,
    /// The largest difference found, every millisecond and between samples.
    pub measured: f64,
}

impl CurveView {
    /// "Walk · Elbow Z: 5 smooth keys from 15.0° to 40.0° · sampled at 60 Hz · stated error
    /// 0.0694° · measured 0.0521°".
    pub fn line(&self) -> String {
        let shape = match self.keys.first().map(|k| k.interp) {
            Some(first) if self.keys.iter().all(|k| k.interp == first) => first.name(),
            Some(_) => "mixed",
            None => "no",
        };
        let (lo, hi) = Curve::new(self.keys.clone()).range();
        format!(
            "{} · {} {}: {} {shape} key{} from {lo:.1}° to {hi:.1}° · sampled at {} Hz · stated error {:.4}° · measured {:.4}°",
            self.clip,
            self.joint,
            self.axis.name(),
            self.keys.len(),
            if self.keys.len() == 1 { "" } else { "s" },
            self.rate,
            self.stated,
            self.measured
        )
    }

    /// The shape of the keys, for a picture's legend.
    pub fn interps(&self) -> Vec<Interp> {
        self.keys.iter().map(|k| k.interp).collect()
    }
}

/// Channel `channel` of `clip` and its samples for an inspector, with `points` authored points.
pub fn inspect(
    clip: &Clip,
    sampled: &Sampled,
    rig: &Rig,
    channel: usize,
    points: usize,
) -> Option<CurveView> {
    let ch = clip.channels.get(channel)?;
    let joint = rig.joints.get(usize::from(ch.joint))?.name.clone();
    let points = points.clamp(2, 4_096);
    let last = (points - 1) as u64;
    let authored = (0..points as u64)
        .map(|i| {
            let t = clip.duration.saturating_mul(i) / last;
            (t, ch.curve.value(t, clip.period()))
        })
        .collect();
    let n = sampled.channels();
    let samples = sampled
        .times
        .iter()
        .enumerate()
        .filter_map(|(i, &t)| {
            sampled
                .values
                .get(i.saturating_mul(n).saturating_add(channel))
                .map(|&v| (t, f64::from(v)))
        })
        .collect();
    Some(CurveView {
        clip: clip.name.clone(),
        joint,
        axis: ch.axis,
        keys: ch.curve.keys.clone(),
        authored,
        samples,
        duration: clip.duration,
        rate: sampled.rate,
        stated: sampled.per_channel.get(channel).copied().unwrap_or(0.0),
        measured: sampled.measure_channel(clip, channel, MILLISECOND),
    })
}
