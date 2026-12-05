//! Open-surface clipping against a convex vertical prism. Both sides retain triangle provenance.
pub type Point = [f64; 3];
pub type Triangle = [Point; 3];
#[derive(Clone, Debug)]
pub struct Prism {
    planes: Vec<(Point, Point)>,
}
fn signed(p: Point, plane: (Point, Point)) -> f64 {
    (0..3).map(|i| (p[i] - plane.0[i]) * plane.1[i]).sum()
}
impl Prism {
    pub fn new(mut xy: Vec<[f64; 2]>, lo: f64, hi: f64) -> Result<Self, String> {
        if !(3..=64).contains(&xy.len())
            || [lo, hi]
                .iter()
                .chain(xy.iter().flatten())
                .any(|x| !x.is_finite() || x.abs() > 1e12)
            || lo >= hi
        {
            return Err("Expected a finite footprint and increasing height interval".into());
        }
        let area = xy
            .windows(2)
            .map(|w| {
                (w[0][0] - xy[0][0]) * (w[1][1] - xy[0][1])
                    - (w[0][1] - xy[0][1]) * (w[1][0] - xy[0][0])
            })
            .sum::<f64>();
        if area.abs() <= 1e-12 {
            return Err("Degenerate footprint".into());
        }
        if area < 0. {
            xy.reverse()
        }
        let mut planes = Vec::new();
        for i in 0..xy.len() {
            let a = xy[i];
            let b = xy[(i + 1) % xy.len()];
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let len = dx.hypot(dy);
            if len < 1e-9 {
                return Err("Duplicate footprint vertex".into());
            }
            let plane = ([a[0], a[1], lo], [-dy / len, dx / len, 0.]);
            if xy.iter().any(|p| signed([p[0], p[1], lo], plane) < -1e-9) {
                return Err("A footprint must be simple and convex".into());
            }
            planes.push(plane);
        }
        planes.push(([0., 0., lo], [0., 0., 1.]));
        planes.push(([0., 0., hi], [0., 0., -1.]));
        Ok(Self { planes })
    }
    pub fn contains(&self, p: Point) -> bool {
        self.planes.iter().all(|&h| signed(p, h) >= 0.)
    }
    /// Each rejected slice is emitted once, before cutting the surviving polygon on the next plane.
    pub fn cut(&self, tri: Triangle) -> (Vec<Triangle>, Vec<Triangle>) {
        let mut inside = tri.to_vec();
        let mut outside = Vec::new();
        for &plane in &self.planes {
            if inside.is_empty() {
                break;
            }
            let mut keep = Vec::new();
            let mut reject = Vec::new();
            let mut a = *inside.last().unwrap();
            for b in inside {
                let da = signed(a, plane);
                let db = signed(b, plane);
                if (da < 0.) != (db < 0.) {
                    let t = da / (da - db);
                    let p = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
                    keep.push(p);
                    reject.push(p)
                }
                if db >= 0. {
                    keep.push(b)
                } else {
                    reject.push(b)
                }
                a = b;
            }
            triangles(&reject, &mut outside);
            inside = keep;
        }
        let mut result = Vec::new();
        triangles(&inside, &mut result);
        (result, outside)
    }
}
fn triangles(p: &[Point], out: &mut Vec<Triangle>) {
    for i in 2..p.len() {
        let t = [p[0], p[i - 1], p[i]];
        let edge = |a: Point, b: Point| -> Point { std::array::from_fn(|i| a[i] - b[i]) };
        let a = edge(t[1], t[0]);
        let b = edge(t[2], t[0]);
        if (0..3).any(|k| a[(k + 1) % 3] * b[(k + 2) % 3] != a[(k + 2) % 3] * b[(k + 1) % 3]) {
            out.push(t)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_sides_conserve_area() {
        let p = Prism::new(vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]], 0., 2.).unwrap();
        let (a, b) = p.cut([[-1., 0., 1.], [2., 0., 1.], [0., 2., 1.]]);
        let area = |t: &Triangle| {
            ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[1][1] - t[0][1]) * (t[2][0] - t[0][0]))
                .abs()
                / 2.
        };
        assert!(!a.is_empty() && !b.is_empty());
        assert!((a.iter().chain(&b).map(area).sum::<f64>() - 3.).abs() < 1e-9);
    }
}
