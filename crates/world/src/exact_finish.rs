//! The exact adapter of stage 062's supported finishes (Workspace 11.T01b, D10.7, D10.9): a
//! block-based part's feature history evaluated to exact quantities, its faces and the face maps
//! of every operation, which [`crate::cad_history::trace`] follows (stage 060's face
//! correspondence), so a mate anchored to a face says after a rebuild whether its face survived.
//!
//! - **Supported**: a block, a straight sweep of its section, one edge finish of the four vertical
//!   edges (fillet or chamfer), a shell open at the top, a linear pattern of through holes in the
//!   floor. Each is exact: areas and volumes are closed forms, the shell is the section's exact
//!   inward offset (a fillet of `r` leaves an inner round of `r − t`, a chamfer of `d` an inner
//!   chamfer of `d − t(2 − √2)`).
//! - **Failures** ([`Failure`]) are named with the feature and the measures that do not fit: a
//!   round wider than half the section, walls that leave no cavity, holes that overlap or leave
//!   the floor, a second edge finish. A failed history leaves the accepted one standing.
//! - **Face identities**: the block's faces are 1 to 6 (bottom, top, −x, +x, −y, +y); a feature at
//!   position `k` names its new faces `100·k + j`. A sweep keeps every face; a finish keeps them
//!   and adds the four edge faces; the shell removes the top face (it is open) and adds the
//!   inner faces; a pattern adds one wall per hole.
//! - **Depth at low cost** (D10.9): the volume and its centroid height are kept with the density
//!   unknown (no mass until a material is assigned); [`stack_up`] adds toleranced dimensions along
//!   a chain worst case and root-sum-square.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, SQRT_2};
use std::fmt;

use lince_scene::doc::finish::{
    Anchor, BOTTOM, Feature, MINUS_X, MINUS_Y, PLUS_X, PLUS_Y, Shape, TOP,
};
use lince_scene::doc::relation::{self, ArmMechanism};
use lince_scene::doc::{Coordinate, DocOp, Document};
use lince_scene::ids::SlotId;

use crate::cad_history::{Face, Match, trace};

/// The finish of the four vertical edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Sharp,
    Fillet(f64),
    Chamfer(f64),
}

/// A history evaluated: the part's exact measures, its faces and every operation's face map.
#[derive(Clone, Debug, PartialEq)]
pub struct Solid {
    /// Length (x, after sweeps), width (y), height (z), frame units.
    pub size: [f64; 3],
    /// How far a sweep took the section on along +x: the block's origin stays where it was.
    pub swept: f64,
    pub edge: Edge,
    /// The shell's wall and floor thickness.
    pub shell: Option<f64>,
    /// The holes: count, pitch, diameter.
    pub holes: Option<(u32, f64, f64)>,
    pub faces: BTreeSet<Face>,
    /// One map per operation after the block: each face to the faces it became.
    pub maps: Vec<BTreeMap<Face, BTreeSet<Face>>>,
}

/// Why a history does not evaluate: the feature (by position, from 1) and what does not fit.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub feature: usize,
    pub name: &'static str,
    pub why: String,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Feature {} ({}) failed: {}",
            self.feature, self.name, self.why
        )
    }
}

impl std::error::Error for Failure {}

/// A length in millimetres, as a failure names it.
fn mm(v: f64) -> String {
    let text = format!("{:.3}", v * 1000.0);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text} mm")
}

fn keep(faces: &BTreeSet<Face>) -> BTreeMap<Face, BTreeSet<Face>> {
    faces.iter().map(|f| (*f, BTreeSet::from([*f]))).collect()
}

fn new_faces(position: usize, count: u64) -> impl Iterator<Item = Face> {
    let base = (position as u64).saturating_mul(100);
    (1..=count).map(move |j| base.saturating_add(j))
}

