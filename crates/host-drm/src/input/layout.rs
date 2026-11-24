//! Where the pointer is: one plane of logical px in which every output is a rectangle. Relative
//! motion moves a point in that plane; the point stays on some output (it slides along edges and
//! crosses only where outputs touch); the Stage receives it as (output, device px).

use lince_stage::host::OutputId;

/// One output in the pointer's plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutOutput {
    pub id: OutputId,
    /// Top-left corner, logical px.
    pub origin: [f64; 2],
    /// Size in logical px (mode size ÷ scale).
    pub size: [f64; 2],
    /// Device px per logical px.
    pub scale: f64,
}

impl LayoutOutput {
    fn contains(&self, p: [f64; 2]) -> bool {
        p[0] >= self.origin[0] && p[1] >= self.origin[1] && p[0] < self.origin[0] + self.size[0] && p[1] < self.origin[1] + self.size[1]
    }

    /// The nearest point of this output to `p` (inside, so a hair inside the far edges).
    fn clamp(&self, p: [f64; 2]) -> [f64; 2] {
        let max = [self.origin[0] + (self.size[0] - 1e-3).max(0.0), self.origin[1] + (self.size[1] - 1e-3).max(0.0)];
        [p[0].clamp(self.origin[0], max[0]), p[1].clamp(self.origin[1], max[1])]
    }

    /// Device px of a point of this output.
    pub fn to_device(&self, p: [f64; 2]) -> [f64; 2] {
        [(p[0] - self.origin[0]) * self.scale, (p[1] - self.origin[1]) * self.scale]
    }

    /// The point of the plane at `norm` (0…1 on each axis) of this output.
    pub fn at_normalized(&self, norm: [f64; 2]) -> [f64; 2] {
        self.clamp([self.origin[0] + norm[0].clamp(0.0, 1.0) * self.size[0], self.origin[1] + norm[1].clamp(0.0, 1.0) * self.size[1]])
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
            .filter_map(|e| e.position.map(|p| f64::from(p[0]) + f64::from(e.size.0) / e.scale.max(0.1)))
            .fold(0.0f64, f64::max);
        for &Placed { id, size: (w, h), scale, position: pos } in entries {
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
            outputs.push(LayoutOutput { id, origin, size, scale });
        }
        Layout { outputs }
    }

    pub fn output(&self, id: OutputId) -> Option<&LayoutOutput> {
        self.outputs.iter().find(|o| o.id == id)
    }

    /// The output under `p` and the point in its device px.
    pub fn locate(&self, p: [f64; 2]) -> Option<(OutputId, [f64; 2])> {
        self.outputs.iter().find(|o| o.contains(p)).map(|o| (o.id, o.to_device(p)))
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
        Layout::arrange(&[Placed { id: 0, size: (1366, 768), scale: 1.0, position: None }, Placed { id: 1, size: (1920, 1080), scale: 1.0, position: None }])
    }

    #[test]
    fn outputs_without_a_position_line_up_left_to_right() {
        let l = two();
        assert_eq!(l.outputs[0].origin, [0.0, 0.0]);
        assert_eq!(l.outputs[1].origin, [1366.0, 0.0]);
        // A configured position is kept; the others go after the rightmost edge.
        let l = Layout::arrange(&[
            Placed { id: 0, size: (1366, 768), scale: 1.0, position: Some([1920, 200]) },
            Placed { id: 1, size: (1920, 1080), scale: 1.0, position: Some([0, 0]) },
            Placed { id: 2, size: (800, 600), scale: 2.0, position: None },
        ]);
        assert_eq!(l.outputs[0].origin, [1920.0, 200.0]);
        assert_eq!(l.outputs[2].origin, [3286.0, 0.0]);
        assert_eq!(l.outputs[2].size, [400.0, 300.0]);
    }

    #[test]
    fn the_pointer_crosses_where_outputs_touch_and_slides_elsewhere() {
        let l = two();
        // From L's right edge into E.
        let p = l.moved([1360.0, 100.0], [20.0, 0.0]);
        assert_eq!(l.locate(p).map(|(o, _)| o), Some(1));
        assert_eq!(l.locate(p).map(|(_, d)| d), Some([14.0, 100.0]));
        // Below L's bottom (768) there is no output at x < 1366: it slides along L's bottom edge.
        let p = l.moved([100.0, 760.0], [5.0, 50.0]);
        assert_eq!(p[0], 105.0);
        assert!(p[1] < 768.0 && p[1] > 767.9);
        // Into E below L's height, from E: allowed.
        let p = l.moved([1500.0, 900.0], [0.0, 100.0]);
        assert_eq!(l.locate(p).map(|(o, _)| o), Some(1));
        // From E leftwards below L: held at E's left edge.
        let p = l.moved([1400.0, 900.0], [-100.0, 0.0]);
        assert_eq!(p, [1366.0, 900.0]);
    }

    #[test]
    fn device_px_follow_the_scale() {
        let l = Layout::arrange(&[Placed { id: 0, size: (2880, 1800), scale: 2.0, position: None }]);
        assert_eq!(l.locate([100.0, 50.0]), Some((0, [200.0, 100.0])));
        assert_eq!(l.outputs[0].at_normalized([0.5, 0.5]), [720.0, 450.0]);
    }

    #[test]
    fn a_pointer_left_outside_after_a_layout_change_comes_home() {
        let l = Layout::arrange(&[Placed { id: 0, size: (1366, 768), scale: 1.0, position: None }]);
        let p = l.moved([3000.0, 500.0], [1.0, 0.0]);
        assert_eq!(l.locate(p).map(|(o, _)| o), Some(0));
        assert!(p[0] < 1366.0 && p[0] > 1365.9);
    }
}
