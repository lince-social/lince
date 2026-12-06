//! Analytic walls (Workspace stage 028; D07.1, 07.T01, 07.T02).
//!
//! A [`Wall`] is a plane frame (its placement's frame), a 2D profile and a thickness: the profile
//! is a rectangle `length` along X by `height` along Y with rectangular hole loops, its
//! [`Opening`]s, and the wall stands `thickness` along Z, centred on the plane (its front at
//! `+thickness / 2`). An opening is a hole feature of the profile, not a topology edit: adding,
//! removing or moving one, or changing the wall's length, writes the profile, and the display
//! surface is derived again from it ([`Wall::surface`]).
//!
//! **Exact dimensions.** Every dimension is a [`Length`], a whole number of micrometres, as it
//! was typed: nothing is accumulated in binary. An edit that would put an opening outside the
//! profile, closer than [`MARGIN`] to its edge or to another opening, is refused and changes
//! nothing (the protected boundary).
//!
//! **Stable ids.** Each face of the surface is named by the feature that made it and its role
//! there ([`face_id`]): the wall's own six faces (feature 0) keep 022's box ids (front 1, back 2,
//! end 3, start 4, top 5, bottom 6) and each opening's four reveals take its feature id times 16
//! plus their role. An edit that does not touch a feature leaves its faces' ids, and an opening's
//! reveals their very triangles. Mounts (stage 022) follow the front and back through
//! [`super::surface::same_faces`].
//!
//! **Triangulation.** The front and back faces are the profile with its holes, triangulated by
//! constrained Delaunay (`spade`); each triangle is wound counter-clockwise about its face's
//! outward normal, checked with the exact orientation predicate of `robust`. The other faces
//! are rectangles of two triangles. One wall re-triangulates alone.
//!
//! **Appearance** (07.T02): flat, sharp or smooth shading and a colour, kept with the source and
//! never part of its geometry.
//!
//! Units: metres in the placement's frame.

use std::collections::BTreeMap;
use std::fmt;

use spade::{ConstrainedDelaunayTriangulation, Point2, Triangulation};

use super::surface::{FaceId, Surface, Triangle, from_axes};
use super::{Coordinate, Definition, DefinitionKind, Document, Placement, Pose};
use crate::ids::{ObjectId, RevisionId, SlotId};
use crate::model::Text;

/// The longest dimension a wall takes: one kilometre.
pub const MAX_LENGTH: Length = Length::mm(1_000_000);
/// How close an opening may come to the profile's edge or to another opening: one centimetre.
pub const MARGIN: Length = Length::mm(10);
/// The smallest opening: one centimetre a side.
pub const MIN_OPENING: Length = Length::mm(10);
/// The most openings one wall holds.
pub const MAX_OPENINGS: usize = 64;

/// A length in whole micrometres: a typed dimension, kept exactly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Length(pub i64);

impl Length {
    /// `mm` millimetres.
    pub const fn mm(mm: i64) -> Length {
        Length(mm.saturating_mul(1000))
    }

    /// The nearest `f64` in metres.
    pub fn metres(self) -> f64 {
        self.0 as f64 / 1e6
    }

    /// A length typed in metres, with at most six decimals ("2.4", "0.035"); `None` for anything
    /// else, a negative value included.
    pub fn parse(text: &str) -> Option<Length> {
        let text = text.trim();
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        if (whole.is_empty() && fraction.is_empty())
            || fraction.len() > 6
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let whole: i64 = if whole.is_empty() {
            0
        } else {
            whole.parse().ok()?
        };
        let mut micro = 0i64;
        for (i, b) in fraction.bytes().enumerate() {
            let digit = i64::from(b - b'0');
            let place = 10i64.checked_pow(5u32.checked_sub(i as u32)?)?;
            micro = micro.checked_add(digit.checked_mul(place)?)?;
        }
        whole.checked_mul(1_000_000)?.checked_add(micro).map(Length)
    }

    fn plus(self, other: Length) -> Option<Length> {
        self.0.checked_add(other.0).map(Length)
    }

    fn minus(self, other: Length) -> Option<Length> {
        self.0.checked_sub(other.0).map(Length)
    }
}

