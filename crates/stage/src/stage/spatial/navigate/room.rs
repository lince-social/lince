//! The standalone room of Workspace stage 023: two rooms on one floor, 8 m × 12 m, walls 2.6 m
//! high, joined through a doorway 1.2 m wide and 2.2 m high in the dividing wall at y = 1 m; an
//! item, 0.8 m × 0.1 m × 0.6 m, stands on the floor of the first room. No roof.
//!
//! One list of boxes ([`BOXES`], metres) gives both what the room declares: the static colliders
//! Fly and Orbit slide along (world units, 100 a metre) and the support Walk stands on, a distance
//! field of 10 cm samples (stage 032a) with its per-brick collision products. The support is only
//! queried: its collider swaps are dropped, never handed to the physics thread.

use super::{Horizon, InputSettings, Room, Subject, Support};
use lince_scene::doc::{Pose, Wall};
use lince_world::collide::{Colliders, Obb};
use lince_world::field::extract::Products;
use lince_world::field::query::Figure;
use lince_world::field::{DistanceField, Edit, Frame, Op, Shape, UNITS_PER_METRE};
use lince_world::math::{DVec3, Quat, Vec3};

/// Metres between the support's samples.
pub const SAMPLE: f32 = 0.1;

/// The walker: a capsule 0.5 m wide and 1.7 m tall that climbs 0.3 m and stands on floors up
/// to 45°.
pub const FIGURE: Figure = Figure {
    radius: 0.25,
    height: 1.7,
    step: 0.3,
    min_up: 0.707,
};

/// The room's boxes, metres: centre and half size.
pub const BOXES: [([f32; 3], [f32; 3]); 8] = [
    // The floor of both rooms.
    ([0.0, 0.0, -0.15], [4.0, 6.0, 0.15]),
    // The west, east, south and north walls.
    ([-3.85, 0.0, 1.15], [0.15, 6.0, 1.45]),
    ([3.85, 0.0, 1.15], [0.15, 6.0, 1.45]),
    ([0.0, -5.85, 1.15], [4.0, 0.15, 1.45]),
    ([0.0, 5.85, 1.15], [4.0, 0.15, 1.45]),
    // The dividing wall on either side of the doorway, and the lintel over it.
    ([-2.3, 1.0, 1.15], [1.7, 0.15, 1.45]),
    ([2.3, 1.0, 1.15], [1.7, 0.15, 1.45]),
    ([0.0, 1.0, 2.4], [0.6, 0.15, 0.2]),
];

/// The item standing in the first room, metres: centre and half size.
pub const ITEM: ([f32; 3], [f32; 3]) = ([1.5, -2.5, 0.3], [0.4, 0.05, 0.3]);
/// The item's identity as a subject.
pub const ITEM_ID: u64 = 1;

/// Where the check starts: a camera in the first room at eye height, units.
pub const START: DVec3 = DVec3::new(0.0, -400.0, 160.0);
/// The centre of the doorway on the floor, units.
pub const DOORWAY: DVec3 = DVec3::new(0.0, 100.0, 0.0);
/// Where Fly stops in front of the doorway, at eye height, units.
pub const DOOR_FRONT: DVec3 = DVec3::new(0.0, -20.0, 160.0);
/// The near and far faces of the dividing wall, metres along y.
pub const WALL_NEAR: f32 = 0.85;
pub const WALL_FAR: f32 = 1.15;
/// How far into the second room the walk goes, metres along y.
pub const INSIDE_Y: f32 = 2.5;
/// A camera beyond the room's floor, units: nothing to walk on under it.
pub const OUTSIDE: DVec3 = DVec3::new(600.0, 0.0, 160.0);
/// A camera beside the west wall, units: the walker would overlap it.
pub const AT_WALL: DVec3 = DVec3::new(-355.0, -200.0, 160.0);

/// The room, with or without its support.
pub fn doorway_room(with_support: bool) -> Room {
    let mut colliders = Colliders::default();
    for (c, h) in BOXES.iter().chain(std::iter::once(&ITEM)) {
        colliders.add_box(Obb {
            centre: units(*c),
            rot: Quat::IDENTITY,
            half: Vec3::from_array(*h) * UNITS_PER_METRE as f32,
        });
    }
    Room {
        colliders,
        support: with_support.then(support),
        horizon: Horizon::default(),
        input: InputSettings::default(),
    }
}

/// The dividing wall's east part in [`BOXES`], which an analytic wall may replace (stage 028).
pub const EAST_PART: usize = 6;
/// A camera in the first room in front of the dividing wall's east part, at eye height, units
/// (stage 028: it looks north through an opening 2.6 to 3.6 m east).
pub const BEFORE_WALL: DVec3 = DVec3::new(310.0, -100.0, 160.0);
/// A camera in the second room behind the same part, units.
pub const BEHIND_WALL: DVec3 = DVec3::new(310.0, 250.0, 160.0);

/// The room (with its support) with the dividing wall's east part replaced by `wall` standing at
/// `pose` (metres, the room's frame, z up): the wall's solid blocks are the colliders where the
/// box was (stage 028). The support keeps its boxes: Walk does not step through an opening.
pub fn with_wall(wall: &Wall, pose: &Pose) -> Room {
    let mut colliders = Colliders::default();
    for (i, (c, h)) in BOXES.iter().chain(std::iter::once(&ITEM)).enumerate() {
        if i == EAST_PART {
            continue;
        }
        colliders.add_box(Obb {
            centre: units(*c),
            rot: Quat::IDENTITY,
            half: Vec3::from_array(*h) * UNITS_PER_METRE as f32,
        });
    }
    let r = pose.rotation;
    let rot = Quat::from_array([r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32]);
    for (centre, half) in wall.blocks() {
        let at = pose.apply(centre);
        colliders.add_box(Obb {
            centre: DVec3::new(at[0], at[1], at[2]) * UNITS_PER_METRE,
            rot,
            half: Vec3::new(half[0] as f32, half[1] as f32, half[2] as f32)
                * UNITS_PER_METRE as f32,
        });
    }
    Room {
        colliders,
        support: Some(support()),
        horizon: Horizon::default(),
        input: InputSettings::default(),
    }
}

/// The room's support: its boxes as a distance field, extracted.
pub fn support() -> Support {
    let mut field = DistanceField::new(Frame::default(), SAMPLE);
    for (c, h) in BOXES {
        field.apply(Edit {
            op: Op::Add,
            shape: Shape::Box {
                centre: Vec3::from_array(c),
                half: Vec3::from_array(h),
            },
        });
    }
    let mut products = Products::new();
    products.update(&mut field);
    // Queried only: nothing goes to the physics thread.
    drop(products.take_swaps());
    Support {
        field,
        products,
        origin: DVec3::ZERO,
        figure: FIGURE,
    }
}

/// The item as the selected subject.
pub fn item() -> Subject {
    Subject {
        id: ITEM_ID,
        at: units(ITEM.0),
    }
}

/// A point given in metres, in world units.
pub fn units(m: [f32; 3]) -> DVec3 {
    Vec3::from_array(m).as_dvec3() * UNITS_PER_METRE
}
