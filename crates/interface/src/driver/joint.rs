//! The Constrained joint: the Laboratory's showcase of two parts assembled around a constrained
//! joint (Workspace stage 034; 11.T01a, D10.5, D11.6). Placed from the Laboratory's panel
//! ("Constrained joint") or the store.
//!
//! Its store holds fixture B41's small nonhuman chain (`lince_scene::doc::arm_mechanism`): a
//! base, an arm on the revolute "Shoulder" (a quarter turn either way) and a carriage held on
//! the arm's rail by three mates ("Rail", "Stop", "Key"). Its rows: the joint's coordinate,
//! permitted motion, limits and writer; each part's free motions and residual; the store's
//! revision; then
//!
//! - "Pose shoulder" (the degrees typed) and "Pose shoulder to its upper limit": one edit of the
//!   relations and the pose they solve to, on the shared least-squares core;
//! - "Reopen assembly": the store opened again from its folder;
//! - "Close a loop" (a carriage tied to the base), "Add an incompatible relation" (a second
//!   hinge whose limits do not hold together) and "Add one relation too many" (a pin on the
//!   carriage): each refused before acceptance with its diagnostic, the store unchanged.

use std::path::{Path, PathBuf};

use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::relation::{
    self, ArmMechanism, Diagnostic, Limits, Motion, Relation, SHOULDER_LIMITS, Writer,
};
use lince_scene::doc::{DocOp, Document, Pose};
use lince_scene::ids::SlotId;
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_workspace::model::StoreGroup;

use super::bench_castle::{self, Bench, Spec};
use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "workspace.joint";
pub const TITLE: &str = "Constrained joint";
pub const JOINTS: &str = "Constrained joint coordinates";
pub const PARTS: &str = "Constrained joint parts";
pub const STORE: &str = "Constrained joint store";
pub const CHECK: &str = "Constrained joint check";
pub const ANGLE: &str = "Shoulder angle (degrees)";
pub const POSE: &str = "Pose shoulder";
pub const LIMIT: &str = "Pose shoulder to its upper limit";
pub const REOPEN: &str = "Reopen assembly";
pub const LOOP: &str = "Close a loop";
pub const INCOMPATIBLE: &str = "Add an incompatible relation";
pub const TOO_MANY: &str = "Add one relation too many";
/// Said before a diagnostic: nothing was sent to the store.
pub const REFUSED: &str = "Refused before acceptance · ";

pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "Two parts assembled around a constrained joint, on the one store",
    size: [720., 620.],
    group: StoreGroup::Castles,
};

pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "workspace.joint.seeded",
    seed_ops: |_, _| Vec::<SceneOp>::new(),
};

static SPEC: Spec = Spec {
    folder: "workspace-joint",
    about: "A base, an arm on a revolute shoulder and a carriage held on the arm's rail by three mates. Each part's pose is solved from its relations on the shared least-squares core; edits go to the one store.",
    fields: &[(ANGLE, "45")],
    actions: &[&[POSE, LIMIT, REOPEN], &[LOOP, INCOMPATIBLE, TOO_MANY]],
    lines: &[JOINTS, PARTS, STORE],
    check: CHECK,
};

/// Declares item `item` as a Constrained joint; false for another kind.
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    _settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    bench_castle::declare::<Joint>(w, item, title, pid, &SPEC);
    true
}

/// The Laboratory's "Constrained joint": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices.push(std::sync::Arc::from(
            "The Constrained joint could not be placed here.",
        ));
    }
}

/// The mechanism's store and its parts.
pub(crate) struct Joint {
    dir: PathBuf,
    /// `None` only while it is reopened.
    store: Option<ModelStore>,
    /// What [`Joint::doc`] reads while the store is closed.
    empty: Document,
    ids: ArmMechanism,
    requests: u64,
}

/// The placement whose definition is named `name`.
fn named(doc: &Document, name: &str) -> Option<SlotId> {
    doc.placements
        .iter()
        .find(|(_, p)| {
            doc.definitions
                .get(&p.definition)
                .is_some_and(|d| &*d.name == name)
        })
        .map(|(slot, _)| *slot)
}

fn parts(doc: &Document) -> Result<ArmMechanism, String> {
    let find = |name: &str| named(doc, name).ok_or_else(|| format!("The store holds no {name}."));
    Ok(ArmMechanism {
        base: find("Base")?,
        arm: find("Arm")?,
        carriage: find("Carriage")?,
    })
}

impl Joint {
    fn doc(&self) -> &Document {
        self.store
            .as_ref()
            .map_or(&self.empty, ModelStore::document)
    }

    /// The log position the next edit takes.
    fn seq(&self) -> u64 {
        self.store.as_ref().map_or(0, ModelStore::next_seq)
    }