impl fmt::Display for Length {
    /// Metres with no trailing zeros: "2.4 m", "0.035 m".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let v = self.0.unsigned_abs();
        let (whole, micro) = (v / 1_000_000, v % 1_000_000);
        if micro == 0 {
            return write!(f, "{sign}{whole} m");
        }
        let fraction = format!("{micro:06}");
        write!(f, "{sign}{whole}.{} m", fraction.trim_end_matches('0'))
    }
}

/// A feature of a wall: 0 is the wall itself, its openings count from 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FeatureId(pub u32);

/// A rectangular hole of the profile: its left edge `x` along the wall from its start, its sill
/// `sill` above the wall's bottom, its width and its height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opening {
    pub id: FeatureId,
    pub x: Length,
    pub sill: Length,
    pub width: Length,
    pub height: Length,
}

impl Opening {
    /// Its right edge and its head, when they can be added up.
    fn far(&self) -> Option<(Length, Length)> {
        Some((self.x.plus(self.width)?, self.sill.plus(self.height)?))
    }

    /// Its rectangle in metres: x0, y0, x1, y1.
    pub fn rect(&self) -> [f64; 4] {
        let x0 = self.x.metres();
        let y0 = self.sill.metres();
        [x0, y0, x0 + self.width.metres(), y0 + self.height.metres()]
    }
}

/// How a wall's faces are shaded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shading {
    /// One normal a triangle.
    #[default]
    Flat,
    /// One normal a face, its edges kept sharp.
    Sharp,
    /// Normals averaged across faces.
    Smooth,
}

impl Shading {
    pub fn name(self) -> &'static str {
        match self {
            Shading::Flat => "flat",
            Shading::Sharp => "sharp",
            Shading::Smooth => "smooth",
        }
    }
}

/// A wall's look: its shading and its colour (RGBA).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Appearance {
    pub shading: Shading,
    pub colour: [u8; 4],
}

impl Default for Appearance {
    fn default() -> Appearance {
        Appearance {
            shading: Shading::Flat,
            colour: [200, 196, 188, 255],
        }
    }
}

/// An analytic wall: its profile, its thickness, its openings by id and its appearance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wall {
    pub length: Length,
    pub height: Length,
    pub thickness: Length,
    /// Ascending ids.
    pub openings: Vec<Opening>,
    pub appearance: Appearance,
    /// The id the next opening takes: ids are never reused.
    pub next: FeatureId,
}

/// Why a wall or an edit of it is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallError {
    /// A length, height or thickness that is not positive or exceeds [`MAX_LENGTH`].
    Dimension,
    /// The opening would leave the profile or come closer than [`MARGIN`] to its edge, or is
    /// smaller than [`MIN_OPENING`].
    OutOfFrame(FeatureId),
    /// Two openings closer than [`MARGIN`].
    Overlap(FeatureId, FeatureId),
    /// More than [`MAX_OPENINGS`].
    TooMany,
    /// No opening has this id.
    NoOpening(FeatureId),
    /// Opening ids out of order, zero, or not below the next id.
    Ids,
    /// The triangulation could not be built.
    Triangulation,
}

impl fmt::Display for WallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WallError::Dimension => f.write_str(
                "a wall's length, height and thickness are positive and at most a kilometre",
            ),
            WallError::OutOfFrame(id) => write!(
                f,
                "opening {} must stay inside the wall, at least 1 cm from its edges, and be at least 1 cm a side",
                id.0
            ),
            WallError::Overlap(a, b) => write!(
                f,
                "openings {} and {} must stay at least 1 cm apart",
                a.0, b.0
            ),
            WallError::TooMany => write!(f, "a wall holds at most {MAX_OPENINGS} openings"),
            WallError::NoOpening(id) => write!(f, "the wall has no opening {}", id.0),
            WallError::Ids => f.write_str("a wall's opening ids ascend from 1, below its next id"),
            WallError::Triangulation => f.write_str("the wall could not be triangulated"),
        }
    }
}

impl std::error::Error for WallError {}

/// What a face is to the feature that made it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    /// The wall's faces, outward along +Z, −Z, +X, −X, +Y and −Y (stage 022's box ids).
    Front = 1,
    Back = 2,
    End = 3,
    Start = 4,
    Top = 5,
    Bottom = 6,
    /// An opening's reveals, facing into the hole.
    LeftJamb = 7,
    RightJamb = 8,
    Sill = 9,
    Head = 10,
}

