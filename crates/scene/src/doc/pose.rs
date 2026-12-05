//! Rigid poses with a uniform scale (D02.3, architecture M3.R1): where a frame's origin stands
//! in its parent frame, as a 64-bit cell and an `f64` offset in metres (the form of
//! [`WorldPos`]), an `f64` unit quaternion, and a uniform scale.
//!
//! Computation is binary in the local frame. The exact decimals a person typed for the three
//! coordinates are kept beside them as provenance ([`Pose::typed`], D02.5, M3.R3); a pose that
//! came from a pointer, or from composing two poses, carries none.

use super::{Coordinate, Decimal, MAX_SCALE};
use crate::model::WorldPos;

/// A unit quaternion, `[x, y, z, w]`, in `f64`.
pub type Rotation = [f64; 4];

/// The rotation that turns nothing.
pub const NO_ROTATION: Rotation = [0.0, 0.0, 0.0, 1.0];
/// The smallest and the largest uniform scale a pose takes.
pub const MIN_SCALE: f64 = 1e-9;
pub const MAX_SCALE_FACTOR: f64 = 1e9;
/// How far a rotation's squared norm may stand from one.
const UNIT: f64 = 1e-9;

/// A rigid pose with a uniform scale, in the frame of its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Where the origin stands, in metres: a cell of [`crate::CELL_UNITS`] metres and an offset
    /// from it. Poses made here use cell zero; a frame farther away than a cell keeps the cell.
    pub at: WorldPos,
    /// The decimals typed for the three coordinates (metres from the parent's origin), if any.
    pub typed: [Option<Decimal>; 3],
    pub rotation: Rotation,
    pub scale: f64,
}

impl Pose {
    /// No translation, no rotation, scale one.
    pub const IDENTITY: Pose = Pose {
        at: WorldPos::ORIGIN,
        typed: [None; 3],
        rotation: NO_ROTATION,
        scale: 1.0,
    };

    /// A pose that only translates, to `metres` from the parent's origin.
    pub fn at(metres: [Coordinate; 3]) -> Pose {
        Pose::IDENTITY.moved_to(metres)
    }

    /// The same rotation and scale, standing at `metres`.
    pub fn moved_to(self, metres: [Coordinate; 3]) -> Pose {
        Pose {
            at: WorldPos {
                cell: [0; 3],
                offset: metres.map(|c| c.metres),
            },
            typed: metres.map(|c| c.typed),
            ..self
        }
    }

    /// The same place and scale, turned by `rotation` (normalised).
    pub fn turned_to(self, rotation: Rotation) -> Pose {
        Pose {
            rotation: normalized(rotation),
            ..self
        }
    }

    /// Metres from the parent's origin; in units of the parent frame when the parent declares
    /// a unit other than the metre (stage 007), as the pose is written.
    pub fn metres(&self) -> [f64; 3] {
        self.at.units_from([0; 3])
    }

    /// The same pose read in metres, written in a parent frame of `unit` metres per unit: its
    /// place scaled (binary, so no typed decimal is kept). A pose in a frame of one metre is
    /// itself.
    pub fn in_metres_of(self, unit: f64) -> Pose {
        if unit == 1.0 {
            return self;
        }
        let m = self.metres();
        Pose {
            at: WorldPos {
                cell: [0; 3],
                offset: [m[0] * unit, m[1] * unit, m[2] * unit],
            },
            typed: [None; 3],
            ..self
        }
    }

    /// The three coordinates with what was typed for them.
    pub fn coordinates(&self) -> [Coordinate; 3] {
        let m = self.metres();
        [0, 1, 2].map(|i| Coordinate {
            metres: m[i],
            typed: self.typed[i],
        })
    }

    /// Finite, a unit rotation, a scale within bounds, and every typed decimal the value it
    /// gives.
    pub fn valid(&self) -> bool {
        let metres = self.metres();
        self.at.is_finite()
            && metres.iter().all(|m| m.is_finite())
            && self.rotation.iter().all(|v| v.is_finite())
            && (norm2(self.rotation) - 1.0).abs() <= UNIT
            && self.scale.is_finite()
            && (MIN_SCALE..=MAX_SCALE_FACTOR).contains(&self.scale)
            && self
                .typed
                .iter()
                .zip(metres)
                .all(|(typed, m)| typed.is_none_or(|d| d.scale <= MAX_SCALE && d.to_f64() == m))
    }

    /// The pose of a frame posed `child` in this one, in this one's parent frame.
    pub fn compose(&self, child: &Pose) -> Pose {
        let local = child.metres().map(|m| m * self.scale);
        let turned = rotate(self.rotation, local);
        Pose {
            at: WorldPos {
                cell: self.at.cell,
                offset: [
                    self.at.offset[0] + turned[0],
                    self.at.offset[1] + turned[1],
                    self.at.offset[2] + turned[2],
                ],
            },
            typed: [None; 3],
            rotation: normalized(multiply(self.rotation, child.rotation)),
            scale: self.scale * child.scale,
        }
    }

