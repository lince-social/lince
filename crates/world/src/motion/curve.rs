//! Authored curves: the keys of one pose coordinate over a clip's time, and the curve they
//! define. A key holds a time on the kernel's clock (nanoseconds from the clip's start) and a
//! value in degrees; its interpolation shapes the segment after it. `Smooth` is a cubic Hermite
//! segment with Catmull–Rom slopes (wrapped across the end of a looping clip, flat at the ends of
//! one that plays once), so the curve is continuous with a continuous slope; `Linear` is a
//! straight segment.
//!
//! The curve's second derivative is linear inside each segment, which is what makes the sampled
//! clip's error bound exact ([`super::clip::Sampled`]).

use lince_wire::stepping::{SECOND, Time};

/// The most keys one curve holds.
pub const MAX_KEYS: usize = 1_024;

/// How a key's segment (to the next key) is shaped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interp {
    Linear,
    Smooth,
}

impl Interp {
    pub fn name(self) -> &'static str {
        match self {
            Interp::Linear => "linear",
            Interp::Smooth => "smooth",
        }
    }
}

/// One key: a time from the clip's start, a value in degrees and the shape of the segment after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub at: Time,
    pub value: f64,
    pub interp: Interp,
}

impl Key {
    pub const fn smooth(at: Time, value: f64) -> Key {
        Key {
            at,
            value,
            interp: Interp::Smooth,
        }
    }

    pub const fn linear(at: Time, value: f64) -> Key {
        Key {
            at,
            value,
            interp: Interp::Linear,
        }
    }
}

/// Seconds of a time, for slopes in degrees per second.
pub fn seconds(t: Time) -> f64 {
    t as f64 / SECOND as f64
}

/// The keys of one coordinate, in time order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Curve {
    pub keys: Vec<Key>,
}

impl Curve {
    pub fn new(keys: Vec<Key>) -> Curve {
        Curve { keys }
    }

    /// The segment holding `t`: the index of the key that starts it. `None` before the first
    /// key, after the last, or with fewer than two keys. A time on a key belongs to the segment
    /// after it, except the last key's, which ends the last segment.
    pub fn segment(&self, t: Time) -> Option<usize> {
        let n = self.keys.len();
        if n < 2 {
            return None;
        }
        let (first, last) = (self.keys.first()?, self.keys.last()?);
        if t < first.at || t > last.at {
            return None;
        }
        let after = self.keys.partition_point(|k| k.at <= t);
        Some(after.saturating_sub(1).min(n - 2))
    }

    /// The slope at key `i`, in degrees per second: Catmull–Rom from its neighbours. At the ends
    /// of a looping curve (`period` is the clip's duration) the neighbours wrap: the key before
    /// the first is the one before the last, a period earlier, and the key after the last is the
    /// second, a period later, so both ends share one slope. At the ends of a curve that plays
    /// once the slope is flat.
    pub fn slope(&self, i: usize, period: Option<Time>) -> f64 {
        let n = self.keys.len();
        if n < 2 || i >= n {
            return 0.0;
        }
        let point =
            |k: usize, shift: f64| self.keys.get(k).map(|k| (seconds(k.at) + shift, k.value));
        let ends = i == 0 || i + 1 == n;
        let pair = match (ends, period) {
            (true, None) => return 0.0,
            (true, Some(p)) => {
                let p = seconds(p);
                if i == 0 {
                    point(n - 2, -p).zip(point(1, 0.0))
                } else {
                    point(n - 2, 0.0).zip(point(1, p))
                }
            }
            (false, _) => point(i - 1, 0.0).zip(point(i + 1, 0.0)),
        };
        let Some(((t0, v0), (t1, v1))) = pair else {
            return 0.0;
        };
        let dt = t1 - t0;
        if dt > 0.0 { (v1 - v0) / dt } else { 0.0 }
    }

    /// The value at `t` (degrees): the first key's value before it, the last key's after it.
    pub fn value(&self, t: Time, period: Option<Time>) -> f64 {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return 0.0;
        };
        if t <= first.at {
            return first.value;
        }
        if t >= last.at {
            return last.value;
        }
        match self.segment(t) {
            Some(i) => self.on_segment(i, t, period).0,
            None => last.value,
        }
    }

    /// The value and the second derivative (degrees per second²) at `t` on segment `i`, with `t`
    /// clamped to the segment.
    pub fn on_segment(&self, i: usize, t: Time, period: Option<Time>) -> (f64, f64) {
        let (Some(a), Some(b)) = (self.keys.get(i), self.keys.get(i + 1)) else {
            return (self.keys.last().map_or(0.0, |k| k.value), 0.0);
        };
        let h = seconds(b.at.saturating_sub(a.at));
        if h <= 0.0 {
            return (b.value, 0.0);
        }
        let u = (seconds(t.clamp(a.at, b.at).saturating_sub(a.at)) / h).clamp(0.0, 1.0);
        match a.interp {
            Interp::Linear => (a.value + (b.value - a.value) * u, 0.0),
            Interp::Smooth => {
                let (m0, m1) = (self.slope(i, period) * h, self.slope(i + 1, period) * h);
                let (u2, u3) = (u * u, u * u * u);
                let value = (2.0 * u3 - 3.0 * u2 + 1.0) * a.value
                    + (u3 - 2.0 * u2 + u) * m0
                    + (3.0 * u2 - 2.0 * u3) * b.value
                    + (u3 - u2) * m1;
                let second = ((12.0 * u - 6.0) * a.value
                    + (6.0 * u - 4.0) * m0
                    + (6.0 - 12.0 * u) * b.value
                    + (6.0 * u - 2.0) * m1)
                    / (h * h);
                (value, second)
            }
        }
    }

    /// The least and greatest key values; `(0, 0)` without keys.
    pub fn range(&self) -> (f64, f64) {
        if self.keys.is_empty() {
            return (0.0, 0.0);
        }
        self.keys
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), k| {
                (lo.min(k.value), hi.max(k.value))
            })
    }
}
