//! The fixture's authored clips for the arm of [`crate::skin::fixture`] (a small B41 stand-in
//! defined in code): "Idle", a slow two-second sway with the arm hanging, and "Walk", a
//! one-second arm swing with the elbow and a wrist twist. Both loop. Also the rigs the retarget
//! cases use: the arm with a longer forearm is compatible, the arm with its wrist's rest frame
//! turned a quarter turn is not, and a renamed three-joint mechanism needs an explicit map.

use lince_wire::stepping::{SECOND, Time};

use super::clip::{Axis, Channel, Clip, ClipError, MILLISECOND, Sampled};
use super::curve::{Curve, Key};
use crate::math::{Quat, Vec3};
use crate::skin::fixture::{ELBOW, SHOULDER, WRIST};
use crate::skin::rig::{Joint, Rig, Xform};

/// The clips by index, as the fixture's domain holds them.
pub const IDLE: usize = 0;
pub const WALK: usize = 1;
/// The error every fixture clip is sampled within, degrees.
pub const TOLERANCE: f64 = 0.1;
/// The fixture occurrences' transition length.
pub const TRANSITION: Time = 400 * MILLISECOND;

const MS: Time = MILLISECOND;

fn channel(joint: u16, axis: Axis, keys: Vec<Key>) -> Channel {
    Channel {
        joint,
        axis,
        curve: Curve::new(keys),
    }
}

/// "Idle": two seconds; the shoulder sways 4° and the elbow bends 4° more and back.
pub fn idle() -> Clip {
    Clip {
        name: "Idle".to_string(),
        duration: 2 * SECOND,
        looping: true,
        channels: vec![
            channel(
                SHOULDER,
                Axis::Z,
                vec![
                    Key::smooth(0, -84.0),
                    Key::smooth(SECOND, -80.0),
                    Key::smooth(2 * SECOND, -84.0),
                ],
            ),
            channel(
                ELBOW,
                Axis::Z,
                vec![
                    Key::smooth(0, 12.0),
                    Key::smooth(SECOND, 16.0),
                    Key::smooth(2 * SECOND, 12.0),
                ],
            ),
        ],
        lineage: Vec::new(),
    }
}

/// "Walk": one second (two steps); the shoulder swings 25° each way about hanging, the elbow
/// bends twice, the wrist twists 12° and back on straight segments.
pub fn walk() -> Clip {
    Clip {
        name: "Walk".to_string(),
        duration: SECOND,
        looping: true,
        channels: vec![
            channel(
                SHOULDER,
                Axis::Z,
                vec![
                    Key::smooth(0, -65.0),
                    Key::smooth(500 * MS, -115.0),
                    Key::smooth(SECOND, -65.0),
                ],
            ),
            channel(
                ELBOW,
                Axis::Z,
                vec![
                    Key::smooth(0, 15.0),
                    Key::smooth(250 * MS, 35.0),
                    Key::smooth(500 * MS, 20.0),
                    Key::smooth(750 * MS, 40.0),
                    Key::smooth(SECOND, 15.0),
                ],
            ),
            channel(
                WRIST,
                Axis::X,
                vec![
                    Key::linear(0, 0.0),
                    Key::linear(500 * MS, 12.0),
                    Key::linear(SECOND, 0.0),
                ],
            ),
        ],
        lineage: Vec::new(),
    }
}

/// The fixture's clips, by [`IDLE`] and [`WALK`].
pub fn clips() -> Vec<Clip> {
    vec![idle(), walk()]
}

/// The fixture's clips validated for `rig` and sampled within [`TOLERANCE`].
pub fn sampled(rig: &Rig) -> Result<Vec<Sampled>, ClipError> {
    clips()
        .iter()
        .map(|c| {
            c.validate(rig)?;
            Sampled::bake(c, TOLERANCE)
        })
        .collect()
}

/// The arm with its wrist's rest frame turned a quarter turn about Z: same names, other axes.
pub fn turned_wrist(rig: &Rig) -> Rig {
    let mut out = rig.clone();
    if let Some(w) = out.joints.get_mut(usize::from(WRIST)) {
        w.rest.rotation = Quat::from_axis_angle(Vec3::Z, 90f32.to_radians());
    }
    out
}

/// A three-joint mechanism shaped like the arm with other names: Base, Link, Tip.
pub fn mechanism() -> Rig {
    let joint = |name: &str, parent: Option<u16>, x: f32| Joint {
        name: name.to_string(),
        parent,
        rest: Xform::at(Vec3::new(x, 0.0, 0.0)),
    };
    Rig {
        joints: vec![
            joint("Base", None, 0.0),
            joint("Link", Some(0), 0.32),
            joint("Tip", Some(1), 0.22),
        ],
    }
}
