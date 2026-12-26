use super::*;
use lince_components::composition::part_path;
use nucleus::component::{ComponentState, Composition, EventBinding, Part};
use std::collections::BTreeMap;

fn shape(g: &api::Geometry) -> Result<([i32; 2], [u32; 2]), String> {
    if g.position.iter().any(|n| n.abs() > 100_000.) || g.size.iter().any(|n| *n > 10_000.) {
        return Err("A portable part is limited to 10,000 units per side.".into());
    }
    Ok((
        g.position.map(|x| x.round() as i32),
        g.size.map(|x| x.round().max(1.) as u32),
    ))
}

fn part(id: &str, g: &api::Geometry, component: &api::Component) -> Result<Part, String> {
    let state = match component {
        api::Component::Builtin { state } => state.clone(),
        api::Component::Composition { .. } | api::Component::Authored { .. } => {
            ComponentState::Composition {
                composition: composition(component, g)?,
            }
        }
        api::Component::Native { .. } => {
            return Err("Place this native component directly on the canvas.".into());
        }
    };
    let (position, size) = shape(g)?;
    Ok(Part {
        id: id.into(),
        position,
        size,
        component: state,
        settings: Default::default(),
        events: Vec::new(),
    })
}

pub(super) fn composition(c: &api::Component, g: &api::Geometry) -> Result<Composition, String> {
    match c {
        api::Component::Builtin {
            state: ComponentState::Composition { composition },
        } => Ok(composition.clone()),
        api::Component::Builtin { state } => {
            let mut bounds = g.clone();
            bounds.position = [0.; 2];
            Ok(Composition {
                name: state.kind().into(),
                parts: vec![part("content", &bounds, c)?],
                origin: None,
            })
        }
        api::Component::Composition { composition: c } => {
            let mut parts = Vec::new();
            for p in &c.parts {
                let mut result = part(&p.id, &p.geometry, &p.component)?;
                result.events = p.events.clone();
                parts.push(result);
            }
            Ok(Composition {
                name: c.name.clone(),
                parts,
                origin: c.origin.clone(),
            })
        }
        api::Component::Authored { base, edits } => {
            let mut doc = composition(base, g)?;
            let mut parents = BTreeMap::new();
            for (id, added) in &edits.added {
                let empty = api::Component::Builtin {
                    state: ComponentState::Text {
                        text: String::new(),
                    },
                };
                let p = part(
                    id,
                    &api::Geometry {
                        position: [0.; 2],
                        size: added.size,
                    },
                    added.component.as_ref().unwrap_or(&empty),
                )?;
                doc.parts.push(p);
                parents.insert(id.clone(), added.parent.clone());
            }
            let mut present = BTreeSet::new();
            edit_parts(&mut doc, "root", edits, &mut parents, &mut present)?;
            if edits
                .parts
                .keys()
                .any(|id| id != "root" && !present.contains(id))
                || edits.groups.values().flatten().any(|id| {
                    !present.contains(id) || edits.parts.get(id).is_some_and(|edit| edit.removed)
                })
            {
                return Err("A portable part or group member is unavailable.".into());
            }
            let local: BTreeMap<_, _> = doc
                .parts
                .iter()
                .map(|p| (part_path("root", &p.id), p.position))
                .collect();
            for p in &mut doc.parts {
                let key = part_path("root", &p.id);
                let mut cursor = &key;
                let mut visited = BTreeSet::new();
                while let Some(parent) = parents.get(cursor).filter(|p| p.as_str() != "root") {
                    if !visited.insert(parent) {
                        return Err("Cyclic authored part hierarchy.".into());
                    }
                    let at = local.get(parent).ok_or("Authored parent is missing.")?;
                    for (i, delta) in at.iter().enumerate() {
                        p.position[i] = p.position[i]
                            .checked_add(*delta)
                            .ok_or("Authored part position overflow.")?;
                    }
                    cursor = parent;
                }
            }
            for behavior in edits.behaviors.values().filter(|b| b.enabled) {
                let p = doc
                    .parts
                    .iter_mut()
                    .find(|p| part_path("root", &p.id) == behavior.part)
                    .ok_or("The event source no longer exists.")?;
                p.events.push(EventBinding {
                    event: behavior.event.clone(),
                    action: behavior.action.clone(),
                });
            }
            if edits.links.values().any(|l| l.enabled) {
                return Err("Part-to-part links require the native event host.".into());
            }
            doc.validate()?;
            Ok(doc)
        }
        api::Component::Native { .. } => {
            Err("This native component has its own placement factory.".into())
        }
    }
}

