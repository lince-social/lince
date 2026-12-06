//! Supporting surfaces (stage 022, D04.4, R0145–R0149): triangles grouped into faces, the plane
//! chart of a flat face, and how faces correspond across a remesh.
//!
//! A face group ([`FaceId`]) is a support's named selection: it keeps its identity when the
//! surface is triangulated again, while a triangle's index does not. A flat face's chart
//! ([`Chart`]) is computed from the face's plane alone (its normal, the foot of the support's
//! origin on that plane and a fixed reference direction), never from which triangles cover it,
//! so two triangulations of one face give the same chart. A curved face has no plane chart
//! ([`Unresolved::NotFlat`]); a triangle with barycentric weights is the anchor there, and is
//! not built here.
//!
//! A remesh states what became of each old face ([`Fate`]): unchanged, split, merged, removed
//! or ambiguous (R0148). A mount follows only a verified successor: the face whose triangles
//! hold the mount's point ([`Surface::contains`]); none or several leave it unresolved, for an
//! explicit repair (R0147).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::pose::{Rotation, normalized};

/// How far a point may stand from a face's plane and still be on the face, in metres.
pub const ON_PLANE: f64 = 1e-6;
/// How far a corner of a flat face may turn from the face's normal (one minus the cosine).
const FLAT: f64 = 1e-9;
/// How far outside a triangle a point may stand and still be inside it, in barycentric weight.
const INSIDE: f64 = 1e-9;

/// A face group of a surface: a stable id within its support, kept across remeshing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FaceId(pub u32);

impl fmt::Display for FaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "face {}", self.0)
    }
}

/// One triangle: three corners by vertex index, counter-clockwise about its outward normal,
/// and the face group it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Triangle {
    pub corners: [u32; 3],
    pub face: FaceId,
}

/// A support's surface in its own frame, in metres: one triangulation, named by `revision`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Surface {
    /// Which triangulation this is: a remesh gives a new revision.
    pub revision: u64,
    pub vertices: Vec<[f64; 3]>,
    pub triangles: Vec<Triangle>,
    /// What each face group is called.
    pub names: BTreeMap<FaceId, String>,
}

/// Why a mount has no place on a surface (it keeps its last pose and waits for repair).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unresolved {
    /// The supporting placement is not in the document.
    SupportRemoved,
    /// The face has no triangle, or no successor in the new surface.
    FaceRemoved,
    /// Several successor faces hold the mount's point, or the remesh says it cannot tell.
    Ambiguous,
    /// No successor face holds the mount's point, or the face's plane turned.
    NotOnFace,
    /// The face is not flat (or has no area): a plane chart does not apply.
    NotFlat,
}

impl fmt::Display for Unresolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unresolved::SupportRemoved => "the support was removed",
            Unresolved::FaceRemoved => "the face is gone",
            Unresolved::Ambiguous => "more than one face could take it",
            Unresolved::NotOnFace => "no face holds its place",
            Unresolved::NotFlat => "the face is not flat",
        })
    }
}

impl std::error::Error for Unresolved {}

pub(super) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scaled(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// `a` at unit length; `None` for a vector too short to have a direction.
fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let n = length(a);
    (n.is_finite() && n > 1e-12).then(|| scaled(a, 1.0 / n))
}

/// The plane frame of a flat face, in its support's frame: an origin on the plane and two unit
/// axes along it; the normal is `u × v`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chart {
    pub origin: [f64; 3],
    pub u: [f64; 3],
    pub v: [f64; 3],
}

impl Chart {
    /// The face's outward normal.
    pub fn normal(&self) -> [f64; 3] {
        cross(self.u, self.v)
    }

    /// The point `at` along the plane's axes, `height` above it along the normal.
    pub fn point(&self, at: [f64; 2], height: f64) -> [f64; 3] {
        add(
            add(
                add(self.origin, scaled(self.u, at[0])),
                scaled(self.v, at[1]),
            ),
            scaled(self.normal(), height),
        )
    }

    /// Where `point` stands in the chart: its two coordinates on the plane and its height above.
    pub fn coordinates(&self, point: [f64; 3]) -> ([f64; 2], f64) {
        let d = sub(point, self.origin);
        ([dot(d, self.u), dot(d, self.v)], dot(d, self.normal()))
    }