/// Evaluates `features` to a solid, or names the first that fails.
pub fn evaluate(features: &[Feature]) -> Result<Solid, Failure> {
    let fail = |at: usize, f: &Feature, why: String| Failure {
        feature: at.saturating_add(1),
        name: f.name(),
        why,
    };
    let Some(Feature::Block { size }) = features.first() else {
        return Err(Failure {
            feature: 1,
            name: "block",
            why: "a history starts with a block".into(),
        });
    };
    if size.iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return Err(Failure {
            feature: 1,
            name: "block",
            why: "its sizes are positive".into(),
        });
    }
    let mut solid = Solid {
        size: *size,
        swept: 0.0,
        edge: Edge::Sharp,
        shell: None,
        holes: None,
        faces: [BOTTOM, TOP, MINUS_X, PLUS_X, MINUS_Y, PLUS_Y].into(),
        maps: Vec::new(),
    };
    for (at, feature) in features.iter().enumerate().skip(1) {
        let mut map = keep(&solid.faces);
        let [length, width, height] = solid.size;
        let half = length.min(width) / 2.0;
        match *feature {
            Feature::Block { .. } => {
                return Err(fail(at, feature, "a history holds one block".into()));
            }
            Feature::Sweep { length: more } => {
                if !(more.is_finite() && more > 0.0) {
                    return Err(fail(
                        at,
                        feature,
                        "a sweep goes on by a positive length".into(),
                    ));
                }
                if solid.shell.is_some() || solid.holes.is_some() {
                    return Err(fail(
                        at,
                        feature,
                        "a sweep comes before the shell and the holes".into(),
                    ));
                }
                solid.size[0] = length + more;
                solid.swept += more;
            }
            Feature::Fillet { radius: r } | Feature::Chamfer { distance: r } => {
                if solid.edge != Edge::Sharp {
                    return Err(fail(
                        at,
                        feature,
                        "the vertical edges carry a finish already".into(),
                    ));
                }
                if solid.shell.is_some() {
                    return Err(fail(
                        at,
                        feature,
                        "an edge finish comes before the shell".into(),
                    ));
                }
                if !(r.is_finite() && r > 0.0) || r >= half {
                    return Err(fail(
                        at,
                        feature,
                        format!(
                            "{} must be under half the {} section's narrower side, {}",
                            mm(r),
                            mm(length.min(width)),
                            mm(half)
                        ),
                    ));
                }
                solid.edge = if matches!(feature, Feature::Fillet { .. }) {
                    Edge::Fillet(r)
                } else {
                    Edge::Chamfer(r)
                };
                for f in new_faces(at, 4) {
                    map.insert(f, BTreeSet::from([f]));
                }
            }
            Feature::Shell { thickness: t } => {
                if solid.shell.is_some() {
                    return Err(fail(at, feature, "the part is a shell already".into()));
                }
                if !(t.is_finite() && t > 0.0) || 2.0 * t >= length.min(width) || t >= height {
                    return Err(fail(
                        at,
                        feature,
                        format!("walls of {} leave no cavity", mm(t)),
                    ));
                }
                solid.shell = Some(t);
                map.insert(TOP, BTreeSet::new());
                // The cavity's floor and four walls, and its four inner edge faces when the
                // outer edges are finished deeper than the wall.
                let inner = if inner_edge(solid.edge, t) > 0.0 {
                    9
                } else {
                    5
                };
                for f in new_faces(at, inner) {
                    map.insert(f, BTreeSet::from([f]));
                }
            }
            Feature::Pattern {
                count,
                pitch,
                diameter,
            } => {
                if solid.holes.is_some() {
                    return Err(fail(at, feature, "the part has its pattern already".into()));
                }
                let n = f64::from(count);
                let span = (n - 1.0) * pitch + diameter;
                let usable = length - 2.0 * solid.shell.unwrap_or(0.0);
                let room = width - 2.0 * solid.shell.unwrap_or(0.0);
                if count == 0 || !(diameter > 0.0 && pitch.is_finite() && diameter.is_finite()) {
                    return Err(fail(at, feature, "a pattern makes holes".into()));
                }
                if count > 1 && pitch <= diameter {
                    return Err(fail(
                        at,
                        feature,
                        format!(
                            "holes of {} at a pitch of {} overlap",
                            mm(diameter),
                            mm(pitch)
                        ),
                    ));
                }
                if span >= usable || diameter >= room {
                    return Err(fail(
                        at,
                        feature,
                        format!(
                            "{} holes spanning {} leave the {} floor",
                            count,
                            mm(span),
                            mm(usable)
                        ),
                    ));
                }
                solid.holes = Some((count, pitch, diameter));
                for f in new_faces(at, u64::from(count)) {
                    map.insert(f, BTreeSet::from([f]));
                }
            }
        }
        solid.faces = map.values().flatten().copied().collect();
        solid.maps.push(map);
    }
    Ok(solid)
}

/// The inner edge finish a shell of `t` leaves: the inward offset of the outer one.
fn inner_edge(edge: Edge, t: f64) -> f64 {
    match edge {
        Edge::Sharp => 0.0,
        Edge::Fillet(r) => (r - t).max(0.0),
        Edge::Chamfer(d) => (d - t * (2.0 - SQRT_2)).max(0.0),
    }
}

