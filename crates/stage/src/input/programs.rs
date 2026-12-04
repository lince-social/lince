//! Input only programs use (design: `02e` §10.2 "To programs and back", "Touch, tablets",
//! "Touchpad gestures", "Drops from programs"; `05d` §10–12): pointer constraints, touch
//! points, the touchpad gestures the Stage does not keep, and a program's drag in progress.
//!
//! The pure parts: clamping a point into a confinement region, and deciding which touchpad
//! gestures the Stage keeps. The Stage drives them from `stage::input`.

/// A program's pointer constraint (`zwp_pointer_constraints_v1`), as the glue reports it while
/// the constraint is active (the Compositor's I-04: the pointer is over the surface).
#[derive(Clone, Debug, PartialEq)]
pub enum PointerConstraint {
    /// The cursor stays where it is; the window gets relative motion only.
    Lock,
    /// The cursor stays inside these rectangles `(x, y, w, h)` in the window's own space; none:
    /// the whole window.
    Confine { region: Vec<[f32; 4]> },
}

/// What a touch point does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TouchPhase {
    Down,
    Motion,
    Up,
    /// The touch sequence was taken away (by the Stage or the device): forget every point.
    Cancel,
}

/// A touchpad gesture (`zwp_pointer_gestures_v1`). Deltas in logical px; `scale` relative to the
/// gesture's start; `rotation` in degrees, clockwise, since the last update.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PadGesture {
    SwipeBegin {
        fingers: u32,
    },
    SwipeUpdate {
        delta: [f32; 2],
    },
    SwipeEnd {
        cancelled: bool,
    },
    PinchBegin {
        fingers: u32,
    },
    PinchUpdate {
        delta: [f32; 2],
        scale: f32,
        rotation: f32,
    },
    PinchEnd {
        cancelled: bool,
    },
    HoldBegin {
        fingers: u32,
    },
    HoldEnd {
        cancelled: bool,
    },
}

impl PadGesture {
    /// Whether this event begins a gesture.
    pub fn is_begin(&self) -> bool {
        matches!(
            self,
            PadGesture::SwipeBegin { .. }
                | PadGesture::PinchBegin { .. }
                | PadGesture::HoldBegin { .. }
        )
    }

    /// Whether this event ends a gesture.
    pub fn is_end(&self) -> bool {
        matches!(
            self,
            PadGesture::SwipeEnd { .. } | PadGesture::PinchEnd { .. } | PadGesture::HoldEnd { .. }
        )
    }

    /// Swipes of three or four fingers belong to the Stage (`05d` §10: rows, workspaces,
    /// Overview); they are never sent to a program.
    pub fn kept_by_stage(&self) -> bool {
        matches!(self, PadGesture::SwipeBegin { fingers } if *fingers >= 3)
    }
}

/// The point of `region` nearest to `p` (`p` itself when inside), in the window's space;
/// `size` stands for the whole window when the region is empty (`02e` §10.6: confinement in
/// surface-local space).
pub fn confine(p: [f32; 2], region: &[[f32; 4]], size: [f32; 2]) -> [f32; 2] {
    let whole = [[0.0, 0.0, size[0], size[1]]];
    let rects: &[[f32; 4]] = if region.is_empty() { &whole } else { region };
    let mut best = p;
    let mut best_d = f32::INFINITY;
    for r in rects {
        let q = [
            p[0].clamp(r[0], (r[0] + r[2] - 0.5).max(r[0])),
            p[1].clamp(r[1], (r[1] + r[3] - 0.5).max(r[1])),
        ];
        let d = (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2);
        if d < best_d {
            best_d = d;
            best = q;
        }
        if d == 0.0 {
            break;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_confined_point_stays_where_it_is_inside_and_comes_back_to_the_nearest_edge_outside() {
        let region = [[10.0, 10.0, 100.0, 50.0], [200.0, 10.0, 50.0, 50.0]];
        assert_eq!(confine([20.0, 20.0], &region, [300.0, 300.0]), [20.0, 20.0]);
        assert_eq!(
            confine([150.0, 20.0], &region, [300.0, 300.0]),
            [109.5, 20.0],
            "nearer the first rectangle"
        );
        assert_eq!(
            confine([190.0, 100.0], &region, [300.0, 300.0]),
            [200.0, 59.5]
        );
        assert_eq!(
            confine([-5.0, 400.0], &[], [300.0, 300.0]),
            [0.0, 299.5],
            "no region: the whole window"
        );
    }

    #[test]
    fn three_and_four_finger_swipes_are_the_stages() {
        assert!(PadGesture::SwipeBegin { fingers: 3 }.kept_by_stage());
        assert!(PadGesture::SwipeBegin { fingers: 4 }.kept_by_stage());
        assert!(!PadGesture::SwipeBegin { fingers: 2 }.kept_by_stage());
        assert!(!PadGesture::PinchBegin { fingers: 3 }.kept_by_stage());
        assert!(
            PadGesture::HoldBegin { fingers: 1 }.is_begin()
                && PadGesture::PinchEnd { cancelled: false }.is_end()
        );
    }
}
