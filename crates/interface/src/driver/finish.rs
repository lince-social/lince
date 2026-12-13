//! The Exact finish: the Laboratory's showcase of finishing an exact part inside an assembly
//! (Workspace stage 062; 11.T01b, D10.7, D10.9, D11.6). Placed from the Laboratory's panel
//! ("Exact finish") or the store.
//!
//! Its store holds stage 034's arm mechanism with the jointed arm made an exact part
//! (`lince_world::exact_finish::finished_mechanism`): a 400 × 50 × 30 mm bar with 5 mm rounds,
//! its shoulder anchored to the bottom face. Its rows: the arm's history and exact measures, the
//! mate's face and a tolerance stack, the 200-part interference check, the store; then "Apply
//! fillet" (the millimetres typed), "Apply an invalid fillet" (30 mm, wider than half the bar),
//! "Reopen assembly" and "Check 200 parts".

use std::path::{Path, PathBuf};

use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::finish::Feature;
use lince_scene::doc::relation;
use lince_scene::doc::{DocOp, Document};
use lince_scene::ids::SlotId;
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_workspace::model::StoreGroup;
use lince_world::cad_history::Match;
use lince_world::exact_finish::{
    self, Edge, Refused, Solid, arm_shape, evaluate, face_name, stack_up,
};
use lince_world::interference;

use super::bench_castle::{self, Bench, Spec};
use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "workspace.finish";
pub const TITLE: &str = "Exact finish";
pub const PART: &str = "Exact finish part";
pub const MATES: &str = "Exact finish mates";
pub const INTERFERENCE: &str = "Exact finish interference";
pub const STORE: &str = "Exact finish store";
pub const CHECK: &str = "Exact finish check";
pub const RADIUS: &str = "Fillet radius (mm)";
pub const APPLY: &str = "Apply fillet";
pub const INVALID: &str = "Apply an invalid fillet";
pub const REOPEN: &str = "Reopen assembly";
pub const PAIRS: &str = "Check 200 parts";

pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "A jointed part's finish edited inside its assembly, and interference by intervals",
    size: [760., 600.],
    group: StoreGroup::Castles,
};

pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "workspace.finish.seeded",
    seed_ops: |_, _| Vec::<SceneOp>::new(),
};

static SPEC: Spec = Spec {
    folder: "workspace-finish",
    about: "Stage 034's jointed arm as an exact part: a bar with rounded edges, its shoulder on the bottom face. A finish edit is evaluated exactly before it is sent; a failed one is named and changes nothing. Interference: a BVH, then tessellated distances as intervals; only pairs that straddle the clearance reach the kernel.",
    fields: &[(RADIUS, "8")],
    actions: &[&[APPLY, INVALID, REOPEN], &[PAIRS]],
    lines: &[PART, MATES, INTERFERENCE, STORE],
    check: CHECK,
};

/// Declares item `item` as an Exact finish; false for another kind.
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
    bench_castle::declare::<Finish>(w, item, title, pid, &SPEC);
    true
}

/// The Laboratory's "Exact finish": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices.push(std::sync::Arc::from(
            "The Exact finish could not be placed here.",
        ));
    }
}

/// The mechanism's store, its arm and the last interference check.
pub(crate) struct Finish {
    dir: PathBuf,
    store: Option<ModelStore>,
    empty: Document,
    arm: SlotId,
    interference: String,
    requests: u64,
}

fn mm(v: f64) -> String {
    let text = format!("{:.3}", v * 1000.0);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text} mm")
}

fn arm_of(doc: &Document) -> Result<SlotId, String> {
    doc.placements
        .iter()
        .find(|(_, p)| p.shape.is_some())
        .map(|(slot, _)| *slot)
        .ok_or_else(|| "The store holds no exact part.".to_owned())
}

