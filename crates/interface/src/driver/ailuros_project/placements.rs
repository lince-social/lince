use std::rc::Rc;

use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Edit, Session};
use lince_scene::doc::{Definition, DefinitionKind, DocOp, Document, Placement, Pose};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};

use super::{Shared, project, refusal};

const WHAT: &str = "Place in Workspace";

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

pub(crate) fn nth(doc: &Document, n: usize) -> Option<SlotId> {
    doc.placements.keys().nth(n.checked_sub(1)?).copied()
}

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

fn refresh(shared: &Shared) {
    *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_project::session::Seed;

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

        let (again, more) =
            place_in(&mut session, &opened.project, Some(design), "ignored", 2).expect("two more");
        assert_eq!(again.key, ObjectKey::Definition(design));
        assert_eq!(more.len(), 2);
        assert_eq!(session.scene().definitions.len(), 1);
        assert_eq!(session.scene().placements.len(), 4);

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

        let generation = session.generation();
        let refused = place_in(&mut session, &opened.project, None, "", 1);
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(session.generation(), generation);
        assert_eq!(session.scene().placements.len(), 5);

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
