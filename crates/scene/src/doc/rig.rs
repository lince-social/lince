use std::fmt;

use super::relation::{self, MAX_TRAVEL, MAX_TURN, Motion, Relation, Writer, joint_pose};
use super::{
    Coordinate, Definition, DefinitionKind, DocOp, Document, Placement, Pose, Rotation,
    from_degrees, multiply, normalized, rotate,
};
use crate::ids::{ObjectId, RevisionId, SlotId};
use crate::lsq::{self, Options, Residuals};
use crate::model::Text;

pub const MAX_LINKS: usize = 16;
pub const REACH_TOLERANCE: f64 = 1e-6;

#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    pub links: Vec<SlotId>,
    pub joints: Vec<Relation>,
    pub effector: [f64; 3],
    pub root: Option<SlotId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RigError {
    NoJoint(SlotId),
    TooLong,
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

fn base(doc: &Document, chain: &Chain) -> Pose {
    chain
        .root
        .and_then(|r| doc.frame(r).ok())
        .unwrap_or(Pose::IDENTITY)
}

pub fn values(chain: &Chain) -> Vec<f64> {
    chain.joints.iter().map(|j| j.value).collect()
}

pub fn reference(chain: &Chain) -> Vec<f64> {
    vec![0.0; chain.joints.len()]
}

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

pub fn effector(doc: &Document, chain: &Chain, values: &[f64]) -> [f64; 3] {
    effector_from(&base(doc, chain), chain, values)
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Solve {
    pub values: Vec<f64>,
    pub residual: f64,
    pub iterations: usize,
    pub reached: bool,
    pub closed_form: bool,
    pub within_limits: bool,
}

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

pub fn two_bone(doc: &Document, chain: &Chain, target: [f64; 3]) -> Result<Solve, RigError> {
    let [first, second] = chain.joints.as_slice() else {
        return Err(RigError::NotTwoBone);
    };
    if first.motion != Motion::Revolute || second.motion != Motion::Revolute {
        return Err(RigError::NotTwoBone);
    }
    let base = base(doc, chain);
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
        let stretched = [wrap(heading - phi1), wrap(-phi2)];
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwingTwist {
    pub axis: [f64; 3],
    pub swing: f64,
    pub twist: relation::Limits,
}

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
    pub fn holds(&self, q: Rotation) -> bool {
        let (swing, twist) = swing_twist(q, self.axis);
        swing <= self.swing && self.twist.holds(twist)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Posable {
    pub copies: [SlotId; 2],
    pub upper_arm: SlotId,
    pub forearm: SlotId,
    pub crane: SlotId,
    pub mast: SlotId,
    pub boom: SlotId,
    pub jib: SlotId,
    pub extension: SlotId,
}

pub const HAND: [f64; 3] = [0.25, 0.0, 0.0];
pub const TIP: [f64; 3] = [0.0, 0.0, 0.1];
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

pub fn posable_models() -> (Document, Posable) {
    let (mut doc, copies) = super::character::starter_character();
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
        let crane = chain(&doc, ids.extension, TIP).expect("the crane");
        assert_eq!(two_bone(&doc, &crane, target), Err(RigError::NotTwoBone));
    }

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
