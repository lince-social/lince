//! Where the pointer is: one plane of logical px in which every output is a rectangle. Relative
//! motion moves a point in that plane; the point stays on some output (it slides along edges and
//! crosses only where outputs touch); the Stage receives it as (output, device px).

use lince_stage::host::OutputId;
use lince_stage::host::magnify::QuarterTurn;

/// One output in the pointer's plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutOutput {
    pub id: OutputId,
    /// Top-left corner, logical px.
    pub origin: [f64; 2],
    /// Size in logical px (the picture's size ÷ scale).
    pub size: [f64; 2],
    /// Device px per logical px.
    pub scale: f64,
    /// How the output's picture shows turned on its display (H-29, H-30). A touch screen or a
    /// tablet reports places on its own surface, which does not turn with the picture: its
    /// points are turned back onto the picture ([`upright`]).
    pub turn: QuarterTurn,
}

/// The place in an upright picture (0…1 on each axis) of the place `norm` of a surface that
/// shows the picture turned by `turn`: what [`QuarterTurn::point`] does, undone. A picture
/// turned 90° clockwise has its top-left corner at the surface's top-right.
pub fn upright(norm: [f64; 2], turn: QuarterTurn) -> [f64; 2] {
    let [u, v] = norm;
    match turn {
        QuarterTurn::Normal => [u, v],
        QuarterTurn::Clockwise90 => [v, 1.0 - u],
        QuarterTurn::UpsideDown => [1.0 - u, 1.0 - v],
        QuarterTurn::Clockwise270 => [1.0 - v, u],
    }
}

impl LayoutOutput {
    fn contains(&self, p: [f64; 2]) -> bool {
        p[0] >= self.origin[0]
            && p[1] >= self.origin[1]
            && p[0] < self.origin[0] + self.size[0]
            && p[1] < self.origin[1] + self.size[1]
    }

    /// The nearest point of this output to `p` (inside, so a hair inside the far edges).
    fn clamp(&self, p: [f64; 2]) -> [f64; 2] {
        let max = [
            self.origin[0] + (self.size[0] - 1e-3).max(0.0),
            self.origin[1] + (self.size[1] - 1e-3).max(0.0),
        ];
        [
            p[0].clamp(self.origin[0], max[0]),
            p[1].clamp(self.origin[1], max[1]),
        ]
    }

    /// Device px of a point of this output.
    pub fn to_device(&self, p: [f64; 2]) -> [f64; 2] {
        [
            (p[0] - self.origin[0]) * self.scale,
            (p[1] - self.origin[1]) * self.scale,
        ]
    }

    /// The point of the plane at `norm` (0…1 on each axis) of this output's display surface:
    /// on a turned picture, the point of the picture shown there.
    pub fn at_normalized(&self, norm: [f64; 2]) -> [f64; 2] {
        let norm = upright(
            [norm[0].clamp(0.0, 1.0), norm[1].clamp(0.0, 1.0)],
            self.turn,
        );
        self.clamp([
            self.origin[0] + norm[0] * self.size[0],
            self.origin[1] + norm[1] * self.size[1],
        ])
    }
}

/// An output to place: its id, mode size in device px, scale, and configured position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub id: OutputId,
    pub size: (u32, u32),
    pub scale: f64,
    pub position: Option<[i32; 2]>,
}

/// The outputs that can show the pointer now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub outputs: Vec<LayoutOutput>,
}

impl Layout {
    /// Places outputs: those with a position take it; the others follow left to right,
    /// top-aligned, after the rightmost edge so far.
    pub fn arrange(entries: &[Placed]) -> Layout {
        let mut outputs = Vec::with_capacity(entries.len());
        let mut next_x = entries
            .iter()
            .filter_map(|e| {
                e.position
                    .map(|p| f64::from(p[0]) + f64::from(e.size.0) / e.scale.max(0.1))
            })
            .fold(0.0f64, f64::max);
        for &Placed {
            id,
            size: (w, h),
            scale,
            position: pos,
        } in entries
        {
            let scale = scale.max(0.1);
            let size = [f64::from(w) / scale, f64::from(h) / scale];
            let origin = match pos {
                Some(p) => [f64::from(p[0]), f64::from(p[1])],
                None => {
                    let o = [next_x, 0.0];
                    next_x += size[0];
                    o
                }
            };
            outputs.push(LayoutOutput {
                id,
                origin,
                size,
                scale,
                turn: QuarterTurn::Normal,
            });
        }
        Layout { outputs }
    }

    /// Output `id`'s picture shows turned by `turn` (its size here is the picture's already).
    /// Nothing for an output that is not placed.
    pub fn turn(&mut self, id: OutputId, turn: QuarterTurn) {
        if let Some(o) = self.outputs.iter_mut().find(|o| o.id == id) {
            o.turn = turn;
        }
    }

    pub fn output(&self, id: OutputId) -> Option<&LayoutOutput> {
        self.outputs.iter().find(|o| o.id == id)
    }

    /// The output under `p` and the point in its device px.
    pub fn locate(&self, p: [f64; 2]) -> Option<(OutputId, [f64; 2])> {
        self.outputs
            .iter()
            .find(|o| o.contains(p))
            .map(|o| (o.id, o.to_device(p)))
    }

    /// Moves from `from` by `delta`: the target when it lies on an output; else the target held to
    /// the output `from` is on (sliding along its edges). A pointer that is on no output (the
    /// layout changed under it) goes to the nearest point of the first output.
    pub fn moved(&self, from: [f64; 2], delta: [f64; 2]) -> [f64; 2] {
        let to = [from[0] + delta[0], from[1] + delta[1]];
        if self.outputs.iter().any(|o| o.contains(to)) {
            return to;
        }
        match self.outputs.iter().find(|o| o.contains(from)) {
            Some(o) => o.clamp(to),
            None => self.home(to),
        }
    }

