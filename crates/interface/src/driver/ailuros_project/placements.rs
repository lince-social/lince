//! `Place in Workspace` as scene edits (01): every copy the room places is a real placement of
//! one shared design revision in the session's scene, published through one guarded edit and
//! saved in `assembly/scene.json`.
//!
//! **One design, many placements, no stock.** The copies share one definition: the room's when
//! the scene still holds it, else the selection's when it names a definition the scene holds,
//! else a new part definition defined in the same edit. Each copy is a placement of its own slot
//! with no physical unit: cloning a design creates no physical stock. A copy's reference resolves
//! in every view and after a reopen, because the placement it names is in the design.

use std::rc::Rc;

use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::Edit;
use lince_scene::doc::{Definition, DefinitionKind, DocOp, Placement, Pose};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};

use super::{Shared, project, refusal};

/// What `Place in Workspace` is called in what it says.
const WHAT: &str = "Place in Workspace";

/// Places `count` copies of the room's design, named `name` when it is defined here, as one
/// guarded scene edit. Returns the shared definition and the new placements, in order, or the
/// refusal in a builder's words, with nothing placed.
pub(crate) fn place_copies(
    shared: &Rc<Shared>,
    name: &str,
    count: u64,
) -> Result<(ObjectRef, Vec<ObjectRef>), String> {
    let reference = |key: ObjectKey| {
        ObjectRef::new(shared.project.clone(), Vec::new(), Discipline::Assembly, key)
            .map_err(|e| refusal(WHAT, &e))
    };
    let mut ops = Vec::new();
    let design = {
        let session = shared.session.borrow();
        let held = |object: Option<ObjectRef>| match object.map(|o| o.key) {
            Some(ObjectKey::Definition(key)) if session.scene().definitions.contains_key(&key) => {
                Some(key)
            }
            _ => None,
        };
        let room = shared.work.room.borrow().definition.clone();
        match held(room).or_else(|| held(shared.selected())) {
            Some(key) => key,
            None => {
                let key = RevisionId::generate();
                ops.push(DocOp::Define {
                    key,
                    definition: Definition {
                        part: ObjectId::generate(),
                        name: name.into(),
                        kind: DefinitionKind::Part,
                        source: None,
                        requires: Vec::new(),
                        local_only: false,
                        slots: Default::default(),
                    },
                });
                key
            }
        }
    };
    let mut placed = Vec::new();
    for _ in 0..count {
        let slot = SlotId::generate();
        ops.push(DocOp::Place {
            slot,
            placement: Placement::new(design, Pose::IDENTITY),
        });
        placed.push(reference(ObjectKey::Placement(slot))?);
    }
    let edit = Edit::Scene(ops);
    let preview = shared
        .session
        .borrow()
        .preview(&edit)
        .map_err(|e| refusal(WHAT, &e))?;
    if let Some(conflict) = preview.conflicts.first() {
        return Err(format!("{WHAT} · nothing was placed: {conflict}"));
    }
    shared
        .session
        .borrow_mut()
        .apply(preview)
        .map_err(|e| refusal(WHAT, &e))?;
    *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
    Ok((reference(ObjectKey::Definition(design))?, placed))
}
