//! Pin selection uses the complete hierarchy and the contact table from
//! the same revision. An individual KiCad file cannot resolve either link.

use super::{
    BTreeMap, Discipline, Error, Link, ObjectKey, ObjectRef, Resolved, RevisionId, Staged,
};
use crate::bench::{CONTACTS_PATH, Contacts};
use lince_ecad::kicad::{circuit::ProjectSheet, sheet::PinId};

fn lookup(staged: &BTreeMap<String, Staged>, key: &ObjectKey) -> Option<(ProjectSheet, PinId)> {
    let ObjectKey::SheetPin {
        sheet_path,
        symbol,
        pin,
    } = key
    else {
        return None;
    };
    let files = staged
        .iter()
        .filter_map(|(path, f)| {
            let name = path.strip_prefix("electronics/")?;
            (name.ends_with(".kicad_sch") || name.ends_with(".kicad_pro"))
                .then(|| (name.to_owned(), f.bytes.clone()))
        })
        .collect();
    let drawing = ProjectSheet::read(&files).ok()?;
    let id = drawing
        .placed_pin(&PinId {
            path: sheet_path.clone(),
            symbol: symbol.clone(),
            number: pin.clone(),
        })?
        .clone();
    Some((drawing, id))
}

pub(super) fn sheet_member(staged: &BTreeMap<String, Staged>, key: &ObjectKey) -> Option<String> {
    let (drawing, pin) = lookup(staged, key)?;
    let file = drawing.at(&pin.path)?.source().file();
    Some(format!("electronics/{file}"))
}

pub(super) fn resolve(
    staged: &BTreeMap<String, Staged>,
    object: &ObjectRef,
    revision: Option<RevisionId>,
) -> Result<Resolved, Error> {
    let (sheet, pin) =
        lookup(staged, &object.key).ok_or_else(|| Error::Unresolved(object.clone()))?;
    let graph = sheet.graph();
    let mut links = Vec::new();
    if let Some(index) = graph.group_of(&pin) {
        for peer in &graph.groups[index] {
            if *peer == pin || sheet.reference(peer).is_none() {
                continue;
            }
            links.push(Link::To {
                relation: "net",
                object: ObjectRef::new(
                    object.project.clone(),
                    object.occurrence.clone(),
                    Discipline::Electronics,
                    ObjectKey::SheetPin {
                        sheet_path: peer.path.clone(),
                        symbol: peer.symbol.clone(),
                        pin: peer.number.clone(),
                    },
                )?,
            });
        }
    }
    let label = sheet
        .label(&pin)
        .ok_or_else(|| Error::Unresolved(object.clone()))?;
    if links.is_empty() {
        links.push(Link::Missing {
            relation: "net",
            reason: format!("No other component terminal shares the intended net of {label}"),
            editor: "kicad-sheet",
        });
    }
    // The table names leads by annotation. A duplicate label cannot
    // establish which physical lead is in a socket.
    let contact = || -> Result<String, String> {
        if sheet.terminal(&label)? != &pin {
            return Err(format!("The label {label} no longer names this terminal"));
        }
        let reference = sheet.reference(&pin).ok_or("Missing symbol")?;
        let table = staged
            .get(CONTACTS_PATH)
            .ok_or("No contact table in this revision")?;
        let contacts = Contacts::read(&table.bytes).map_err(|e| e.to_string())?;
        contacts
            .socket_of(&reference, &pin.number)
            .map(str::to_owned)
            .ok_or_else(|| format!("No bench socket holds {label}"))
    };
    links.push(match contact() {
        Ok(hole) => Link::To {
            relation: "contact",
            object: ObjectRef::new(
                object.project.clone(),
                object.occurrence.clone(),
                Discipline::Bench,
                ObjectKey::Contact { hole },
            )?,
        },
        Err(reason) => Link::Missing {
            relation: "contact",
            reason,
            editor: "assembly-bindings",
        },
    });
    Ok(Resolved {
        object: object.clone(),
        revision,
        kind: object.key.kind(),
        value: None,
        links,
    })
}
