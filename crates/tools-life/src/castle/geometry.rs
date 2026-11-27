//! Where an instant sits on the Time Castle's face (`05ab` §1–§3): on a coiled face, a flat
//! spiral whose first turn runs along the rim and each later turn one pitch further in; on a
//! straight face, a timeline across the face. Pure arithmetic over the face's size, the moment the
//! face was drawn for, and the settings; the face is drawn from these points as strokes and boxes.
//!
//! Angles start at twelve o'clock and run clockwise. With the moving cursor, "now" sits at the
//! angle its local time takes within the aperture (with a one-hour aperture the cursor moves like
//! a minute hand), so an instant keeps its angle as time passes and only moves one turn out per
//! aperture; with the fixed cursor, "now" stays at twelve o'clock and the face turns under it.

use crate::civil::SECOND;
use std::f64::consts::TAU;

/// The face's shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// A spiral: one turn per aperture.
    #[default]
    Coiled,
    /// A timeline: the whole horizon across the face.
    Straight,
}

/// Where "now" is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    /// The cursor moves; the face stands still.
    #[default]
    Moving,
    /// The cursor stays at the top; the face moves under it.
    Fixed,
}

/// The face's geometry at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub mode: Mode,
    /// The face's box, logical px.
    pub size: [f32; 2],
    /// The moment drawn as "now", ms since the Unix epoch.
    pub now_ms: i64,
    /// The time one turn covers, ms.
    pub aperture_ms: i64,
    /// How far ahead the face reaches, ms.
    pub horizon_ms: i64,
    /// The angle of "now", radians from twelve o'clock (zero with the fixed cursor).
    pub phase: f64,
}

/// The angle of "now" for the cursor: the local time within the aperture, or zero when fixed.
pub fn phase(cursor: Cursor, now_ms: i64, offset_ms: i64, aperture_ms: i64) -> f64 {
    match cursor {
        Cursor::Fixed => 0.0,
        Cursor::Moving => TAU * (now_ms + offset_ms).rem_euclid(aperture_ms.max(1)) as f64 / aperture_ms.max(1) as f64,
    }
}

impl Geometry {
    /// The centre of the face.
    pub fn centre(&self) -> [f32; 2] {
        [self.size[0] * 0.5, self.size[1] * 0.5]
    }

    /// The radius of the first turn: 40 % of the face's shorter side.
    pub fn radius(&self) -> f32 {
        self.size[0].min(self.size[1]).max(1.0) * 0.40
    }

    /// Turns the horizon covers (at least one).
    pub fn turns(&self) -> f64 {
        (self.horizon_ms as f64 / self.aperture_ms.max(1) as f64).max(1.0)
    }

    /// The distance between two turns: the turns share the space from the rim to a fifth of the
    /// radius, and a turn is never more than 45 % of the radius from the next.
    pub fn pitch(&self) -> f32 {
        let r = self.radius();
        ((r * 0.8) / self.turns() as f32).min(r * 0.45)
    }

    /// The straight timeline's ends and height: 90 % of the width, centred, at 55 % of the height.
    pub fn track(&self) -> ([f32; 2], [f32; 2]) {
        let y = self.size[1] * 0.55;
        ([self.size[0] * 0.05, y], [self.size[0] * 0.95, y])
    }

    /// Turns from now to `at` (none before now).
    fn elapsed_turns(&self, at: i64) -> f64 {
        at.saturating_sub(self.now_ms).max(0) as f64 / self.aperture_ms.max(1) as f64
    }

    /// The point of instant `at`, `offset` px from the track (inwards on a spiral, upwards on a
    /// timeline: where the lanes of overlapping bands stack).
    pub fn point(&self, at: i64, offset: f32) -> [f32; 2] {
        match self.mode {
            Mode::Coiled => {
                let turns = self.elapsed_turns(at);
                let angle = self.phase + TAU * turns;
                let r = (self.radius() - self.pitch() * turns as f32 - offset).max(0.0);
                let c = self.centre();
                [c[0] + r * angle.sin() as f32, c[1] - r * angle.cos() as f32]
            }
            Mode::Straight => {
                let (a, b) = self.track();
                let f = at.saturating_sub(self.now_ms).max(0) as f64 / self.horizon_ms.max(1) as f64;
                [a[0] + (b[0] - a[0]) * f as f32, a[1] - offset]
            }
        }
    }

    /// The angle of instant `at` on a coiled face, radians from twelve o'clock.
    pub fn angle(&self, at: i64) -> f64 {
        self.phase + TAU * self.elapsed_turns(at)
    }

