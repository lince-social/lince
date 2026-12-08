//! Articulated models posed forward or by an end effector (Workspace 11.T06, D11.2, D11.4,
//! D10.5, stage 037).
//!
//! An articulated model is an assembly of stage 034: parts (stable links) held each by one joint
//! ([`super::relation`]) to its frame parent, with typed coordinates and limits. A [`Chain`] is
//! the links from a part up to the first that holds no joint (the model's root), and a point on
//! the last link (the end effector).
//!
//! - **Forward posing** sets one joint's coordinate: [`super::relation::pose`].
//! - **Two bones** ([`two_bone`]): two revolute joints about parallel axes, the effector in their
//!   plane, are posed in one closed-form step (the law of cosines), the elbow solution chosen
//!   within the limits and nearest the current one.
//! - **Longer chains** ([`reach`]): damped least squares on the shared least-squares core
//!   ([`crate::lsq`]) with every coordinate clamped to its limits after each step, so the chain
//!   respects its limits on the way, not only at the end.
//! - **Unreachable**: a target past the chain's reach, out of its plane or behind its limits gives
//!   [`Solve::reached`] false with the distance left; nothing is written, so the accepted pose
//!   stays (11.T06: a recoverable accepted pose on a failed solve).
//! - **Reference pose**: every coordinate at its reference value ([`reference`]: zero, the pose
//!   the model was authored in).
//! - **Swing and twist** (D11.4): [`swing_twist`] splits a turn into a twist about an axis and the
//!   swing of that axis, for limits of the [`SwingTwist`] form on ball-like joints.
//!
//! A posed chain becomes ordinary ops ([`ops`]): per link whose coordinate changed, one `Relate`
//! (the joint's new coordinate and its writer) and one `Move` (the pose the joint gives), so the
//! one store saves, reopens and undoes it as any other edit.

use std::fmt;

use super::relation::{self, MAX_TRAVEL, MAX_TURN, Motion, Relation, Writer, joint_pose};
use super::{
    Coordinate, Definition, DefinitionKind, DocOp, Document, Placement, Pose, Rotation,
    from_degrees, multiply, normalized, rotate,
};
use crate::ids::{ObjectId, RevisionId, SlotId};
use crate::lsq::{self, Options, Residuals};
use crate::model::Text;

/// The most links a chain holds.
pub const MAX_LINKS: usize = 16;
/// How near its target an end effector counts as there, frame units.
pub const REACH_TOLERANCE: f64 = 1e-6;

/// The links of a chain, root first, and its end effector.
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    pub links: Vec<SlotId>,
    /// Each link's joint, as the document held it.
    pub joints: Vec<Relation>,
    /// The end effector: a point in the last link's frame.
    pub effector: [f64; 3],
    /// The part the first link hangs from (`None`: the document's root).
    pub root: Option<SlotId>,
}

/// Why a chain cannot be read or posed this way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RigError {
    /// The part holds no single joint.
    NoJoint(SlotId),
    /// More than [`MAX_LINKS`] links.
    TooLong,
    /// Not two revolute joints about parallel axes with the effector in their plane.
    NotTwoBone,
}

impl fmt::Display for RigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RigError::NoJoint(slot) => write!(f, "{slot} holds no single joint"),
            RigError::TooLong => f.write_str("a chain holds at most 16 links"),
            RigError::NotTwoBone => f.write_str(
                "not two revolute joints about parallel axes with the effector in their plane",
            ),
        }
    }
}

impl std::error::Error for RigError {}

/// The chain ending at the part in `end`: its frame parents up while each holds exactly one
/// relation and it is a joint.
pub fn chain(doc: &Document, end: SlotId, effector: [f64; 3]) -> Result<Chain, RigError> {
    let mut links = Vec::new();
    let mut joints = Vec::new();
    let mut at = Some(end);
    while let Some(slot) = at {
        let Some(placement) = doc.placements.get(&slot) else {
            break;
        };
        let Some(joint) = placement
            .relations
            .first()
            .filter(|r| placement.relations.len() == 1 && r.motion.is_joint())
        else {
            break;
        };
        if links.len() >= MAX_LINKS {
            return Err(RigError::TooLong);
        }
        links.push(slot);
        joints.push(joint.clone());
        at = placement.parent;
    }
    links.reverse();
    joints.reverse();
    let first = *links.first().ok_or(RigError::NoJoint(end))?;
    Ok(Chain {
        root: doc.placements.get(&first).and_then(|p| p.parent),
        links,
        joints,
        effector,
    })
}

