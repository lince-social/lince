//! The Structure: the Laboratory's showcase of a structure built from reusable parts (Workspace
//! stage 064; 11.T02, D07.1, D10.2, D11.6). Placed from the Laboratory's panel ("Structure") or
//! the store.
//!
//! Its store holds `lince_world::building::building`: a room on a slab, four walls from two
//! shared definitions fixed on the slab, a door and a window each on a joint along its wall,
//! every part an exact block whose definition requires its material. Its rows: the plan, the
//! section through the south wall, the elevation, the sources (dimensions and materials) and the
//! store; then "Move door" (the metres typed: the door's centre from the wall's centre) and
//! "Reopen structure".

use std::path::{Path, PathBuf};

use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::relation::{self, Writer};
use lince_scene::doc::{DocOp, Document};
use lince_scene::ids::SlotId;
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_workspace::model::StoreGroup;
use lince_world::building::{self, ALONG_WALL, PLAN_CUT, metres};

use super::bench_castle::{self, Bench, Spec};
use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "workspace.structure";
pub const TITLE: &str = "Structure";
pub const PLAN: &str = "Structure plan";
pub const SECTION: &str = "Structure section";
pub const ELEVATION: &str = "Structure elevation";
pub const SOURCES: &str = "Structure sources";
pub const STORE: &str = "Structure store";
pub const CHECK: &str = "Structure check";
pub const DOOR: &str = "Door centre from the south wall's centre (m)";
pub const MOVE: &str = "Move door";
pub const REOPEN: &str = "Reopen structure";

pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "Walls, a slab and openings from shared definitions, with plan, section and elevation",
    size: [820., 640.],
    group: StoreGroup::Castles,
};

pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == KIND,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "workspace.structure.seeded",
    seed_ops: |_, _| Vec::<SceneOp>::new(),
};

static SPEC: Spec = Spec {
    folder: "workspace-structure",
    about: "A room on a slab: four walls from two shared definitions, a door and a window as hole features on joints along their walls. Plan, section and elevation are drawn from the accepted geometry each time.",
    fields: &[(DOOR, "0.5")],
    actions: &[&[MOVE, REOPEN]],
    lines: &[PLAN, SECTION, ELEVATION, SOURCES, STORE],
    check: CHECK,
};

/// Declares item `item` as a Structure; false for another kind.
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
    bench_castle::declare::<Structure>(w, item, title, pid, &SPEC);
    true
}

/// The Laboratory's "Structure": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices.push(std::sync::Arc::from(
            "The Structure could not be placed here.",
        ));
    }
}

/// The structure's store, its door and its south wall.
pub(crate) struct Structure {
    dir: PathBuf,
    store: Option<ModelStore>,
    empty: Document,
    door: SlotId,
    south: SlotId,
    requests: u64,
}

fn parts(doc: &Document) -> Result<(SlotId, SlotId), String> {
    let door = doc
        .placements
        .iter()
        .find(|(_, p)| {
            p.relations.iter().any(|r| &*r.name == ALONG_WALL) && {
                doc.definitions
                    .get(&p.definition)
                    .is_some_and(|d| &*d.name == "Door")
            }
        })
        .map(|(slot, _)| *slot)
        .ok_or("The store holds no door.")?;
    let south = doc
        .placements
        .get(&door)
        .and_then(|p| p.parent)
        .ok_or("The door stands in no wall.")?;
    Ok((door, south))
}

impl Structure {
    fn doc(&self) -> &Document {
        self.store
            .as_ref()
            .map_or(&self.empty, ModelStore::document)
    }

    fn accept(&mut self, ops: Vec<DocOp>) -> Result<(), String> {
        // An earlier controller edit may have changed a wall or opening's
        // size since the joint limits were authored.
        let mut preview = self.doc().clone();
        lince_scene::doc::apply_all(&mut preview, &ops).map_err(|(_, e)| e.to_string())?;
        Self::validate_model(&preview)?;
        self.requests = self.requests.saturating_add(1);
        let request = Text::from(format!(
            "structure-{}-{}",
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

    fn move_door(&mut self, centre: f64) -> String {
        match relation::pose(self.doc(), self.door, ALONG_WALL, centre, Writer::Author) {
            Err(d) => format!("Refused before acceptance · {}", d.describe(self.doc())),
            Ok(ops) => match self.accept(ops) {
                Err(e) => format!("The store refused the move: {e}"),
                Ok(()) => format!(
                    "Moved the door to {} m from the south wall's centre",
                    metres(centre)
                ),
            },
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
                    "Reopened: dimensions, materials and the door's position as saved".to_owned()
                } else {
                    "Reopened: the document differs from the one left.".to_owned()
                }
            }
        }
    }
}

impl Bench for Structure {
    const SELECTION: &'static str = "Door";

    fn model(&mut self) -> Option<&mut ModelStore> {
        self.store.as_mut()
    }

    fn validate_model(doc: &Document) -> Result<(), String> {
        const EPS: f64 = 1e-9;
        for wall in building::walls(doc) {
            for (i, opening) in wall.openings.iter().enumerate() {
                if opening.from < -EPS
                    || opening.to > wall.length + EPS
                    || opening.sill < -EPS
                    || opening.head > wall.height + EPS
                {
                    return Err(format!(
                        "{} would extend beyond {}",
                        opening.name, wall.name
                    ));
                }
                for other in &wall.openings[..i] {
                    if opening.from + EPS < other.to
                        && opening.sill + EPS < other.head
                        && other.sill + EPS < opening.head
                    {
                        return Err(format!("{} would overlap {}", opening.name, other.name));
                    }
                }
            }
        }
        Ok(())
    }

