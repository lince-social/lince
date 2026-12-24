use crate::civil::SECOND;
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Coiled,
    Straight,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Moving,
    Fixed,
}

pub fn phase(cursor: Cursor, now_ms: i64, offset_ms: i64, aperture_ms: i64) -> f64 {
    match cursor {
        Cursor::Fixed => 0.0,
        Cursor::Moving => local_phase(now_ms, offset_ms, aperture_ms),
    }
}

pub fn local_phase(at: i64, offset_ms: i64, aperture_ms: i64) -> f64 {
    TAU * (at + offset_ms).rem_euclid(aperture_ms.max(1)) as f64 / aperture_ms.max(1) as f64
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub mode: Mode,
    pub size: [f32; 2],
    pub now_ms: i64,
    pub aperture_ms: i64,
    pub phase: f64,
}

impl Geometry {
    pub fn centre(&self) -> [f32; 2] {
        [self.size[0] * 0.5, self.size[1] * 0.5]
    }

    pub fn radius(&self) -> f32 {
        self.size[0].min(self.size[1]).max(1.0) * 0.40
    }

    pub fn track(&self) -> ([f32; 2], [f32; 2]) {
        let y = self.size[1] * 0.5;
        ([self.size[0] * 0.05, y], [self.size[0] * 0.95, y])
    }

    fn fraction(&self, at: i64) -> f64 {
        (at.saturating_sub(self.now_ms).max(0) as f64 / self.aperture_ms.max(1) as f64).min(1.0)
    }

    pub fn angle(&self, at: i64) -> f64 {
        self.phase + TAU * self.fraction(at)
    }

    pub fn point(&self, at: i64, offset: f32) -> [f32; 2] {
        match self.mode {
            Mode::Coiled => self.polar(self.angle(at), self.radius() + offset),
            Mode::Straight => {
                let (a, b) = self.track();
                [
                    a[0] + (b[0] - a[0]) * self.fraction(at) as f32,
                    a[1] + offset,
                ]
            }
        }
    }

    pub fn polar(&self, angle: f64, r: f32) -> [f32; 2] {
        let c = self.centre();
        [c[0] + r * angle.sin() as f32, c[1] - r * angle.cos() as f32]
    }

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
                let span = (self.fraction(until) - self.fraction(from)) * TAU;
                let n = ((span / f64::from(crate::draw::MAX_TURN)).ceil() as usize).clamp(1, 512);
                for i in 0..=n {
                    let at = from + ((until - from) as f64 * i as f64 / n as f64).round() as i64;
                    out.push(self.point(at, offset));
                }
            }
        }
    }

    pub fn face_every_ms(&self) -> i64 {
        match self.mode {
            Mode::Straight => every((self.size[0] * 0.9) as f64 / self.aperture_ms.max(1) as f64),
            Mode::Coiled => i64::MAX,
        }
    }

    pub fn seam_every_ms(&self) -> i64 {
        match self.mode {
            Mode::Coiled => every(TAU * f64::from(self.radius()) / self.aperture_ms.max(1) as f64),
            Mode::Straight => i64::MAX,
        }
    }

    pub fn turn(&self) -> f64 {
        -TAU * 1000.0 / self.aperture_ms.max(1) as f64
    }

    pub fn dial_angle(&self, cursor: Cursor, at: i64, offset_ms: i64) -> f64 {
        match cursor {
            Cursor::Moving => local_phase(at, offset_ms, self.aperture_ms),
            Cursor::Fixed => TAU * (at - self.now_ms) as f64 / self.aperture_ms.max(1) as f64,
        }
    }
}

fn every(px_per_ms: f64) -> i64 {
    if px_per_ms <= 0.0 {
        return i64::MAX;
    }
    ((0.5 / px_per_ms) as i64).max(SECOND)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::civil::{HOUR, MINUTE};

    fn geo(mode: Mode, cursor: Cursor, now: i64) -> Geometry {
        Geometry {
            mode,
            size: [500.0, 500.0],
            now_ms: now,
            aperture_ms: HOUR,
            phase: phase(cursor, now, 0, HOUR),
        }
    }

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
    }

    #[test]
    fn the_moving_cursor_sits_where_the_local_time_falls_in_the_aperture() {
        let now = 1_795_773_600_000 + 15 * MINUTE;
        let g = geo(Mode::Coiled, Cursor::Moving, now);
        assert!(
            close(g.point(now, 0.0), [250.0 + 200.0, 250.0]),
            "{:?}",
            g.point(now, 0.0)
        );
        assert!(close(
            g.point(now + 30 * MINUTE, 10.0),
            [250.0 - 210.0, 250.0]
        ));
        let g2 = geo(Mode::Coiled, Cursor::Moving, now + MINUTE);
        assert!(
            (g2.angle(now + 30 * MINUTE).rem_euclid(TAU)
                - g.angle(now + 30 * MINUTE).rem_euclid(TAU))
            .abs()
                < 1e-9
        );
        assert_eq!(
            g.face_every_ms(),
            i64::MAX,
            "a moving cursor's dial stands still"
        );
        assert!(
            (1_400..=1_450).contains(&g.seam_every_ms()),
            "a 200 px hand moves half a pixel in about 1.43 s: {}",
            g.seam_every_ms()
        );
        assert!((g.dial_angle(Cursor::Moving, now + 30 * MINUTE, 0) - 0.75 * TAU).abs() < 1e-9);
    }

    #[test]
    fn the_fixed_cursor_stays_at_the_top_and_the_face_turns() {
        let now = 1_795_773_600_000 + 15 * MINUTE;
        let g = geo(Mode::Coiled, Cursor::Fixed, now);
        assert!(close(g.point(now, 0.0), [250.0, 50.0]));
        assert_eq!(g.face_every_ms(), i64::MAX);
        assert!((g.turn() + TAU / 3600.0).abs() < 1e-12, "{}", g.turn());
        let every = g.seam_every_ms();
        assert!(
            (1_400..=1_450).contains(&every),
            "the rim moves half a pixel in about 1.43 s: {every}"
        );
        assert!((g.dial_angle(Cursor::Fixed, now + 15 * MINUTE, 0) - 0.25 * TAU).abs() < 1e-9);
        assert!((g.dial_angle(Cursor::Fixed, now + 75 * MINUTE, 0) - 1.25 * TAU).abs() < 1e-9);
    }

    #[test]
    fn a_timeline_runs_across_ninety_percent_of_the_width_through_the_middle() {
        let now = 1_795_773_600_000;
        let g = geo(Mode::Straight, Cursor::Moving, now);
        assert_eq!(
            (g.seam_every_ms(), g.face_every_ms()),
            (i64::MAX, 4_000),
            "450 px an hour: half a pixel in 4 s"
        );
        assert!(close(g.point(now, 0.0), [25.0, 250.0]));
        assert!(close(g.point(now + HOUR, 0.0), [475.0, 250.0]));
        assert!(close(g.point(now + HOUR / 2, 10.0), [250.0, 260.0]));
        assert!(
            close(g.point(now - HOUR, 0.0), [25.0, 250.0]),
            "before now: at now"
        );
        assert!(
            close(g.point(now + 2 * HOUR, 0.0), [475.0, 250.0]),
            "after the aperture: at its end"
        );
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
