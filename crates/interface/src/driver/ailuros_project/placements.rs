//! `Place in Workspace` as scene edits (01): every copy the room places is a real placement of
//! one shared design revision in the session's scene, published through one guarded edit and
//! saved in `assembly/scene.json`.
//!
//! **One design, many placements, no stock.** The copies share one definition: the room's when
//! the scene still holds it, else the selection's when it names a definition the scene holds,
//! else a new part definition defined in the same edit. Each copy is a placement of its own slot
//! with no physical unit: cloning a design creates no physical stock. A copy's reference resolves
//! in every view and after a reopen, because the placement it names is in the design.
//!
//! **A design alternative is a design of its own** (`Place new design`): a new part definition
//! and one placement of it, so a host and the parts tried on it can be told apart.
//!
//! [`place_in`] is the whole edit on a bare [`Session`]; [`place_copies`] adds what the Castle
//! shares (the room's definition, the selection and the staged contents it lists).

use std::rc::Rc;

use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Edit, Session};
use lince_scene::doc::{Definition, DefinitionKind, DocOp, Document, Placement, Pose};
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
    let source = shared.work.lamps.borrow().source.clone();
    let design = {
        let session = shared.session.borrow();
        let held = |object: Option<ObjectRef>| match object.map(|o| o.key) {
            Some(ObjectKey::Definition(key)) if session.scene().definitions.contains_key(&key) => {
                Some(key)
            }
            _ => None,
        };
        let room = shared.work.room.borrow().definition.clone();
        if source.is_some() { held(room) } else { held(room).or_else(|| held(shared.selected())) }
    };
    let placed = match source {
        Some(source) => super::lamps::source::place(&mut shared.session.borrow_mut(), &source, design, count)?,
        None => place_in(&mut shared.session.borrow_mut(), &shared.project, design, name, count)?,
    };
    refresh(shared);
    Ok(placed)
}

/// Places `count` placements of `design`, or of a new part design named `name` when `design` is
/// `None` or not in the scene, as one guarded scene edit of `session`. Returns the definition and
/// the placements, in order; refused whole, with nothing placed.
pub(crate) fn place_in(
    session: &mut Session,
    project: &ProjectId,
    design: Option<RevisionId>,
    name: &str,
    count: u64,
) -> Result<(ObjectRef, Vec<ObjectRef>), String> {
    let reference = |key: ObjectKey| {
        ObjectRef::new(project.clone(), Vec::new(), Discipline::Assembly, key)
            .map_err(|e| refusal(WHAT, &e))
    };
    let mut ops = Vec::new();
    let design = match design.filter(|key| session.scene().definitions.contains_key(key)) {
        Some(key) => key,
        None => {
            let (key, define) = new_design(name);
            ops.push(define);
            key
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
    publish(session, WHAT, ops)?;
    Ok((reference(ObjectKey::Definition(design))?, placed))
}

/// `Place new design`: a new part design named `name` and one placement of it, as one guarded
/// scene edit. A design alternative is a design of its own, never a copy's private state.
pub(crate) fn place_design(shared: &Rc<Shared>, name: &str) -> Result<SlotId, String> {
    let (design, define) = new_design(name);
    let slot = SlotId::generate();
    let place = DocOp::Place {
        slot,
        placement: Placement::new(design, Pose::IDENTITY),
    };
    publish(
        &mut shared.session.borrow_mut(),
        "Place new design",
        vec![define, place],
    )?;
    refresh(shared);
    Ok(slot)
}

/// Placement `n` of the design, counted from 1 in the order of their identities: the number the
/// Castle's placement fields take.
pub(crate) fn nth(doc: &Document, n: usize) -> Option<SlotId> {
    doc.placements.keys().nth(n.checked_sub(1)?).copied()
}

/// The placement `typed` names: a placement number, or the name of a design placed exactly once.
pub(crate) fn find(doc: &Document, typed: &str) -> Result<SlotId, String> {
    let typed = typed.trim();
    if let Ok(n) = typed.parse::<usize>() {
        return nth(doc, n).ok_or_else(|| {
            format!(
                "the design has {} placement(s); there is no placement {n}",
                doc.placements.len()
            )
        });
    }
    let named: Vec<SlotId> = doc
        .placements
        .iter()
        .filter(|(_, p)| {
            doc.definitions
                .get(&p.definition)
                .is_some_and(|d| &*d.name == typed)
        })
        .map(|(slot, _)| *slot)
        .collect();
    match named.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!("no placement is of a design named {typed:?}")),
        many => Err(format!(
            "{} placements are of {typed:?}; name one by its number",
            many.len()
        )),
    }
}

