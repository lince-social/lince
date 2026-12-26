use super::ws;
use nucleus::canvas::{self, Component};
use nucleus::component::ComponentState;
use serde_json::Value;

fn portable(mut component: Component) -> Result<Component, String> {
    if component.origin().is_some() {
        return Err("Managed components need a separate publication review.".into());
    }
    match &mut component {
        Component::Authored { .. } => {
            return Err("Authored behavior and part edits need a host adapter.".into());
        }
        Component::Native {
            kind,
            settings,
            bindings,
        } if matches!(kind.as_str(), "text-sand" | "editable-sand")
            && bindings.is_empty()
            && settings.len() == 1 =>
        {
            let areas: Vec<Value> = settings
                .get("sand.areas")
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_str(s).ok())
                .ok_or("Review the note in its original component.")?;
            let [area] = areas.as_slice() else {
                return Err("Choose a note with a single text area.".into());
            };
            let text = area
                .get("text")
                .and_then(Value::as_str)
                .filter(|_| area.get("rect").is_none_or(Value::is_null))
                .ok_or("A positioned text area needs a host adapter.")?;
            return Ok(Component::Builtin {
                state: ComponentState::Text { text: text.into() },
            });
        }
        Component::Native { .. } => {
            return Err("A native component has no compatible host adapter. Select supported items to capture.".into());
        }
        Component::Composition { composition } => {
            composition.parts = std::mem::take(&mut composition.parts)
                .into_iter()
                .map(|mut part| {
                    part.component = portable(part.component)?;
                    Ok::<_, String>(part)
                })
                .collect::<Result<_, _>>()?;
            return Ok(component);
        }
        Component::Builtin { state } => {
            state.visit(&mut |child| {
                if let ComponentState::Composition { composition } = child
                    && (composition.origin.is_some()
                        || composition.parts.iter().any(|p| !p.settings.is_empty()))
                {
                    return Err(
                        "Nested owner settings require a separate publication review.".into(),
                    );
                }
                Ok(())
            })?;
        }
    }
    Ok(ws::adapters::portable(component))
}

pub(super) fn append(
    layout: &mut ws::Layout,
    snapshot: canvas::Snapshot,
    selected_only: bool,
) -> Result<(), String> {
    let active = snapshot
        .workspaces
        .iter()
        .find(|w| w.id == snapshot.active_workspace)
        .ok_or("Could not resolve the active workspace.")?;
    if active.view.as_ref().is_some_and(|view| view.spatial) || active.tiling.is_some() {
        return Err("Capture an untiled, flat workspace for two-dimensional sharing.".into());
    }
    let sync = canvas::declaration::fields::slug(crate::sync::SYNC.kind);
    for mut p in snapshot.placements {
        if p.workspace != active.id || selected_only && !p.selected {
            continue;
        }
        if matches!(&p.component, Component::Native {kind,..} if kind == &sync) {
            continue;
        }
        if p.metadata.spatial.depth == Some(lince_scene::Placement::DEFAULT_DEPTH.into()) {
            p.metadata.spatial.depth = None;
        }
        if p.group.is_some() || p.metadata != canvas::Metadata::default() {
            return Err(format!(
                "Placement {} has local appearance, visibility, links or layout the host cannot preserve. Select supported items to capture.",
                p.id
            ));
        }
        if layout.elements.len() >= 256 {
            return Err("Hosted workspace element limit exceeded".into());
        }
        layout.elements.push(ws::Element {
            id: p.id,
            component: portable(p.component)?,
            geometry: p.geometry,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn flat() -> canvas::Snapshot {
        let mut metadata = canvas::Metadata::default();
        metadata.spatial.depth = Some(lince_scene::Placement::DEFAULT_DEPTH.into());
        let note = canvas::Placement {
            id: nucleus::new_uid("placement"),
            workspace: 2,
            geometry: canvas::Geometry {
                position: [22., -11.],
                size: [180., 40.],
            },
            selected: true,
            group: None,
            metadata,
            component: Component::Native {
                kind: "editable-sand".into(),
                settings: [("sand.areas".into(), json!(r#"[{"text":"Review this"}]"#))].into(),
                bindings: vec![],
            },
        };
        let mut other = note.clone();
        other.selected = false;
        other.id = nucleus::new_uid("placement");
        other.component = Component::Native {
            kind: "program".into(),
            settings: Default::default(),
            bindings: vec![],
        };
        canvas::Snapshot {
            revision: 1,
            active_workspace: 2,
            next_offset: None,
            workspaces: vec![canvas::Workspace {
                id: 2,
                name: "Desk".into(),
                center: [0.; 2],
                zoom: 1.,
                style: Default::default(),
                dynamics: Default::default(), environment: Default::default(),
                tiling: None,
                view: None,
            }],
            placements: vec![note, other],
        }
    }

    #[test]
    fn only_selected_flat_items_enter_a_valid_private_publication_draft() {
        let mut layout = ws::Layout::default();
        append(&mut layout, flat(), true).unwrap();
        layout.validate().unwrap();
        assert_eq!(layout.elements.len(), 1);
        assert_eq!(layout.elements[0].geometry.position, [22., -11.]);
        assert!(
            matches!(&layout.elements[0].component,Component::Builtin {state:ComponentState::Text { text }} if text=="Review this")
        );
        assert!(append(&mut ws::Layout::default(), flat(), false).is_err());
        let mut scene = flat();
        scene.placements[1].component = Component::Native {
            kind: canvas::declaration::fields::slug(crate::sync::SYNC.kind),
            settings: Default::default(),
            bindings: vec![],
        };
        let mut all = ws::Layout::default();
        append(&mut all, scene, false).unwrap();
        assert_eq!(all.elements.len(), 1);
    }

    #[test]
    fn a_draft_never_flattens_restricted_content_or_silently_drops_an_endpoint() {
        for change in 0..5 {
            let mut snap = flat();
            let p = &mut snap.placements[0];
            match change {
                0 => p.metadata.spatial.depth = Some(20.),
                1 => p.metadata.visibility = Some(canvas::declaration::Visibility::OnDemand),
                2 => p.metadata.target = Some(nucleus::new_uid("placement")),
                3 => {
                    p.metadata
                        .tokens
                        .insert("SandBackground".into(), "#203040".into());
                }
                _ => p.group = Some("review".into()),
            }
            assert!(append(&mut ws::Layout::default(), snap, true).is_err());
        }
    }
}
