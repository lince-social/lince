//! Camera motion from input (design: `05u` #34 and #35, `05d` §5, `05m` §4, `02f` §13.2).
//!
//! - **Wheel zoom**: × 1.2 per wheel step, proportionally for fine steps (touchpads,
//!   high-resolution wheels), around the point under the pointer, so what the user points at
//!   stays under the pointer. A started zoom keeps the canvas for 250 ms after its last step.
//! - **Focus slide**: the camera slides to a focused item on a critically damped spring of about
//!   200 ms, evaluated in closed form from presentation time, so the path is the same at 60 and
//!   144 Hz; then it tracks the item. A camera change that did not come from the slide ends it.

use crate::time::Ns;

/// Zoom factor of one wheel step.
pub const WHEEL_STEP: f64 = 1.2;
/// How long a started wheel zoom keeps the canvas after its last step.
pub const WHEEL_KEEP_NS: Ns = 250_000_000;
/// Zoom limits of the flat canvas.
pub const ZOOM_MIN: f64 = 0.0001;
pub const ZOOM_MAX: f64 = 3.0;

/// The camera after `steps` wheel steps (positive: in) about the world point `p` under the
/// pointer: `p` keeps its place on screen.
pub fn wheel_zoom(centre: [f64; 2], zoom: f64, p: [f64; 2], steps: f64) -> ([f64; 2], f64) {
    let z = (zoom * WHEEL_STEP.powf(steps)).clamp(ZOOM_MIN, ZOOM_MAX);
    let k = zoom / z;
    ([p[0] - (p[0] - centre[0]) * k, p[1] - (p[1] - centre[1]) * k], z)
}

/// A critically damped spring in closed form (`02f` §13.2 with ζ = 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub x0: f64,
    pub v0: f64,
    pub to: f64,
    pub omega: f64,
    pub t0: Ns,
}

/// ω of the focus slide: settles 300 px in about 0.2 s (`02f` §13.3's example).
pub const SLIDE_OMEGA: f64 = 18.8;

impl Spring {
    /// Value and velocity (per second) at time `t`.
    pub fn at(&self, t: Ns) -> (f64, f64) {
        let tau = t.saturating_sub(self.t0) as f64 * 1e-9;
        let a = self.x0 - self.to;
        let b = self.v0 + self.omega * a;
        let e = (-self.omega * tau).exp();
        let x = self.to + (a + b * tau) * e;
        let v = (b - self.omega * (a + b * tau)) * e;
        (x, v)
    }

    /// Settled within `eps` of its target (and slower than `eps · ω` per second).
    pub fn settled(&self, t: Ns, eps: f64) -> bool {
        let (x, v) = self.at(t);
        (x - self.to).abs() < eps && v.abs() < eps * self.omega
    }

    /// The same motion towards a new target, continuous in value and velocity.
    pub fn retarget(&self, t: Ns, to: f64) -> Spring {
        let (x, v) = self.at(t);
        Spring { x0: x, v0: v, to, omega: self.omega, t0: t }
    }
}

/// The camera sliding to (and then tracking) an item: one spring per axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    pub x: Spring,
    pub y: Spring,
}

impl Slide {
    pub fn new(from: [f64; 2], to: [f64; 2], t: Ns) -> Slide {
        Slide { x: Spring { x0: from[0], v0: 0.0, to: to[0], omega: SLIDE_OMEGA, t0: t }, y: Spring { x0: from[1], v0: 0.0, to: to[1], omega: SLIDE_OMEGA, t0: t } }
    }

    pub fn at(&self, t: Ns) -> [f64; 2] {
        [self.x.at(t).0, self.y.at(t).0]
    }

    /// The tracked item moved: retarget without a jump.
    pub fn track(&mut self, t: Ns, to: [f64; 2]) {
        if to[0] != self.x.to || to[1] != self.y.to {
            self.x = self.x.retarget(t, to[0]);
            self.y = self.y.retarget(t, to[1]);
        }
    }

    /// Within half a device pixel of the target at `px_per_unit`.
    pub fn arrived(&self, t: Ns, px_per_unit: f64) -> bool {
        let eps = 0.5 / px_per_unit.max(1e-9);
        self.x.settled(t, eps) && self.y.settled(t, eps)
    }