/// A placement as the Castle names it: its number and its design's name.
pub(crate) fn name_of(doc: &Document, slot: SlotId) -> String {
    let design = doc
        .placements
        .get(&slot)
        .and_then(|p| doc.definitions.get(&p.definition))
        .map_or_else(|| "?".to_owned(), |d| d.name.to_string());
    match doc.placements.keys().position(|s| *s == slot) {
        Some(i) => format!("placement {} ({design})", i + 1),
        None => format!("placement {slot} (not in the design)"),
    }
}

/// A new part design named `name`, and the op that defines it.
fn new_design(name: &str) -> (RevisionId, DocOp) {
    let key = RevisionId::generate();
    let define = DocOp::Define {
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
    };
    (key, define)
}

/// Previews and applies `ops` as one guarded scene edit of `session`, or says why nothing
/// changed.
fn publish(session: &mut Session, what: &str, ops: Vec<DocOp>) -> Result<(), String> {
    let preview = session
        .preview(&Edit::Scene(ops))
        .map_err(|e| refusal(what, &e))?;
    if let Some(conflict) = preview.conflicts.first() {
        return Err(format!("{what} · nothing was placed: {conflict}"));
    }
    session.apply(preview).map_err(|e| refusal(what, &e))?;
    Ok(())
}

/// The staged contents every view of the session lists, read again after a scene edit.
fn refresh(shared: &Shared) {
    *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::Seed;

    /// `place_in` on a bare session: a new design and two placements of it in one guarded edit;
    /// two more of the same design in a second; a design the scene does not hold is replaced by a
    /// new one named as asked; and nothing is placed when the edit is refused.
    #[test]
    fn place_in_places_real_placements_of_one_design() {
        let (mut session, opened) = Session::new_project("Room", Seed::Sheet).expect("a project");
        let generation = session.generation();
        let (definition, placed) =
            place_in(&mut session, &opened.project, None, "Lamp", 2).expect("two lamps");
        assert_eq!(session.generation(), generation.next(), "one guarded edit");
        let ObjectKey::Definition(design) = definition.key else {
            panic!("a definition: {definition:?}");
        };
        assert_eq!(session.scene().definitions.len(), 1);
        assert_eq!(&*session.scene().definitions[&design].name, "Lamp");
        assert_eq!(placed.len(), 2);
        for object in &placed {
            let ObjectKey::Placement(slot) = object.key else {
                panic!("a placement: {object:?}");
            };
            let placement = &session.scene().placements[&slot];
            assert_eq!(placement.definition, design);
            assert!(placement.installation.is_none(), "no physical stock");
            assert!(session.resolve(object).is_ok(), "{object:?} resolves");
        }

        // The same design again: two more placements, no second definition.
        let (again, more) =
            place_in(&mut session, &opened.project, Some(design), "ignored", 2).expect("two more");
        assert_eq!(again.key, ObjectKey::Definition(design));
        assert_eq!(more.len(), 2);
        assert_eq!(session.scene().definitions.len(), 1);
        assert_eq!(session.scene().placements.len(), 4);

        // A design the scene does not hold: a new one, named as asked.
        let (other, _) = place_in(
            &mut session,
            &opened.project,
            Some(RevisionId::generate()),
            "Host",
            1,
        )
        .expect("a host");
        let ObjectKey::Definition(host) = other.key else {
            panic!("a definition: {other:?}");
        };
        assert_ne!(host, design);
        assert_eq!(&*session.scene().definitions[&host].name, "Host");
        assert_eq!(session.scene().placements.len(), 5);

        // An empty name is no definition: refused whole, nothing placed.
        let generation = session.generation();
        let refused = place_in(&mut session, &opened.project, None, "", 1);
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(session.generation(), generation);
        assert_eq!(session.scene().placements.len(), 5);

        // The placements are numbered in the order of their identities.
        let doc = session.scene();
        let first = nth(doc, 1).expect("placement 1");
        assert_eq!(first, *doc.placements.keys().next().expect("one"));
        assert!(name_of(doc, first).starts_with("placement 1 ("));
        assert_eq!(nth(doc, 0), None);
        assert_eq!(nth(doc, 6), None);
        assert_eq!(find(doc, "1"), Ok(first));
        let host_slot = doc
            .placements
            .iter()
            .find(|(_, p)| p.definition == host)
            .map(|(slot, _)| *slot)
            .expect("the host is placed");
        assert_eq!(find(doc, "Host"), Ok(host_slot), "a design placed once is found by name");
        assert!(find(doc, "Lamp").is_err(), "four lamps: a name is not enough");
        assert!(find(doc, "Nothing").is_err());
    }
}
