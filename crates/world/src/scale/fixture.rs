//! Fixture B48, the thin scale route: an ellipsoid drawn from a formula, a supplied house holding
//! a 40 mm ball and a 7 mm feature, and one invented sparse structure, joined by nested frames
//! that each declare a unit. No map provider, terrain source or ephemeris: every number is here.
//!
//! | Frame | Unit | Reach | Holds |
//! | --- | --- | --- | --- |
//! | space (root) | 1 km | 10⁸ units (widened: 10¹¹) | nothing of its own |
//! | ellipsoid | 1 m | 1.2 a | the ellipsoid, a = 6,378 km, b = 6,357 km |
//! | site | 1 m | 100 | a local tangent frame at parametric latitude 0.6, longitude 0.3 |
//! | house | 1 cm | 1,500 | floor, four walls, a table |
//! | table | 0.1 mm | 1,500 | the tabletop's frame |
//! | ball | 10 µm | 2,500 | the 40 mm ball |
//! | feature | 1 µm | 7,000 | the 7 mm die, turned 0.4 rad |
//! | node, levels 0–7 | 1 km / 20^level | 2,000 | a cube of 500 units; three children at 800 units |
//!
//! The ellipsoid sits at −2·10⁷ km in space and the structure's root at (2·10⁷, 0, 10⁶) km, so
//! the two are about 4·10¹⁰ m apart with nothing between them; the structure's cubes run from
//! 500 km down to 0.39 mm. Each node's children lie along its x, y and z axes, each turned 0.7 rad
//! about its axis: 3,280 frames in eight levels, the deepest 13 levels from the ball through
//! space.

use super::frame::{
    DQuat, Decimal, ElementKey, FrameId, FrameKey, FramePose, Frames, Point, Shape, Unit,
};
use crate::math::DVec3;

/// The ellipsoid's semi-axes, metres (invented, not a datum).
pub const A: f64 = 6_378_000.0;
pub const B: f64 = 6_357_000.0;
/// The ball's radius in its frame's units (10 µm): 20 mm.
pub const BALL_RADIUS: f64 = 2_000.0;
/// The die's half edge in its frame's units (1 µm): 3.5 mm.
pub const DIE_HALF: f64 = 3_500.0;
/// A structure node's half edge and its children's distance, own units.
pub const NODE_HALF: f64 = 250.0;
pub const CHILD_AT: f64 = 800.0;
pub const NODE_REACH: f64 = 2_000.0;
/// Levels of the structure below its root.
pub const NODE_LEVELS: u32 = 7;
/// The space frame's reach, km.
pub const SPACE_REACH: f64 = 1.0e8;
/// The leaf the far route goes to: the child taken at each level.
pub const LEAF_PATH: [usize; NODE_LEVELS as usize] = [0, 1, 2, 0, 1, 2, 0];

const KEY_SPACE: u64 = 0x019a_0000_0000_0001;
const KEY_ELLIPSOID: u64 = 0x019a_0000_0000_0002;
const KEY_SITE: u64 = 0x019a_0000_0000_0003;
const KEY_HOUSE: u64 = 0x019a_0000_0000_0004;
const KEY_TABLE: u64 = 0x019a_0000_0000_0005;
const KEY_BALL: u64 = 0x019a_0000_0000_0006;
const KEY_FEATURE: u64 = 0x019a_0000_0000_0007;
const KEY_NODE: u64 = 0x019a_0001_0000_0000;

/// The fixture's frames and elements by name.
#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    pub space: FrameId,
    pub ellipsoid: FrameId,
    pub site: FrameId,
    pub house: FrameId,
    pub table: FrameId,
    pub ball: FrameId,
    pub feature: FrameId,
    pub structure: FrameId,
    pub leaf: FrameId,
    pub globe: ElementKey,
    pub ball_element: ElementKey,
    pub die: ElementKey,
    pub leaf_element: ElementKey,
    /// From the ellipsoid's centre toward the site, its frame's axes.
    pub site_dir: DVec3,
}