    fn open(dir: &Path) -> Result<Structure, String> {
        let store = match ModelStore::open_dir(dir) {
            Ok((store, _)) => store,
            Err(_) => {
                ModelStore::create_dir(dir, building::building().0).map_err(|e| e.to_string())?
            }
        };
        let (door, south) = parts(store.document())?;
        Ok(Structure {
            dir: dir.to_path_buf(),
            store: Some(store),
            empty: Document::new(),
            door,
            south,
            requests: 0,
        })
    }

    fn act(&mut self, action: &str, fields: &[String]) -> String {
        match action {
            MOVE => match fields.first().map(|t| t.trim().parse::<f64>()) {
                Some(Ok(v)) if v.is_finite() => self.move_door(v),
                _ => "Enter the door's centre in metres.".to_owned(),
            },
            REOPEN => self.reopen(),
            _ => format!("No action {action}."),
        }
    }

    fn lines(&self) -> Vec<String> {
        let doc = self.doc();
        let south = building::walls(doc)
            .into_iter()
            .find(|w| w.slot == self.south);
        let plan = building::plan(doc, PLAN_CUT);
        // The south wall's line of the plan, the one the door is in.
        let south_plan = south.as_ref().map_or_else(String::new, |w| {
            let gaps = w
                .openings
                .iter()
                .filter(|o| o.sill <= PLAN_CUT && PLAN_CUT <= o.head)
                .map(|o| format!("{} {}–{} m", o.name, metres(o.from), metres(o.to)))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "Plan at {} m: south wall {} m long, {gaps} · {} lines",
                metres(PLAN_CUT),
                metres(w.length),
                plan.lines.len()
            )
        });
        let sources = building::sources(doc)
            .into_iter()
            .map(|(name, size, materials)| {
                format!(
                    "{name} {} × {} × {} m in {}",
                    metres(size[0]),
                    metres(size[1]),
                    metres(size[2]),
                    materials.join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(" · ");
        vec![
            south_plan,
            building::section(doc, self.south).text,
            building::elevation(doc, self.south).text,
            sources,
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

    #[test]
    fn opening_and_joint_respond_to_the_final_dimensions() {
        use lince_laboratory::geist::control::{
            Command, Feature,
            scene::{Scene, Selection},
        };
        use lince_scene::doc::Occurrence;
        let dir = tempfile::tempdir().unwrap();
        let mut owner = Structure::open(dir.path()).unwrap();
        let selection = Selection::control(Occurrence::top(owner.door));
        let mut trial = Scene::new(owner.model().unwrap(), &[selection])
            .unwrap()
            .constrained(Structure::validate_model);
        let before = trial.preview().clone();
        let width = trial
            .channels()
            .outputs
            .iter()
            .position(|c| c.name.ends_with(".length"))
            .unwrap();
        let mut commands = [
            Command { port: 0, value: 1. },
            Command {
                port: width,
                value: 2.5,
            },
        ];
        assert!(trial.apply(&commands).is_err());
        assert_eq!(trial.preview(), &before);
        commands[0].value = 0.5;
        trial.apply(&commands).unwrap();
        trial
            .keep(owner.model().unwrap(), dir.path(), [1; 32], 1, || true)
            .unwrap();
        assert!(owner.move_door(-1.).contains("extend beyond"));
        assert!(owner.move_door(0.).starts_with("Moved"));
    }

    /// Completion check: the door moved shows at its new position in plan and section; saved
    /// and reopened, the source dimensions and materials are intact.
    #[test]
    fn a_moved_door_shows_in_plan_and_section_and_reopens() {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let mut s = Structure::open(dir.path()).expect("opened");
        assert!(s.lines()[0].starts_with("Plan at 1.2 m: south wall 4 m long, Door 0.55–1.45 m"));
        let sources = s.lines()[3].clone();
        assert!(
            sources.contains("Wall 4 m 4 × 0.2 × 2.7 m in Concrete"),
            "{sources}"
        );
        assert!(sources.contains("Door 0.9 × 0.2 × 2.1 m in Oak"));
        assert_eq!(
            s.act(MOVE, &["0.5".into()]),
            "Moved the door to 0.5 m from the south wall's centre"
        );
        assert!(s.lines()[0].starts_with("Plan at 1.2 m: south wall 4 m long, Door 2.05–2.95 m"));
        assert_eq!(
            s.lines()[1],
            "Section A–A: Wall 4 m 0–4 m from 0.2 to 2.9 m; Door 2.05–2.95 m from 0.2 to 2.3 m"
        );
        assert_eq!(
            s.act(REOPEN, &[]),
            "Reopened: dimensions, materials and the door's position as saved"
        );
        assert_eq!(s.lines()[3], sources);
        assert!(s.lines()[0].contains("Door 2.05–2.95 m"));
        assert!(
            s.act(MOVE, &["1.8".into()])
                .starts_with("Refused before acceptance · Outside its limits")
        );
    }
}
