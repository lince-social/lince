//! The Jointed body: the Laboratory's showcase of a rigid body run with a joint (Workspace stage
//! 126; 18.T01, D18.1, D18.3, D18.4, D18.8). Placed from the Laboratory's panel ("Jointed body")
//! or the store.
//!
//! Its store holds stage 034's arm mechanism. The bench builds a bounded Dynamics world from it
//! (`lince_dynamics::jointed`): the base fixed, the arm dynamic on a revolute joint whose axis,
//! anchor and limits are the stored "Shoulder" relation's, its mass and inertia from its steel's
//! density as stage 125's offline evidence pack resolves it, each body traced to its placement.
//! Its rows: the bodies and their sources, the joint, the run (tick, turn, the reference), the
//! replay hash and step costs, the store; then "Apply the load", "Run", "Pause", "Step",
//! "Reset", "Replay twice", "Measure step cost" and "Keep the pose" (the turn written to the
//! store as the shoulder's coordinate, by the simulation).

use std::path::Path;

use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_dynamics::jointed::{ARM, Mass, Rig, hinged_arms, pivot_inertia, step_cost};
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::relation::{self, Writer};
use lince_scene::doc::{DocOp, Document};
use lince_scene::ids::SlotId;
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_specimen::properties::pack::{Kind, Pack, Resolution};
use lince_workspace::model::StoreGroup;

use super::bench_castle::{self, Bench, Spec};
use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "workspace.rigid";
pub const TITLE: &str = "Jointed body";
pub const BODIES: &str = "Jointed body bodies";
pub const JOINT: &str = "Jointed body joint";
pub const MOTION: &str = "Jointed body motion";
pub const REPLAY: &str = "Jointed body replay";
pub const STORE: &str = "Jointed body store";
pub const CHECK: &str = "Jointed body check";
pub const LOAD: &str = "Apply the load";
pub const RUN: &str = "Run";
pub const PAUSE: &str = "Pause";
pub const STEP: &str = "Step";
pub const RESET: &str = "Reset";
pub const TWICE: &str = "Replay twice";
pub const COST: &str = "Measure step cost";
pub const KEEP: &str = "Keep the pose";

/// The fixture's load: 1 N·s across the arm at its tip.
pub const IMPULSE: f64 = 1.0;
/// Steps one "Run" takes: half a second at 120 Hz.
pub const RUN_STEPS: u32 = 60;
/// The arm's material, and the conditions it is resolved at.
const MATERIAL: &str = "arm steel";
const KELVIN: f64 = 293.15;
const PASCAL: f64 = 101_325.0;

/// The offline evidence pack the arm's density comes from (stage 125's format).
pub const PACK: &str = r#"{
  "schema": 1,
  "revision": "workspace-126-1",
  "entries": [
    {
      "id": "arm-steel-density",
      "material": "arm steel",
      "source": "Fixture B126: declared structural steel",
      "source_revision": "1",
      "license": "fixture",
      "retrieved": "2026-12-05",
      "method": "declared nominal value",
      "kelvin": [250.0, 350.0],
      "pressure_pa": [90000.0, 110000.0],
      "value": { "Density": { "value": 7850.0, "unit": "kg/m3" } }
    }
  ]
}"#;

pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "A rigid arm on a limited revolute joint, run, paused, stepped, reset and replayed",
    size: [780., 640.],
    group: StoreGroup::Castles,
};

pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "workspace.rigid.seeded",
    seed_ops: |_, _| Vec::<SceneOp>::new(),
};

static SPEC: Spec = Spec {
    folder: "workspace-rigid",
    about: "Stage 034's arm on its shoulder, run in a bounded Dynamics world: the base fixed, the arm dynamic, the joint's limits from the stored relation, the arm's mass from its steel's evidence. A world is a function of its fixture and its commands at a fixed step.",
    fields: &[],
    actions: &[&[LOAD, RUN, PAUSE, STEP, RESET], &[TWICE, COST, KEEP]],
    lines: &[BODIES, JOINT, MOTION, REPLAY, STORE],
    check: CHECK,
};