/// The unit of a structure node at `level`: 1,000 m / 20^level = 5^level · 10^(3 − 2 level).
pub fn node_unit(level: u32) -> Unit {
    Unit::new(Decimal::new(5i64.pow(level), 3 - 2 * level as i32))
}

/// Builds the fixture; `widen` multiplies the space frame's reach (the empty outer extent).
pub fn build(widen: f64) -> (Frames, Fixture) {
    let mut f = Frames::new();
    let km = Unit::new(Decimal::new(1, 3));
    let space = f.add(
        FrameKey(KEY_SPACE),
        "space",
        None,
        km,
        FramePose::at(DVec3::ZERO),
        SPACE_REACH * widen,
    );
    let ellipsoid = f.add(
        FrameKey(KEY_ELLIPSOID),
        "ellipsoid",
        Some(space),
        Unit::metre(),
        FramePose::at(DVec3::new(-2.0e7, 0.0, 0.0)),
        1.2 * A,
    );
    let globe = f.add_element(
        ellipsoid,
        "ellipsoid",
        DVec3::ZERO,
        Shape::Ellipsoid {
            radii: DVec3::new(A, A, B),
        },
    );

    // The site: the ellipsoid's point at parametric latitude 0.6 and longitude 0.3, with x east,
    // z along the surface normal and y completing the frame.
    let (lat, lon) = (0.6f64, 0.3f64);
    let p = DVec3::new(
        A * lat.cos() * lon.cos(),
        A * lat.cos() * lon.sin(),
        B * lat.sin(),
    );
    let normal = DVec3::new(p.x / (A * A), p.y / (A * A), p.z / (B * B)).normalize_or_zero();
    let east = DVec3::new(-normal.y, normal.x, 0.0).normalize_or_zero();
    let third = normal.cross(east);
    let site = f.add(
        FrameKey(KEY_SITE),
        "site",
        Some(ellipsoid),
        Unit::metre(),
        FramePose::at(p).rotated(DQuat::from_basis(east, third, normal)),
        100.0,
    );

    // The supplied house, in centimetres: a floor, four walls 2.6 m high and a table whose top
    // is at 76 cm. No roof, so the route looks in from above.
    let house = f.add(
        FrameKey(KEY_HOUSE),
        "house",
        Some(site),
        Unit::new(Decimal::new(1, -2)),
        FramePose::at(DVec3::new(-3.0, -2.0, 0.0)),
        1_500.0,
    );
    let boxes: [(&str, [f64; 3], [f64; 3]); 10] = [
        ("floor", [400.0, 300.0, -10.0], [400.0, 300.0, 10.0]),
        ("wall 1", [400.0, 0.0, 130.0], [400.0, 10.0, 130.0]),
        ("wall 2", [400.0, 600.0, 130.0], [400.0, 10.0, 130.0]),
        ("wall 3", [0.0, 300.0, 130.0], [10.0, 300.0, 130.0]),
        ("wall 4", [800.0, 300.0, 130.0], [10.0, 300.0, 130.0]),
        ("tabletop", [300.0, 200.0, 74.0], [60.0, 40.0, 2.0]),
        ("leg 1", [245.0, 165.0, 36.0], [2.0, 2.0, 36.0]),
        ("leg 2", [355.0, 165.0, 36.0], [2.0, 2.0, 36.0]),
        ("leg 3", [245.0, 235.0, 36.0], [2.0, 2.0, 36.0]),
        ("leg 4", [355.0, 235.0, 36.0], [2.0, 2.0, 36.0]),
    ];
    for (name, c, h) in boxes {
        f.add_element(
            house,
            name,
            DVec3::from_array(c),
            Shape::Box {
                half: DVec3::from_array(h),
            },
        );
    }
    let table = f.add(
        FrameKey(KEY_TABLE),
        "table",
        Some(house),
        Unit::new(Decimal::new(1, -4)),
        FramePose::at(DVec3::new(300.0, 200.0, 76.0)),
        1_500.0,
    );
    let ball = f.add(
        FrameKey(KEY_BALL),
        "ball",
        Some(table),
        Unit::new(Decimal::new(1, -5)),
        FramePose::at(DVec3::new(-1_000.0, 0.0, 200.0)),
        2_500.0,
    );
    let ball_element = f.add_element(
        ball,
        "40 mm ball",
        DVec3::ZERO,
        Shape::Ball {
            radius: BALL_RADIUS,
        },
    );
    let feature = f.add(
        FrameKey(KEY_FEATURE),
        "feature",
        Some(table),
        Unit::new(Decimal::new(1, -6)),
        FramePose::at(DVec3::new(600.0, 0.0, 35.0)).rotated(DQuat::from_axis_angle(DVec3::Z, 0.4)),
        7_000.0,
    );
    let die = f.add_element(
        feature,
        "7 mm die",
        DVec3::ZERO,
        Shape::Box {
            half: DVec3::splat(DIE_HALF),
        },
    );

    // The invented structure: cubes of 500 units, three children per node at 800 units, each
    // level's unit a twentieth of its parent's.
    let structure = f.add(
        FrameKey(KEY_NODE),
        "node 0",
        Some(space),
        node_unit(0),
        FramePose::at(DVec3::new(2.0e7, 0.0, 1.0e6)),
        NODE_REACH,
    );
    let mut next_key = KEY_NODE + 1;
    let mut leaf = structure;
    let mut leaf_element = f.add_element(
        structure,
        "node",
        DVec3::ZERO,
        Shape::Box {
            half: DVec3::splat(NODE_HALF),
        },
    );
    // (frame, level, whether it is on the leaf's path)
    let mut todo = vec![(structure, 0u32, true)];
    while let Some((parent, level, on_path)) = todo.pop() {
        if level >= NODE_LEVELS {
            continue;
        }
        for c in 0..3usize {
            let axis = [DVec3::X, DVec3::Y, DVec3::Z][c];
            let id = f.add(
                FrameKey(next_key),
                &format!("node {}", level + 1),
                Some(parent),
                node_unit(level + 1),
                FramePose::at(axis * CHILD_AT).rotated(DQuat::from_axis_angle(axis, 0.7)),
                NODE_REACH,
            );
            next_key += 1;
            let el = f.add_element(
                id,
                "node",
                DVec3::ZERO,
                Shape::Box {
                    half: DVec3::splat(NODE_HALF),
                },
            );
            let on = on_path && LEAF_PATH[level as usize] == c;
            if on && level + 1 == NODE_LEVELS {
                leaf = id;
                leaf_element = el;
            }
            todo.push((id, level + 1, on));
        }
    }
    let fixture = Fixture {
        space,
        ellipsoid,
        site,
        house,
        table,
        ball,
        feature,
        structure,
        leaf,
        globe,
        ball_element,
        die,
        leaf_element,
        site_dir: p.normalize_or_zero(),
    };
    (f, fixture)
}

/// Two opposite points of the ball's surface, its own frame.
pub fn ball_diameter(fx: &Fixture) -> (Point, Point) {
    (
        Point {
            frame: fx.ball,
            at: DVec3::new(BALL_RADIUS, 0.0, 0.0),
        },
        Point {
            frame: fx.ball,
            at: DVec3::new(-BALL_RADIUS, 0.0, 0.0),
        },
    )
}

/// The two ends of one of the die's edges, its own frame.
pub fn die_edge(fx: &Fixture) -> (Point, Point) {
    (
        Point {
            frame: fx.feature,
            at: DVec3::new(-DIE_HALF, -DIE_HALF, -DIE_HALF),
        },
        Point {
            frame: fx.feature,
            at: DVec3::new(DIE_HALF, -DIE_HALF, -DIE_HALF),
        },
    )
}

/// The two ends of one of the leaf cube's edges, its own frame.
pub fn leaf_edge(fx: &Fixture) -> (Point, Point) {
    (
        Point {
            frame: fx.leaf,
            at: DVec3::new(-NODE_HALF, -NODE_HALF, NODE_HALF),
        },
        Point {
            frame: fx.leaf,
            at: DVec3::new(NODE_HALF, -NODE_HALF, NODE_HALF),
        },
    )
}