    /// Accepts `ops` as one edit.
    fn accept(&mut self, ops: Vec<DocOp>) -> Result<(), String> {
        self.requests = self.requests.saturating_add(1);
        let request = Text::from(format!("joint-{}-{}", self.seq(), self.requests));
        let store = self.store.as_mut().ok_or("The store is closed.")?;
        store
            .accept(&Edit {
                request,
                actor: None,
                ops,
            })
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn refused(&self, d: &Diagnostic) -> String {
        format!("{REFUSED}{}", d.describe(self.doc()))
    }

    /// Poses the shoulder to `radians`.
    fn pose(&mut self, radians: f64) -> String {
        let arm = self.ids.arm;
        match relation::pose(self.doc(), arm, "Shoulder", radians, Writer::Author) {
            Err(d) => self.refused(&d),
            Ok(ops) => match self.accept(ops) {
                Err(e) => format!("The store refused the pose: {e}"),
                Ok(()) => {
                    let at = self
                        .doc()
                        .frame(self.ids.carriage)
                        .map(|p| p.metres())
                        .unwrap_or_default();
                    let edge = if radians == SHOULDER_LIMITS.upper {
                        " (its upper limit)"
                    } else if radians == SHOULDER_LIMITS.lower {
                        " (its lower limit)"
                    } else {
                        ""
                    };
                    format!(
                        "Posed Shoulder to {}{edge} · the carriage stands at ({}, {}, {}) m",
                        relation::shown(Motion::Revolute, radians),
                        short(at[0]),
                        short(at[1]),
                        short(at[2])
                    )
                }
            },
        }
    }

    fn reopen(&mut self) -> String {
        let before = (
            self.doc().clone(),
            self.store.as_ref().map(ModelStore::revision),
        );
        // The directory's lock goes with the store: closed first, then opened again.
        self.store = None;
        match ModelStore::open_dir(&self.dir) {
            Err(e) => format!("The store could not be reopened: {e}"),
            Ok((store, _)) => {
                let revision = store.revision();
                self.store = Some(store);
                match parts(self.doc()) {
                    Err(e) => e,
                    Ok(ids) => {
                        self.ids = ids;
                        let same = before.0 == *self.doc() && before.1 == Some(revision);
                        let shoulder = shoulder(self.doc(), ids.arm)
                            .map(|r| relation::shown(r.motion, r.value))
                            .unwrap_or_default();
                        format!(
                            "Reopened from the store: Shoulder at {shoulder} · {}",
                            if same {
                                "the same revision and poses"
                            } else {
                                "the reopened document differs"
                            }
                        )
                    }
                }
            }
        }
    }

    /// Proposes `relation` on the part in `slot`: refused with its diagnostic, or accepted.
    fn propose(&mut self, slot: SlotId, relation: Relation) -> String {
        match relation::add(self.doc(), slot, relation) {
            Err(d) => self.refused(&d),
            Ok(ops) => match self.accept(ops) {
                Ok(()) => "Accepted the relation.".to_owned(),
                Err(e) => format!("The store refused the relation: {e}"),
            },
        }
    }
}

fn shoulder(doc: &Document, arm: SlotId) -> Option<&Relation> {
    doc.placements
        .get(&arm)?
        .relations
        .iter()
        .find(|r| &*r.name == "Shoulder")
}

/// A length in metres, at most four decimals.
fn short(v: f64) -> String {
    let text = format!("{v:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

impl Bench for Joint {
    fn open(dir: &Path) -> Result<Joint, String> {
        let store = match ModelStore::open_dir(dir) {
            Ok((store, _)) => store,
            Err(_) => ModelStore::create_dir(dir, relation::arm_mechanism().0)
                .map_err(|e| e.to_string())?,
        };
        let ids = parts(store.document())?;
        Ok(Joint {
            dir: dir.to_path_buf(),
            store: Some(store),
            empty: Document::new(),
            ids,
            requests: 0,
        })
    }

    fn act(&mut self, action: &str, fields: &[String]) -> String {
        let ids = self.ids;
        match action {
            POSE => match fields.first().map(|t| t.trim().parse::<f64>()) {
                Some(Ok(degrees)) if degrees.is_finite() => self.pose(degrees.to_radians()),
                _ => "Enter the shoulder's angle in degrees.".to_owned(),
            },
            LIMIT => self.pose(SHOULDER_LIMITS.upper),
            REOPEN => self.reopen(),
            LOOP => self.propose(
                ids.carriage,
                relation::relation(
                    "Tie",
                    ids.base,
                    Motion::Coincident,
                    Pose::IDENTITY,
                    Pose::IDENTITY,
                ),
            ),
            INCOMPATIBLE => self.propose(
                ids.arm,
                Relation {
                    limits: Some(Limits {
                        lower: 0.5,
                        upper: -0.5,
                    }),
                    ..relation::relation(
                        "Hinge 2",
                        ids.base,
                        Motion::Revolute,
                        Pose::IDENTITY,
                        Pose::IDENTITY,
                    )
                },
            ),
            TOO_MANY => self.propose(
                ids.carriage,
                relation::relation(
                    "Pin",
                    ids.arm,
                    Motion::Coincident,
                    Pose::IDENTITY,
                    relation::rail_frame(),
                ),
            ),
            _ => format!("No action {action}."),
        }
    }

    fn lines(&self) -> Vec<String> {
        let doc = self.doc();
        let joints = relation::joints(doc)
            .into_iter()
            .map(|(_, r)| {
                let limits = r.limits.map_or_else(
                    || "no limits".to_owned(),
                    |l| {
                        format!(
                            "{} to {}",
                            relation::shown(r.motion, l.lower),
                            relation::shown(r.motion, l.upper)
                        )
                    },
                );
                format!(
                    "{} · {}: {} · at {} · limits {limits} · written by {}",
                    r.name,
                    r.motion.name(),
                    r.motion.permits(),
                    relation::shown(r.motion, r.value),
                    r.writer.name()
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let parts = [self.ids.base, self.ids.arm, self.ids.carriage]
            .into_iter()
            .map(|slot| {
                let held = doc.placements.get(&slot).map_or(0, |p| p.relations.len());
                format!(
                    "{}: {held} relation{}, {} free motions",
                    relation::part_name(doc, slot),
                    if held == 1 { "" } else { "s" },
                    relation::freedom(doc, slot)
                )
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let worst = [self.ids.arm, self.ids.carriage]
            .into_iter()
            .map(|slot| relation::residual(doc, slot))
            .fold(0.0, f64::max);
        let held = if worst <= relation::TOLERANCE {
            "every relation holds"
        } else {
            "a relation does not hold"
        };
        vec![
            joints,
            format!("{parts} · {held}"),
            self.store.as_ref().map_or_else(
                || "The store is closed.".to_owned(),
                |s| {
                    format!(
                        "Revision {} · {} edits in the log",
                        s.revision(),
                        s.next_seq()
                    )
                },
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench() -> (tempfile::TempDir, Joint) {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let joint = Joint::open(dir.path()).expect("opened");
        (dir, joint)
    }

    /// Completion check 1: posed to its upper limit, the shoulder stays there when the assembly
    /// is reopened; a loop and an incompatible relation are named before acceptance.
    #[test]
    fn the_shoulder_posed_to_its_limit_reopens_there() {
        let (_dir, mut joint) = bench();
        assert!(joint.lines()[0].starts_with(
            "Shoulder · revolute: turns about the port's z axis by its coordinate · at 0° · limits -90° to 90° · written by the author"
        ));
        assert_eq!(
            joint.act(LIMIT, &[]),
            "Posed Shoulder to 90° (its upper limit) · the carriage stands at (0, 0.2, 0.1) m"
        );
        assert_eq!(
            joint.act(REOPEN, &[]),
            "Reopened from the store: Shoulder at 90° · the same revision and poses"
        );
        assert!(joint.lines()[0].contains("at 90°"));
        assert!(joint.lines()[1].ends_with("every relation holds"));
        assert_eq!(
            joint.act(POSE, &["120".into()]),
            "Refused before acceptance · Outside its limits: Shoulder on Arm takes -90° to 90°, not 120°."
        );
        let seq = joint.seq();
        assert_eq!(
            joint.act(LOOP, &[]),
            "Refused before acceptance · Unsupported loop: Tie on Carriage closes Carriage → Arm → Base → Carriage."
        );
        assert_eq!(
            joint.act(INCOMPATIBLE, &[]),
            "Refused before acceptance · Incompatible relation: Hinge 2 on Arm: its lower limit is above its upper."
        );
        assert_eq!(joint.seq(), seq, "nothing reached the store");
    }

    /// Completion check 2: one relation too many names the smallest conflicting set.
    #[test]
    fn one_relation_too_many_names_the_smallest_set() {
        let (_dir, mut joint) = bench();
        assert_eq!(
            joint.act(TOO_MANY, &[]),
            "Refused before acceptance · Over-constrained: Rail, Pin on Carriage repeat 2 equations; the smallest conflicting set of its 4 relations."
        );
        assert!(joint.lines()[1].contains("Carriage: 3 relations, 0 free motions"));
        assert_eq!(
            joint.act(POSE, &["-30".into()]).split(" · ").next(),
            Some("Posed Shoulder to -30°")
        );
    }
}