    /// Points along the track from `from` to `until`, `offset` px off it, close enough that a
    /// polyline through them turns at most `crate::draw::MAX_TURN` at a joint (a timeline: its two
    /// ends). An instant (no `until`, or an empty span) is one point.
    pub fn samples(&self, from: i64, until: i64, offset: f32, out: &mut Vec<[f32; 2]>) {
        let from = from.max(self.now_ms);
        if until <= from {
            out.push(self.point(from, offset));
            return;
        }
        match self.mode {
            Mode::Straight => {
                out.push(self.point(from, offset));
                out.push(self.point(until, offset));
            }
            Mode::Coiled => {
                let span = (until - from) as f64 / self.aperture_ms.max(1) as f64 * TAU;
                let n = ((span / f64::from(crate::draw::MAX_TURN)).ceil() as usize).clamp(1, 4096);
                for i in 0..=n {
                    let at = from + ((until - from) as f64 * i as f64 / n as f64).round() as i64;
                    out.push(self.point(at, offset));
                }
            }
        }
    }

    /// How long until the face drawn for `now_ms` is half a pixel off where it should be, ms (the
    /// rate at which the face is redrawn as time passes, `05ab` §3): with the fixed cursor the rim
    /// turns past the cursor; with the moving cursor a coil moves a pitch out per aperture; a
    /// timeline slides its width per horizon. At least a second.
    pub fn redraw_every_ms(&self) -> i64 {
        let px_per_ms = match (self.mode, self.phase == 0.0) {
            (Mode::Straight, _) => (self.size[0] * 0.9) as f64 / self.horizon_ms.max(1) as f64,
            (Mode::Coiled, true) => TAU * f64::from(self.radius()) / self.aperture_ms.max(1) as f64,
            (Mode::Coiled, false) => f64::from(self.pitch()) / self.aperture_ms.max(1) as f64,
        };
        if px_per_ms <= 0.0 {
            return i64::MAX;
        }
        ((0.5 / px_per_ms) as i64).max(SECOND)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::civil::{HOUR, MINUTE};

    fn geo(mode: Mode, cursor: Cursor, now: i64) -> Geometry {
        Geometry { mode, size: [500.0, 500.0], now_ms: now, aperture_ms: HOUR, horizon_ms: 2 * HOUR, phase: phase(cursor, now, 0, HOUR) }
    }

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
    }

    #[test]
    fn the_moving_cursor_sits_where_the_local_time_falls_in_the_aperture() {
        // 10:15 with a one-hour aperture: a quarter turn, at three o'clock on the rim.
        let now = 1_795_773_600_000 + 15 * MINUTE;
        let g = geo(Mode::Coiled, Cursor::Moving, now);
        assert!(close(g.point(now, 0.0), [250.0 + 200.0, 250.0]), "{:?}", g.point(now, 0.0));
        // Half an hour later: half a turn on, a quarter pitch in.
        let later = g.point(now + 30 * MINUTE, 0.0);
        let r = 200.0 - g.pitch() * 0.5;
        assert!(close(later, [250.0 - r, 250.0]), "{later:?}");
        // An instant keeps its angle as time passes: drawn a minute later, 10:45 is still at nine.
        let g2 = geo(Mode::Coiled, Cursor::Moving, now + MINUTE);
        assert!((g2.angle(now + 30 * MINUTE).rem_euclid(TAU) - g.angle(now + 30 * MINUTE).rem_euclid(TAU)).abs() < 1e-9);
    }

    #[test]
    fn the_fixed_cursor_stays_at_the_top() {
        let now = 1_795_773_600_000 + 15 * MINUTE;
        let g = geo(Mode::Coiled, Cursor::Fixed, now);
        assert!(close(g.point(now, 0.0), [250.0, 50.0]));
        assert!(g.redraw_every_ms() < geo(Mode::Coiled, Cursor::Moving, now).redraw_every_ms(), "a turning face is redrawn more often than a moving cursor's");
    }

    #[test]
    fn a_timeline_runs_across_ninety_percent_of_the_width() {
        let now = 1_795_773_600_000;
        let g = geo(Mode::Straight, Cursor::Moving, now);
        assert!(close(g.point(now, 0.0), [25.0, 275.0]));
        assert!(close(g.point(now + 2 * HOUR, 0.0), [475.0, 275.0]));
        assert!(close(g.point(now + HOUR, 10.0), [250.0, 265.0]));
        // Before now: at now.
        assert!(close(g.point(now - HOUR, 0.0), [25.0, 275.0]));
    }

    #[test]
    fn samples_turn_little_between_points() {
        let now = 1_795_773_600_000;
        let g = geo(Mode::Coiled, Cursor::Moving, now);
        let mut pts = Vec::new();
        g.samples(now, now + HOUR, 0.0, &mut pts);
        assert!(pts.len() >= 121, "a full turn in 3° steps: {}", pts.len());
        let mut out = Vec::new();
        g.samples(now + HOUR, now + HOUR, 0.0, &mut out);
        assert_eq!(out.len(), 1, "an instant is one point");
    }
}