/// The part's measures in words.
pub fn measures(solid: &Solid) -> String {
    let [l, w, h] = solid.size;
    let edge = match solid.edge {
        Edge::Sharp => "sharp edges".to_owned(),
        Edge::Fillet(r) => format!("fillet {}", mm(r)),
        Edge::Chamfer(d) => format!("chamfer {}", mm(d)),
    };
    format!(
        "block {} × {} × {} · {edge} · volume {:.3} cm³ · centroid {} up · mass unknown (no material)",
        mm(l).trim_end_matches(" mm"),
        mm(w).trim_end_matches(" mm"),
        mm(h),
        solid.volume() * 1e6,
        mm(solid.centroid_height())
    )
}

impl Finish {
    fn doc(&self) -> &Document {
        self.store
            .as_ref()
            .map_or(&self.empty, ModelStore::document)
    }

    fn accept(&mut self, ops: Vec<DocOp>) -> Result<(), String> {
        self.requests = self.requests.saturating_add(1);
        let request = Text::from(format!(
            "finish-{}-{}",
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

    fn solid(&self) -> Option<Solid> {
        let shape = self.doc().placements.get(&self.arm)?.shape.as_ref()?;
        evaluate(&shape.features).ok()
    }

    /// Gives the arm a fillet of `radius`.
    fn fillet(&mut self, radius: f64) -> String {
        let mut shape = self
            .doc()
            .placements
            .get(&self.arm)
            .and_then(|p| p.shape.clone())
            .unwrap_or_else(|| arm_shape(radius));
        for feature in &mut shape.features {
            if let Feature::Fillet { radius: r } = feature {
                *r = radius;
            }
        }
        match exact_finish::reshape(self.doc(), self.arm, shape) {
            Err(Refused::Failed(failure)) => {
                format!("Failed before acceptance · {failure} · the accepted history stands")
            }
            Err(other) => format!("Refused before acceptance · {other}"),
            Ok(edit) => {
                let mates = edit
                    .mates
                    .iter()
                    .map(|(name, m)| match m {
                        Match::Exact(face) => {
                            format!("{name} on the {} face, exact", face_name(*face))
                        }
                        _ => format!("{name} unresolved"),
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let volume = edit.solid.volume();
                match self.accept(edit.ops) {
                    Err(e) => format!("The store refused the finish: {e}"),
                    Ok(()) => format!(
                        "Fillet {} accepted · volume {:.3} cm³ · {mates}",
                        mm(radius),
                        volume * 1e6
                    ),
                }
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
                let fillet = self
                    .solid()
                    .map(|s| match s.edge {
                        Edge::Fillet(r) => format!("fillet {}", mm(r)),
                        _ => "no fillet".to_owned(),
                    })
                    .unwrap_or_default();
                if *self.doc() == before {
                    format!("Reopened: {fillet}, its mate and its joint as accepted")
                } else {
                    "Reopened: the document differs from the one left.".to_owned()
                }
            }
        }
    }

    fn pairs(&mut self) -> String {
        let bodies = interference::two_hundred();
        let report = interference::check(&bodies, interference::CLEARANCE, interference::COARSE);
        self.interference = format!(
            "{} parts · {} candidate pairs from the BVH · {} asked the kernel (their intervals straddle {}) · {} closer than the clearance",
            bodies.len(),
            report.candidates,
            report.kernel_calls,
            mm(interference::CLEARANCE),
            report.close()
        );
        format!(
            "Checked 200 parts: only the {} pairs whose interval straddles the clearance reached the kernel",
            report.kernel_calls
        )
    }
}

impl Bench for Finish {
    const SELECTION: &'static str = "Arm";

    fn model(&mut self) -> Option<&mut ModelStore> {
        self.store.as_mut()
    }

    fn model_changed(&mut self) {
        self.interference = "Design changed. Check the new finish.".into();
    }

    fn open(dir: &Path) -> Result<Finish, String> {
        let store = match ModelStore::open_dir(dir) {
            Ok((store, _)) => store,
            Err(_) => ModelStore::create_dir(dir, exact_finish::finished_mechanism().0)
                .map_err(|e| e.to_string())?,
        };
        let arm = arm_of(store.document())?;
        Ok(Finish {
            dir: dir.to_path_buf(),
            store: Some(store),
            empty: Document::new(),
            arm,
            interference: "Not checked yet.".to_owned(),
            requests: 0,
        })
    }

    fn act(&mut self, action: &str, fields: &[String]) -> String {
        match action {
            APPLY => match fields.first().map(|t| t.trim().parse::<f64>()) {
                Some(Ok(v)) if v.is_finite() && v > 0.0 => self.fillet(v / 1000.0),
                _ => "Enter the fillet's radius in millimetres.".to_owned(),
            },
            INVALID => self.fillet(0.03),
            REOPEN => self.reopen(),
            PAIRS => self.pairs(),
            _ => format!("No action {action}."),
        }
    }

    fn lines(&self) -> Vec<String> {
        let doc = self.doc();
        let part = self.solid().map_or_else(
            || "The arm's history does not evaluate.".to_owned(),
            |s| format!("Arm: {}", measures(&s)),
        );
        let anchors = doc
            .placements
            .get(&self.arm)
            .and_then(|p| p.shape.as_ref())
            .map(|shape| shape.anchors.clone())
            .unwrap_or_default();
        let mates = self.solid().map_or_else(String::new, |s| {
            s.anchors(&anchors)
                .into_iter()
                .map(|(name, m)| match m {
                    Match::Exact(face) => {
                        format!("{name}: port on the {} face, exact", face_name(face))
                    }
                    _ => format!("{name}: its face is unresolved"),
                })
                .collect::<Vec<_>>()
                .join(" · ")
        });
        let holds = if relation::residual(doc, self.arm) <= relation::TOLERANCE {
            "the joint holds"
        } else {
            "the joint does not hold"
        };
        // The arm's top above the base: the shoulder's height and the bar's, each toleranced.
        let stack = stack_up(&[(relation::SHOULDER_HEIGHT, 0.0002), (0.03, 0.0001)]);
        vec![
            part,
            format!(
                "{mates} · {holds} · arm top {} ± {} worst case, ± {} RSS",
                mm(stack.nominal),
                mm(stack.worst),
                mm(stack.rss)
            ),
            self.interference.clone(),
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

    /// Completion check 1 through the Castle: one finish edited and reopened, its dimension and
    /// mate read back; the invalid fillet is named and the store is unchanged. Check 2: the 200
    /// parts.
    #[test]
    fn a_finish_is_edited_reopened_and_a_failure_is_named() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let mut f = Finish::open(dir.path()).expect("opened");
        assert!(f.lines()[0].starts_with("Arm: block 400 × 50 × 30 mm · fillet 5 mm · volume "));
        let said = f.act(APPLY, &["8".into()]);
        assert!(
            said.starts_with("Fillet 8 mm accepted · volume ")
                && said.ends_with("Shoulder on the bottom face, exact"),
            "{said}"
        );
        assert_eq!(
            f.act(REOPEN, &[]),
            "Reopened: fillet 8 mm, its mate and its joint as accepted"
        );
        assert!(f.lines()[1].starts_with(
            "Shoulder: port on the bottom face, exact · the joint holds · arm top 130 mm ± 0.3 mm worst case, ± 0.224 mm RSS"
        ));
        let seq = f.store.as_ref().map(ModelStore::next_seq);
        assert_eq!(
            f.act(INVALID, &[]),
            "Failed before acceptance · Feature 2 (fillet) failed: 30 mm must be under half the 50 mm section's narrower side, 25 mm · the accepted history stands"
        );
        assert_eq!(f.store.as_ref().map(ModelStore::next_seq), seq);
        assert!(f.lines()[0].contains("fillet 8 mm"));
        assert_eq!(
            f.act(PAIRS, &[]),
            "Checked 200 parts: only the 4 pairs whose interval straddles the clearance reached the kernel"
        );
        assert_eq!(
            f.lines()[2],
            "200 parts · 44 candidate pairs from the BVH · 4 asked the kernel (their intervals straddle 20 mm) · 44 closer than the clearance"
        );
    }
}