/// Declares item `item` as a Jointed body; false for another kind.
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
    bench_castle::declare::<Rigid>(w, item, title, pid, &SPEC);
    true
}

/// The Laboratory's "Jointed body": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices.push(std::sync::Arc::from(
            "The Jointed body could not be placed here.",
        ));
    }
}

/// The arm's mass from the evidence pack: its density resolved at room conditions.
pub fn arm_mass() -> Result<Mass, String> {
    let pack = Pack::import(PACK.as_bytes())?;
    match pack.resolve(MATERIAL, Kind::Density, KELVIN, PASCAL) {
        Resolution::Supported(c) => {
            let density = c.value.si()?.first().copied().ok_or("no density")?;
            Ok(Mass::solid_box(
                ARM,
                density,
                format!(
                    "{density} kg/m³ from {} ({}, pack {})",
                    c.source, c.id, pack.revision
                ),
            ))
        }
        Resolution::Conflict(_) => Err("the pack's densities conflict".into()),
        Resolution::OutOfDomain(_) => Err("no density applies at room conditions".into()),
        Resolution::Incomplete => Err("the pack holds no density of the arm's steel".into()),
    }
}

/// The store, the world built from it and what was measured.
pub(crate) struct Rigid {
    store: Option<ModelStore>,
    empty: Document,
    base: SlotId,
    arm: SlotId,
    rig: Rig,
    replay: String,
    requests: u64,
}

fn named(doc: &Document, name: &str) -> Result<SlotId, String> {
    doc.placements
        .iter()
        .find(|(_, p)| {
            doc.definitions
                .get(&p.definition)
                .is_some_and(|d| &*d.name == name)
        })
        .map(|(slot, _)| *slot)
        .ok_or_else(|| format!("The store holds no {name}."))
}

/// The world of the stored mechanism: the shoulder's limits from its relation, `count` arms.
fn rig_of(doc: &Document, base: SlotId, arm: SlotId, count: usize) -> Result<Rig, String> {
    let shoulder = doc
        .placements
        .get(&arm)
        .and_then(|p| p.relations.iter().find(|r| &*r.name == "Shoulder"))
        .ok_or("The arm holds no shoulder.")?;
    let limits = shoulder.limits.map(|l| [l.lower, l.upper]);
    let fixture = hinged_arms(count, &arm_mass()?, limits, [base.0.0, arm.0.0]);
    Rig::new(fixture).map_err(|e| e.to_string())
}

fn degrees(radians: f64) -> String {
    relation::shown(relation::Motion::Revolute, radians)
}

impl Rigid {
    fn doc(&self) -> &Document {
        self.store
            .as_ref()
            .map_or(&self.empty, ModelStore::document)
    }

    /// The reference turn after `ticks` steps of the load: the impulse's moment about the hinge
    /// over the arm's inertia about it, at a constant rate until the limit.
    fn reference(&self, ticks: u64) -> f64 {
        let Some(arm) = self.rig.fixture().bodies.get(1) else {
            return 0.0;
        };
        let rate = IMPULSE * ARM[0] / pivot_inertia(&arm.mass);
        let limit = self
            .rig
            .fixture()
            .hinges
            .first()
            .and_then(|h| h.limits)
            .map_or(f64::INFINITY, |[_, hi]| hi);
        (rate * ticks as f64 * self.rig.fixture().step).min(limit)
    }

    fn load(&mut self) {
        self.rig.impulse(1, [0.0, IMPULSE, 0.0], [ARM[0], 0.0, 0.0]);
    }