impl Role {
    const ALL: [Role; 10] = [
        Role::Front,
        Role::Back,
        Role::End,
        Role::Start,
        Role::Top,
        Role::Bottom,
        Role::LeftJamb,
        Role::RightJamb,
        Role::Sill,
        Role::Head,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Role::Front => "Front",
            Role::Back => "Back",
            Role::End => "End",
            Role::Start => "Start",
            Role::Top => "Top",
            Role::Bottom => "Bottom",
            Role::LeftJamb => "left jamb",
            Role::RightJamb => "right jamb",
            Role::Sill => "sill",
            Role::Head => "head",
        }
    }
}

/// The face `role` of `feature` makes: the feature's id times 16 plus the role.
pub fn face_id(feature: FeatureId, role: Role) -> FaceId {
    FaceId(feature.0.saturating_mul(16).saturating_add(role as u32))
}

/// The feature and role a face id names.
pub fn role_of(face: FaceId) -> Option<(FeatureId, Role)> {
    let role = Role::ALL.into_iter().find(|r| *r as u32 == face.0 % 16)?;
    Some((FeatureId(face.0 / 16), role))
}

/// One box of a wall's solid parts, in its frame: centre and half extents, metres.
pub type Block = ([f64; 3], [f64; 3]);

impl Wall {
    /// A plain wall, no opening, the default appearance.
    pub fn new(length: Length, height: Length, thickness: Length) -> Result<Wall, WallError> {
        let wall = Wall {
            length,
            height,
            thickness,
            openings: Vec::new(),
            appearance: Appearance::default(),
            next: FeatureId(1),
        };
        wall.check()?;
        Ok(wall)
    }

    /// The opening with id `id`.
    pub fn opening(&self, id: FeatureId) -> Option<&Opening> {
        self.openings.iter().find(|o| o.id == id)
    }

    /// Every bound of the profile and its openings holds.
    pub fn check(&self) -> Result<(), WallError> {
        let positive = |l: Length| l.0 > 0 && l <= MAX_LENGTH;
        if !(positive(self.length) && positive(self.height) && positive(self.thickness)) {
            return Err(WallError::Dimension);
        }
        if self.openings.len() > MAX_OPENINGS {
            return Err(WallError::TooMany);
        }
        if self.next.0 == 0
            || self
                .openings
                .iter()
                .any(|o| o.id.0 == 0 || o.id >= self.next)
            || self.openings.windows(2).any(|w| w[0].id >= w[1].id)
        {
            return Err(WallError::Ids);
        }
        let right = self.length.minus(MARGIN).ok_or(WallError::Dimension)?;
        let top = self.height.minus(MARGIN).ok_or(WallError::Dimension)?;
        for o in &self.openings {
            let out = WallError::OutOfFrame(o.id);
            let (x1, y1) = o.far().ok_or(out)?;
            if o.width < MIN_OPENING
                || o.height < MIN_OPENING
                || o.x < MARGIN
                || o.sill < MARGIN
                || x1 > right
                || y1 > top
            {
                return Err(out);
            }
        }
        for (i, a) in self.openings.iter().enumerate() {
            for b in &self.openings[i + 1..] {
                if !apart(a, b).ok_or(WallError::Overlap(a.id, b.id))? {
                    return Err(WallError::Overlap(a.id, b.id));
                }
            }
        }
        Ok(())
    }

    /// The wall with an opening of `width` × `height` whose left edge is `x` along it and whose
    /// sill is `sill` up, and the opening's id.
    pub fn with_opening(
        &self,
        x: Length,
        sill: Length,
        width: Length,
        height: Length,
    ) -> Result<(Wall, FeatureId), WallError> {
        let id = self.next;
        let mut wall = self.clone();
        wall.openings.push(Opening {
            id,
            x,
            sill,
            width,
            height,
        });
        wall.next = FeatureId(id.0.checked_add(1).ok_or(WallError::Ids)?);
        wall.check()?;
        Ok((wall, id))
    }

    /// The wall without opening `id`.
    pub fn without_opening(&self, id: FeatureId) -> Result<Wall, WallError> {
        let mut wall = self.clone();
        let before = wall.openings.len();
        wall.openings.retain(|o| o.id != id);
        if wall.openings.len() == before {
            return Err(WallError::NoOpening(id));
        }
        wall.check()?;
        Ok(wall)
    }

