use std::path::Path;

use lince_scene::doc::{Coordinate, Pose};
use lince_scene::ids::{DocumentId, SlotId};
use lince_scene::pid::Pid;
use lince_world::package::Rights;
use lince_world::package::export::{Catalogue, Profile, export};
use lince_world::package::fixture::{Supplied, supplied};

use crate::offline_package::OneStore;
use crate::place_package_io::write_new;

pub const TITLE: &str = "Write place packages";
pub const FOLDER: &str = "Place package folder";
pub const FIRST: SlotId = SlotId(Pid(0x0000_0000_0000_7000_8000_0000_0000_0091));
pub const SECOND: SlotId = SlotId(Pid(0x0000_0000_0000_7000_8000_0000_0000_0092));

pub fn write(folder: &str) -> (String, Vec<String>) {
    let mut lines = Vec::new();
    match write_all(Path::new(folder), &mut lines) {
        Ok(()) => (
            format!("{TITLE}: {} packages written to {folder}", lines.len()),
            lines,
        ),
        Err(e) => (format!("{TITLE}: {e}"), lines),
    }
}

fn one(
    folder: &Path,
    name: &str,
    catalogue: &Catalogue,
    profile: &Profile,
    drop_mandatory: bool,
) -> Result<String, String> {
    let mut out = export(catalogue, profile, &OneStore).map_err(|e| e.to_string())?;
    let mut note = String::new();
    if drop_mandatory {
        let entry = out
            .manifest
            .payloads
            .iter()
            .find(|p| p.required)
            .ok_or("no mandatory payload to take out")?;
        let chunk = entry.blobs().into_iter().next().ok_or("an empty payload")?;
        note = format!(" · the chunk of mandatory {} taken out", entry.name);
        out.blobs.remove(&chunk);
    }
    write_new(&folder.join(name), &out)?;
    Ok(format!(
        "{name} · {} documents · {} mandatory and {} optional payloads{note}",
        out.report.documents.len(),
        out.report.required_payloads,
        out.report.optional_payloads
    ))
}

fn scene(
    catalogue: &mut Catalogue,
    id: DocumentId,
) -> Result<&mut lince_world::package::export::SourceDocument, String> {
    catalogue
        .documents
        .get_mut(&id)
        .ok_or_else(|| "the supplied scene is missing".to_string())
}

fn place(catalogue: &mut Catalogue, id: DocumentId, slot: SlotId, x: f64) -> Result<(), String> {
    let p = scene(catalogue, id)?
        .document
        .placements
        .get_mut(&slot)
        .ok_or("the assembly's placement is missing")?;
    p.pose = Pose::at([x, 0.0, 0.0].map(Coordinate::binary));
    Ok(())
}

fn write_all(folder: &Path, lines: &mut Vec<String>) -> Result<(), String> {
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    let Supplied {
        mut catalogue,
        profile,
        scene: id,
        ..
    } = supplied();
    scene(&mut catalogue, id)?.rights = Rights::Public;
    let owner = Profile {
        grant: Rights::Private,
        ..profile
    };
    lines.push(one(
        folder,
        "host-denied.workspace",
        &catalogue,
        &owner,
        false,
    )?);
    for p in &mut catalogue.payloads {
        if p.required {
            p.rights = Rights::Public;
        }
    }
    lines.push(one(
        folder,
        "host-public.workspace",
        &catalogue,
        &owner,
        false,
    )?);
    lines.push(one(
        folder,
        "host-missing.workspace",
        &catalogue,
        &owner,
        true,
    )?);

    let Supplied {
        mut catalogue,
        profile,
        scene: id,
        ids,
        ..
    } = supplied();
    let doc = &mut scene(&mut catalogue, id)?.document;
    for (old, new) in [(ids.first, FIRST), (ids.second, SECOND)] {
        let p = doc
            .placements
            .remove(&old)
            .ok_or("the assembly's placement is missing")?;
        doc.placements.insert(new, p);
    }
    lines.push(one(
        folder,
        "generator-previous.workspace",
        &catalogue,
        &profile,
        false,
    )?);
    let mut generated = catalogue.clone();
    place(&mut generated, id, FIRST, 9.0)?;
    place(&mut generated, id, SECOND, 5.0)?;
    lines.push(one(
        folder,
        "generator-new.workspace",
        &generated,
        &profile,
        false,
    )?);
    place(&mut catalogue, id, FIRST, 7.0)?;
    lines.push(one(
        folder,
        "edited.workspace",
        &catalogue,
        &profile,
        false,
    )?);
    Ok(())
}