/// The area a corner finish takes from a rectangle's four corners.
fn corners(edge: Edge) -> f64 {
    match edge {
        Edge::Sharp => 0.0,
        Edge::Fillet(r) => (4.0 - PI) * r * r,
        Edge::Chamfer(d) => 2.0 * d * d,
    }
}

/// The perimeter of a `length` × `width` rectangle whose four corners carry `edge`: a round of
/// `r` trades `2r` of straight side for a quarter circle at each corner, a chamfer of `d` trades
/// `2d` for its diagonal.
fn perimeter(length: f64, width: f64, edge: Edge) -> f64 {
    let sides = 2.0 * (length + width);
    match edge {
        Edge::Sharp => sides,
        Edge::Fillet(r) => sides - 8.0 * r + 2.0 * PI * r,
        Edge::Chamfer(d) => sides - 8.0 * d + 4.0 * SQRT_2 * d,
    }
}

impl Solid {
    /// The outer section's area.
    pub fn section(&self) -> f64 {
        self.size[0] * self.size[1] - corners(self.edge)
    }

    /// The cavity's section, when shelled.
    fn cavity(&self) -> f64 {
        match self.shell {
            None => 0.0,
            Some(t) => (self.size[0] - 2.0 * t) * (self.size[1] - 2.0 * t) - corners(self.inner(t)),
        }
    }

    /// The inner edge finish a shell leaves, or the outer one when the part is not shelled.
    fn inner(&self, t: f64) -> Edge {
        match self.edge {
            Edge::Sharp => Edge::Sharp,
            Edge::Fillet(_) => Edge::Fillet(inner_edge(self.edge, t)),
            Edge::Chamfer(_) => Edge::Chamfer(inner_edge(self.edge, t)),
        }
    }

    /// The exact area of every face (stage 063's takeoff): the bottom and the top (or, shelled,
    /// the rim and the cavity's floor, which add up to the same two sections), the outer walls,
    /// the cavity's walls, and each hole's wall less the two discs it takes from the floor.
    pub fn area(&self) -> f64 {
        let [length, width, height] = self.size;
        let mut area = 2.0 * self.section() + perimeter(length, width, self.edge) * height;
        if let Some(t) = self.shell {
            let inner = perimeter(length - 2.0 * t, width - 2.0 * t, self.inner(t));
            area += inner * (height - t);
        }
        if let Some((n, _, d)) = self.holes {
            let floor = self.shell.unwrap_or(height);
            area += f64::from(n) * (PI * d * floor - 2.0 * PI * (d / 2.0) * (d / 2.0));
        }
        area
    }

    /// The exact volume.
    pub fn volume(&self) -> f64 {
        let height = self.size[2];
        let cavity = self.shell.map_or(0.0, |t| self.cavity() * (height - t));
        let floor = self.shell.unwrap_or(height);
        let holes = self.holes.map_or(0.0, |(n, _, d)| {
            f64::from(n) * PI * (d / 2.0) * (d / 2.0) * floor
        });
        self.section() * height - cavity - holes
    }

    /// The centroid's height above the bottom face (the holes, centred, do not move it along x
    /// or y; a shell lowers it).
    pub fn centroid_height(&self) -> f64 {
        let height = self.size[2];
        let full = self.section() * height;
        let mut moment = full * height / 2.0;
        let mut volume = full;
        if let Some(t) = self.shell {
            let cavity = self.cavity() * (height - t);
            moment -= cavity * (t + (height - t) / 2.0);
            volume -= cavity;
        }
        if let Some((n, _, d)) = self.holes {
            let floor = self.shell.unwrap_or(height);
            let hole = f64::from(n) * PI * (d / 2.0) * (d / 2.0) * floor;
            moment -= hole * floor / 2.0;
            volume -= hole;
        }
        if volume > 0.0 { moment / volume } else { 0.0 }
    }

    /// The centre of block face `face`, in the part's frame (`None` for another face, or the top
    /// face once the shell has removed it).
    pub fn face_centre(&self, face: Face) -> Option<[f64; 3]> {
        if !self.faces.contains(&face) {
            return None;
        }
        let [length, width, height] = self.size;
        let mid = self.swept / 2.0;
        Some(match face {
            BOTTOM => [mid, 0.0, 0.0],
            TOP => [mid, 0.0, height],
            MINUS_X => [mid - length / 2.0, 0.0, height / 2.0],
            PLUS_X => [mid + length / 2.0, 0.0, height / 2.0],
            MINUS_Y => [mid, -width / 2.0, height / 2.0],
            PLUS_Y => [mid, width / 2.0, height / 2.0],
            _ => return None,
        })
    }