    /// The wall `length` long, its start and its openings where they are.
    pub fn with_length(&self, length: Length) -> Result<Wall, WallError> {
        let wall = Wall {
            length,
            ..self.clone()
        };
        wall.check()?;
        Ok(wall)
    }

    /// The wall with another look; its geometry unchanged.
    pub fn with_appearance(&self, appearance: Appearance) -> Wall {
        Wall {
            appearance,
            ..self.clone()
        }
    }

    /// Its display surface as triangulation `revision`: the front and back triangulated with
    /// their holes, the start, end, top and bottom, and each opening's four reveals.
    pub fn surface(&self, revision: u64) -> Result<Surface, WallError> {
        self.check()?;
        let (l, h) = (self.length.metres(), self.height.metres());
        let hz = self.thickness.metres() / 2.0;
        let mut s = Surface {
            revision,
            ..Surface::default()
        };
        let flat = self.profile_triangles()?;
        let wall = FeatureId(0);
        for (role, z) in [(Role::Front, hz), (Role::Back, -hz)] {
            let face = face_id(wall, role);
            s.names.insert(face, role.name().to_owned());
            for [a, b, c] in &flat {
                let first = vertex_count(&s)?;
                s.vertices
                    .extend([[a[0], a[1], z], [b[0], b[1], z], [c[0], c[1], z]]);
                // Counter-clockwise seen from +Z; the back looks along −Z.
                let corners = if role == Role::Front {
                    [first, first + 1, first + 2]
                } else {
                    [first, first + 2, first + 1]
                };
                s.triangles.push(Triangle { corners, face });
            }
        }
        let sides = [
            (
                Role::Start,
                [-1.0, 0.0, 0.0],
                [[0.0, 0.0, hz], [0.0, h, hz], [0.0, h, -hz], [0.0, 0.0, -hz]],
            ),
            (
                Role::End,
                [1.0, 0.0, 0.0],
                [[l, 0.0, hz], [l, h, hz], [l, h, -hz], [l, 0.0, -hz]],
            ),
            (
                Role::Bottom,
                [0.0, -1.0, 0.0],
                [[0.0, 0.0, hz], [l, 0.0, hz], [l, 0.0, -hz], [0.0, 0.0, -hz]],
            ),
            (
                Role::Top,
                [0.0, 1.0, 0.0],
                [[0.0, h, hz], [l, h, hz], [l, h, -hz], [0.0, h, -hz]],
            ),
        ];
        for (role, normal, quad) in sides {
            let face = face_id(wall, role);
            s.names.insert(face, role.name().to_owned());
            push_quad(&mut s, face, normal, quad)?;
        }
        for o in &self.openings {
            let [x0, y0, x1, y1] = o.rect();
            let reveals = [
                (
                    Role::LeftJamb,
                    [1.0, 0.0, 0.0],
                    [[x0, y0, hz], [x0, y1, hz], [x0, y1, -hz], [x0, y0, -hz]],
                ),
                (
                    Role::RightJamb,
                    [-1.0, 0.0, 0.0],
                    [[x1, y0, hz], [x1, y1, hz], [x1, y1, -hz], [x1, y0, -hz]],
                ),
                (
                    Role::Sill,
                    [0.0, 1.0, 0.0],
                    [[x0, y0, hz], [x1, y0, hz], [x1, y0, -hz], [x0, y0, -hz]],
                ),
                (
                    Role::Head,
                    [0.0, -1.0, 0.0],
                    [[x0, y1, hz], [x1, y1, hz], [x1, y1, -hz], [x0, y1, -hz]],
                ),
            ];
            for (role, normal, quad) in reveals {
                let face = face_id(o.id, role);
                s.names
                    .insert(face, format!("Opening {} {}", o.id.0, role.name()));
                push_quad(&mut s, face, normal, quad)?;
            }
        }
        Ok(s)
    }