/// The frame the chain hangs from, in the document's root frame.
fn base(doc: &Document, chain: &Chain) -> Pose {
    chain
        .root
        .and_then(|r| doc.frame(r).ok())
        .unwrap_or(Pose::IDENTITY)
}

/// The chain's coordinates as the document holds them.
pub fn values(chain: &Chain) -> Vec<f64> {
    chain.joints.iter().map(|j| j.value).collect()
}

/// The reference pose: every coordinate at zero, as the model was authored.
pub fn reference(chain: &Chain) -> Vec<f64> {
    vec![0.0; chain.joints.len()]
}

/// Each coordinate's bounds: its limits, else the widest supported range.
pub fn bounds(chain: &Chain) -> Vec<(f64, f64)> {
    chain
        .joints
        .iter()
        .map(|j| match j.limits {
            Some(l) => (l.lower, l.upper),
            None if j.motion.is_angular() => (-MAX_TURN, MAX_TURN),
            None => (-MAX_TRAVEL, MAX_TRAVEL),
        })
        .collect()
}

/// Whether every coordinate of `values` lies within its bounds.
pub fn within(chain: &Chain, values: &[f64]) -> bool {
    bounds(chain)
        .iter()
        .zip(values)
        .all(|((lower, upper), v)| (*lower..=*upper).contains(v))
}

fn effector_from(base: &Pose, chain: &Chain, values: &[f64]) -> [f64; 3] {
    let mut pose = *base;
    for (joint, value) in chain.joints.iter().zip(values) {
        pose = pose.compose(&joint_pose(joint, *value));
    }
    pose.apply(chain.effector)
}

/// Where the end effector stands, in the document's root frame, with the chain at `values`.
pub fn effector(doc: &Document, chain: &Chain, values: &[f64]) -> [f64; 3] {
    effector_from(&base(doc, chain), chain, values)
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// What a pose solve reached.
#[derive(Clone, Debug, PartialEq)]
pub struct Solve {
    /// The coordinates reached (the current ones when nothing better was found).
    pub values: Vec<f64>,
    /// How far the end effector stays from the target.
    pub residual: f64,
    /// Steps taken: one for the closed form.
    pub iterations: usize,
    pub reached: bool,
    pub closed_form: bool,
    /// Every iterate lay within the joint limits.
    pub within_limits: bool,
}

/// The end effector's error as residuals of the chain's coordinates.
struct Reach<'a> {
    base: Pose,
    chain: &'a Chain,
    target: [f64; 3],
}

impl Residuals for Reach<'_> {
    fn variables(&self) -> usize {
        self.chain.joints.len()
    }

    fn equations(&self) -> usize {
        3
    }

    fn residuals(&self, x: &[f64], out: &mut [f64]) {
        let at = effector_from(&self.base, self.chain, x);
        for (o, (a, t)) in out.iter_mut().zip(at.iter().zip(self.target)) {
            *o = a - t;
        }
    }
}

/// Damped least squares from the chain's current coordinates toward `target` (in the root
/// frame), every step clamped to the joint limits.
pub fn reach(doc: &Document, chain: &Chain, target: [f64; 3]) -> Solve {
    let problem = Reach {
        base: base(doc, chain),
        chain,
        target,
    };
    let limits = bounds(chain);
    let mut within_limits = true;
    let options = Options {
        iterations: 200,
        tolerance: REACH_TOLERANCE * 1e-3,
        ..Options::DEFAULT
    };
    let solved = lsq::solve_traced(
        &problem,
        values(chain),
        &limits,
        &options,
        &mut |x: &[f64]| {
            within_limits &= limits
                .iter()
                .zip(x)
                .all(|((lower, upper), v)| (*lower..=*upper).contains(v));
        },
    );
    let residual = distance(effector_from(&problem.base, chain, &solved.x), target);
    Solve {
        reached: residual <= REACH_TOLERANCE,
        values: solved.x,
        residual,
        iterations: solved.iterations,
        closed_form: false,
        within_limits,
    }
}

fn planar(v: [f64; 3]) -> f64 {
    v[0].hypot(v[1])
}