    fn replay_twice(&mut self) -> String {
        let mut hashes = Vec::new();
        for _ in 0..2 {
            self.rig.reset();
            self.load();
            self.rig.resume();
            self.rig.run(RUN_STEPS * 3);
            hashes.push(self.rig.hash());
        }
        self.rig.reset();
        let same = hashes.first() == hashes.last();
        self.replay = format!(
            "Two runs from reset: {:016x} and {:016x} · {}",
            hashes.first().copied().unwrap_or(0),
            hashes.last().copied().unwrap_or(0),
            if same {
                "the same state"
            } else {
                "different states"
            }
        );
        if same {
            "Replayed twice from reset: the same state hash".to_owned()
        } else {
            "Replayed twice from reset: the states differ".to_owned()
        }
    }

    fn cost(&mut self) -> String {
        let (doc, base, arm) = (self.doc(), self.base, self.arm);
        let mut measured = Vec::new();
        for count in [1, 10] {
            match rig_of(doc, base, arm, count) {
                Ok(mut rig) => {
                    measured.push((rig.fixture().bodies.len(), step_cost(&mut rig, 120)))
                }
                Err(e) => return e,
            }
        }
        let text = measured
            .iter()
            .map(|(bodies, ns)| format!("{bodies} bodies {:.1} µs a step", ns / 1000.0))
            .collect::<Vec<_>>()
            .join(" · ");
        self.replay = format!("Step cost: {text}");
        "Measured the step cost at the fixture's size and at ten times its bodies".to_owned()
    }

    fn keep(&mut self) -> String {
        let Some(turn) = self.rig.turn(1) else {
            return "No arm to read.".to_owned();
        };
        // A limit is held within the solver's tolerance: the coordinate kept is within it.
        let turn = match self.rig.fixture().hinges.first().and_then(|h| h.limits) {
            Some([lo, hi]) => turn.clamp(lo, hi),
            None => turn,
        };
        match relation::pose(self.doc(), self.arm, "Shoulder", turn, Writer::Dynamics) {
            Err(d) => format!("Refused before acceptance · {}", d.describe(self.doc())),
            Ok(ops) => match self.accept(ops) {
                Ok(()) => format!(
                    "Kept the pose: Shoulder at {} by the simulation",
                    degrees(turn)
                ),
                Err(e) => format!("The store refused the pose: {e}"),
            },
        }
    }

    fn accept(&mut self, ops: Vec<DocOp>) -> Result<(), String> {
        self.requests = self.requests.saturating_add(1);
        let request = Text::from(format!(
            "rigid-{}-{}",
            self.store.as_ref().map_or(0, ModelStore::next_seq),
            self.requests
        ));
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
}

impl Bench for Rigid {
    const SELECTION: &'static str = "Arm";

    fn model(&mut self) -> Option<&mut ModelStore> {
        self.store.as_mut()
    }

    fn model_changed(&mut self) {
        self.rig.reset();
        self.replay = "Design changed. The dynamics trial was reset.".into();
    }

    fn open(dir: &Path) -> Result<Rigid, String> {
        let store = match ModelStore::open_dir(dir) {
            Ok((store, _)) => store,
            Err(_) => ModelStore::create_dir(dir, relation::arm_mechanism().0)
                .map_err(|e| e.to_string())?,
        };
        let base = named(store.document(), "Base")?;
        let arm = named(store.document(), "Arm")?;
        let rig = rig_of(store.document(), base, arm, 1)?;
        Ok(Rigid {
            store: Some(store),
            empty: Document::new(),
            base,
            arm,
            rig,
            replay: "Not replayed yet.".to_owned(),
            requests: 0,
        })
    }

    fn act(&mut self, action: &str, _fields: &[String]) -> String {
        match action {
            LOAD => {
                self.load();
                format!("Applied the load: {IMPULSE} N·s across the arm at its tip")
            }
            RUN => {
                self.rig.resume();
                let taken = self.rig.run(RUN_STEPS);
                format!("Ran {taken} steps")
            }
            PAUSE => {
                self.rig.pause();
                "Paused".to_owned()
            }
            STEP => {
                self.rig.pause();
                self.rig.step();
                "Stepped once".to_owned()
            }
            RESET => {
                self.rig.reset();
                "Reset: the initial state".to_owned()
            }
            TWICE => self.replay_twice(),
            COST => self.cost(),
            KEEP => self.keep(),
            _ => format!("No action {action}."),
        }
    }