    /// Finite, both axes of unit length and square to each other.
    pub fn valid(&self) -> bool {
        let finite = self
            .origin
            .iter()
            .chain(&self.u)
            .chain(&self.v)
            .all(|v| v.is_finite());
        finite
            && (dot(self.u, self.u) - 1.0).abs() <= 1e-9
            && (dot(self.v, self.v) - 1.0).abs() <= 1e-9
            && dot(self.u, self.v).abs() <= 1e-9
    }

    /// The rotation that turns X, Y and Z onto `u`, `v` and the normal.
    pub fn rotation(&self) -> Rotation {
        from_axes(self.u, self.v, self.normal())
    }
}

/// The unit quaternion of the rotation whose matrix has columns `x`, `y` and `z` (a right-handed
/// orthonormal frame).
pub fn from_axes(x: [f64; 3], y: [f64; 3], z: [f64; 3]) -> Rotation {
    // m[row][column]
    let (m00, m01, m02) = (x[0], y[0], z[0]);
    let (m10, m11, m12) = (x[1], y[1], z[1]);
    let (m20, m21, m22) = (x[2], y[2], z[2]);
    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [(m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [(m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s]
    };
    normalized(q)
}

/// The weights of `p` in triangle `a b c` (by its projection on the triangle's plane), or
/// `None` for a triangle with no area.
fn weights(a: [f64; 3], b: [f64; 3], c: [f64; 3], p: [f64; 3]) -> Option<[f64; 3]> {
    let (v0, v1, v2) = (sub(b, a), sub(c, a), sub(p, a));
    let (d00, d01, d11) = (dot(v0, v0), dot(v0, v1), dot(v1, v1));
    let (d20, d21) = (dot(v2, v0), dot(v2, v1));
    let denom = d00 * d11 - d01 * d01;
    if !(denom.is_finite() && denom > 1e-24) {
        return None;
    }
    let v = (d11 * d20 - d01 * d21) / denom;
    let w = (d00 * d21 - d01 * d20) / denom;
    Some([1.0 - v - w, v, w])
}

impl Surface {
    /// The corners of triangle `t`, in metres.
    fn corners(&self, t: &Triangle) -> Option<[[f64; 3]; 3]> {
        let at = |i: u32| self.vertices.get(i as usize).copied();
        Some([at(t.corners[0])?, at(t.corners[1])?, at(t.corners[2])?])
    }

    /// The face groups it has.
    pub fn faces(&self) -> BTreeSet<FaceId> {
        self.triangles.iter().map(|t| t.face).collect()
    }

    /// What face `face` is called ("face N" without a name).
    pub fn name(&self, face: FaceId) -> String {
        self.names
            .get(&face)
            .cloned()
            .unwrap_or_else(|| face.to_string())
    }

    /// The plane chart of face `face`: its normal is the area-weighted mean of its triangles'
    /// normals; its origin is the foot of the support's origin on the plane; `v` is the support's
    /// Y along the plane (its X for a face that looks up or down), `u = v × n`. Nothing in it
    /// depends on how the face is triangulated.
    pub fn chart(&self, face: FaceId) -> Result<Chart, Unresolved> {
        let mut sum = [0.0; 3];
        let mut corners = Vec::new();
        for t in self.triangles.iter().filter(|t| t.face == face) {
            let [a, b, c] = self.corners(t).ok_or(Unresolved::FaceRemoved)?;
            sum = add(sum, cross(sub(b, a), sub(c, a)));
            corners.extend([a, b, c]);
        }
        if corners.is_empty() {
            return Err(Unresolved::FaceRemoved);
        }
        let n = unit(sum).ok_or(Unresolved::NotFlat)?;
        // Flat: every triangle faces the same way and every corner stands on one plane.
        for t in self.triangles.iter().filter(|t| t.face == face) {
            let [a, b, c] = self.corners(t).ok_or(Unresolved::FaceRemoved)?;
            if let Some(own) = unit(cross(sub(b, a), sub(c, a)))
                && 1.0 - dot(own, n) > FLAT
            {
                return Err(Unresolved::NotFlat);
            }
        }
        let height = corners.iter().map(|p| dot(*p, n)).sum::<f64>() / corners.len() as f64;
        if corners
            .iter()
            .any(|p| (dot(*p, n) - height).abs() > ON_PLANE)
        {
            return Err(Unresolved::NotFlat);
        }
        let origin = scaled(n, height);
        let along = |axis: [f64; 3]| unit(sub(axis, scaled(n, dot(axis, n))));
        let (u, v) = if dot(n, [0.0, 1.0, 0.0]).abs() > 0.9 {
            let u = along([1.0, 0.0, 0.0]).ok_or(Unresolved::NotFlat)?;
            (u, cross(n, u))
        } else {
            let v = along([0.0, 1.0, 0.0]).ok_or(Unresolved::NotFlat)?;
            (cross(v, n), v)
        };
        Ok(Chart { origin, u, v })
    }

    /// Whether `point` (in the support's frame) is on face `face`: within [`ON_PLANE`] of one
    /// of its triangles and inside it.
    pub fn contains(&self, face: FaceId, point: [f64; 3]) -> bool {
        self.triangles
            .iter()
            .filter(|t| t.face == face)
            .any(|t| self.inside(t, point))
    }

    fn inside(&self, t: &Triangle, point: [f64; 3]) -> bool {
        let Some([a, b, c]) = self.corners(t) else {
            return false;
        };
        let Some(n) = unit(cross(sub(b, a), sub(c, a))) else {
            return false;
        };
        dot(sub(point, a), n).abs() <= ON_PLANE
            && weights(a, b, c, point).is_some_and(|w| w.iter().all(|w| *w >= -INSIDE))
    }

    /// The triangle that holds `point`, by index, and the point's barycentric weights in it:
    /// an anchor good for this triangulation only (not durable across a remesh, R0149).
    pub fn barycentric(&self, point: [f64; 3]) -> Option<(usize, [f64; 3])> {
        let (index, t) = self
            .triangles
            .iter()
            .enumerate()
            .find(|(_, t)| self.inside(t, point))?;
        let [a, b, c] = self.corners(t)?;
        Some((index, weights(a, b, c, point)?))
    }

    /// The point of triangle `index` at barycentric `weights`.
    pub fn at_barycentric(&self, index: usize, weights: [f64; 3]) -> Option<[f64; 3]> {
        let [a, b, c] = self.corners(self.triangles.get(index)?)?;
        Some(add(
            add(scaled(a, weights[0]), scaled(b, weights[1])),
            scaled(c, weights[2]),
        ))
    }
}

/// What became of an old face in a remesh (R0148).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fate {
    /// The same face group, its triangles possibly cut again.
    Unchanged,
    /// The same face group with its extent changed.
    Modified,
    /// Cut into these face groups.
    Split(Vec<FaceId>),
    /// Joined into this face group.
    Merged(FaceId),
    Removed,
    /// The remesh cannot tell.
    Ambiguous,
}

/// The fate of each old face in a remesh. A face it does not name is unchanged if the new
/// surface still has it, and removed otherwise.
pub type Correspondence = BTreeMap<FaceId, Fate>;

/// The correspondence of a remesh that keeps every face group it can: a re-triangulation.
pub fn same_faces(old: &Surface, new: &Surface) -> Correspondence {
    let kept = new.faces();
    old.faces()
        .into_iter()
        .map(|f| {
            let fate = if kept.contains(&f) {
                Fate::Unchanged
            } else {
                Fate::Removed
            };
            (f, fate)
        })
        .collect()
}

/// The faces of `new` that may succeed `face`, by `correspondence`.
pub fn successors(
    face: FaceId,
    new: &Surface,
    correspondence: &Correspondence,
) -> Result<Vec<FaceId>, Unresolved> {
    let fate = correspondence.get(&face).cloned().unwrap_or_else(|| {
        if new.faces().contains(&face) {
            Fate::Unchanged
        } else {
            Fate::Removed
        }
    });
    match fate {
        Fate::Unchanged | Fate::Modified => Ok(vec![face]),
        Fate::Split(faces) => Ok(faces),
        Fate::Merged(into) => Ok(vec![into]),
        Fate::Removed => Err(Unresolved::FaceRemoved),
        Fate::Ambiguous => Err(Unresolved::Ambiguous),
    }
}

/// The face groups of a box wall, outward along +Z, −Z, +X, −X, +Y and −Y.
pub const FRONT: FaceId = FaceId(1);
pub const BACK: FaceId = FaceId(2);
pub const RIGHT: FaceId = FaceId(3);
pub const LEFT: FaceId = FaceId(4);
pub const TOP: FaceId = FaceId(5);
pub const BOTTOM: FaceId = FaceId(6);

/// A box wall `size` metres (width along X, height along Y, thickness along Z) centred on its
/// origin, each face cut into `cuts × cuts` cells of two triangles. The faces are written in an
/// order that turns with `revision`, so two triangulations do not even share triangle order.
pub fn wall(size: [f64; 3], cuts: u32, revision: u64) -> Surface {
    let cuts = cuts.max(1);
    let [hx, hy, hz] = size.map(|s| s.abs() / 2.0);
    let x = [1.0, 0.0, 0.0];
    let y = [0.0, 1.0, 0.0];
    let z = [0.0, 0.0, 1.0];
    let neg = |a: [f64; 3]| scaled(a, -1.0);
    // (face, name, outward normal, axis a, axis b, half extents along a and b): a × b = normal.
    let mut faces = vec![
        (FRONT, "Front", z, hz, x, y, [hx, hy]),
        (BACK, "Back", neg(z), hz, neg(x), y, [hx, hy]),
        (RIGHT, "Right", x, hx, neg(z), y, [hz, hy]),
        (LEFT, "Left", neg(x), hx, z, y, [hz, hy]),
        (TOP, "Top", y, hy, x, neg(z), [hx, hz]),
        (BOTTOM, "Bottom", neg(y), hy, x, z, [hx, hz]),
    ];
    let turn = (revision % faces.len() as u64) as usize;
    faces.rotate_left(turn);
    let mut surface = Surface {
        revision,
        ..Surface::default()
    };
    let side = cuts as usize + 1;
    for (face, name, normal, depth, a, b, half) in faces {
        surface.names.insert(face, name.to_string());
        let centre = scaled(normal, depth);
        let first = surface.vertices.len() as u32;
        for j in 0..side {
            for i in 0..side {
                let s = half[0] * (2.0 * i as f64 / cuts as f64 - 1.0);
                let t = half[1] * (2.0 * j as f64 / cuts as f64 - 1.0);
                surface
                    .vertices
                    .push(add(add(centre, scaled(a, s)), scaled(b, t)));
            }
        }
        let index = |i: usize, j: usize| first + (j * side + i) as u32;
        for j in 0..cuts as usize {
            for i in 0..cuts as usize {
                let (p00, p10) = (index(i, j), index(i + 1, j));
                let (p01, p11) = (index(i, j + 1), index(i + 1, j + 1));
                surface.triangles.push(Triangle {
                    corners: [p00, p10, p11],
                    face,
                });
                surface.triangles.push(Triangle {
                    corners: [p00, p11, p01],
                    face,
                });
            }
        }
    }
    surface
}

/// `surface` with face `face` cut in two along its chart's `v` axis: the triangles whose centre
/// lies at negative `u` go to `into[0]`, the others to `into[1]`; and the correspondence of that
/// remesh, as revision `revision`.
pub fn split_face(
    surface: &Surface,
    face: FaceId,
    into: [FaceId; 2],
    revision: u64,
) -> Result<(Surface, Correspondence), Unresolved> {
    let chart = surface.chart(face)?;
    let mut out = surface.clone();
    out.revision = revision;
    let name = surface.name(face);
    for t in out.triangles.iter_mut().filter(|t| t.face == face) {
        let Some([a, b, c]) = surface.corners(t) else {
            continue;
        };
        let centre = scaled(add(add(a, b), c), 1.0 / 3.0);
        let (at, _) = chart.coordinates(centre);
        t.face = if at[0] < 0.0 { into[0] } else { into[1] };
    }
    out.names.remove(&face);
    out.names.insert(into[0], format!("{name} left"));
    out.names.insert(into[1], format!("{name} right"));
    let mut correspondence = same_faces(surface, &out);
    correspondence.insert(face, Fate::Split(into.to_vec()));
    Ok((out, correspondence))
}

#[cfg(test)]
mod tests {
    use super::super::pose::rotate;
    use super::*;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    #[test]
    fn a_frame_of_axes_is_its_rotation() {
        let quarter = from_axes([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert!(close(rotate(quarter, [1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]));
        assert!(close(rotate(quarter, [0.0, 1.0, 0.0]), [-1.0, 0.0, 0.0]));
        let back = from_axes([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]);
        assert!(close(rotate(back, [0.0, 0.0, 1.0]), [0.0, 0.0, -1.0]));
        let down = from_axes([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]);
        assert!(close(rotate(down, [0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]));
    }

    #[test]
    fn every_face_of_the_wall_has_its_plane_chart() {
        let wall = wall([2.0, 1.5, 0.1], 1, 1);
        assert_eq!(wall.triangles.len(), 12);
        assert_eq!(wall.faces().len(), 6);
        let front = wall.chart(FRONT).expect("flat");
        assert!(front.valid());
        assert!(close(front.origin, [0.0, 0.0, 0.05]));
        assert!(close(front.u, [1.0, 0.0, 0.0]));
        assert!(close(front.v, [0.0, 1.0, 0.0]));
        assert!(close(front.normal(), [0.0, 0.0, 1.0]));
        let top = wall.chart(TOP).expect("flat");
        assert!(close(top.normal(), [0.0, 1.0, 0.0]));
        assert!(close(top.origin, [0.0, 0.75, 0.0]));
        for face in wall.faces() {
            let chart = wall.chart(face).expect("flat");
            assert!(chart.valid(), "{face}");
            assert!(wall.contains(face, chart.origin), "the centre of {face}");
        }
        assert!(wall.contains(FRONT, [0.99, -0.74, 0.05]));
        assert!(!wall.contains(FRONT, [1.01, 0.0, 0.05]), "beyond its edge");
        assert!(!wall.contains(FRONT, [0.0, 0.0, 0.06]), "off its plane");
        assert_eq!(wall.chart(FaceId(9)), Err(Unresolved::FaceRemoved));
    }

    #[test]
    fn a_new_triangulation_keeps_the_chart_and_not_the_triangles() {
        let coarse = wall([2.0, 1.5, 0.1], 1, 1);
        let fine = wall([2.0, 1.5, 0.1], 4, 2);
        assert_eq!(fine.triangles.len(), 192);
        for face in coarse.faces() {
            let (a, b) = (
                coarse.chart(face).expect("flat"),
                fine.chart(face).expect("flat"),
            );
            assert!(close(a.origin, b.origin) && close(a.u, b.u) && close(a.v, b.v));
        }
        assert!(
            same_faces(&coarse, &fine)
                .values()
                .all(|f| *f == Fate::Unchanged)
        );
        // The same index in the new triangulation is another triangle, on another face.
        let point = [0.3, 0.2, 0.05];
        let (index, w) = coarse.barycentric(point).expect("on the front");
        assert_eq!(coarse.triangles[index].face, FRONT);
        let elsewhere = fine.at_barycentric(index, w).expect("an index still");
        assert!(!close(elsewhere, point), "a triangle index is not durable");
    }

    #[test]
    fn a_curved_face_has_no_plane_chart() {
        let mut bent = wall([2.0, 1.5, 0.1], 2, 1);
        let lifted: Vec<u32> = bent
            .triangles
            .iter()
            .filter(|t| t.face == FRONT)
            .flat_map(|t| t.corners)
            .collect();
        // Push the front's middle vertex out of its plane.
        let chart = bent.chart(FRONT).expect("flat first");
        if let Some(i) = lifted
            .iter()
            .copied()
            .find(|i| close(bent.vertices[*i as usize], chart.origin))
        {
            bent.vertices[i as usize][2] += 0.2;
        }
        assert_eq!(bent.chart(FRONT), Err(Unresolved::NotFlat));
    }

    #[test]
    fn a_split_face_names_its_two_successors() {
        let wall = wall([2.0, 1.5, 0.1], 2, 1);
        let (split, correspondence) =
            split_face(&wall, FRONT, [FaceId(7), FaceId(8)], 2).expect("split");
        assert_eq!(
            successors(FRONT, &split, &correspondence),
            Ok(vec![FaceId(7), FaceId(8)])
        );
        assert!(split.contains(FaceId(7), [-0.5, 0.0, 0.05]));
        assert!(split.contains(FaceId(8), [0.5, 0.0, 0.05]));
        assert!(!split.contains(FaceId(8), [-0.5, 0.0, 0.05]));
        assert_eq!(successors(BACK, &split, &correspondence), Ok(vec![BACK]));
        assert_eq!(
            successors(FaceId(40), &split, &correspondence),
            Err(Unresolved::FaceRemoved)
        );
    }
}