/// The two-bone limb's pose for `target` in one closed-form step: the law of cosines in the
/// plane of the first joint, both elbow solutions tried and the one within the limits nearest
/// the current coordinates kept.
pub fn two_bone(doc: &Document, chain: &Chain, target: [f64; 3]) -> Result<Solve, RigError> {
    let [first, second] = chain.joints.as_slice() else {
        return Err(RigError::NotTwoBone);
    };
    if first.motion != Motion::Revolute || second.motion != Motion::Revolute {
        return Err(RigError::NotTwoBone);
    }
    let base = base(doc, chain);
    // The first joint's frame: everything is read in it.
    let frame = base.compose(&first.base);
    let into = relation::inverted(&frame);
    let link = base.compose(&joint_pose(first, 0.0));
    let elbow = into.compose(&link.compose(&second.base));
    let axis = rotate(elbow.rotation, [0.0, 0.0, 1.0]);
    let p2 = elbow.metres();
    let pe = into.apply(effector_from(&base, chain, &[0.0, 0.0]));
    let flat = 1e-9;
    if p2[2].abs() > flat || pe[2].abs() > flat || (axis[2] - 1.0).abs() > flat {
        return Err(RigError::NotTwoBone);
    }
    let (l1, phi1) = (planar(p2), p2[1].atan2(p2[0]));
    let v = [pe[0] - p2[0], pe[1] - p2[1], 0.0];
    let l2 = planar(v);
    if l1 < flat || l2 < flat {
        return Err(RigError::NotTwoBone);
    }
    let phi2 = v[1].atan2(v[0]) - phi1;
    let t = into.apply(target);
    let current = values(chain);
    let unreached = |residual: f64| Solve {
        values: current.clone(),
        residual,
        iterations: 1,
        reached: false,
        closed_form: true,
        within_limits: true,
    };
    if t[2].abs() > REACH_TOLERANCE {
        return Ok(unreached(t[2].abs()));
    }
    let d = planar(t);
    let (outer, inner) = (l1 + l2, (l1 - l2).abs());
    if d > outer + REACH_TOLERANCE {
        return Ok(unreached(d - outer));
    }
    if d < inner - REACH_TOLERANCE {
        return Ok(unreached(inner - d));
    }
    let cosine = ((d * d - l1 * l1 - l2 * l2) / (2.0 * l1 * l2)).clamp(-1.0, 1.0);
    let bend = cosine.acos();
    let heading = t[1].atan2(t[0]);
    let wrap = |a: f64| {
        let w = a - std::f64::consts::TAU * (a / std::f64::consts::TAU).round();
        if w <= -std::f64::consts::PI {
            w + std::f64::consts::TAU
        } else {
            w
        }
    };
    let mut best: Option<(f64, Vec<f64>)> = None;
    for a2 in [bend, -bend] {
        let a1 = heading - (l2 * a2.sin()).atan2(l1 + l2 * a2.cos());
        let q = vec![wrap(a1 - phi1), wrap(a2 - phi2)];
        if !within(chain, &q) {
            continue;
        }
        let change: f64 = q.iter().zip(&current).map(|(a, b)| (a - b).abs()).sum();
        if best.as_ref().is_none_or(|(c, _)| change < *c) {
            best = Some((change, q));
        }
    }
    let Some((_, q)) = best else {
        // Both elbow solutions lie behind the limits.
        let stretched = vec![wrap(heading - phi1), wrap(-phi2)];
        let clamped: Vec<f64> = stretched
            .iter()
            .zip(bounds(chain))
            .map(|(v, (lower, upper))| v.clamp(lower, upper))
            .collect();
        return Ok(unreached(distance(
            effector_from(&base, chain, &clamped),
            target,
        )));
    };
    let residual = distance(effector_from(&base, chain, &q), target);
    Ok(Solve {
        reached: residual <= REACH_TOLERANCE,
        values: q,
        residual,
        iterations: 1,
        closed_form: true,
        within_limits: true,
    })
}

/// The ops that put the chain at `values`, each changed joint written by `writer`: per link one
/// `Relate` and one `Move` to the pose its joint gives.
pub fn ops(doc: &Document, chain: &Chain, values: &[f64], writer: Writer) -> Vec<DocOp> {
    let mut out = Vec::new();
    for ((slot, joint), value) in chain.links.iter().zip(&chain.joints).zip(values) {
        let Some(placement) = doc.placements.get(slot) else {
            continue;
        };
        if joint.value == *value {
            continue;
        }
        let moved = Relation {
            value: *value,
            writer,
            ..joint.clone()
        };
        let pose = joint_pose(&moved, *value);
        out.push(DocOp::Relate {
            slot: *slot,
            from: placement.relations.clone(),
            to: vec![moved],
        });
        if pose != placement.pose {
            out.push(DocOp::Move {
                slot: *slot,
                from: placement.pose,
                to: pose,
            });
        }
    }
    out
}

