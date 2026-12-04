//! The portable composition model is shared by stored components, the Organ and
//! the Fiote balloon. Stable part identities survive export and receipt undo.
use super::*;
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
            for (id, edit) in &edits.parts {
                if id == "root" {
                    continue;
                }
                if edit.removed {
                    doc.parts.retain(|p| &p.id != id);
                    continue;
                }
                let p = doc
                    .parts
                    .iter_mut()
                    .find(|p| &p.id == id)
                    .ok_or_else(|| format!("Unknown component part {id}."))?;
                if let Some(parent) = &edit.parent {
                    parents.insert(id.clone(), parent.clone());
                }
                if let Some(text) = &edit.text {
                    match &mut p.component {
                        ComponentState::Text { text: t } => *t = text.clone(),
                        ComponentState::Button { label, .. } => *label = text.clone(),
                        _ => return Err(format!("{id} has no editable text.")),
                    }
                }
                p.settings.extend(edit.settings.clone());
                if let Some(geom) = &edit.geometry {
                    (p.position, p.size) = shape(geom)?;
                }
                if edit.native_actions_enabled == Some(false) {
                    p.events.clear();
                    if let ComponentState::Button { label, .. } = &p.component {
                        p.component = ComponentState::Text {
                            text: label.clone(),
                        };
                    }
                }
                if !edit.tokens.is_empty()
                    || !edit.token_uses.is_empty()
                    || !edit.style.dimensions.is_empty()
                    || !edit.style.numbers.is_empty()
                    || !edit.style.choices.is_empty()
                    || edit.layout.is_some()
                {
                    return Err(
                        "This portable component does not expose those native style properties."
                            .into(),
                    );
                }
            }
            doc.parts.sort_by_key(|p| {
                edits
                    .parts
                    .get(&p.id)
                    .and_then(|e| e.order)
                    .unwrap_or(usize::MAX)
            });
            let local: BTreeMap<_, _> = doc
                .parts
                .iter()
                .map(|p| (p.id.clone(), p.position))
                .collect();
            for p in &mut doc.parts {
                let mut cursor = &p.id;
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
                    .find(|p| p.id == behavior.part)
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

pub(super) fn inspect(element: &mut api::authoring::Element, offset: usize, limit: usize) {
    let c = &element.placement.component;
    let edits = api::authoring::edits(c);
    let mut parts = vec![(
        "root".to_owned(),
        element.placement.geometry.clone(),
        None,
        "Component".to_owned(),
    )];
    if let Ok(doc) = composition(c, &element.placement.geometry) {
        for p in doc.parts {
            let text = match &p.component {
                ComponentState::Text { text } => Some(text.clone()),
                ComponentState::Button { label, .. } => Some(label.clone()),
                _ => None,
            };
            parts.push((
                p.id,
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
        .map(|(id, g, text, role)| {
            let e = edits.parts.get(&id).cloned().unwrap_or_default();
            api::authoring::PartInfo {
                parent: if id == "root" {
                    None
                } else {
                    e.parent.or_else(|| Some("root".into()))
                },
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
}
