//! Public visitor view of a host-side catalogue. Project before chunking: even denied node IDs
//! must not survive in a public document header, placement, reference or payload list.
use super::{
    DocumentForm, Rights,
    export::{Catalogue, Export, Profile, SourceDocument, export, reachable},
    manifest::Purpose,
};
use lince_scene::{
    doc::Document,
    ids::{DocumentId, RevisionId},
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
fn visible(cat: &Catalogue, doc: &Document, root: RevisionId) -> bool {
    reachable(doc, [root]).into_iter().all(|r| {
        doc.definitions.get(&r).is_some_and(|d| {
            !d.local_only
                && d.source.is_none_or(|id| {
                    cat.documents.get(&id).is_some_and(|s| {
                        s.rights == Rights::Public
                            && s.document
                                .definitions
                                .get(&r)
                                .is_some_and(|original| !original.local_only)
                    })
                })
        })
    })
}
/// The anonymous host grant is fixed at public. A visitor may narrow the detail and purposes.
pub fn publish(
    cat: &Catalogue,
    scene: DocumentId,
    max_level: u8,
    purposes: Vec<Purpose>,
    form: &dyn DocumentForm,
) -> Result<Export, String> {
    let src = cat
        .documents
        .get(&scene)
        .filter(|d| d.rights == Rights::Public)
        .ok_or("No public place is available")?;
    src.document
        .validate()
        .map_err(|_| "Invalid host document")?;
    let mut root = src.document.clone();
    root.canvas = None;
    root.placements
        .retain(|_, p| visible(cat, &src.document, p.definition));
    loop {
        let held = root.placements.keys().copied().collect::<BTreeSet<_>>();
        let count = held.len();
        root.placements
            .retain(|_, p| p.parent.is_none_or(|s| held.contains(&s)));
        if root.placements.len() == count {
            break;
        }
    }
    // A Record or Room link has no anonymous-read proof in a model package.
    for p in root.placements.values_mut() {
        p.record = None
    }
    let used = reachable(&root, root.placements.values().map(|p| p.definition));
    root.definitions.retain(|r, _| used.contains(r));
    let mut selections = BTreeMap::<DocumentId, BTreeSet<RevisionId>>::new();
    let mut todo = VecDeque::new();
    for (&id, d) in &root.definitions {
        if let Some(source) = d.source {
            todo.push_back((source, id))
        }
    }
    while let Some((source, id)) = todo.pop_front() {
        if source == scene
            || selections
                .get(&source)
                .is_some_and(|keys| keys.contains(&id))
        {
            continue;
        }
        let s = cat
            .documents
            .get(&source)
            .filter(|s| s.rights == Rights::Public)
            .ok_or("A mandatory public source is unavailable")?;
        if !visible(cat, &s.document, id) {
            return Err("A selected definition depends on a restricted source".into());
        }
        for k in reachable(&s.document, [id]) {
            if selections.entry(source).or_default().insert(k) {
                if let Some(other) = s.document.definitions[&k].source {
                    todo.push_back((other, k))
                }
            }
        }
    }
    let mut published = Catalogue::default();
    let mut owners = BTreeSet::from([scene.pid()]);
    for (id, keys) in selections {
        let old = &cat.documents[&id];
        let mut doc = old.document.clone();
        doc.canvas = None;
        doc.placements.clear();
        doc.definitions.retain(|r, _| keys.contains(r));
        owners.extend(doc.definitions.values().map(|d| d.part.pid()));
        published.documents.insert(
            id,
            SourceDocument {
                document: doc,
                ..old.clone()
            },
        );
    }
    owners.extend(root.definitions.values().map(|d| d.part.pid()));
    published.documents.insert(
        scene,
        SourceDocument {
            document: root,
            ..src.clone()
        },
    );
    for p in &cat.payloads {
        if owners.contains(&p.owner) && p.level <= max_level && purposes.contains(&p.purpose) {
            if p.rights > Rights::Public {
                if p.required {
                    return Err("A mandatory payload is unavailable to the public visitor".into());
                }
                continue;
            }
            published.payloads.push(p.clone());
        }
    }
    let profile = Profile {
        name: "Public offline place".into(),
        scene,
        grant: Rights::Public,
        max_level,
        purposes,
    };
    export(&published, &profile, form).map_err(|e| e.to_string())
}