/// A ball-like joint's limits as a swing and a twist (D11.4): the axis may swing at most
/// `swing` radians from where it rests, and turn about itself within `twist`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwingTwist {
    pub axis: [f64; 3],
    pub swing: f64,
    pub twist: relation::Limits,
}

/// Splits the turn `q` into a twist about `axis` (a unit vector) and the swing that follows it:
/// `q = swing · twist`. Gives the swing's angle (0 to π) and the twist's (−π to π).
pub fn swing_twist(q: Rotation, axis: [f64; 3]) -> (f64, f64) {
    let q = normalized(q);
    let along = q[0] * axis[0] + q[1] * axis[1] + q[2] * axis[2];
    let twist = normalized([axis[0] * along, axis[1] * along, axis[2] * along, q[3]]);
    let inverse = [-twist[0], -twist[1], -twist[2], twist[3]];
    let swing = multiply(q, inverse);
    let twist_angle = {
        let a =
            2.0 * (twist[0] * axis[0] + twist[1] * axis[1] + twist[2] * axis[2]).atan2(twist[3]);
        if a > std::f64::consts::PI {
            a - std::f64::consts::TAU
        } else if a <= -std::f64::consts::PI {
            a + std::f64::consts::TAU
        } else {
            a
        }
    };
    (2.0 * swing[3].abs().clamp(0.0, 1.0).acos(), twist_angle)
}

impl SwingTwist {
    /// Whether the turn `q` lies within these limits.
    pub fn holds(&self, q: Rotation) -> bool {
        let (swing, twist) = swing_twist(q, self.axis);
        swing <= self.swing && self.twist.holds(twist)
    }
}

/// The identities of the two posable fixtures: B41's supplied character given an arm (stage
/// 036's starter character, its first copy) and the differently structured mechanism, a crane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Posable {
    /// The character's copies (stage 036).
    pub copies: [SlotId; 2],
    pub upper_arm: SlotId,
    pub forearm: SlotId,
    pub crane: SlotId,
    pub mast: SlotId,
    pub boom: SlotId,
    pub jib: SlotId,
    pub extension: SlotId,
}

/// The hand: the end effector on the forearm.
pub const HAND: [f64; 3] = [0.25, 0.0, 0.0];
/// The crane's tip: the end effector on its extension (along the extension's z).
pub const TIP: [f64; 3] = [0.0, 0.0, 0.1];
/// Where the crane stands, metres along x.
pub const CRANE_AT: f64 = 2.0;

fn part(name: &str) -> Definition {
    Definition {
        part: ObjectId::generate(),
        name: Text::from(name),
        kind: DefinitionKind::Part,
        source: None,
        requires: Vec::new(),
        local_only: false,
        slots: std::collections::BTreeMap::new(),
    }
}

fn metres(x: f64, y: f64, z: f64) -> Pose {
    Pose::at([x, y, z].map(Coordinate::binary))
}

fn degrees(lower: f64, upper: f64) -> relation::Limits {
    relation::Limits {
        lower: lower.to_radians(),
        upper: upper.to_radians(),
    }
}

/// Places a link `name` held to `parent` by the joint `joint` (its pose the joint's at zero).
fn link(doc: &mut Document, name: &str, parent: SlotId, joint: Relation) -> SlotId {
    let key = RevisionId::generate();
    doc.definitions.insert(key, part(name));
    let slot = SlotId::generate();
    let pose = joint_pose(&joint, joint.value);
    doc.placements.insert(
        slot,
        Placement {
            parent: Some(parent),
            relations: vec![joint],
            ..Placement::new(key, pose)
        },
    );
    slot
}

fn joint(
    name: &str,
    with: SlotId,
    motion: Motion,
    base: Pose,
    limits: relation::Limits,
) -> Relation {
    Relation {
        limits: Some(limits),
        ..relation::relation(name, with, motion, Pose::IDENTITY, base)
    }
}