    /// The nearest point on any output to `p` (after a layout change).
    pub fn home(&self, p: [f64; 2]) -> [f64; 2] {
        self.outputs
            .iter()
            .map(|o| o.clamp(p))
            .min_by(|a, b| {
                let da = (a[0] - p[0]).powi(2) + (a[1] - p[1]).powi(2);
                let db = (b[0] - p[0]).powi(2) + (b[1] - p[1]).powi(2);
                da.total_cmp(&db)
            })
            .unwrap_or(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference setup: the panel L (1366×768) on the left, E (1920×1080) to its right.
    fn two() -> Layout {
        Layout::arrange(&[
            Placed {
                id: 0,
                size: (1366, 768),
                scale: 1.0,
                position: None,
            },
            Placed {
                id: 1,
                size: (1920, 1080),
                scale: 1.0,
                position: None,
            },
        ])
    }

    #[test]
    fn outputs_without_a_position_line_up_left_to_right() {
        let l = two();
        assert_eq!(l.outputs[0].origin, [0.0, 0.0]);
        assert_eq!(l.outputs[1].origin, [1366.0, 0.0]);
        let l = Layout::arrange(&[
            Placed {
                id: 0,
                size: (1366, 768),
                scale: 1.0,
                position: Some([1920, 200]),
            },
            Placed {
                id: 1,
                size: (1920, 1080),
                scale: 1.0,
                position: Some([0, 0]),
            },
            Placed {
                id: 2,
                size: (800, 600),
                scale: 2.0,
                position: None,
            },
        ]);
        assert_eq!(l.outputs[0].origin, [1920.0, 200.0]);
        assert_eq!(l.outputs[2].origin, [3286.0, 0.0]);
        assert_eq!(l.outputs[2].size, [400.0, 300.0]);
    }

    #[test]
    fn the_pointer_crosses_where_outputs_touch_and_slides_elsewhere() {
        let l = two();
        let p = l.moved([1360.0, 100.0], [20.0, 0.0]);
        assert_eq!(l.locate(p).map(|(o, _)| o), Some(1));
        assert_eq!(l.locate(p).map(|(_, d)| d), Some([14.0, 100.0]));
        let p = l.moved([100.0, 760.0], [5.0, 50.0]);
        assert_eq!(p[0], 105.0);
        assert!(p[1] < 768.0 && p[1] > 767.9);
        let p = l.moved([1500.0, 900.0], [0.0, 100.0]);
        assert_eq!(l.locate(p).map(|(o, _)| o), Some(1));
        let p = l.moved([1400.0, 900.0], [-100.0, 0.0]);
        assert_eq!(p, [1366.0, 900.0]);
    }

    #[test]
    fn device_px_follow_the_scale() {
        let l = Layout::arrange(&[Placed {
            id: 0,
            size: (2880, 1800),
            scale: 2.0,
            position: None,
        }]);
        assert_eq!(l.locate([100.0, 50.0]), Some((0, [200.0, 100.0])));
        assert_eq!(l.outputs[0].at_normalized([0.5, 0.5]), [720.0, 450.0]);
    }

    #[test]
    fn a_touch_on_a_turned_picture_lands_on_what_is_shown_there() {
        for turn in [
            QuarterTurn::Normal,
            QuarterTurn::Clockwise90,
            QuarterTurn::UpsideDown,
            QuarterTurn::Clockwise270,
        ] {
            let picture: [u32; 2] = if turn.swaps_axes() {
                [1080, 1920]
            } else {
                [1920, 1080]
            };
            for point in [
                [0.0, 0.0],
                [f64::from(picture[0]), 0.0],
                [0.0, f64::from(picture[1])],
                [270.0, 1440.0 / 2.0],
            ] {
                let shown = turn.point(point, picture).expect("a point");
                let surface = turn.source_size(picture).map(f64::from);
                let back = upright([shown[0] / surface[0], shown[1] / surface[1]], turn);
                assert!(
                    (back[0] * f64::from(picture[0]) - point[0]).abs() < 1e-9
                        && (back[1] * f64::from(picture[1]) - point[1]).abs() < 1e-9,
                    "{turn:?} {point:?}"
                );
            }
        }
        let mut l = Layout::arrange(&[Placed {
            id: 0,
            size: (1080, 1920),
            scale: 1.0,
            position: None,
        }]);
        l.turn(0, QuarterTurn::Clockwise90);
        l.turn(7, QuarterTurn::UpsideDown);
        assert_eq!(l.outputs[0].at_normalized([1.0, 0.0]), [0.0, 0.0]);
        let middle = l.outputs[0].at_normalized([0.5, 0.5]);
        assert_eq!(middle, [540.0, 960.0]);
        l.turn(0, QuarterTurn::UpsideDown);
        assert_eq!(
            l.outputs[0].at_normalized([0.25, 0.0]),
            l.outputs[0].clamp([810.0, 1920.0])
        );
    }

    #[test]
    fn a_pointer_left_outside_after_a_layout_change_comes_home() {
        let l = Layout::arrange(&[Placed {
            id: 0,
            size: (1366, 768),
            scale: 1.0,
            position: None,
        }]);
        let p = l.moved([3000.0, 500.0], [1.0, 0.0]);
        assert_eq!(l.locate(p).map(|(o, _)| o), Some(0));
        assert!(p[0] < 1366.0 && p[0] > 1365.9);
    }
}