    /// The profile with its holes as triangles in the plane (x, y), counter-clockwise, by
    /// constrained Delaunay; no triangle lies in a hole.
    fn profile_triangles(&self) -> Result<Vec<[[f64; 2]; 3]>, WallError> {
        let (l, h) = (self.length.metres(), self.height.metres());
        let mut cdt = Cdt::new();
        ring(&mut cdt, [0.0, 0.0, l, h])?;
        let holes: Vec<[f64; 4]> = self.openings.iter().map(Opening::rect).collect();
        for hole in &holes {
            ring(&mut cdt, *hole)?;
        }
        let mut at = vec![[0.0f64; 2]; cdt.num_vertices()];
        for v in cdt.vertices() {
            let p = v.position();
            if let Some(slot) = at.get_mut(v.fix().index()) {
                *slot = [p.x, p.y];
            }
        }
        let mut out = Vec::with_capacity(cdt.num_inner_faces());
        for face in cdt.inner_faces() {
            let [a, b, c] = face.vertices().map(|v| v.fix().index());
            let (Some(&a), Some(&b), Some(&c)) = (at.get(a), at.get(b), at.get(c)) else {
                return Err(WallError::Triangulation);
            };
            let centre = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0];
            if holes.iter().any(|r| inside(r, centre)) {
                continue;
            }
            let turn = robust::orient2d(
                robust::Coord { x: a[0], y: a[1] },
                robust::Coord { x: b[0], y: b[1] },
                robust::Coord { x: c[0], y: c[1] },
            );
            if turn > 0.0 {
                out.push([a, b, c]);
            } else if turn < 0.0 {
                out.push([a, c, b]);
            }
        }
        Ok(out)
    }

    /// Its solid parts as boxes in its frame: the profile cut at every opening's edges, the
    /// cells outside the holes joined along each row. For colliders.
    pub fn blocks(&self) -> Vec<Block> {
        let (l, h) = (self.length.metres(), self.height.metres());
        let hz = self.thickness.metres() / 2.0;
        let holes: Vec<[f64; 4]> = self.openings.iter().map(Opening::rect).collect();
        let cuts = |ends: [f64; 2], pick: fn(&[f64; 4]) -> [f64; 2]| {
            let mut v = vec![ends[0], ends[1]];
            for r in &holes {
                v.extend(pick(r));
            }
            v.sort_by(f64::total_cmp);
            v.dedup();
            v
        };
        let xs = cuts([0.0, l], |r| [r[0], r[2]]);
        let ys = cuts([0.0, h], |r| [r[1], r[3]]);
        let mut out = Vec::new();
        for row in ys.windows(2) {
            let (y0, y1) = (row[0], row[1]);
            let mut run: Option<f64> = None;
            for (k, col) in xs.windows(2).enumerate() {
                let centre = [(col[0] + col[1]) / 2.0, (y0 + y1) / 2.0];
                let solid = !holes.iter().any(|r| inside(r, centre));
                if solid && run.is_none() {
                    run = Some(col[0]);
                }
                let last = k + 2 == xs.len();
                if let Some(x0) = run
                    && (!solid || last)
                {
                    let x1 = if solid { col[1] } else { col[0] };
                    out.push((
                        [(x0 + x1) / 2.0, (y0 + y1) / 2.0, 0.0],
                        [(x1 - x0) / 2.0, (y1 - y0) / 2.0, hz],
                    ));
                    run = None;
                }
            }
        }
        out
    }
}

type Cdt = ConstrainedDelaunayTriangulation<Point2<f64>>;

/// Adds rectangle `r` (x0, y0, x1, y1) to `cdt` as a closed loop of constraint edges.
fn ring(cdt: &mut Cdt, r: [f64; 4]) -> Result<(), WallError> {
    let corners = [[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]];
    let mut handles = Vec::with_capacity(4);
    for c in corners {
        handles.push(
            cdt.insert(Point2::new(c[0], c[1]))
                .map_err(|_| WallError::Triangulation)?,
        );
    }
    for i in 0..4 {
        cdt.add_constraint(handles[i], handles[(i + 1) % 4]);
    }
    Ok(())
}

/// Whether two openings stand at least [`MARGIN`] apart along X or along Y.
fn apart(a: &Opening, b: &Opening) -> Option<bool> {
    let (ax1, ay1) = a.far()?;
    let (bx1, by1) = b.far()?;
    Some(
        ax1.plus(MARGIN)? <= b.x
            || bx1.plus(MARGIN)? <= a.x
            || ay1.plus(MARGIN)? <= b.sill
            || by1.plus(MARGIN)? <= a.sill,
    )
}

/// Whether `p` lies strictly inside rectangle `r` (x0, y0, x1, y1).
fn inside(r: &[f64; 4], p: [f64; 2]) -> bool {
    r[0] < p[0] && p[0] < r[2] && r[1] < p[1] && p[1] < r[3]
}