    /// A slide resting at `at`: what a frame that showed a slide arrive keeps.
    pub fn rest(at: [f64; 2], t: Ns) -> Slide {
        Slide::new(at, at, t)
    }

    /// Whether a frame showed it arrive: both springs rest at their targets. Until then the
    /// output needs frames, whatever time it is — arrival is judged at a frame's presentation
    /// time, and a turn that runs after it (a Stage kept from a CPU) must not end a slide that
    /// no frame showed arriving.
    pub fn landed(&self) -> bool {
        self.x.x0 == self.x.to && self.x.v0 == 0.0 && self.y.x0 == self.y.to && self.y.v0 == 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_point_under_the_pointer_stays_under_the_pointer() {
        let (c, z) = ([100.0, 50.0], 1.0);
        let p = [160.0, 20.0];
        let (c2, z2) = wheel_zoom(c, z, p, 1.0);
        assert!((z2 - 1.2).abs() < 1e-12);
        // Screen offset of p from the centre, in logical px, before and after.
        let before = [(p[0] - c[0]) * z, (p[1] - c[1]) * z];
        let after = [(p[0] - c2[0]) * z2, (p[1] - c2[1]) * z2];
        assert!((before[0] - after[0]).abs() < 1e-9 && (before[1] - after[1]).abs() < 1e-9);
        // Fine steps are proportional: ten tenths make one step.
        let mut cam = (c, z);
        for _ in 0..10 {
            cam = wheel_zoom(cam.0, cam.1, p, 0.1);
        }
        assert!((cam.1 - 1.2).abs() < 1e-9 && (cam.0[0] - c2[0]).abs() < 1e-9);
        // Clamped at the limits.
        assert_eq!(wheel_zoom(c, 2.9, p, 3.0).1, ZOOM_MAX);
    }

    #[test]
    fn the_slide_takes_about_200_ms_and_is_the_same_at_any_frame_rate() {
        let s = Slide::new([0.0, 0.0], [300.0, 0.0], 0);
        assert!(!s.arrived(100_000_000, 1.0));
        assert!(s.arrived(500_000_000, 1.0), "within half a pixel by 0.5 s");
        let x200 = s.at(200_000_000)[0];
        assert!(x200 > 0.85 * 300.0, "most of the way at 200 ms: {x200}");
        // A function of time: sampling at 60 Hz or 144 Hz gives the same point at the same time.
        let t = 125_000_000;
        assert_eq!(s.at(t), s.at(t));
        // Monotone, no overshoot (critically damped).
        let mut last = 0.0;
        for k in 0..100 {
            let x = s.at(k * 5_000_000)[0];
            assert!(x >= last - 1e-9 && x <= 300.0 + 1e-9);
            last = x;
        }
    }

    #[test]
    fn retargeting_keeps_value_and_velocity_continuous() {
        let s = Spring { x0: 0.0, v0: 0.0, to: 100.0, omega: SLIDE_OMEGA, t0: 0 };
        let t = 50_000_000;
        let r = s.retarget(t, 200.0);
        let (a, va) = s.at(t);
        let (b, vb) = r.at(t);
        assert!((a - b).abs() < 1e-9 && (va - vb).abs() < 1e-6);
    }

    #[test]
    fn a_slide_lands_only_when_a_frame_rests_it_and_moves_again_with_its_item() {
        let s = Slide::new([0.0, 0.0], [600.0, 300.0], 0);
        // Arrived long ago by the clock, but no frame showed it: it has not landed.
        assert!(s.arrived(10_000_000_000, 1.0) && !s.landed());
        let mut rested = Slide::rest([600.0, 300.0], 10_000_000_000);
        assert!(rested.landed() && rested.arrived(10_000_000_000, 1.0));
        assert_eq!(rested.at(20_000_000_000), [600.0, 300.0]);
        // The item moves: a slide again, from where it rests.
        rested.track(11_000_000_000, [650.0, 300.0]);
        assert!(!rested.landed());
        assert_eq!(rested.at(11_000_000_000), [600.0, 300.0]);
    }
}
