//! Fixture B50 (field of bricks) and the container's own proofs.

use super::extract::Products;
use super::query::{Figure, Route, capsule_contact, drop_figure, walk};
use super::stencil::{Automaton, Diffusion, TypedField};
use super::*;
use crate::math::{Rng, Vec3};

const CM: f32 = 0.01;

fn add_box(centre: Vec3, half: Vec3) -> Edit {
    Edit {
        op: Op::Add,
        shape: Shape::Box { centre, half },
    }
}

/// B50's block: one metre wide at one-centimetre samples.
fn block(width: f32) -> DistanceField {
    let mut f = DistanceField::new(Frame::default(), CM);
    f.apply(add_box(Vec3::splat(width * 0.5), Vec3::splat(width * 0.5)));
    f
}

/// The sphere carved from the block's top: a bowl 30 cm deep.
fn bowl() -> Edit {
    Edit {
        op: Op::Subtract,
        shape: Shape::Sphere {
            centre: Vec3::new(0.5, 0.5, 1.0),
            radius: 0.3,
        },
    }
}

/// The second carve, elsewhere: a bottom corner.
fn corner() -> Edit {
    Edit {
        op: Op::Subtract,
        shape: Shape::Sphere {
            centre: Vec3::new(0.15, 0.15, 0.0),
            radius: 0.1,
        },
    }
}

/// B50's protected opening: a passage 10 cm square into the block's side.
fn opening() -> Edit {
    Edit {
        op: Op::Protect,
        shape: Shape::Box {
            centre: Vec3::new(0.1, 0.5, 0.4),
            half: Vec3::new(0.12, 0.05, 0.05),
        },
    }
}

const FIGURE: Figure = Figure {
    radius: 0.04,
    height: 0.16,
    step: 0.045,
    min_up: 0.5,
};

#[test]
fn memory_follows_the_surface_not_the_volume() {
    let big = block(1.0);
    let small = block(0.5);
    let (b, s) = (big.budget(), small.budget());
    // Surfaces grow four times from the half-metre block to the metre block; volumes eight.
    let ratio = b.band_bricks as f64 / s.band_bricks as f64;
    assert!(
        (3.0..5.0).contains(&ratio),
        "band bricks {ratio}× for 4× the surface"
    );
    assert!(b.solid_bricks > 0, "the interior is held as keys alone");
    assert!(
        b.bytes < b.dense_bytes,
        "{} bytes against {} dense",
        b.bytes,
        b.dense_bytes
    );
    // Interior bricks cost their entry, not their samples.
    assert!(
        b.bytes - b.band_bricks * b.bytes_per_band_brick
            <= b.solid_bricks * std::mem::size_of::<(BrickKey, Brick)>() * 2
    );
    // Empty space costs nothing.
    assert!(big.brick(BrickKey([40, 40, 40])).is_none());
    // D08.6: bytes per square metre of surface at the fixture's resolution.
    let mut f = big;
    let mut p = Products::new();
    let ex = p.update(&mut f);
    assert!(!ex.extracted.is_empty());
    let area = p.area();
    assert!((area - 6.0).abs() < 0.2, "surface {area} m²");
    let per_m2 = b.bytes as f64 / area;
    assert!(per_m2 < 400_000.0, "{per_m2} bytes per m²");
}