fn edit_parts(
    doc: &mut Composition,
    owner: &str,
    edits: &api::authoring::Edits,
    parents: &mut BTreeMap<String, String>,
    present: &mut BTreeSet<String>,
) -> Result<(), String> {
    for part in &mut doc.parts {
        let id = part_path(owner, &part.id);
        if !present.insert(id.clone()) {
            return Err("Ambiguous portable part identity.".into());
        }
        if let Some(edit) = edits.parts.get(&id) {
            if let Some(parent) = &edit.parent {
                if owner != "root" {
                    return Err("Keep nested parts with their composition state owner.".into());
                }
                parents.insert(id.clone(), parent.clone());
            }
            if let Some(text) = &edit.text {
                match &mut part.component {
                    ComponentState::Text { text: t } => *t = text.clone(),
                    ComponentState::Button { label, .. } => *label = text.clone(),
                    _ => return Err("Choose a part with editable text.".into()),
                }
            }
            part.settings.extend(edit.settings.clone());
            if let Some(geom) = &edit.geometry {
                (part.position, part.size) = shape(geom)?;
            }
            if edit.native_actions_enabled == Some(false) {
                part.events.clear();
                if let ComponentState::Button { label, .. } = &part.component {
                    part.component = ComponentState::Text {
                        text: label.clone(),
                    };
                }
            }
            if edit.tokens.iter().any(|(key, token)| {
                !matches!(key.as_str(), "background" | "border")
                    || !matches!(token, api::authoring::TokenValue::Color(_))
            }) || !edit.token_uses.is_empty()
                || edit.style != Default::default()
                || edit.layout.is_some()
                || edit.layout_parent.is_some()
                || edit.layout_detached
            {
                return Err("Portable parts accept background and border colors only.".into());
            }
        }
        if let ComponentState::Composition { composition } = &mut part.component {
            edit_parts(composition, &id, edits, parents, present)?;
        }
    }
    doc.parts.retain(|p| {
        !edits
            .parts
            .get(&part_path(owner, &p.id))
            .is_some_and(|e| e.removed)
    });
    doc.parts.sort_by_cached_key(|p| {
        edits
            .parts
            .get(&part_path(owner, &p.id))
            .and_then(|edit| edit.order)
            .unwrap_or(usize::MAX)
    });
    Ok(())
}

pub(super) fn portable_parts(doc: &Composition) -> Vec<(String, String, &Part)> {
    fn walk<'a>(doc: &'a Composition, owner: &str, out: &mut Vec<(String, String, &'a Part)>) {
        for part in &doc.parts {
            let key = part_path(owner, &part.id);
            out.push((key.clone(), owner.to_owned(), part));
            if let ComponentState::Composition { composition } = &part.component {
                walk(composition, &key, out);
            }
        }
    }
    let mut parts = Vec::new();
    walk(doc, "root", &mut parts);
    parts
}

pub(super) fn inspect(element: &mut api::authoring::Element, offset: usize, limit: usize) {
    let c = &element.placement.component;
    let edits = api::authoring::edits(c);
    let mut parts = vec![(
        "root".to_owned(),
        None,
        element.placement.geometry.clone(),
        None,
        "Component".to_owned(),
    )];
    if let Ok(doc) = composition(c, &element.placement.geometry) {
        for (id, parent, p) in portable_parts(&doc) {
            let text = match &p.component {
                ComponentState::Text { text } => Some(text.clone()),
                ComponentState::Button { label, .. } => Some(label.clone()),
                _ => None,
            };
            parts.push((
                id,
                Some(parent),
                api::Geometry {
                    position: p.position.map(f64::from),
                    size: p.size.map(f64::from),
                },
                text,
                p.component.kind().into(),
            ));
        }
    }
    element.total_parts = parts.len();
    element.next_offset = (offset.saturating_add(limit) < parts.len()).then(|| offset + limit);
    element.parts = parts
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(id, owner, g, text, role)| {
            let e = edits.parts.get(&id).cloned().unwrap_or_default();
            api::authoring::PartInfo {
                parent: e.parent.or(owner),
                name: id.clone(),
                role,
                id: id.clone(),
                style: e.style,
                measured_size: g.size.map(|f| f as f32),
                geometry: Some(g),
                group: edits
                    .groups
                    .iter()
                    .find(|(_, ids)| ids.contains(&id))
                    .map(|(k, _)| k.clone()),
                layout: e.layout,
                layout_parent: e.layout_parent,
                tokens: Vec::new(),
                text,
                settings: serde_json::json!(e.settings),
                removed: e.removed,
                structural_reason: None,
            }
        })
        .collect();
    element
        .capabilities
        .retain(|s| !matches!(s.as_str(), "tokens" | "event-links"));
    element
        .capabilities
        .extend(["background".into(), "border".into()]);
}
