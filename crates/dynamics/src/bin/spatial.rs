//! The spatial piles bench in the bench's room (`dynamics-spatial`; the machinery is
//! `spatial/piles.rs`, shared with the product's room in the `lince-dynamics-rooms` package):
//! a floor and four walls (boxes), a ramp and a table (meshes), a dome of 352 triangles (a
//! model), a terrain tile of 41 × 41 heights; the cards dropped in layers of 18 × 18, 320 apart,
//! from 400 up.
//!
//! Usage (built with `--features measure`): `dynamics-spatial [options]`, the options of `spatial/piles.rs`.

#[path = "spatial/piles.rs"]
mod piles;

use lince_dynamics::{Pose, StaticShape};
use std::sync::Arc;

fn boxed(centre: [f64; 3], half: [f32; 3]) -> StaticShape {
    StaticShape::Box {
        centre,
        rot: Pose::IDENTITY_ROT,
        half,
    }
}

/// The room's static colliders, as World's model would describe them.
fn room() -> Vec<StaticShape> {
    let mut v = vec![
        boxed([0.0, 0.0, -50.0], [3_100.0, 3_100.0, 50.0]),
        boxed([3_050.0, 0.0, 600.0], [50.0, 3_100.0, 600.0]),
        boxed([-3_050.0, 0.0, 600.0], [50.0, 3_100.0, 600.0]),
        boxed([0.0, 3_050.0, 600.0], [3_100.0, 50.0, 600.0]),
        boxed([0.0, -3_050.0, 600.0], [3_100.0, 50.0, 600.0]),
    ];
    let ramp: Vec<[f32; 3]> = vec![
        [0.0, 0.0, 0.0],
        [1_200.0, 0.0, 0.0],
        [1_200.0, 800.0, 0.0],
        [0.0, 800.0, 0.0],
        [1_200.0, 0.0, 500.0],
        [1_200.0, 800.0, 500.0],
    ];
    let ramp_tris: Vec<[u32; 3]> = vec![
        [0, 1, 4],
        [0, 4, 5],
        [0, 5, 3],
        [3, 5, 2],
        [1, 2, 5],
        [1, 5, 4],
        [0, 3, 2],
        [0, 2, 1],
    ];
    v.push(StaticShape::Mesh {
        pose: Pose {
            pos: [600.0, 900.0, 0.0],
            rot: Pose::IDENTITY_ROT,
            scale: 1.0,
        },
        vertices: ramp.into(),
        triangles: ramp_tris.into(),
    });
    let (hx, hy, hz) = (450.0f32, 300.0f32, 200.0f32);
    let tv: Vec<[f32; 3]> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { -hx } else { hx },
                if i & 2 == 0 { -hy } else { hy },
                if i & 4 == 0 { -hz } else { hz },
            ]
        })
        .collect();
    let tt: Vec<[u32; 3]> = vec![
        [0, 2, 1],
        [1, 2, 3],
        [4, 5, 6],
        [5, 7, 6],
        [0, 1, 4],
        [1, 5, 4],
        [2, 6, 3],
        [3, 6, 7],
        [0, 4, 2],
        [2, 4, 6],
        [1, 3, 5],
        [3, 7, 5],
    ];
    v.push(StaticShape::Mesh {
        pose: Pose {
            pos: [-1_600.0, 1_500.0, 200.0],
            rot: Pose::IDENTITY_ROT,
            scale: 1.0,
        },
        vertices: tv.into(),
        triangles: tt.into(),
    });
    let (seg, rings, r) = (32u32, 6u32, 500.0f32);
    let mut dv: Vec<[f32; 3]> = Vec::new();
    for j in 0..rings {
        let phi = std::f32::consts::FRAC_PI_2 * j as f32 / rings as f32;
        for i in 0..seg {
            let th = std::f32::consts::TAU * i as f32 / seg as f32;
            dv.push([
                r * phi.cos() * th.cos(),
                r * phi.cos() * th.sin(),
                r * phi.sin(),
            ]);
        }
    }
    let apex = dv.len() as u32;
    dv.push([0.0, 0.0, r]);
    let mut dt: Vec<[u32; 3]> = Vec::new();
    for j in 0..rings {
        for i in 0..seg {
            let (a, b) = (j * seg + i, j * seg + (i + 1) % seg);
            if j + 1 < rings {
                let (c, d) = (a + seg, b + seg);
                dt.push([a, b, d]);
                dt.push([a, d, c]);
            } else {
                dt.push([a, b, apex]);
            }
        }
    }
    v.push(StaticShape::Mesh {
        pose: Pose {
            pos: [1_500.0, -1_500.0, 0.0],
            rot: Pose::IDENTITY_ROT,
            scale: 1.0,
        },
        vertices: dv.into(),
        triangles: dt.into(),
    });
    let (cols, rows, step) = (41u32, 41u32, 50.0);
    let heights: Vec<f32> = (0..rows)
        .flat_map(|y| {
            (0..cols).map(move |x| {
                (120.0 + 120.0 * (x as f64 * step / 300.0).sin() * (y as f64 * step / 250.0).cos())
                    as f32
            })
        })
        .collect();
    v.push(StaticShape::Heights {
        origin: [-2_900.0, -2_900.0, 0.0],
        step,
        columns: cols,
        rows,
        heights: heights.into(),
    });
    v
}

/// Where a card is, by the parts of the room (for `--diag`).
fn region(p: [f64; 3]) -> &'static str {
    let (x, y) = (p[0], p[1]);
    if (600.0..=1_800.0).contains(&x) && (900.0..=1_700.0).contains(&y) {
        "ramp"
    } else if (-2_050.0..=-1_150.0).contains(&x) && (1_200.0..=1_800.0).contains(&y) {
        "table"
    } else if ((x - 1_500.0).powi(2) + (y + 1_500.0).powi(2)).sqrt() <= 600.0 {
        "dome"
    } else if (-2_900.0..=-900.0).contains(&x) && (-2_900.0..=-900.0).contains(&y) {
        "terrain"
    } else if x.abs() > 2_850.0 || y.abs() > 2_850.0 {
        "wall"
    } else {
        "floor"
    }
}

fn main() {
    let statics = room()
        .into_iter()
        .enumerate()
        .map(|(k, s)| (k as u64 + 1, Arc::new(s)))
        .collect();
    piles::run(piles::Room {
        name: "bench",
        statics,
        drop: piles::Drop {
            grids: vec![(-2_720.0, -2_720.0, 18, 18, 320.0)],
            z0: 400.0,
        },
        region,
    });
}