#[test]
fn a_second_carve_extracts_only_the_bricks_it_touched_and_borders_close() {
    let mut f = block(1.0);
    let mut p = Products::new();
    p.update(&mut f);
    f.apply(bowl());
    p.update(&mut f);
    assert_eq!(p.border_faults(), 0, "no crack after the first carve");
    let before: Vec<(BrickKey, u64)> = p.bricks().iter().map(|(k, b)| (*k, b.generation)).collect();

    let second = corner();
    let mut reach: KeySet = KeySet::default();
    for k in f.reach_of(&second) {
        for z in -1..=1 {
            for y in -1..=1 {
                for x in -1..=1 {
                    reach.insert(k.offset([x, y, z]));
                }
            }
        }
    }
    f.apply(second);
    let ex = p.update(&mut f);
    assert!(!ex.extracted.is_empty());
    assert!(
        ex.extracted.iter().all(|k| reach.contains(k)),
        "only bricks the carve reached (with their halo) are extracted"
    );
    for (k, generation) in before {
        if !ex.extracted.contains(&k) {
            assert_eq!(
                p.get(k).map(|b| b.generation),
                Some(generation),
                "{k:?} kept"
            );
        }
    }
    // The bowl's bricks were not touched.
    let (bowl_brick, _) = BrickKey::of_sample([50, 50, 70]);
    assert!(!ex.extracted.contains(&bowl_brick));
    // Borders: every edge closed, every shared cell at the same bits.
    assert_eq!(p.border_faults(), 0);
    // The products extracted step by step are the products extracted afresh.
    let mut fresh = Products::new();
    let mut g = f.clone();
    fresh.rebuild(&mut g);
    assert_eq!(fresh.bricks().len(), p.bricks().len());
    for (k, b) in fresh.bricks() {
        assert_eq!(p.get(*k).map(|x| &x.mesh), Some(&b.mesh), "{k:?}");
    }
    // Collider swaps were queued for the step boundary.
    assert!(!p.take_swaps().is_empty());
    assert!(p.take_swaps().is_empty());
}

#[test]
fn a_capsule_rests_on_the_carved_floor() {
    let mut f = block(1.0);
    f.apply(bowl());
    let mut p = Products::new();
    p.update(&mut f);
    let rest = drop_figure(&f, &p, &FIGURE, Vec3::new(0.5, 0.5, 1.1), 1.0)
        .expect("the figure finds the bowl's floor");
    assert!(
        (rest.feet.z - 0.70).abs() < 0.006,
        "feet at {} (the bowl's floor is at 0.70)",
        rest.feet.z
    );
    assert!(
        rest.normal.z > 0.9,
        "standing on a floor: {:?}",
        rest.normal
    );
    assert!(rest.clearance < 0.002);
    // A little lower it would overlap the floor.
    let (a, b) = FIGURE.segment(rest.feet - Vec3::Z * 0.005);
    let c = capsule_contact(&f, &p, a, b, FIGURE.radius).expect("lower, it touches");
    assert!(c.depth > 0.002 && c.normal.z > 0.9);

    // Walking toward the bowl: its rim is a vertical wall (the sphere's centre is on the top), so
    // the span voxelisation finds no floor flat enough there and the figure stops at the rim,
    // standing on the top.
    let route = Route {
        from: [0.1, 0.5],
        to: [0.9, 0.5],
        start_z: 1.0,
        stride: CM,
        fall: 0.5,
    };
    let w = walk(&f, &p, &FIGURE, &route);
    assert_eq!(w.blocked, Some("no walkable floor within a step"));
    assert!(w.path.len() >= 9, "it walked the top up to the rim");
    for r in &w.path {
        assert!(r.feet.x < 0.23, "it stopped at the rim: {:?}", r.feet);
        assert!((r.feet.z - 1.0).abs() < 0.006, "on the top: {:?}", r.feet);
    }
    at_rest(&f, &p, &w.path);

    // A shallow hollow, its sides at most 37° (a sphere of 50 cm whose centre is 40 cm above the
    // top: 10 cm deep), is walked across: down to its floor and up the other side.
    let mut f = block(1.0);
    f.apply(Edit {
        op: Op::Subtract,
        shape: Shape::Sphere {
            centre: Vec3::new(0.5, 0.5, 1.4),
            radius: 0.5,
        },
    });
    let mut p = Products::new();
    p.update(&mut f);
    let w = walk(
        &f,
        &p,
        &FIGURE,
        &Route {
            from: [0.05, 0.5],
            to: [0.95, 0.5],
            ..route
        },
    );
    assert_eq!(w.blocked, None, "it crossed the hollow");
    let lowest = w.path.iter().map(|r| r.feet.z).fold(f32::MAX, f32::min);
    assert!(
        (lowest - 0.90).abs() < 0.01,
        "it went down to the hollow's floor at 0.90: {lowest}"
    );
    let last = w.path.last().expect("it walked");
    assert!(
        (last.feet.z - 1.0).abs() < 0.006,
        "and up onto the top: {:?}",
        last.feet
    );
    at_rest(&f, &p, &w.path);
}

