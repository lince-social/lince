use super::{Horizon, InputSettings, Room, Subject, Support};
use lince_scene::doc::{Pose, Wall};
use lince_world::collide::{Colliders, Obb};
use lince_world::field::extract::Products;
use lince_world::field::query::Figure;
use lince_world::field::{DistanceField, Edit, Frame, Op, Shape, UNITS_PER_METRE};
use lince_world::math::{DVec3, Quat, Vec3};

pub const SAMPLE: f32 = 0.1;

pub const FIGURE: Figure = Figure {
    radius: 0.25,
    height: 1.7,
    step: 0.3,
    min_up: 0.707,
};

pub const BOXES: [([f32; 3], [f32; 3]); 8] = [
    ([0.0, 0.0, -0.15], [4.0, 6.0, 0.15]),
    ([-3.85, 0.0, 1.15], [0.15, 6.0, 1.45]),
    ([3.85, 0.0, 1.15], [0.15, 6.0, 1.45]),
    ([0.0, -5.85, 1.15], [4.0, 0.15, 1.45]),
    ([0.0, 5.85, 1.15], [4.0, 0.15, 1.45]),
    ([-2.3, 1.0, 1.15], [1.7, 0.15, 1.45]),
    ([2.3, 1.0, 1.15], [1.7, 0.15, 1.45]),
    ([0.0, 1.0, 2.4], [0.6, 0.15, 0.2]),
];

pub const ITEM: ([f32; 3], [f32; 3]) = ([1.5, -2.5, 0.3], [0.4, 0.05, 0.3]);
pub const ITEM_ID: u64 = 1;

pub const START: DVec3 = DVec3::new(0.0, -400.0, 160.0);
pub const DOORWAY: DVec3 = DVec3::new(0.0, 100.0, 0.0);
pub const DOOR_FRONT: DVec3 = DVec3::new(0.0, -20.0, 160.0);
pub const WALL_NEAR: f32 = 0.85;
pub const WALL_FAR: f32 = 1.15;
pub const INSIDE_Y: f32 = 2.5;
pub const OUTSIDE: DVec3 = DVec3::new(600.0, 0.0, 160.0);
pub const AT_WALL: DVec3 = DVec3::new(-355.0, -200.0, 160.0);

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

pub const EAST_PART: usize = 6;
pub const BEFORE_WALL: DVec3 = DVec3::new(310.0, -100.0, 160.0);
pub const BEHIND_WALL: DVec3 = DVec3::new(310.0, 250.0, 160.0);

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
    drop(products.take_swaps());
    Support {
        field,
        products,
        origin: DVec3::ZERO,
        figure: FIGURE,
    }
}

pub fn item() -> Subject {
    Subject {
        id: ITEM_ID,
        at: units(ITEM.0),
    }
}

pub fn units(m: [f32; 3]) -> DVec3 {
    Vec3::from_array(m).as_dvec3() * UNITS_PER_METRE
}