    /// A point given in this frame, in metres from the parent's origin.
    pub fn apply(&self, point: [f64; 3]) -> [f64; 3] {
        let turned = rotate(self.rotation, point.map(|v| v * self.scale));
        let at = self.metres();
        [at[0] + turned[0], at[1] + turned[1], at[2] + turned[2]]
    }
}

fn norm2(q: Rotation) -> f64 {
    q.iter().map(|v| v * v).sum()
}

/// `q` scaled to unit length; no rotation for a zero or non-finite `q`.
pub fn normalized(q: Rotation) -> Rotation {
    let n = norm2(q).sqrt();
    if !n.is_finite() || n == 0.0 {
        return NO_ROTATION;
    }
    q.map(|v| v / n)
}

/// The rotation `b` then `a` (the Hamilton product `a·b`).
pub fn multiply(a: Rotation, b: Rotation) -> Rotation {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// `v` turned by the unit rotation `q`.
pub fn rotate(q: Rotation, v: [f64; 3]) -> [f64; 3] {
    let [x, y, z, w] = q;
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let u = [x, y, z];
    let uv = cross(u, v);
    let uuv = cross(u, uv);
    [
        v[0] + 2.0 * (w * uv[0] + uuv[0]),
        v[1] + 2.0 * (w * uv[1] + uuv[1]),
        v[2] + 2.0 * (w * uv[2] + uuv[2]),
    ]
}

/// The rotation of turning `degrees[0]` about X, then `degrees[1]` about Y, then `degrees[2]`
/// about Z, all about the parent's axes.
pub fn from_degrees(degrees: [f64; 3]) -> Rotation {
    let half = degrees.map(|d| d.to_radians() / 2.0);
    let about = |axis: usize| {
        let mut q = [0.0, 0.0, 0.0, half[axis].cos()];
        q[axis] = half[axis].sin();
        q
    };
    normalized(multiply(about(2), multiply(about(1), about(0))))
}

/// The three turns [`from_degrees`] takes to give `q`, in degrees (X and Z within ±180, Y
/// within ±90).
pub fn to_degrees(q: Rotation) -> [f64; 3] {
    let [x, y, z, w] = normalized(q);
    let about_x = (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y));
    let about_y = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0).asin();
    let about_z = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z));
    [about_x, about_y, about_z].map(f64::to_degrees)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    #[test]
    fn turns_read_back_as_typed() {
        for degrees in [[90.0, 0.0, 0.0], [0.0, 45.0, 0.0], [10.0, -20.0, 135.0]] {
            assert!(
                close(to_degrees(from_degrees(degrees)), degrees),
                "{degrees:?}"
            );
        }
        let quarter = from_degrees([0.0, 0.0, 90.0]);
        assert!(close(rotate(quarter, [1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]));
    }

    #[test]
    fn a_pose_in_a_turned_frame_is_turned_with_it() {
        let parent = Pose::at([
            Coordinate::binary(1.0),
            Coordinate::binary(0.0),
            Coordinate::binary(0.0),
        ])
        .turned_to(from_degrees([0.0, 0.0, 90.0]));
        let child = Pose::at([
            Coordinate::binary(0.5),
            Coordinate::binary(0.0),
            Coordinate::binary(0.0),
        ]);
        let both = parent.compose(&child);
        assert!(close(both.metres(), [1.0, 0.5, 0.0]), "{:?}", both.metres());
        assert!(both.valid());
        assert!(close(to_degrees(both.rotation), [0.0, 0.0, 90.0]));
        assert!(close(parent.apply([0.5, 0.0, 0.0]), both.metres()));
    }

    #[test]
    fn a_typed_coordinate_is_the_value_it_gives() {
        let typed = Coordinate::typed(Decimal {
            mantissa: -2,
            scale: 3,
        });
        let pose = Pose::at([typed, typed, typed]);
        assert!(pose.valid());
        assert_eq!(pose.coordinates(), [typed; 3]);
        let mut wrong = pose;
        wrong.at.offset[0] = 0.5;
        assert!(!wrong.valid(), "the decimal no longer gives the value");
        let mut skewed = Pose::IDENTITY;
        skewed.rotation = [1.0, 1.0, 0.0, 0.0];
        assert!(!skewed.valid(), "not a unit rotation");
        assert!(
            !Pose {
                scale: 0.0,
                ..Pose::IDENTITY
            }
            .valid()
        );
    }
}