/// Every place a walk stood is at rest: the capsule there does not overlap the material.
fn at_rest(f: &DistanceField, p: &Products, path: &[super::query::Rest]) {
    for r in path {
        let (a, b) = FIGURE.segment(r.feet);
        let depth = capsule_contact(f, p, a, b, FIGURE.radius).map_or(0.0, |c| c.depth);
        assert!(depth < 0.002, "at {:?} it overlaps by {depth}", r.feet);
        assert!(
            r.clearance < 0.002,
            "at {:?} it floats by {}",
            r.feet,
            r.clearance
        );
    }
}

#[test]
fn a_protected_opening_stays_open_and_its_walls_hold_a_capsule() {
    let mut f = block(1.0);
    f.apply(opening());
    // An addition over the opening does not close it.
    f.apply(Edit {
        op: Op::Add,
        shape: Shape::Sphere {
            centre: Vec3::new(0.1, 0.5, 0.4),
            radius: 0.15,
        },
    });
    let centre = Vec3::new(0.1, 0.5, 0.4);
    assert!(f.distance(centre) > f.band() * 0.9, "the passage is free");
    let mut p = Products::new();
    p.update(&mut f);
    assert_eq!(p.border_faults(), 0);
    let Edit { shape: open, .. } = opening();
    for b in p.bricks().values() {
        for v in &b.mesh.vertices {
            let at = Vec3::from_array(v.pos);
            assert!(
                open.distance(at) > -0.5 * CM,
                "a surface inside the opening at {at:?}"
            );
        }
    }
    // A capsule in the passage against its wall at y = 0.45 cannot enter it.
    let c = capsule_contact(
        &f,
        &p,
        Vec3::new(0.03, 0.47, 0.4),
        Vec3::new(0.15, 0.47, 0.4),
        0.03,
    )
    .expect("the wall is touched");
    assert!((0.005..0.015).contains(&c.depth), "depth {}", c.depth);
    assert!(
        c.normal.y > 0.9,
        "pushed back into the passage: {:?}",
        c.normal
    );
}

#[test]
fn undo_restores_the_field_from_its_edit_log() {
    let mut f = block(1.0);
    f.apply(bowl());
    let mut p = Products::new();
    p.update(&mut f);
    let after_bowl = f.clone();
    f.apply(corner());
    p.update(&mut f);
    let after_corner = f.clone();
    assert!(!f.same_samples(&after_bowl));

    assert!(f.undo());
    assert!(
        f.same_samples(&after_bowl),
        "undo gives the field before the carve, bit for bit"
    );
    p.update(&mut f);
    let mut fresh = Products::new();
    let mut g = after_bowl.clone();
    fresh.rebuild(&mut g);
    assert_eq!(fresh.bricks().len(), p.bricks().len());
    for (k, b) in fresh.bricks() {
        assert_eq!(p.get(*k).map(|x| &x.mesh), Some(&b.mesh));
    }
    assert!(f.redo());
    assert!(f.same_samples(&after_corner));
    assert!(!f.redo(), "nothing more to redo");

    // Applying edits one by one and replaying the log give the same bits.
    assert!(f.rebuilt().same_samples(&f));
    // An edit after an undo drops what could be redone.
    assert!(f.undo());
    f.apply(opening());
    assert!(!f.log().can_redo());
    assert_eq!(f.log().applied().len(), 3);
    assert!(f.rebuilt().same_samples(&f));
}

#[test]
fn save_and_reopen_from_the_log() {
    let mut f = block(1.0);
    f.apply(bowl());
    f.apply(opening());
    f.apply(Edit {
        op: Op::Subtract,
        shape: Shape::Swept {
            path: vec![
                Vec3::new(0.1, 0.1, 1.0),
                Vec3::new(0.4, 0.15, 1.0),
                Vec3::new(0.9, 0.2, 0.98),
            ],
            radius: 0.05,
        },
    });
    f.apply(corner());
    assert!(f.undo());
    let text = f.log().encode(f.sample());
    let (log, sample) = Log::decode(&text).expect("the saved log reads");
    assert_eq!(sample, f.sample());
    assert_eq!(&log, f.log());
    let mut g = DistanceField::from_log(Frame::default(), sample, log);
    assert!(g.same_samples(&f), "reopened bit for bit");
    assert!(g.redo() && f.redo());
    assert!(
        g.same_samples(&f),
        "what was undone can be redone after reopening"
    );
    // Bricks as chunks of the store read back the same.
    for (k, b) in f.bricks() {
        let chunk = f.chunk(*k).expect("a held brick has a chunk");
        assert_eq!(DistanceField::read_chunk(&chunk), Some((*k, b.clone())));
    }
    assert!(Log::decode("not a log").is_err());
    assert!(
        Log::decode("lince-field-log 1\nsample 0.01\napplied 2\nadd sphere 0 0 0 1\n").is_err()
    );
}

