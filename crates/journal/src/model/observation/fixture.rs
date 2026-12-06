//! A small known room in the manner of CV.F01, generated in code: no recording, no camera and no
//! downloaded data. A room four metres wide and five deep with an authored table, a ceiling camera
//! three metres above the floor looking straight down (64 × 48 pixels, 40 pixels a unit of focal
//! length), and synthetic luma frames: the floor at level 90, the table at 60 and, in the second
//! frame, a simple object at 220, eight pixels square. An auto-exposure frame raises every pixel
//! by 30 and holds no object.

use std::collections::BTreeMap;

use lince_scene::doc::{
    Coordinate, Decimal, Definition, DefinitionKind, Document, Placement, Pose,
};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;

use super::super::delegation::Room;
use super::{Calibration, Camera, Frame, Intrinsics};

pub const WIDTH: u32 = 64;
pub const HEIGHT: u32 = 48;
pub const CAMERA: &str = "ceiling camera";
pub const CLOCK: &str = "ceiling camera clock";
/// The room's floor: lowest and highest X and Z, in metres of its frame.
pub const FLOOR: [[f64; 2]; 2] = [[0.0, 0.0], [4.0, 5.0]];
pub const ROOM_HEIGHT: f64 = 2.7;
/// The object's top-left pixel and side, in pixels.
pub const OBJECT: [usize; 2] = [40, 28];
pub const OBJECT_SIDE: usize = 8;
/// Each frame's exposure and rolling-shutter readout, in microseconds.
pub const EXPOSURE_US: u64 = 10_000;
pub const READOUT_US: u64 = 20_000;
/// The levels of luma of the floor, the table and the object.
const FLOOR_LUMA: u8 = 90;
const TABLE_LUMA: u8 = 60;
const OBJECT_LUMA: u8 = 220;
/// The table's pixels: columns 8 to 23, rows 8 to 19.
const TABLE_PIXELS: [[usize; 2]; 2] = [[8, 8], [24, 20]];

/// The identities of the observed room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObservedRoom {
    pub room_part: RevisionId,
    pub table_part: RevisionId,
    /// "Observed proxy": what an adopted proxy places.
    pub proxy_part: RevisionId,
    /// The room, the target component, at the root's origin.
    pub room: SlotId,
    /// The authored table, in the room's frame.
    pub table: SlotId,
}

fn part(name: &str) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: BTreeMap::new(),
    }
}

fn mm(mantissa: i128) -> Coordinate {
    Coordinate::typed(Decimal { mantissa, scale: 3 })
}

/// A new document holding the observed room, and its identities.
pub fn observed_room() -> (Document, ObservedRoom) {
    let ids = ObservedRoom {
        room_part: RevisionId::generate(),
        table_part: RevisionId::generate(),
        proxy_part: RevisionId::generate(),
        room: SlotId::generate(),
        table: SlotId::generate(),
    };
    let mut doc = Document::new();
    doc.definitions.insert(ids.room_part, part("Room"));
    doc.definitions.insert(ids.table_part, part("Table"));
    doc.definitions
        .insert(ids.proxy_part, part("Observed proxy"));
    doc.placements.insert(
        ids.room,
        Placement::new(ids.room_part, Pose::at([mm(0); 3])),
    );
    let mut table = Placement::new(ids.table_part, Pose::at([mm(800), mm(0), mm(1_750)]));
    table.parent = Some(ids.room);
    doc.placements.insert(ids.table, table);
    (doc, ids)
}

/// The room's grant: its box, with the observed proxy permitted.
pub fn grant(ids: &ObservedRoom) -> Room {
    Room {
        frame: ids.room,
        min: [FLOOR[0][0], 0.0, FLOOR[0][1]],
        max: [FLOOR[1][0], ROOM_HEIGHT, FLOOR[1][1]],
        assets: vec![ids.proxy_part],
    }
}

/// The ceiling camera, uncalibrated.
pub fn camera() -> Camera {
    Camera::new(CAMERA, WIDTH, HEIGHT)
}

/// Looking straight down: the image's X along the room's X, the image's rows along its Z.
const DOWN: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]];

/// The camera's calibration: three metres above the middle of the floor, looking down.
pub fn calibration() -> Calibration {
    Calibration {
        intrinsics: Intrinsics {
            fx: 40.0,
            fy: 40.0,
            cx: 32.0,
            cy: 24.0,
        },
        position: [2.0, 3.0, 2.5],
        rotation: DOWN,
        pixel_sigma: 0.5,
        pose_sigma: 0.02,
        residual_px: 0.3,
    }
}

/// The calibration after the camera was found 0.2 m further along X.
pub fn moved_calibration() -> Calibration {
    Calibration {
        position: [2.2, 3.0, 2.5],
        ..calibration()
    }
}

/// One synthetic frame exposed from `at_us`, every pixel raised by `exposure`, with the object
/// when `object` is set.
pub fn frame(at_us: u64, exposure: u8, object: bool) -> Frame {
    let (w, h) = (WIDTH as usize, HEIGHT as usize);
    let mut luma = vec![FLOOR_LUMA; w * h];
    let [lo, hi] = TABLE_PIXELS;
    for y in lo[1]..hi[1] {
        for x in lo[0]..hi[0] {
            luma[y * w + x] = TABLE_LUMA;
        }
    }
    if object {
        for y in OBJECT[1]..OBJECT[1] + OBJECT_SIDE {
            for x in OBJECT[0]..OBJECT[0] + OBJECT_SIDE {
                luma[y * w + x] = OBJECT_LUMA;
            }
        }
    }
    for v in &mut luma {
        *v = v.saturating_add(exposure);
    }
    Frame {
        camera: Text::from(CAMERA),
        domain: Text::from(CLOCK),
        at_us,
        exposure_us: EXPOSURE_US,
        readout_us: READOUT_US,
        luma,
    }
}

/// The window: the empty room, then the object on the floor a tenth of a second later.
pub fn window() -> Vec<Frame> {
    vec![frame(0, 0, false), frame(100_000, 0, true)]
}

/// An auto-exposure change and nothing else.
pub fn exposure_window() -> Vec<Frame> {
    vec![frame(0, 0, false), frame(100_000, 30, false)]
}