    /// What block face `face` became through the history (stage 060's trace).
    pub fn correspondence(&self, face: Face) -> Match {
        trace(face, &self.maps)
    }

    /// Each anchor's face through the history.
    pub fn anchors(&self, anchors: &[Anchor]) -> Vec<(String, Match)> {
        anchors
            .iter()
            .map(|a| (a.relation.to_string(), self.correspondence(a.face)))
            .collect()
    }
}

/// The name of block face `face`.
pub fn face_name(face: Face) -> &'static str {
    match face {
        BOTTOM => "bottom",
        TOP => "top",
        MINUS_X => "−x",
        PLUS_X => "+x",
        MINUS_Y => "−y",
        PLUS_Y => "+y",
        _ => "a face of a later feature",
    }
}

/// Why a finish edit is refused before acceptance.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// The history does not evaluate.
    Failed(Failure),
    /// A mate's face did not come through the history exactly.
    Unresolved { relation: String, found: Match },
    /// The part is not in the document, or its relations do not stand.
    Part(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Failed(failure) => write!(f, "{failure}"),
            Refused::Unresolved { relation, found } => write!(
                f,
                "the face {relation} stands on is {}",
                match found {
                    Match::Removed => "removed".to_owned(),
                    Match::Unknown => "unknown to the history".to_owned(),
                    Match::Split(faces) => format!("split into {} faces", faces.len()),
                    Match::Exact(face) => format!("face {face}"),
                }
            ),
            Refused::Part(why) => f.write_str(why),
        }
    }
}

/// A finish edit ready to send: its ops, the solid it evaluates to and each mate's face.
#[derive(Clone, Debug, PartialEq)]
pub struct Reshaped {
    pub ops: Vec<DocOp>,
    pub solid: Solid,
    pub mates: Vec<(String, Match)>,
}

/// The ops that give the part in `slot` the history `to`: one `Shape`, and, when an anchored
/// face's centre moved, the relation's port moved with it and the part solved again (stage
/// 034). Refused, with the failed feature or the mate whose face did not survive, before any op
/// is made.
pub fn reshape(doc: &Document, slot: SlotId, to: Shape) -> Result<Reshaped, Refused> {
    let placement = doc
        .placements
        .get(&slot)
        .ok_or_else(|| Refused::Part("the part is not in the document".into()))?;
    let solid = evaluate(&to.features).map_err(Refused::Failed)?;
    let mates = solid.anchors(&to.anchors);
    if let Some((name, found)) = mates.iter().find(|(_, m)| !matches!(m, Match::Exact(_))) {
        return Err(Refused::Unresolved {
            relation: name.clone(),
            found: found.clone(),
        });
    }
    let mut relations = placement.relations.clone();
    let mut moved = false;
    for anchor in &to.anchors {
        let Some(centre) = solid.face_centre(anchor.face) else {
            continue;
        };
        if let Some(r) = relations.iter_mut().find(|r| r.name == anchor.relation)
            && r.port.metres() != centre
        {
            r.port = r.port.moved_to(centre.map(Coordinate::binary));
            moved = true;
        }
    }
    let mut ops = vec![DocOp::Shape {
        slot,
        from: placement.shape.clone(),
        to: Some(to),
    }];
    if moved {
        let more = relation::edit(doc, slot, relations, None)
            .map_err(|d| Refused::Part(d.describe(doc)))?;
        ops.extend(more);
    }
    Ok(Reshaped { ops, solid, mates })
}

/// The arm's history in [`finished_mechanism`]: a 400 × 50 × 30 mm bar with 5 mm rounds, its
/// shoulder on the bottom face.
pub fn arm_shape(radius: f64) -> Shape {
    Shape {
        features: vec![
            Feature::Block {
                size: [0.4, 0.05, 0.03],
            },
            Feature::Fillet { radius },
        ],
        anchors: vec![Anchor {
            relation: "Shoulder".into(),
            face: BOTTOM,
        }],
    }
}

/// Stage 034's arm mechanism with its jointed arm made an exact part ([`arm_shape`] at 5 mm).
pub fn finished_mechanism() -> (Document, ArmMechanism) {
    let (mut doc, ids) = relation::arm_mechanism();
    if let Some(arm) = doc.placements.get_mut(&ids.arm) {
        arm.shape = Some(arm_shape(0.005));
    }
    (doc, ids)
}