#[test]
fn spans_find_an_overhang_and_the_floor_under_it() {
    let mut f = DistanceField::new(Frame::default(), CM);
    f.apply(add_box(Vec3::new(0.5, 0.5, 0.1), Vec3::new(0.5, 0.5, 0.1)));
    f.apply(add_box(Vec3::new(0.5, 0.5, 0.6), Vec3::new(0.5, 0.5, 0.05)));
    let spans = f.column(50, 50);
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert!((spans[0].floor - 0.2).abs() < 0.002 && (spans[0].ceiling - 0.55).abs() < 0.002);
    assert!((spans[1].floor - 0.65).abs() < 0.002 && spans[1].ceiling.is_infinite());
    assert_eq!(
        f.walkable(0.5, 0.5, &FIGURE).len(),
        2,
        "both floors are walkable"
    );
    let tall = Figure {
        height: 0.4,
        ..FIGURE
    };
    assert_eq!(
        f.walkable(0.5, 0.5, &tall).len(),
        1,
        "only the top one for a tall figure"
    );
    assert_eq!(f.spans(48, 48, 52, 52).len(), 25);
    assert!(f.column(500, 500).is_empty());
}

#[test]
fn a_ray_picks_the_surface_and_queries_answer_in_the_band() {
    let f = block(1.0);
    let (t, n) = f
        .ray(Vec3::new(0.5, 0.5, 2.0), -Vec3::Z, 3.0)
        .expect("the ray meets the top");
    assert!((t - 1.0).abs() < 0.001, "t = {t}");
    assert!(n.z > 0.99);
    assert!(f.ray(Vec3::new(2.0, 2.0, 2.0), Vec3::Z, 3.0).is_none());
    // A small sphere against the samples alone.
    let c = f
        .sphere_contact(Vec3::new(0.5, 0.5, 1.01), 0.015)
        .expect("a touch");
    assert!((c.depth - 0.005).abs() < 0.001 && c.normal.z > 0.99);
    assert!(f.sphere_contact(Vec3::new(0.5, 0.5, 1.1), 0.015).is_none());
    // The frame places field points in the world: 100 units a metre.
    let mut g = DistanceField::new(
        Frame {
            origin: WorldPos::from_units([10.0, 0.0, 0.0]),
            rotation: Quat::IDENTITY,
        },
        CM,
    );
    g.apply(add_box(Vec3::splat(0.1), Vec3::splat(0.1)));
    assert_eq!(
        g.frame.world_of(Vec3::new(1.0, 0.0, 0.0)),
        WorldPos::from_units([110.0, 0.0, 0.0])
    );
}

#[test]
fn diffusion_crosses_brick_faces_and_keeps_its_heat() {
    let mut t = TypedField::new(Frame::default(), CM, "K", 1, 0.0);
    for z in -1..=1 {
        for y in -1..=1 {
            for x in -1..=2 {
                t.activate(BrickKey([x, y, z]));
            }
        }
    }
    t.set([7, 4, 4], 0, 100.0);
    t.step(&Diffusion { rate: 0.1 });
    assert!(
        (t.get([8, 4, 4], 0) - 10.0).abs() < 1e-4,
        "heat crossed into the next brick"
    );
    assert!((t.get([7, 4, 4], 0) - 40.0).abs() < 1e-4);
    assert!((t.get([7, 4, 3], 0) - 10.0).abs() < 1e-4);
    assert!(
        (t.total(0) - 100.0).abs() < 1e-3,
        "nothing lost inside the held bricks"
    );
    assert_eq!(t.unit, "K");
}

