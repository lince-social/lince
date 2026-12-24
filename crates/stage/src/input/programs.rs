#[derive(Clone, Debug, PartialEq)]
pub enum PointerConstraint {
    Lock,
    Confine { region: Vec<[f32; 4]> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TouchPhase {
    Down,
    Motion,
    Up,
    Cancel,
}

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
    pub fn is_begin(&self) -> bool {
        matches!(
            self,
            PadGesture::SwipeBegin { .. }
                | PadGesture::PinchBegin { .. }
                | PadGesture::HoldBegin { .. }
        )
    }

    pub fn is_end(&self) -> bool {
        matches!(
            self,
            PadGesture::SwipeEnd { .. } | PadGesture::PinchEnd { .. } | PadGesture::HoldEnd { .. }
        )
    }

    pub fn kept_by_stage(&self) -> bool {
        matches!(self, PadGesture::SwipeBegin { fingers } if *fingers >= 3)
    }
}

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