/// A chain of toleranced dimensions added up (D10.9): the nominal sum, the worst case (the sum of
/// the tolerances) and the root sum of squares, all ±.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stack {
    pub nominal: f64,
    pub worst: f64,
    pub rss: f64,
}

/// Adds `dimensions` (nominal, ± tolerance) along a chain.
pub fn stack_up(dimensions: &[(f64, f64)]) -> Stack {
    Stack {
        nominal: dimensions.iter().map(|(n, _)| n).sum(),
        worst: dimensions.iter().map(|(_, t)| t.abs()).sum(),
        rss: dimensions.iter().map(|(_, t)| t * t).sum::<f64>().sqrt(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: f64 = 0.4;
    const W: f64 = 0.05;
    const H: f64 = 0.03;

    fn block() -> Feature {
        Feature::Block { size: [L, W, H] }
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-15_f64.max(b.abs() * 1e-12)
    }

    #[test]
    fn finishes_evaluate_to_exact_volumes() {
        let plain = evaluate(&[block()]).expect("a block");
        assert!(near(plain.volume(), L * W * H));
        let r = 0.005;
        let filleted = evaluate(&[block(), Feature::Fillet { radius: r }]).expect("rounded");
        assert!(near(filleted.volume(), (L * W - (4.0 - PI) * r * r) * H));
        let d = 0.004;
        let chamfered = evaluate(&[block(), Feature::Chamfer { distance: d }]).expect("cut");
        assert!(near(chamfered.volume(), (L * W - 2.0 * d * d) * H));
        // Shelled at 3 mm after the 5 mm round: an inner round of 2 mm, a floor of 3 mm.
        let t = 0.003;
        let shelled = evaluate(&[
            block(),
            Feature::Fillet { radius: r },
            Feature::Shell { thickness: t },
        ])
        .expect("shelled");
        let outer = L * W - (4.0 - PI) * r * r;
        let inner = (L - 2.0 * t) * (W - 2.0 * t) - (4.0 - PI) * (r - t) * (r - t);
        assert!(near(shelled.volume(), outer * H - inner * (H - t)));
        let holed = evaluate(&[
            block(),
            Feature::Sweep { length: 0.1 },
            Feature::Pattern {
                count: 3,
                pitch: 0.05,
                diameter: 0.01,
            },
        ])
        .expect("holed");
        assert!(near(
            holed.volume(),
            0.5 * W * H - 3.0 * PI * 0.005 * 0.005 * H
        ));
        let centre = holed.face_centre(PLUS_X).expect("the +x face");
        assert!((centre[0] - 0.3).abs() < 1e-12 && centre[1] == 0.0 && near(centre[2], H / 2.0));
        let s = stack_up(&[(0.1, 0.0001), (0.2, 0.0002), (0.05, 0.0002)]);
        assert!(near(s.nominal, 0.35) && near(s.worst, 0.0005) && near(s.rss, 0.0003));
    }

    /// Stage 063: the exact area of every supported finish against its faces added up by hand.
    #[test]
    fn finishes_evaluate_to_exact_areas() {
        let plain = evaluate(&[block()]).expect("a block");
        assert!(near(plain.area(), 2.0 * (L * W + L * H + W * H)));
        let r = 0.005;
        let filleted = evaluate(&[block(), Feature::Fillet { radius: r }]).expect("rounded");
        let section = L * W - (4.0 - PI) * r * r;
        let around = 2.0 * (L - 2.0 * r) + 2.0 * (W - 2.0 * r) + 2.0 * PI * r;
        assert!(near(filleted.area(), 2.0 * section + around * H));
        let d = 0.004;
        let chamfered = evaluate(&[block(), Feature::Chamfer { distance: d }]).expect("cut");
        let around = 2.0 * (L - 2.0 * d) + 2.0 * (W - 2.0 * d) + 4.0 * d * SQRT_2;
        assert!(near(
            chamfered.area(),
            2.0 * (L * W - 2.0 * d * d) + around * H
        ));
        // Shelled at 3 mm with sharp edges: the bottom, the rim, the outer and inner walls and
        // the cavity's floor.
        let t = 0.003;
        let shelled = evaluate(&[block(), Feature::Shell { thickness: t }]).expect("shelled");
        let (li, wi) = (L - 2.0 * t, W - 2.0 * t);
        let faces =
            L * W + (L * W - li * wi) + 2.0 * (L + W) * H + 2.0 * (li + wi) * (H - t) + li * wi;
        assert!(near(shelled.area(), faces));
        // Three holes of 10 mm through the 30 mm bar: each takes two discs and adds its wall.
        let holed = evaluate(&[
            block(),
            Feature::Pattern {
                count: 3,
                pitch: 0.05,
                diameter: 0.01,
            },
        ])
        .expect("holed");
        let disc = PI * 0.005 * 0.005;
        assert!(near(
            holed.area(),
            plain.area() + 3.0 * (PI * 0.01 * H - 2.0 * disc)
        ));
    }

    /// Completion check 1's failure: an independently specified invalid case is named.
    #[test]
    fn invalid_finishes_fail_with_their_measures() {
        let too_round = evaluate(&[block(), Feature::Fillet { radius: 0.03 }]);
        assert_eq!(
            too_round.map(|_| ()).map_err(|f| f.to_string()),
            Err("Feature 2 (fillet) failed: 30 mm must be under half the 50 mm section's narrower side, 25 mm".to_owned())
        );
        let thick = evaluate(&[block(), Feature::Shell { thickness: 0.03 }]);
        assert!(matches!(thick, Err(Failure { feature: 2, .. })));
        let overlapping = evaluate(&[
            block(),
            Feature::Pattern {
                count: 3,
                pitch: 0.01,
                diameter: 0.02,
            },
        ]);
        assert!(overlapping.is_err());
        let twice = evaluate(&[
            block(),
            Feature::Fillet { radius: 0.005 },
            Feature::Chamfer { distance: 0.002 },
        ]);
        assert!(matches!(twice, Err(Failure { feature: 3, .. })));
    }

    #[test]
    fn faces_are_traced_through_the_history() {
        let solid = evaluate(&[
            block(),
            Feature::Fillet { radius: 0.005 },
            Feature::Shell { thickness: 0.003 },
            Feature::Pattern {
                count: 2,
                pitch: 0.05,
                diameter: 0.01,
            },
        ])
        .expect("evaluated");
        assert_eq!(solid.correspondence(BOTTOM), Match::Exact(BOTTOM));
        assert_eq!(solid.correspondence(TOP), Match::Removed);
        assert_eq!(solid.correspondence(77), Match::Unknown);
        assert_eq!(solid.face_centre(TOP), None);
        assert_eq!(solid.face_centre(BOTTOM), Some([0.0, 0.0, 0.0]));
        assert!(solid.faces.contains(&201) && solid.faces.contains(&302));
        assert!(
            solid.centroid_height() < H / 2.0,
            "a shell lowers its centroid"
        );
    }

    /// Completion check 1 on the document: one finish edited, the mate's face exact, the
    /// relation unchanged; an invalid finish and a mate whose face goes are refused.
    #[test]
    fn a_finish_edit_keeps_its_mate_and_a_failure_changes_nothing() {
        let (mut doc, ids) = finished_mechanism();
        assert_eq!(doc.validate(), Ok(()));
        let edit = reshape(&doc, ids.arm, arm_shape(0.008)).expect("an 8 mm round");
        assert_eq!(edit.ops.len(), 1, "the shoulder's face did not move");
        assert_eq!(
            edit.mates,
            vec![("Shoulder".to_owned(), Match::Exact(BOTTOM))]
        );
        lince_scene::doc::apply_all(&mut doc, &edit.ops).expect("applies");
        assert_eq!(doc.placements[&ids.arm].shape, Some(arm_shape(0.008)));
        assert!(relation::residual(&doc, ids.arm) < relation::TOLERANCE);
        let before = doc.clone();
        let failed = reshape(&doc, ids.arm, arm_shape(0.03));
        assert!(matches!(
            failed,
            Err(Refused::Failed(Failure { feature: 2, .. }))
        ));
        let mut open_top = arm_shape(0.008);
        open_top.anchors[0].face = TOP;
        open_top.features.push(Feature::Shell { thickness: 0.003 });
        assert_eq!(
            reshape(&doc, ids.arm, open_top).map(|_| ()),
            Err(Refused::Unresolved {
                relation: "Shoulder".into(),
                found: Match::Removed
            })
        );
        assert_eq!(doc, before);
        // A sweep moves the bottom face's centre: the port follows and the arm is solved again.
        let mut longer = arm_shape(0.008);
        longer.features.push(Feature::Sweep { length: 0.1 });
        let edit = reshape(&doc, ids.arm, longer).expect("swept");
        assert!(edit.ops.iter().any(|op| matches!(op, DocOp::Relate { .. })));
    }
}