fn vertex_count(s: &Surface) -> Result<u32, WallError> {
    u32::try_from(s.vertices.len())
        .ok()
        .filter(|n| n.checked_add(4).is_some())
        .ok_or(WallError::Triangulation)
}

/// A rectangle face of two triangles, its corners in order round it, wound about `normal`.
fn push_quad(
    s: &mut Surface,
    face: FaceId,
    normal: [f64; 3],
    quad: [[f64; 3]; 4],
) -> Result<(), WallError> {
    let first = vertex_count(s)?;
    let [p0, p1, p2, _] = quad;
    let e1 = sub(p1, p0);
    let e2 = sub(p2, p0);
    let n = [
        e1[1] * e2[2] - e1[2] * e2[1],
        e1[2] * e2[0] - e1[0] * e2[2],
        e1[0] * e2[1] - e1[1] * e2[0],
    ];
    let outward = n[0] * normal[0] + n[1] * normal[1] + n[2] * normal[2] > 0.0;
    s.vertices.extend(quad);
    let (a, b, c, d) = (first, first + 1, first + 2, first + 3);
    let pair = if outward {
        [[a, b, c], [a, c, d]]
    } else {
        [[a, c, b], [a, d, c]]
    };
    for corners in pair {
        s.triangles.push(Triangle { corners, face });
    }
    Ok(())
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The nearest face a ray from `origin` along `dir` meets on `surface` (either side), and how
/// far along it: what a viewer at `origin` sees of the wall that way.
pub fn hit(surface: &Surface, origin: [f64; 3], dir: [f64; 3]) -> Option<(f64, FaceId)> {
    let mut best: Option<(f64, FaceId)> = None;
    for t in &surface.triangles {
        let at = |i: u32| surface.vertices.get(i as usize).copied();
        let (Some(a), Some(b), Some(c)) = (at(t.corners[0]), at(t.corners[1]), at(t.corners[2]))
        else {
            continue;
        };
        let e1 = sub(b, a);
        let e2 = sub(c, a);
        let p = cross(dir, e2);
        let det = dot(e1, p);
        if det.abs() < 1e-15 {
            continue;
        }
        let inv = 1.0 / det;
        let s = sub(origin, a);
        let u = dot(s, p) * inv;
        if !(-1e-12..=1.0 + 1e-12).contains(&u) {
            continue;
        }
        let q = cross(s, e1);
        let v = dot(dir, q) * inv;
        if v < -1e-12 || u + v > 1.0 + 1e-12 {
            continue;
        }
        let d = dot(e2, q) * inv;
        if d > 1e-9 && best.is_none_or(|(near, _)| d < near) {
            best = Some((d, t.face));
        }
    }
    best
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The identities of stage 028's fixture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomWall {
    pub part: RevisionId,
    pub wall: SlotId,
}

/// Where the fixture's wall starts in the room, metres: the east part of stage 023's dividing
/// wall, from 0.6 m east, on the floor, centred on y = 1 m.
pub const ROOM_WALL_AT: [f64; 3] = [0.6, 1.0, 0.0];

/// A new document holding one "Wall" placement: the east part of stage 023's dividing wall as an
/// analytic wall, 3.4 m long, 2.6 m high and 0.3 m thick, in the room's frame (z up): its length
/// along +x, its height along +z and its front towards the first room (−y), so its front face
/// stands at y = 0.85 m.
pub fn room_wall() -> (Document, RoomWall) {
    let ids = RoomWall {
        part: RevisionId::generate(),
        wall: SlotId::generate(),
    };
    let mut doc = Document::new();
    doc.definitions.insert(
        ids.part,
        Definition {
            part: ObjectId::generate(),
            name: Text::from("Wall"),
            kind: DefinitionKind::Part,
            source: None,
            requires: Vec::new(),
            local_only: false,
            slots: BTreeMap::new(),
        },
    );
    let turn = from_axes([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]);
    let pose = Pose::at(ROOM_WALL_AT.map(Coordinate::binary)).turned_to(turn);
    // Positive dimensions within bounds: cannot fail.
    let wall = Wall::new(Length::mm(3_400), Length::mm(2_600), Length::mm(300)).ok();
    doc.placements.insert(
        ids.wall,
        Placement {
            wall,
            ..Placement::new(ids.part, pose)
        },
    );
    (doc, ids)
}

#[cfg(test)]
mod tests;
