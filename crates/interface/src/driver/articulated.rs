//! The Articulated pose: the Laboratory's showcase of posing an articulated model (Workspace
//! stage 037; 11.T06, D11.2, D11.4, D10.5). Placed from the Laboratory's panel ("Articulated
//! pose") or the store.
//!
//! Its store holds `lince_scene::doc::rig::posable_models`: stage 036's supplied character with a
//! two-bone arm (Shoulder, Elbow) on its first copy, and a crane of four joints (Slew, Luff,
//! Knuckle, Telescope). Its rows: each model's coordinates and end effector; the store; then
//!
//! - "Hand to a supported pose", "Hand to an unreachable pose": the arm posed by its hand in one
//!   closed-form step, or refused with the distance left and the accepted pose kept;
//! - "Crane tip to a supported pose", "Crane tip to an unreachable pose": the crane posed by
//!   damped least squares on the shared core, every step within its limits;
//! - "Pose elbow" (the degrees typed): forward posing of one joint;
//! - "Undo pose": the last accepted pose undone as a new edit; "Reopen poses".

use std::path::{Path, PathBuf};

use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::relation::{self, Motion, Writer};
use lince_scene::doc::rig::{self, Chain, HAND, Solve, TIP};
use lince_scene::doc::{self, DocOp, Document};
use lince_scene::ids::SlotId;
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_workspace::model::StoreGroup;

use super::bench_castle::{self, Bench, Spec};
use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "workspace.articulated";
pub const TITLE: &str = "Articulated pose";
pub const CHARACTER: &str = "Articulated pose character";
pub const MECHANISM: &str = "Articulated pose mechanism";
pub const STORE: &str = "Articulated pose store";
pub const CHECK: &str = "Articulated pose check";
pub const ELBOW: &str = "Elbow angle (degrees)";
pub const HAND_SUPPORTED: &str = "Hand to a supported pose";
pub const HAND_UNREACHABLE: &str = "Hand to an unreachable pose";
pub const CRANE_SUPPORTED: &str = "Crane tip to a supported pose";
pub const CRANE_UNREACHABLE: &str = "Crane tip to an unreachable pose";
pub const POSE_ELBOW: &str = "Pose elbow";
pub const UNDO: &str = "Undo pose";
pub const REOPEN: &str = "Reopen poses";

/// The supported targets: where the chains' end effectors stand at these coordinates.
const ARM_GOAL: [f64; 2] = [-0.5, 1.2];
const CRANE_GOAL: [f64; 4] = [0.35, -0.25, 0.45, 0.12];

pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "A character's arm and a crane posed forward or by their end effectors",
    size: [760., 640.],
    group: StoreGroup::Castles,
};

pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "workspace.articulated.seeded",
    seed_ops: |_, _| Vec::<SceneOp>::new(),
};

static SPEC: Spec = Spec {
    folder: "workspace-articulated",
    about: "Stage 036's character with a two-bone arm, and a crane of four joints. A two-bone limb is posed in one closed-form step; a longer chain by damped least squares on the shared core, every step within its joint limits. An unreachable target writes nothing.",
    fields: &[(ELBOW, "45")],
    actions: &[
        &[HAND_SUPPORTED, HAND_UNREACHABLE, POSE_ELBOW],
        &[CRANE_SUPPORTED, CRANE_UNREACHABLE],
        &[UNDO, REOPEN],
    ],
    lines: &[CHARACTER, MECHANISM, STORE],
    check: CHECK,
};

/// Declares item `item` as an Articulated pose; false for another kind.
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
    bench_castle::declare::<Articulated>(w, item, title, pid, &SPEC);
    true
}

/// The Laboratory's "Articulated pose": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices.push(std::sync::Arc::from(
            "The Articulated pose could not be placed here.",
        ));
    }
}

