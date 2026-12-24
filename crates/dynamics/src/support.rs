use lince_wire::Row;
use lince_wire::dynamics::rotation_matrix;

use crate::statics::{StaticId, StaticShape};

pub const SUPPORT_TOLERANCE: f64 = 0.5;

pub const SUPPORT_REACH: f64 = 2.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SupportState {
    pub source: u64,
    pub active: Option<u64>,
    pub refused: u64,
}

impl SupportState {
    pub fn obsolete(&self, revision: u64) -> bool {
        revision < self.source || self.active.is_some_and(|a| revision <= a)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SupportReport {
    pub id: StaticId,
    pub revision: u64,
    pub accepted: bool,
    pub tick: u64,
    pub woke: Vec<Row>,
    pub kept: Vec<Row>,
    pub moved: f64,
}

pub fn column_tops(shape: &StaticShape, points: &[[f64; 2]], below: f64) -> Vec<Option<f64>> {
    match shape {
        StaticShape::Box { centre, rot, half } => {
            let m = rotation_matrix(*rot);
            let d = [-m[2][0], -m[2][1], -m[2][2]];
            let h = [f64::from(half[0]), f64::from(half[1]), f64::from(half[2])];
            points
                .iter()
                .map(|p| {
                    let w = [p[0] - centre[0], p[1] - centre[1], below - centre[2]];
                    let o: [f64; 3] =
                        std::array::from_fn(|i| m[0][i] * w[0] + m[1][i] * w[1] + m[2][i] * w[2]);
                    let (mut enter, mut exit) = (f64::NEG_INFINITY, f64::INFINITY);
                    for i in 0..3 {
                        if d[i].abs() < 1e-12 {
                            if o[i].abs() > h[i] {
                                return None;
                            }
                        } else {
                            let a = (-h[i] - o[i]) / d[i];
                            let b = (h[i] - o[i]) / d[i];
                            enter = enter.max(a.min(b));
                            exit = exit.min(a.max(b));
                        }
                    }
                    let enter = enter.max(0.0);
                    (exit >= enter).then_some(below - enter)
                })
                .collect()
        }
        StaticShape::Mesh {
            pose,
            vertices,
            triangles,
        } => {
            let m = rotation_matrix(pose.rot);
            let s = f64::from(pose.scale);
            let world: Vec<[f64; 3]> = vertices
                .iter()
                .map(|v| -> [f64; 3] {
                    let v = [
                        f64::from(v[0]) * s,
                        f64::from(v[1]) * s,
                        f64::from(v[2]) * s,
                    ];
                    std::array::from_fn(|i| {
                        pose.pos[i] + m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2]
                    })
                })
                .collect();
            points
                .iter()
                .map(|p| {
                    let mut top: Option<f64> = None;
                    for t in triangles.iter() {
                        let (a, b, c) = (
                            world[t[0] as usize],
                            world[t[1] as usize],
                            world[t[2] as usize],
                        );
                        if let Some(z) = triangle_height(a, b, c, p[0], p[1])
                            && z <= below
                            && top.is_none_or(|h| z > h)
                        {
                            top = Some(z);
                        }
                    }
                    top
                })
                .collect()
        }
        StaticShape::Heights {
            origin,
            step,
            columns,
            rows,
            heights,
        } => {
            let (nc, nr) = (*columns as usize, *rows as usize);
            points
                .iter()
                .map(|p| {
                    let (gx, gy) = ((p[0] - origin[0]) / step, (p[1] - origin[1]) / step);
                    if nc < 2
                        || nr < 2
                        || !(0.0..=(nc - 1) as f64).contains(&gx)
                        || !(0.0..=(nr - 1) as f64).contains(&gy)
                    {
                        return None;
                    }
                    let (i, j) = (
                        (gx.floor() as usize).min(nc - 2),
                        (gy.floor() as usize).min(nr - 2),
                    );
                    let (fx, fy) = (gx - i as f64, gy - j as f64);
                    let h = |i: usize, j: usize| f64::from(heights[j * nc + i]);
                    let z = origin[2]
                        + (h(i, j) * (1.0 - fx) + h(i + 1, j) * fx) * (1.0 - fy)
                        + (h(i, j + 1) * (1.0 - fx) + h(i + 1, j + 1) * fx) * fy;
                    Some(z.min(below))
                })
                .collect()
        }
    }
}

fn triangle_height(a: [f64; 3], b: [f64; 3], c: [f64; 3], x: f64, y: f64) -> Option<f64> {
    let det = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
    if det.abs() < 1e-12 {
        return None;
    }
    let l1 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / det;
    let l2 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / det;
    let l3 = 1.0 - l1 - l2;
    let eps = 1e-9;
    (l1 >= -eps && l2 >= -eps && l3 >= -eps).then_some(l1 * a[2] + l2 * b[2] + l3 * c[2])
}

pub fn support_moved(
    old: Option<&StaticShape>,
    new: Option<&StaticShape>,
    points: &[[f64; 2]],
    bottom: f64,
    below: f64,
) -> f64 {
    let tops = |s: Option<&StaticShape>| match s {
        Some(s) => column_tops(s, points, below),
        None => vec![None; points.len()],
    };
    let (a, b) = (tops(old), tops(new));
    let near = |h: Option<f64>| h.filter(|h| *h >= bottom - SUPPORT_REACH);
    a.iter()
        .zip(&b)
        .map(|(x, y)| match (near(*x), near(*y)) {
            (None, None) => 0.0,
            (Some(x), Some(y)) => (x - y).abs(),
            _ => f64::INFINITY,
        })
        .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::Pose;
    use std::sync::Arc;

    fn slab(top: f64) -> StaticShape {
        StaticShape::Box {
            centre: [0.0, 0.0, top - 50.0],
            rot: Pose::IDENTITY_ROT,
            half: [500.0, 500.0, 50.0],
        }
    }

    fn sheet(z: f64) -> StaticShape {
        StaticShape::Mesh {
            pose: Pose {
                pos: [0.0, 0.0, z],
                rot: Pose::IDENTITY_ROT,
                scale: 1_000.0,
            },
            vertices: Arc::from(vec![
                [-0.5, -0.5, 0.0],
                [0.5, -0.5, 0.0],
                [0.5, 0.5, 0.0],
                [-0.5, 0.5, 0.0],
            ]),
            triangles: Arc::from(vec![[0, 1, 2], [0, 2, 3]]),
        }
    }

    const FOOT: [[f64; 2]; 3] = [[-40.0, -40.0], [0.0, 0.0], [40.0, 40.0]];

    #[test]
    fn a_column_finds_the_top_of_a_box_a_mesh_and_a_grid() {
        let tops = column_tops(&slab(200.0), &FOOT, 208.0);
        assert!(
            tops.iter()
                .all(|t| t.is_some_and(|z| (z - 200.0).abs() < 1e-9))
        );
        assert_eq!(
            column_tops(&slab(200.0), &[[900.0, 0.0]], 208.0),
            vec![None]
        );
        assert_eq!(
            column_tops(&slab(300.0), &[[0.0, 0.0]], 208.0),
            vec![Some(208.0)],
            "a column starting inside the box"
        );
        let tops = column_tops(&sheet(150.0), &FOOT, 208.0);
        assert!(
            tops.iter()
                .all(|t| t.is_some_and(|z| (z - 150.0).abs() < 1e-6))
        );
        assert_eq!(
            column_tops(&sheet(250.0), &[[0.0, 0.0]], 208.0),
            vec![None],
            "a sheet above the column's start"
        );
        let grid = StaticShape::Heights {
            origin: [-100.0, -100.0, 10.0],
            step: 100.0,
            columns: 3,
            rows: 3,
            heights: Arc::from(vec![0.0, 0.0, 0.0, 0.0, 40.0, 0.0, 0.0, 0.0, 0.0]),
        };
        assert_eq!(column_tops(&grid, &[[0.0, 0.0]], 100.0), vec![Some(50.0)]);
        assert_eq!(column_tops(&grid, &[[500.0, 0.0]], 100.0), vec![None]);
    }

    #[test]
    fn support_moved_measures_the_change_under_the_body_only() {
        let (old, near, far) = (slab(200.0), slab(200.3), slab(150.0));
        let moved = support_moved(Some(&old), Some(&near), &FOOT, 200.0, 208.0);
        assert!((moved - 0.3).abs() < 1e-9, "{moved}");
        assert!(moved < SUPPORT_TOLERANCE);
        let moved = support_moved(Some(&old), Some(&far), &FOOT, 200.0, 208.0);
        assert!(moved.is_infinite(), "dropped beyond reach: {moved}");
        let moved = support_moved(Some(&old), Some(&sheet(199.9)), &FOOT, 200.0, 208.0);
        assert!(
            (moved - 0.1).abs() < 1e-6,
            "a mesh proxy of the same support: {moved}"
        );
        assert!(support_moved(Some(&old), None, &FOOT, 200.0, 208.0).is_infinite());
        assert!(support_moved(None, Some(&old), &FOOT, 200.0, 208.0).is_infinite());
        assert_eq!(
            support_moved(Some(&slab(100.0)), Some(&slab(80.0)), &FOOT, 200.0, 208.0),
            0.0,
            "a support far below the body does not hold it"
        );
        let moved = support_moved(Some(&old), Some(&slab(204.0)), &FOOT, 200.0, 208.0);
        assert!((moved - 4.0).abs() < 1e-9, "raised into the body: {moved}");
    }

    #[test]
    fn a_proxy_is_obsolete_when_older_than_the_source_or_not_newer_than_the_active() {
        let s = SupportState {
            source: 3,
            active: Some(1),
            refused: 0,
        };
        assert!(s.obsolete(2), "a late proxy for an earlier source");
        assert!(s.obsolete(1), "the proxy in use, again");
        assert!(!s.obsolete(3));
        assert!(!s.obsolete(4));
        assert!(!SupportState::default().obsolete(0));
    }
}