/// Stage 036's supplied character placed twice, its first copy given a two-bone arm ("Upper
/// arm" on the revolute "Shoulder", "Forearm" on the revolute "Elbow", both turning about the
/// character's y axis so the arm swings in its xz plane; the hand 25 cm along the forearm), and
/// a crane two metres away: "Mast" on "Slew" (about the vertical), "Boom" on "Luff", "Jib" on
/// "Knuckle" (both about the mast's y axis) and "Extension" on the prismatic "Telescope" along
/// the jib, its tip 10 cm on. Every coordinate starts at zero, the reference pose.
pub fn posable_models() -> (Document, Posable) {
    let (mut doc, copies) = super::character::starter_character();
    // Turned so that a joint's z axis is the parent's y: a quarter turn about x.
    let about_y = from_degrees([-90.0, 0.0, 0.0]);
    let shoulder = joint(
        "Shoulder",
        copies[0],
        Motion::Revolute,
        metres(0.0, 0.2, 1.4).turned_to(about_y),
        degrees(-90.0, 170.0),
    );
    let upper_arm = link(&mut doc, "Upper arm", copies[0], shoulder);
    let elbow = joint(
        "Elbow",
        upper_arm,
        Motion::Revolute,
        metres(0.3, 0.0, 0.0),
        degrees(0.0, 150.0),
    );
    let forearm = link(&mut doc, "Forearm", upper_arm, elbow);

    let crane_key = RevisionId::generate();
    doc.definitions.insert(crane_key, part("Crane base"));
    let crane = SlotId::generate();
    doc.placements
        .insert(crane, Placement::new(crane_key, metres(CRANE_AT, 0.0, 0.0)));
    let slew = joint(
        "Slew",
        crane,
        Motion::Revolute,
        metres(0.0, 0.0, 0.5),
        degrees(-90.0, 90.0),
    );
    let mast = link(&mut doc, "Mast", crane, slew);
    let luff = joint(
        "Luff",
        mast,
        Motion::Revolute,
        metres(0.0, 0.0, 0.3).turned_to(about_y),
        degrees(-80.0, 30.0),
    );
    let boom = link(&mut doc, "Boom", mast, luff);
    let knuckle = joint(
        "Knuckle",
        boom,
        Motion::Revolute,
        metres(0.6, 0.0, 0.0),
        degrees(-100.0, 100.0),
    );
    let jib = link(&mut doc, "Jib", boom, knuckle);
    let telescope = joint(
        "Telescope",
        jib,
        Motion::Prismatic,
        metres(0.4, 0.0, 0.0).turned_to(from_degrees([0.0, 90.0, 0.0])),
        relation::Limits {
            lower: 0.0,
            upper: 0.3,
        },
    );
    let extension = link(&mut doc, "Extension", jib, telescope);
    (
        doc,
        Posable {
            copies,
            upper_arm,
            forearm,
            crane,
            mast,
            boom,
            jib,
            extension,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{apply_all, inverses};

    fn near(a: [f64; 3], b: [f64; 3], tolerance: f64) -> bool {
        distance(a, b) <= tolerance
    }

    #[test]
    fn the_fixtures_are_valid_chains_at_their_reference_pose() {
        let (doc, ids) = posable_models();
        assert_eq!(doc.validate(), Ok(()));
        let arm = chain(&doc, ids.forearm, HAND).expect("the arm");
        assert_eq!(arm.links, vec![ids.upper_arm, ids.forearm]);
        assert_eq!(arm.root, Some(ids.copies[0]));
        let crane = chain(&doc, ids.extension, TIP).expect("the crane");
        assert_eq!(crane.links.len(), 4);
        assert_eq!(values(&crane), reference(&crane));
        for slot in [
            ids.upper_arm,
            ids.forearm,
            ids.mast,
            ids.boom,
            ids.jib,
            ids.extension,
        ] {
            assert!(relation::residual(&doc, slot) < relation::TOLERANCE);
        }
        // The hand hangs 55 cm out along x from the shoulder; the tip 1 m out at 80 cm high.
        assert!(near(
            effector(&doc, &arm, &[0.0, 0.0]),
            [0.55, 0.2, 1.4],
            1e-9
        ));
        assert!(near(
            effector(&doc, &crane, &[0.0; 4]),
            [CRANE_AT + 1.1, 0.0, 0.8],
            1e-9
        ));
        assert_eq!(
            chain(&doc, ids.crane, TIP),
            Err(RigError::NoJoint(ids.crane))
        );
    }

    /// Completion check 2: the two-bone limb reaches its target in one closed-form step.
    #[test]
    fn a_two_bone_limb_reaches_in_one_closed_form_step() {
        let (doc, ids) = posable_models();
        let arm = chain(&doc, ids.forearm, HAND).expect("the arm");
        let goal = [(-30f64).to_radians(), 60f64.to_radians()];
        let target = effector(&doc, &arm, &goal);
        let s = two_bone(&doc, &arm, target).expect("a two-bone limb");
        assert!(s.reached && s.closed_form, "{s:?}");
        assert_eq!(s.iterations, 1);
        assert!(
            s.values.iter().zip(goal).all(|(a, b)| (a - b).abs() < 1e-9),
            "{s:?}"
        );
        assert!(within(&arm, &s.values));
        // The crane is not a two-bone limb.
        let crane = chain(&doc, ids.extension, TIP).expect("the crane");
        assert_eq!(two_bone(&doc, &crane, target), Err(RigError::NotTwoBone));
    }

    /// Completion check 2: a longer chain respects every joint limit on the way, reachable or
    /// not.
    #[test]
    fn a_longer_chain_respects_every_limit_on_the_way() {
        let (doc, ids) = posable_models();
        let crane = chain(&doc, ids.extension, TIP).expect("the crane");
        let goal = [
            20f64.to_radians(),
            (-15f64).to_radians(),
            25f64.to_radians(),
            0.05,
        ];
        let target = effector(&doc, &crane, &goal);
        let s = reach(&doc, &crane, target);
        assert!(s.reached && !s.closed_form, "{s:?}");
        assert!(s.within_limits);
        assert!(near(
            effector(&doc, &crane, &s.values),
            target,
            REACH_TOLERANCE
        ));
        let far = [CRANE_AT + 5.0, 0.0, 0.8];
        let s = reach(&doc, &crane, far);
        assert!(!s.reached, "{s:?}");
        assert!(s.within_limits && within(&crane, &s.values));
        assert!(s.residual > 3.0);
    }

    /// Completion check 1 on each fixture: a supported pose, an unreachable one (nothing written),
    /// then undo back to the previous configuration.
    #[test]
    fn a_supported_pose_an_unreachable_one_and_undo_on_each_fixture() {
        let (mut doc, ids) = posable_models();
        let before = doc.clone();
        let arm = chain(&doc, ids.forearm, HAND).expect("the arm");
        let crane = chain(&doc, ids.extension, TIP).expect("the crane");

        let hand = effector(&doc, &arm, &[0.5, 1.0]);
        let s = two_bone(&doc, &arm, hand).expect("two bones");
        assert!(s.reached);
        let posed = ops(&doc, &arm, &s.values, Writer::Rig);
        let undo_arm = inverses(&posed);
        apply_all(&mut doc, &posed).expect("posed");
        let arm = chain(&doc, ids.forearm, HAND).expect("the arm");
        assert!(near(effector(&doc, &arm, &values(&arm)), hand, 1e-9));
        assert!(arm.joints.iter().all(|j| j.writer == Writer::Rig));
        let unreachable = two_bone(&doc, &arm, [3.0, 0.2, 1.4]).expect("two bones");
        assert!(!unreachable.reached);
        assert_eq!(unreachable.values, values(&arm), "the accepted pose stays");

        let tip = effector(&doc, &crane, &[0.3, -0.2, 0.4, 0.1]);
        let s = reach(&doc, &crane, tip);
        assert!(s.reached, "{s:?}");
        let posed = ops(&doc, &crane, &s.values, Writer::Rig);
        let undo_crane = inverses(&posed);
        apply_all(&mut doc, &posed).expect("posed");
        let crane = chain(&doc, ids.extension, TIP).expect("the crane");
        assert!(!reach(&doc, &crane, [CRANE_AT, 9.0, 0.0]).reached);

        apply_all(&mut doc, &undo_crane).expect("undone");
        apply_all(&mut doc, &undo_arm).expect("undone");
        assert_eq!(doc, before, "the previous configuration, exactly");
    }

    #[test]
    fn swing_and_twist_split_a_turn() {
        let z = [0.0, 0.0, 1.0];
        let (swing, twist) = swing_twist(from_degrees([0.0, 0.0, 30.0]), z);
        assert!(swing.abs() < 1e-12 && (twist - 30f64.to_radians()).abs() < 1e-12);
        let (swing, twist) = swing_twist(from_degrees([40.0, 0.0, 0.0]), z);
        assert!((swing - 40f64.to_radians()).abs() < 1e-12 && twist.abs() < 1e-12);
        let limits = SwingTwist {
            axis: z,
            swing: 45f64.to_radians(),
            twist: degrees(-20.0, 20.0),
        };
        assert!(limits.holds(from_degrees([30.0, 0.0, 10.0])));
        assert!(!limits.holds(from_degrees([0.0, 0.0, 30.0])));
        assert!(!limits.holds(from_degrees([60.0, 0.0, 0.0])));
    }
}