    fn lines(&self) -> Vec<String> {
        let fixture = self.rig.fixture();
        let bodies = fixture
            .bodies
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let source = if b.source == self.arm.0.0 {
                    self.arm
                } else {
                    self.base
                };
                format!(
                    "{} ({:?}) ← placement {} · {:.3} kg, {}",
                    b.name,
                    b.mode,
                    if self.rig.source(i) == Some(source.0.0) {
                        relation::part_name(self.doc(), source)
                    } else {
                        "unknown".to_owned()
                    },
                    b.mass.kilograms,
                    b.mass.provenance
                )
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let joint = fixture.hinges.first().map_or_else(String::new, |h| {
            format!(
                "{}: revolute about z, limits {}",
                h.name,
                h.limits.map_or("none".to_owned(), |[lo, hi]| format!(
                    "{} to {}",
                    degrees(lo),
                    degrees(hi)
                ))
            )
        });
        let turn = self.rig.turn(1).unwrap_or(0.0);
        let motion = format!(
            "Tick {} · {} · turn {} · reference {}",
            self.rig.tick(),
            if self.rig.paused() {
                "paused"
            } else {
                "running"
            },
            degrees(turn),
            degrees(self.reference(self.rig.tick()))
        );
        vec![
            bodies,
            joint,
            motion,
            self.replay.clone(),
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

    /// Completion checks 1 and 2 through the Castle: the load, the reference, the limit, the
    /// source, reset, two equal replays, the step cost, and the pose kept on the store.
    #[test]
    fn the_jointed_body_runs_resets_and_replays() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let mut r = Rigid::open(dir.path()).expect("opened");
        let mass = arm_mass().expect("the steel's density");
        assert!((mass.kilograms - 7850.0 * 0.4 * 0.05 * 0.03).abs() < 1e-9);
        assert!(
            r.lines()[0]
                .contains("Arm (Dynamic) ← placement Arm · 4.710 kg, 7850 kg/m³ from Fixture B126")
        );
        assert_eq!(
            r.lines()[1],
            "Shoulder: revolute about z, limits -90° to 90°"
        );
        let initial = r.rig.hash();
        r.act(LOAD, &[]);
        assert_eq!(r.act(RUN, &[]), "Ran 60 steps");
        let turn = r.rig.turn(1).unwrap_or(0.0);
        let reference = r.reference(60);
        assert!(
            (turn - reference).abs() <= 0.03 * reference,
            "{turn} vs {reference}"
        );
        r.act(RUN, &[]);
        r.act(RUN, &[]);
        r.act(RUN, &[]);
        assert!(r.rig.turn(1).unwrap_or(0.0) <= std::f64::consts::FRAC_PI_2 + 0.08);
        assert_eq!(r.act(PAUSE, &[]), "Paused");
        // Paused, the world takes no step by itself ("Run" resumes it; "Step" takes one).
        assert!(r.rig.paused());
        assert_eq!(r.rig.run(60), 0);
        let tick = r.rig.tick();
        r.act(STEP, &[]);
        assert_eq!(r.rig.tick(), tick + 1);
        assert!(r.act(KEEP, &[]).starts_with("Kept the pose: Shoulder at "));
        assert_eq!(r.act(RESET, &[]), "Reset: the initial state");
        assert_eq!(r.rig.hash(), initial);
        assert_eq!(
            r.act(TWICE, &[]),
            "Replayed twice from reset: the same state hash"
        );
        assert!(r.lines()[3].ends_with("the same state"));
        r.act(COST, &[]);
        assert!(r.lines()[3].starts_with("Step cost: 2 bodies "));
        assert!(r.lines()[3].contains(" · 20 bodies "));
    }
}