/// The two models' store, their links and the inverses of the accepted poses.
pub(crate) struct Articulated {
    dir: PathBuf,
    /// `None` only while it is reopened.
    store: Option<ModelStore>,
    empty: Document,
    hand_link: SlotId,
    tip_link: SlotId,
    undo: Vec<Vec<DocOp>>,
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

fn links(doc: &Document) -> Result<(SlotId, SlotId), String> {
    let find = |name: &str| named(doc, name).ok_or_else(|| format!("The store holds no {name}."));
    Ok((find("Forearm")?, find("Extension")?))
}

/// A length in metres, at most three decimals.
fn short(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

fn point(p: [f64; 3]) -> String {
    format!("({}, {}, {}) m", short(p[0]), short(p[1]), short(p[2]))
}

impl Articulated {
    fn doc(&self) -> &Document {
        self.store
            .as_ref()
            .map_or(&self.empty, ModelStore::document)
    }

    fn seq(&self) -> u64 {
        self.store.as_ref().map_or(0, ModelStore::next_seq)
    }

    fn accept(&mut self, ops: Vec<DocOp>) -> Result<(), String> {
        self.requests = self.requests.saturating_add(1);
        let request = Text::from(format!("pose-{}-{}", self.seq(), self.requests));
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

    fn chain(&self, end: SlotId, effector: [f64; 3]) -> Result<Chain, String> {
        rig::chain(self.doc(), end, effector).map_err(|e| e.to_string())
    }

    /// Solves the chain ending at `end` for `target`: two bones in closed form, else by damped
    /// least squares.
    fn solve(&self, chain: &Chain, target: [f64; 3]) -> Solve {
        match rig::two_bone(self.doc(), chain, target) {
            Ok(solve) => solve,
            Err(_) => rig::reach(self.doc(), chain, target),
        }
    }

    /// Moves the end effector of the chain ending at `end` to `target`; `who` names it.
    fn move_to(&mut self, end: SlotId, effector: [f64; 3], target: [f64; 3], who: &str) -> String {
        let chain = match self.chain(end, effector) {
            Ok(c) => c,
            Err(e) => return e,
        };
        let solve = self.solve(&chain, target);
        if !solve.reached {
            return format!(
                "Unreachable: the {who} stays {} m from its target · every joint within its limits · the accepted pose is kept",
                short(solve.residual)
            );
        }
        let ops = rig::ops(self.doc(), &chain, &solve.values, Writer::Rig);
        let inverse = doc::inverses(&ops);
        match self.accept(ops) {
            Err(e) => format!("The store refused the pose: {e}"),
            Ok(()) => {
                self.undo.push(inverse);
                let how = if solve.closed_form {
                    "in one closed-form step".to_owned()
                } else {
                    format!(
                        "in {} steps of damped least squares, every step within its joint limits",
                        solve.iterations
                    )
                };
                let name = who[..1].to_uppercase() + &who[1..];
                format!("{name} reached its target {how}")
            }
        }
    }

    /// Where the chain ending at `end` reaches at `goal`: a supported target.
    fn goal(&self, end: SlotId, effector: [f64; 3], goal: &[f64]) -> Result<[f64; 3], String> {
        let chain = self.chain(end, effector)?;
        Ok(rig::effector(self.doc(), &chain, goal))
    }

    fn pose_elbow(&mut self, degrees: f64) -> String {
        let forearm = self.hand_link;
        match relation::pose(
            self.doc(),
            forearm,
            "Elbow",
            degrees.to_radians(),
            Writer::Author,
        ) {
            Err(d) => format!("Refused before acceptance · {}", d.describe(self.doc())),
            Ok(ops) => {
                let inverse = doc::inverses(&ops);
                match self.accept(ops) {
                    Err(e) => format!("The store refused the pose: {e}"),
                    Ok(()) => {
                        self.undo.push(inverse);
                        format!(
                            "Posed Elbow to {}",
                            relation::shown(Motion::Revolute, degrees.to_radians())
                        )
                    }
                }
            }
        }
    }

    fn undo(&mut self) -> String {
        let Some(ops) = self.undo.pop() else {
            return "Nothing to undo.".to_owned();
        };
        match self.accept(ops.clone()) {
            Ok(()) => "Undone: the previous configuration is back.".to_owned(),
            Err(e) => {
                self.undo.push(ops);
                format!("The undo was refused: {e}")
            }
        }
    }

    fn reopen(&mut self) -> String {
        let before = self.doc().clone();
        self.store = None;
        match ModelStore::open_dir(&self.dir) {
            Err(e) => format!("The store could not be reopened: {e}"),
            Ok((store, _)) => {
                self.store = Some(store);
                if *self.doc() == before {
                    "Reopened: both models in the pose last accepted.".to_owned()
                } else {
                    "Reopened: the document differs from the one left.".to_owned()
                }
            }
        }
    }

    /// One model's line: each joint's coordinate, its writer, and where the effector stands.
    fn line(&self, end: SlotId, effector: [f64; 3]) -> String {
        match self.chain(end, effector) {
            Err(e) => e,
            Ok(chain) => {
                let joints = chain
                    .joints
                    .iter()
                    .map(|j| format!("{} {}", j.name, relation::shown(j.motion, j.value)))
                    .collect::<Vec<_>>()
                    .join(" · ");
                let writer = chain
                    .joints
                    .iter()
                    .map(|j| j.writer)
                    .max()
                    .map_or("nobody", Writer::name);
                format!(
                    "{joints} · end effector at {} · written by {writer}",
                    point(rig::effector(self.doc(), &chain, &rig::values(&chain)))
                )
            }
        }
    }
}

impl Bench for Articulated {
    const SELECTION: &'static str = "Upper arm, Forearm";

    fn model(&mut self) -> Option<&mut ModelStore> {
        self.store.as_mut()
    }

    fn model_changed(&mut self) {
        self.undo.clear();
    }

    fn open(dir: &Path) -> Result<Articulated, String> {
        let store = match ModelStore::open_dir(dir) {
            Ok((store, _)) => store,
            Err(_) => {
                ModelStore::create_dir(dir, rig::posable_models().0).map_err(|e| e.to_string())?
            }
        };
        let (hand_link, tip_link) = links(store.document())?;
        Ok(Articulated {
            dir: dir.to_path_buf(),
            store: Some(store),
            empty: Document::new(),
            hand_link,
            tip_link,
            undo: Vec::new(),
            requests: 0,
        })
    }

    fn act(&mut self, action: &str, fields: &[String]) -> String {
        let (hand, tip) = (self.hand_link, self.tip_link);
        match action {
            HAND_SUPPORTED => match self.goal(hand, HAND, &ARM_GOAL) {
                Ok(target) => self.move_to(hand, HAND, target, "hand"),
                Err(e) => e,
            },
            HAND_UNREACHABLE => match self.goal(hand, HAND, &[0.0, 0.0]) {
                // Straight out, a metre beyond the arm's reach.
                Ok(at) => self.move_to(hand, HAND, [at[0] + 1.0, at[1], at[2]], "hand"),
                Err(e) => e,
            },
            CRANE_SUPPORTED => match self.goal(tip, TIP, &CRANE_GOAL) {
                Ok(target) => self.move_to(tip, TIP, target, "crane tip"),
                Err(e) => e,
            },
            CRANE_UNREACHABLE => match self.goal(tip, TIP, &[0.0; 4]) {
                Ok(at) => self.move_to(tip, TIP, [at[0] + 5.0, at[1], at[2]], "crane tip"),
                Err(e) => e,
            },
            POSE_ELBOW => match fields.first().map(|t| t.trim().parse::<f64>()) {
                Some(Ok(degrees)) if degrees.is_finite() => self.pose_elbow(degrees),
                _ => "Enter the elbow's angle in degrees.".to_owned(),
            },
            UNDO => self.undo(),
            REOPEN => self.reopen(),
            _ => format!("No action {action}."),
        }
    }

    fn lines(&self) -> Vec<String> {
        vec![
            format!("Character arm: {}", self.line(self.hand_link, HAND)),
            format!("Crane: {}", self.line(self.tip_link, TIP)),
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

    /// Completion check 1 on each fixture, through the Castle's own actions: a supported pose, an
    /// unreachable one (nothing written), undo, and the previous configuration back.
    #[test]
    fn each_fixture_poses_refuses_and_undoes() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let mut a = Articulated::open(dir.path()).expect("opened");
        let rest = a.lines();
        assert_eq!(
            rest[0],
            "Character arm: Shoulder 0° · Elbow 0° · end effector at (0.55, 0.2, 1.4) m · written by the author"
        );
        assert_eq!(
            a.act(HAND_SUPPORTED, &[]),
            "Hand reached its target in one closed-form step"
        );
        assert!(a.lines()[0].starts_with("Character arm: Shoulder -28.648° · Elbow 68.755°"));
        let seq = a.seq();
        assert_eq!(
            a.act(HAND_UNREACHABLE, &[]),
            "Unreachable: the hand stays 1 m from its target · every joint within its limits · the accepted pose is kept"
        );
        assert_eq!(a.seq(), seq, "nothing written");
        let crane = a.act(CRANE_SUPPORTED, &[]);
        assert!(
            crane.starts_with("Crane tip reached its target in "),
            "{crane}"
        );
        assert!(
            a.act(CRANE_UNREACHABLE, &[])
                .starts_with("Unreachable: the crane tip stays ")
        );
        assert_eq!(
            a.act(UNDO, &[]),
            "Undone: the previous configuration is back."
        );
        assert_eq!(
            a.act(UNDO, &[]),
            "Undone: the previous configuration is back."
        );
        assert_eq!(a.lines()[0], rest[0]);
        assert_eq!(a.lines()[1], rest[1]);
        assert_eq!(a.act(UNDO, &[]), "Nothing to undo.");
        assert_eq!(a.act(POSE_ELBOW, &["30".into()]), "Posed Elbow to 30°");
        assert_eq!(
            a.act(REOPEN, &[]),
            "Reopened: both models in the pose last accepted."
        );
        assert!(a.lines()[0].contains("Elbow 30°"));
    }
}
