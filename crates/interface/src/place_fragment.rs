use crate::{
    offline_package::OneStore,
    place_form::Form,
    place_package_io::{catalogue, write_new},
};
use lince_scene::{
    doc::{Coordinate, Document, Occurrence, Pose},
    ids::{ObjectId, RevisionId, SlotId},
};
use lince_world::package::{
    export::{Catalogue, Profile, export, reachable},
    fixture::supplied,
    short,
};
use std::collections::BTreeMap;
const FORM: Form = Form {
    fields: &[
        (
            "Source workspace package (blank for the bundled bracket scene)",
            "",
        ),
        (
            "Selection min, max and new origin (metres)",
            "[[-10,-10,-10],[10,10,10],[0,0,0]]",
        ),
        (
            "Destination workspace package for placing (blank for an empty fictional world)",
            "",
        ),
        ("Occurrence translation (metres)", "[0,0,0]"),
        ("New output package", ""),
    ],
    actions: &[
        "Extract fragment",
        "Place shared instance",
        "Place editable copy",
        "Edit editable copy",
        "Inspect source package",
    ],
    apply,
};
fn subset(src: &Document, bounds: [[f64; 3]; 3]) -> Result<Document, String> {
    let [min, max, origin] = bounds;
    if (0..3).any(|i| min[i] > max[i] || !origin[i].is_finite()) {
        return Err("Invalid region".into());
    }
    let mut doc = Document::new();
    let back = Pose::at(origin.map(|x| Coordinate::binary(-x)));
    for (&slot, p) in &src.placements {
        let world = src
            .resolve(&Occurrence::top(slot))
            .map_err(|e| format!("{e:?}"))?
            .pose;
        let pos = world.metres();
        if (0..3).all(|i| pos[i] >= min[i] && pos[i] <= max[i]) {
            let mut p = p.clone();
            p.parent = None;
            p.pose = back.compose(&world);
            doc.placements.insert(slot, p);
        }
    }
    if doc.placements.is_empty() {
        return Err("No placement origins inside the selected region".into());
    }
    for key in reachable(src, doc.placements.values().map(|p| p.definition)) {
        doc.definitions.insert(key, src.definitions[&key].clone());
    }
    doc.validate().map_err(|e| format!("{e:?}"))?;
    Ok(doc)
}
fn place(
    src: &Document,
    dst: &mut Document,
    offset: [f64; 3],
    copy: bool,
) -> Result<BTreeMap<ObjectId, ObjectId>, String> {
    let translate = Pose::at(offset.map(Coordinate::binary));
    let mut revisions = BTreeMap::new();
    let mut parts = BTreeMap::new();
    let mut slots = BTreeMap::new();
    for (&id, d) in &src.definitions {
        revisions.insert(id, if copy { RevisionId::generate() } else { id });
        parts
            .entry(d.part)
            .or_insert_with(|| if copy { ObjectId::generate() } else { d.part });
    }
    for (&id, d) in &src.definitions {
        let mut d = d.clone();
        if copy {
            d.source = None;
            d.part = parts[&d.part];
            for r in &mut d.requires {
                *r = revisions[r]
            }
            d.requires.sort();
            for s in d.slots.values_mut() {
                s.definition = revisions[&s.definition]
            }
        }
        let key = revisions[&id];
        if dst.definitions.get(&key).is_some_and(|prior| prior != &d) {
            return Err("Destination holds a conflicting definition".into());
        }
        dst.definitions.insert(key, d);
    }
    for &s in src.placements.keys() {
        slots.insert(s, SlotId::generate());
    }
    for (&id, p) in &src.placements {
        let mut p = p.clone();
        p.definition = revisions[&p.definition];
        if let Some(parent) = p.parent {
            p.parent = Some(slots[&parent])
        } else {
            p.pose = translate.compose(&p.pose)
        }
        dst.placements.insert(slots[&id], p);
    }
    dst.validate().map_err(|e| format!("{e:?}"))?;
    Ok(parts)
}
/// The supplied bracket scene (the Offline package's), as its package reopens.
fn bundled() -> (Catalogue, Profile) {
    let f = supplied();
    (f.catalogue, f.profile)
}
/// An empty world under the bracket scene's grant: no documents but its own scene, no payloads.
fn fictional_world() -> (Catalogue, Profile) {
    let (mut cat, mut profile) = bundled();
    let scene = profile.scene;
    cat.payloads.clear();
    cat.documents.retain(|&id, _| id == scene);
    if let Some(world) = cat.documents.get_mut(&scene) {
        world.document.placements.clear();
        world.document.definitions.clear();
        world.name = "Fictional world".into();
    }
    profile.name = "Fictional world".into();
    (cat, profile)
}
fn package(
    text: &str,
    blank: fn() -> (Catalogue, Profile),
) -> Result<(Catalogue, Profile), String> {
    if text.trim().is_empty() {
        Ok(blank())
    } else {
        catalogue(&crate::place_form::path(text))
    }
}
/// A scene as a line: its placements and its definitions by name.
fn inspect(name: &str, doc: &Document) -> String {
    let mut names: BTreeMap<String, usize> = BTreeMap::new();
    for d in doc.definitions.values() {
        *names.entry(d.name.to_string()).or_default() += 1;
    }
    let list: Vec<String> = names
        .iter()
        .map(|(n, &count)| {
            if count > 1 {
                format!("{n} ×{count}")
            } else {
                n.clone()
            }
        })
        .collect();
    format!(
        "Scene “{name}” · {} placements · {} definitions: {}",
        doc.placements.len(),
        doc.definitions.len(),
        list.join(", ")
    )
}
/// The editable copy of the source fragment in the destination edited: each definition the
/// fragment does not hold (the copy's own revisions) renamed. The shared instance keeps the
/// fragment's revisions, so it must come out equal to them; the result is a new package.
fn edit_copy(v: &[String]) -> Result<(Vec<String>, String), String> {
    let (fragment, fp) = package(&v[0], bundled)?;
    let reference = &fragment
        .documents
        .get(&fp.scene)
        .ok_or("No source scene")?
        .document;
    let (mut dst, p) = package(&v[2], fictional_world)?;
    let target = dst
        .documents
        .get_mut(&p.scene)
        .ok_or("No destination scene")?;
    let mut renamed = 0;
    for (key, d) in target.document.definitions.iter_mut() {
        if !reference.definitions.contains_key(key) {
            d.name = format!("{} (edited copy)", d.name).into();
            renamed += 1;
        }
    }
    if renamed == 0 {
        return Err("The destination holds no editable copy of this fragment".into());
    }
    let shared = reference
        .definitions
        .iter()
        .all(|(k, d)| target.document.definitions.get(k) == Some(d));
    target.document.validate().map_err(|e| format!("{e:?}"))?;
    let exported = export(&dst, &p, &OneStore).map_err(|e| e.to_string())?;
    write_new(&crate::place_form::path(&v[4]), &exported)?;
    let scene = &dst.documents[&p.scene];
    Ok((
        v.to_vec(),
        format!(
            "Edited the editable copy: {renamed} definitions renamed · the shared instance's {} definitions {} the fragment's · wrote revision {} · {}",
            reference.definitions.len(),
            if shared { "equal" } else { "differ from" },
            short(&exported.root),
            inspect(&scene.name, &scene.document)
        ),
    ))
}
fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    if action == "Edit editable copy" {
        return edit_copy(v);
    }
    if action == "Inspect source package" {
        let (cat, profile) = package(&v[0], bundled)?;
        let scene = cat.documents.get(&profile.scene).ok_or("No source scene")?;
        return Ok((v.to_vec(), inspect(&scene.name, &scene.document)));
    }
    let (mut src, mut profile) = package(&v[0], bundled)?;
    let original = profile.scene;
    let mut holder = src.documents.remove(&original).ok_or("No source scene")?;
    let (cat, p) = if action == "Extract fragment" {
        let bounds = serde_json::from_str(&v[1]).map_err(|e| e.to_string())?;
        holder.document = subset(&holder.document, bounds)?;
        profile.scene = holder.document.id;
        profile.name = format!("Fragment of {}", holder.name);
        // Scene-wide terrain has no selected bounds; only element-owned geometry/support travels.
        src.payloads.retain(|p| p.owner != original.pid());
        src.documents.insert(profile.scene, holder);
        (src, profile)
    } else {
        let (mut dst, p) = package(&v[2], fictional_world)?;
        if profile.grant > p.grant || holder.rights > p.grant {
            return Err("Destination grant is narrower than the fragment; extract a compatible fragment first".into());
        }
        let target = dst
            .documents
            .get_mut(&p.scene)
            .ok_or("No destination scene")?;
        let offset = serde_json::from_str(&v[3]).map_err(|e| e.to_string())?;
        let parts = place(
            &holder.document,
            &mut target.document,
            offset,
            action == "Place editable copy",
        )?;
        for (id, d) in src.documents {
            if dst
                .documents
                .get(&id)
                .is_some_and(|prev| prev.document != d.document || prev.rights != d.rights)
            {
                return Err("Source document collision".into());
            }
            dst.documents.entry(id).or_insert(d);
        }
        for mut payload in src.payloads {
            let Some(id) = parts.get(&ObjectId(payload.owner)) else {
                continue;
            };
            payload.owner = id.pid();
            if !dst.payloads.iter().any(|q| {
                q.owner == payload.owner && q.name == payload.name && q.bytes == payload.bytes
            }) {
                dst.payloads.push(payload)
            }
        }
        (dst, p)
    };
    let exported = export(&cat, &p, &OneStore).map_err(|e| e.to_string())?;
    write_new(&crate::place_form::path(&v[4]), &exported)?;
    let scene = &cat.documents[&p.scene].document;
    Ok((
        v.to_vec(),
        format!(
            "Wrote revision {} with {} placements of {} definitions, {} payloads and {} attribution entries.",
            short(&exported.root),
            scene.placements.len(),
            scene.definitions.len(),
            exported.manifest.payloads.len(),
            exported.manifest.credits.len()
        ),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_fragment_placed_twice_and_its_copy_edited() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let mut v: Vec<String> = FORM.fields.iter().map(|(_, s)| s.to_string()).collect();
        v[1] = "[[-0.1,-1,-1],[0.3,1,1],[0.25,0,0]]".into();
        v[4] = at("fragment");
        let (_, r) = apply("Extract fragment", &v).unwrap();
        assert!(r.contains("with 2 placements of 4 definitions"), "{r}");
        v[0] = at("fragment");
        v[3] = "[10,0,0]".into();
        v[4] = at("world-1");
        let (_, r) = apply("Place shared instance", &v).unwrap();
        assert!(r.contains("with 2 placements of 4 definitions"), "{r}");
        v[2] = at("world-1");
        v[3] = "[20,0,0]".into();
        v[4] = at("world-2");
        let (_, r) = apply("Place editable copy", &v).unwrap();
        assert!(r.contains("with 4 placements of 8 definitions"), "{r}");
        v[2] = at("world-2");
        v[4] = at("world-3");
        let (_, r) = apply("Edit editable copy", &v).unwrap();
        assert!(
            r.contains("4 definitions renamed · the shared instance's 4 definitions equal"),
            "{r}"
        );
        let (_, r) = apply("Inspect source package", &v).unwrap();
        assert!(
            r.ends_with("2 placements · 4 definitions: Bracket, Bracket assembly, Screw, Washer"),
            "{r}"
        );
        v[0] = at("world-2");
        let (_, r) = apply("Inspect source package", &v).unwrap();
        assert!(
            r.ends_with(
                "4 placements · 8 definitions: Bracket ×2, Bracket assembly ×2, Screw ×2, Washer ×2"
            ),
            "{r}"
        );
        v[0] = at("world-3");
        let (_, r) = apply("Inspect source package", &v).unwrap();
        assert!(
            r.ends_with(
                "4 placements · 8 definitions: Bracket, Bracket (edited copy), Bracket assembly, Bracket assembly (edited copy), Screw, Screw (edited copy), Washer, Washer (edited copy)"
            ),
            "{r}"
        );
    }
    #[test]
    fn unrelated_copies_keep_independent_definitions() {
        let (s, _) = lince_scene::doc::bracket_assembly();
        let frag = subset(&s, [[-1e6; 3], [1e6; 3], [2., 0., 0.]]).unwrap();
        let mut d = Document::new();
        place(&frag, &mut d, [1., 0., 0.], false).unwrap();
        place(&frag, &mut d, [3., 0., 0.], true).unwrap();
        assert_eq!(d.placements.len(), 2 * frag.placements.len());
        assert_eq!(d.definitions.len(), 2 * frag.definitions.len());
    }
}

crate::place_form::declare_form!(
    "place_fragment",
    "Move a place fragment",
    "Extract permitted content from a workspace package and place shared or independently editable copies."
);