#[test]
fn the_kernel_matches_a_sample_by_sample_reference() {
    let mut t = TypedField::new(Frame::default(), CM, "1", 3, 0.5);
    let mut rng = Rng::new(32);
    for z in 0..2 {
        for y in 0..2 {
            for x in 0..2 {
                t.activate(BrickKey([x, y, z]));
            }
        }
    }
    for z in 0..16 {
        for y in 0..16 {
            for x in 0..16 {
                for c in 0..3 {
                    t.set([x, y, z], c, rng.range(-1.0, 1.0));
                }
            }
        }
    }
    let rule = Diffusion { rate: 0.125 };
    let before = t.clone();
    t.step(&rule);
    for z in 0..16 {
        for y in 0..16 {
            for x in 0..16 {
                for c in 0..3 {
                    let g = |dx: i32, dy: i32, dz: i32| before.get([x + dx, y + dy, z + dz], c);
                    let centre = g(0, 0, 0);
                    let sum = g(-1, 0, 0)
                        + g(1, 0, 0)
                        + g(0, -1, 0)
                        + g(0, 1, 0)
                        + g(0, 0, -1)
                        + g(0, 0, 1);
                    let want = centre + rule.rate * (sum - 6.0 * centre);
                    assert_eq!(
                        t.get([x, y, z], c).to_bits(),
                        want.to_bits(),
                        "{x} {y} {z} {c}"
                    );
                }
            }
        }
    }
}

#[test]
fn an_automaton_grows_a_cross() {
    let mut t = TypedField::new(Frame::default(), CM, "1", 1, 0.0);
    for z in -1..=1 {
        for y in -1..=1 {
            for x in -1..=1 {
                t.activate(BrickKey([x, y, z]));
            }
        }
    }
    t.set([0, 0, 0], 0, 1.0);
    t.step(&Automaton {
        birth: (1.0, 1.0),
        survive: (0.0, 6.0),
    });
    assert_eq!(t.total(0), 7.0, "the cell and its six faces");
    assert_eq!(t.get([-1, 0, 0], 0), 1.0, "born across a brick face");
    assert_eq!(t.get([1, 1, 0], 0), 0.0);
}

/// A planar rule over the eight neighbours of the x–y plane: the sum of the diagonals times ten
/// plus the sum of the side neighbours.
struct PlaneSum;

impl super::stencil::Rule for PlaneSum {
    const DIAGONALS: bool = true;
    const PLANAR: bool = true;

    fn row(&self, rows: super::stencil::Rows<'_>, out: &mut super::stencil::Row) {
        let [xm, xp, ym, yp, _, _] = rows.around;
        let [dl, dr, ul, ur] = rows.diagonals;
        for (l, o) in out.iter_mut().enumerate() {
            *o = 10.0 * (dl[l] + dr[l] + ul[l] + ur[l]) + xm[l] + xp[l] + ym[l] + yp[l];
        }
    }
}

#[test]
fn the_kernel_gathers_the_diagonals_of_the_plane_across_brick_edges() {
    let mut t = TypedField::new(Frame::default(), CM, "1", 1, 0.0);
    for y in 0..3 {
        for x in 0..3 {
            t.activate(BrickKey([x, y, 0]));
        }
    }
    // Small whole numbers, so the sums are exact.
    let mut rng = Rng::new(46);
    for y in 0..24 {
        for x in 0..24 {
            t.set([x, y, 0], 0, rng.range(0.0, 4.0).floor());
        }
    }
    t.set([3, 3, 2], 0, 7.0);
    let before = t.clone();
    t.step(&PlaneSum);
    assert!(t.changed());
    for y in 0..24 {
        for x in 0..24 {
            let g = |dx: i32, dy: i32| before.get([x + dx, y + dy, 0], 0);
            let want = 10.0 * (g(-1, -1) + g(1, -1) + g(-1, 1) + g(1, 1))
                + g(-1, 0)
                + g(1, 0)
                + g(0, -1)
                + g(0, 1);
            assert_eq!(t.get([x, y, 0], 0), want, "{x} {y}");
        }
    }
    assert_eq!(
        t.get([3, 3, 2], 0),
        7.0,
        "a planar rule leaves the other planes as they were"
    );
    let held = t.brick(BrickKey([1, 1, 0]), 0).expect("held");
    assert_eq!(held[index(0, 0, 0)], t.get([8, 8, 0], 0));
    assert!(t.brick(BrickKey([5, 5, 0]), 0).is_none());
}
