use crate::{
    offline_package::OneStore,
    place_form::Form,
    place_package_io::{catalogue, write_new},
};
use lince_scene::{
    doc::{Coordinate, Document, Occurrence, Pose},
    ids::{ObjectId, RevisionId, SlotId},
};
use lince_world::package::manifest::{Format, Purpose};
use lince_world::package::{
    Rights,
    export::{Catalogue, Profile, SourceDocument, SourcePayload, export, reachable},
    fixture::supplied,
    short,
};
use std::collections::{BTreeMap, BTreeSet};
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
        ("Second attributed source in the same frame (optional)", ""),
    ],
    actions: &[
        "Extract fragment",
        "Place shared instance",
        "Place editable copy",
        "Edit editable copy",
        "Inspect source package",
        "Preview selection",
    ],
    apply,
};
fn subset(src: &Document, bounds: [[f64; 3]; 3]) -> Result<Document, String> {
    selected(src, bounds, &BTreeSet::new())
}
fn selected(
    src: &Document,
    bounds: [[f64; 3]; 3],
    touching: &BTreeSet<SlotId>,
) -> Result<Document, String> {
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
        if touching.contains(&slot) || (0..3).all(|i| pos[i] >= min[i] && pos[i] <= max[i]) {
            let mut p = p.clone();
            p.parent = None;
            p.mount = None;
            p.relations.clear();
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
    // Avoid generating the bundled terrain, meshes and scan for an empty destination.
    let document = Document::new();
    let profile = Profile {
        name: "Fictional world".into(),
        scene: document.id,
        grant: Rights::Shared,
        max_level: 1,
        purposes: vec![Purpose::Draw, Purpose::Collide],
    };
    let mut cat = Catalogue::default();
    cat.documents.insert(
        profile.scene,
        SourceDocument {
            name: profile.name.clone(),
            document,
            rights: profile.grant,
            credit: None,
        },
    );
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
/// A mesh can do double duty as drawing and collision geometry. The manifest
/// pairs its credits by item name, so disambiguate names before exporting.
fn merge_payload(
    cat: &mut Catalogue,
    mut payload: SourcePayload,
    scene: &str,
) -> Result<(), String> {
    if let Some(existing) = cat.payloads.iter().find(|q| {
        q.owner == payload.owner
            && q.name == payload.name
            && q.level == payload.level
            && q.purpose == payload.purpose
    }) {
        if existing.bytes != payload.bytes
            || existing.credit != payload.credit
            || existing.rights != payload.rights
            || existing.format != payload.format
            || existing.required != payload.required
        {
            return Err("Conflicting geometry or attribution.".into());
        }
        return Ok(());
    }
    let original = payload.name.clone();
    let mut suffix = 0;
    while cat
        .payloads
        .iter()
        .any(|q| q.name == payload.name && q.credit != payload.credit)
        || cat
            .documents
            .values()
            .any(|d| d.name == payload.name && d.credit != payload.credit)
    {
        suffix += 1;
        payload.name = format!("{scene} · {original} · {suffix}");
    }
    cat.payloads.push(payload);
    Ok(())
}

/// Preserve source ownership and rights. A second package joins in the same
/// metric frame. Both sources must already be available for offline reading.
fn overlap(cat: &mut Catalogue, profile: &Profile, path: &str) -> Result<(), String> {
    let (mut second, p) = catalogue(&crate::place_form::path(path))?;
    if p.grant > profile.grant
        || p.max_level > profile.max_level
        || p.purposes
            .iter()
            .any(|purpose| !profile.purposes.contains(purpose))
    {
        return Err("Choose packages with compatible grants and detail profiles.".into());
    }
    let src = second
        .documents
        .remove(&p.scene)
        .ok_or("Missing second scene")?;
    let dst = cat
        .documents
        .get_mut(&profile.scene)
        .ok_or("Missing first scene")?;
    dst.rights = dst.rights.max(src.rights);
    let parts = place(&src.document, &mut dst.document, [0.; 3], false)?;
    for (key, doc) in second.documents {
        if cat.documents.get(&key).is_some_and(|d| {
            d.document != doc.document || d.rights != doc.rights || d.credit != doc.credit
        }) {
            return Err("Conflicting source revisions or credits.".into());
        }
        cat.documents.entry(key).or_insert(doc);
    }
    for mut payload in second.payloads {
        if !parts.contains_key(&ObjectId(payload.owner)) {
            continue;
        }
        if payload.credit.is_none() {
            payload.credit = src.credit.clone();
        }
        merge_payload(cat, payload, &src.name)?;
    }
    Ok(())
}

/// Test triangles against all six planes. Whole crossed objects are retained,
/// with the boundary reported in the preview instead of silently cutting UVs.
fn selection(
    cat: &Catalogue,
    doc: &Document,
    profile: &Profile,
    bounds: [[f64; 3]; 3],
) -> Result<(Document, String), String> {
    let [lo, hi, _] = bounds;
    let prism = lince_world::region_clip::Prism::new(
        vec![
            [lo[0], lo[1]],
            [hi[0], lo[1]],
            [hi[0], hi[1]],
            [lo[0], hi[1]],
        ],
        lo[2],
        hi[2],
    )?;
    let mut touching = BTreeSet::new();
    let mut cuts = BTreeMap::<String, usize>::new();
    let mut tested = 0usize;
    let mut products = BTreeMap::new();
    for (i, p) in cat.payloads.iter().enumerate() {
        if p.format == Format::Tile
            && p.rights <= profile.grant
            && p.level <= profile.max_level
            && profile.purposes.contains(&p.purpose)
            && p.owner != doc.id.pid()
        {
            let mesh =
                lince_world::tileset::payload::decode(&p.bytes).map_err(|e| e.to_string())?;
            products.insert(i, mesh);
        }
    }
    for &slot in doc.placements.keys() {
        for at in doc.occurrences(slot).map_err(|e| format!("{e:?}"))? {
            if doc.hidden(&at) {
                continue;
            }
            let r = doc.resolve(&at).map_err(|e| format!("{e:?}"))?;
            let part = doc.definitions[&r.definition].part.pid();
            for (&i, m) in &products {
                let p = &cat.payloads[i];
                if p.owner != part {
                    continue;
                }
                tested += m.triangles();
                if tested > 4_000_000 {
                    return Err("Narrow the source selection to four million triangles.".into());
                }
                for t in m.indices.as_chunks::<3>().0 {
                    let tri = t.map(|j| {
                        r.pose.apply(
                            (m.bounds.origin
                                + m.local_position(&m.vertices[j as usize]).as_dvec3())
                            .to_array(),
                        )
                    });
                    let (inside, outside) = prism.cut(tri);
                    if !inside.is_empty() {
                        touching.insert(slot);
                        if !outside.is_empty() {
                            *cuts.entry(format!("{} ({slot:?})", p.name)).or_default() += 1;
                        }
                    }
                }
            }
        }
    }
    let fragment = if touching.is_empty() {
        subset(doc, bounds)?
    } else {
        selected(doc, bounds, &touching)?
    };
    let expected = inventory(cat, &fragment, profile)?;
    Ok((
        fragment,
        format!(
            "Expected from selection {expected}. Crossing triangles retained with their objects {cuts:?}."
        ),
    ))
}

fn inventory(cat: &Catalogue, doc: &Document, profile: &Profile) -> Result<String, String> {
    let owners: BTreeSet<_> = doc.definitions.values().map(|d| d.part.pid()).collect();
    let mut credits = BTreeSet::new();
    if let Some(c) = cat
        .documents
        .get(&profile.scene)
        .and_then(|d| d.credit.as_ref())
    {
        credits.insert(c);
    }
    let mut sources = BTreeSet::new();
    let (mut triangles, mut textures, mut materials, mut support, mut raw) = (0, 0, 0, 0, 0);
    for d in doc.definitions.values() {
        if let Some(id) = d.source {
            sources.insert(id);
            if let Some(c) = cat.documents.get(&id).and_then(|d| d.credit.as_ref()) {
                credits.insert(c);
            }
        }
    }
    for p in &cat.payloads {
        if !owners.contains(&p.owner)
            || p.rights > profile.grant
            || p.level > profile.max_level
            || !profile.purposes.contains(&p.purpose)
        {
            continue;
        }
        if let Some(c) = &p.credit {
            credits.insert(c);
        }
        if p.purpose == Purpose::Collide {
            support += 1;
        }
        if p.format == Format::Tile {
            let m = lince_world::tileset::payload::decode(&p.bytes).map_err(|e| e.to_string())?;
            triangles += m.triangles();
            textures += m.textures.len();
            if p.purpose == Purpose::Draw {
                materials += 1;
            }
        } else {
            raw += 1;
        }
    }
    Ok(format!(
        "{} source documents, {triangles} triangle primitives, {textures} textures, {materials} draw tile material bindings, {support} collision payloads, {raw} opaque payloads, credits {credits:?}",
        sources.len() + 1
    ))
}

fn apply(action: &str, v: &[String]) -> Result<(Vec<String>, String), String> {
    if action == "Edit editable copy" {
        return edit_copy(v);
    }
    if action == "Inspect source package" {
        let (cat, profile) = package(&v[0], bundled)?;
        let scene = cat.documents.get(&profile.scene).ok_or("No source scene")?;
        return Ok((
            v.to_vec(),
            format!(
                "{}. {}",
                inventory(&cat, &scene.document, &profile)?,
                inspect(&scene.name, &scene.document)
            ),
        ));
    }
    let (mut src, mut profile) = package(&v[0], bundled)?;
    let extracting = matches!(action, "Extract fragment" | "Preview selection");
    if extracting && let Some(path) = v.get(5).filter(|s| !s.trim().is_empty()) {
        overlap(&mut src, &profile, path)?;
    }
    let mut preview = String::new();
    let original = profile.scene;
    let mut holder = src
        .documents
        .get(&original)
        .ok_or("No source scene")?
        .clone();
    let (cat, p) = if extracting {
        let bounds = serde_json::from_str(&v[1]).map_err(|e| e.to_string())?;
        let (fragment, report) = selection(&src, &holder.document, &profile, bounds)?;
        if action == "Preview selection" {
            return Ok((v.to_vec(), report));
        }
        preview = report;
        holder.document = fragment;
        profile.scene = holder.document.id;
        profile.name = format!("Fragment of {}", holder.name);
        // Scene-wide terrain has no selected bounds; only element-owned geometry/support travels.
        src.payloads.retain(|p| p.owner != original.pid());
        src.documents.remove(&original);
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
        src.documents.remove(&original);
        for (id, d) in src.documents {
            if dst.documents.get(&id).is_some_and(|prev| {
                prev.document != d.document || prev.rights != d.rights || prev.credit != d.credit
            }) {
                return Err("Source document collision".into());
            }
            dst.documents.entry(id).or_insert(d);
        }
        for mut payload in src.payloads {
            let Some(id) = parts.get(&ObjectId(payload.owner)) else {
                continue;
            };
            payload.owner = id.pid();
            if payload.credit.is_none() {
                payload.credit = holder.credit.clone();
            }
            if !p.purposes.contains(&payload.purpose) || payload.level > p.max_level {
                return Err("Destination excludes a fragment purpose or detail level.".into());
            }
            merge_payload(&mut dst, payload, &holder.name)?;
        }
        (dst, p)
    };
    let exported = export(&cat, &p, &OneStore).map_err(|e| e.to_string())?;
    write_new(&crate::place_form::path(&v[4]), &exported)?;
    let scene = &cat.documents[&p.scene].document;
    Ok((
        v.to_vec(),
        format!(
            "{preview} Wrote revision {} with {} placements of {} definitions, {} payloads and {} attribution entries.",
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
    use std::path::Path;

    #[test]
    fn blank_destination_preserves_the_bracket_grant_and_scene_metadata() {
        let (cat, profile) = package(" ", fictional_world).unwrap();
        let (reference, mut expected) = bundled();
        let original = &reference.documents[&expected.scene];
        assert_eq!(cat.documents.len(), 1);
        assert!(cat.payloads.is_empty());
        let world = &cat.documents[&profile.scene];
        assert_eq!(world.name, "Fictional world");
        assert_eq!(world.rights, original.rights);
        assert_eq!(world.credit, original.credit);
        assert_eq!(world.document.id, profile.scene);
        assert_eq!(world.document.canvas, original.document.canvas);
        assert_eq!(world.document.calibration, original.document.calibration);
        assert!(world.document.placements.is_empty());
        assert!(world.document.definitions.is_empty());
        expected.scene = world.document.id;
        expected.name = world.name.clone();
        expected.purposes.push(Purpose::Collide);
        assert_eq!(profile, expected);

        let (next, p) = fictional_world();
        assert_ne!(p.scene, profile.scene);
        assert_ne!(next.documents[&p.scene].document.root, world.document.root);
    }

    #[test]
    fn two_sources_keep_credits_and_collision_after_offline_placement_and_edit() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        for name in ["East", "West"] {
            let (mut cat, mut p) = bundled();
            p.purposes.push(Purpose::Collide);
            let scene = cat.documents.get_mut(&p.scene).unwrap();
            scene.name = name.into();
            scene.credit = Some((name.into(), "CC0-1.0".into()));
            cat.payloads.retain(|q| q.name == "Bracket surface");
            let mut support = cat.payloads[0].clone();
            support.purpose = Purpose::Collide;
            cat.payloads.push(support);
            write_new(Path::new(&at(name)), &export(&cat, &p, &OneStore).unwrap()).unwrap();
        }
        let mut v: Vec<String> = FORM.fields.iter().map(|(_, s)| s.to_string()).collect();
        v[0] = at("East");
        v[5] = at("West");
        // The slab crosses both brackets while excluding their placement origins.
        v[1] = "[[0.01,-1,-1],[0.03,1,1],[0,0,0]]".into();
        v[4] = at("fragment");
        let (_, report) = apply("Extract fragment", &v).unwrap();
        assert!(report.contains("2 collision payloads"), "{report}");
        assert!(
            report.contains("Crossing triangles retained with their objects {\""),
            "{report}"
        );
        std::fs::remove_file(&v[0]).unwrap();
        std::fs::remove_file(&v[5]).unwrap();
        v[0] = at("fragment");
        let (_, offline) = apply("Inspect source package", &v).unwrap();
        assert!(
            offline.contains("East") && offline.contains("West"),
            "{offline}"
        );
        let (src, fp) = catalogue(Path::new(&v[0])).unwrap();
        let original = &src.documents[&fp.scene].document;
        assert_eq!(original.placements.len(), 2);
        v[4] = at("shared");
        apply("Place shared instance", &v).unwrap();
        v[2] = at("shared");
        v[3] = "[5,0,0]".into();
        v[4] = at("copies");
        apply("Place editable copy", &v).unwrap();
        v[2] = at("copies");
        v[4] = at("edited");
        apply("Edit editable copy", &v).unwrap();
        let (edited, p) = catalogue(Path::new(&v[4])).unwrap();
        let scene = &edited.documents[&p.scene].document;
        for (id, def) in &original.definitions {
            assert_eq!(&scene.definitions[id], def);
        }
        for placement in scene.placements.values() {
            let name = &scene.definitions[&placement.definition].name;
            assert_eq!(
                name.ends_with("(edited copy)"),
                placement.pose.metres()[0] == 5.
            );
        }
        for source in ["East", "West"] {
            for purpose in [Purpose::Draw, Purpose::Collide] {
                assert_eq!(
                    edited
                        .payloads
                        .iter()
                        .filter(|q| q.purpose == purpose
                            && q.credit
                                .as_ref()
                                .is_some_and(|(by, licence)| by == source && licence == "CC0-1.0"))
                        .count(),
                    2
                );
            }
        }
        assert_eq!(apply("Inspect source package", &v).unwrap().1, offline);
    }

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
