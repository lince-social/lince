use super::ws;
use nucleus::canvas::{self, Component};
use nucleus::component::ComponentState;
use serde_json::Value;
use std::collections::BTreeSet;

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
        Component::Native {
            kind,
            settings,
            bindings,
        } if kind == "lynx" && bindings.is_empty() => {
            let style = settings
                .get("lynx.style")
                .and_then(Value::as_str)
                .unwrap_or("white");
            if !matches!(style, "white" | "black" | "ghost") {
                return Err("Choose a known Lynx style.".into());
            }
            *settings = [("lynx.style".into(), Value::String(style.into()))].into();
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

fn identity(host: &str, kind: &str, local: &str) -> Result<String, String> {
    let bytes = nucleus::json::sha256(&("lince.workspace.presentation", host, kind, local))
        .map_err(super::strerr)?;
    let mut first = [0; 16];
    first.copy_from_slice(&bytes[..16]);
    let id = u128::from_le_bytes(first);
    Ok(format!(
        "{kind}_{}",
        nucleus::ulid_from((id >> 80) as u64, id)
    ))
}

pub(super) fn check_selected(
    snapshot: &canvas::Snapshot,
    expected: &mut BTreeSet<String>,
) -> Result<(), String> {
    for placement in snapshot.placements.iter().filter(|p| p.selected) {
        if placement.workspace != snapshot.active_workspace || !expected.remove(&placement.id) {
            return Err("The selection changed. Select the items again.".into());
        }
    }
    if snapshot.next_offset.is_none() && !expected.is_empty() {
        return Err("The selection changed. Select the items again.".into());
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Projection {
    pub host: String,
    pub colours: bool,
    pub selected: bool,
    pub omitted: BTreeSet<String>,
    pub layout: ws::Layout,
}

impl Projection {
    pub(super) fn append(&mut self, snapshot: canvas::Snapshot) -> Result<(), String> {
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
            if p.workspace != active.id {
                continue;
            }
            if self.selected && !p.selected
                || matches!(&p.component, Component::Native {kind,..} if kind == &sync)
            {
                if let Some(group) = p.group {
                    self.omitted.insert(identity(&self.host, "group", &group)?);
                }
                continue;
            }
            if p.metadata.spatial.depth == Some(lince_scene::Placement::DEFAULT_DEPTH.into()) {
                p.metadata.spatial.depth = None;
            }
            let id = identity(&self.host, "placement", &p.id)?;
            let group = p
                .group
                .as_deref()
                .map(|group| {
                    if !nucleus::valid_uid(group, "group")
                        && !(group.len() == 32 && group.bytes().all(|v| v.is_ascii_hexdigit()))
                    {
                        return Err(
                            "Choose a transform group with a persistent identity.".to_string()
                        );
                    }
                    identity(&self.host, "group", group)
                })
                .transpose()?;
            let style = ws::Presentation {
                group,
                pinned: p.metadata.pinned.take(),
                tokens: if self.colours {
                    std::mem::take(&mut p.metadata.tokens)
                } else {
                    Default::default()
                },
            };
            if !p.metadata.tokens.is_empty() {
                return Err("Choose whether to include explicit static note colours, or exclude this placement.".into());
            }
            if p.metadata != canvas::Metadata::default() {
                return Err("The selection has private appearance, visibility, links or layout the host cannot preserve. Select supported items to capture.".into());
            }
            if self.layout.elements.len() >= 256 {
                return Err("Hosted workspace element limit exceeded".into());
            }
            let component = portable(p.component)?;
            if style != ws::Presentation::default() {
                self.layout.presentation.insert(id.clone(), style);
            }
            self.layout.elements.push(ws::Element {
                id,
                component,
                geometry: p.geometry,
            });
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Result<ws::Layout, String> {
        if self.selected && self.layout.elements.is_empty() {
            return Err("Select items to capture in the current workspace.".into());
        }
        if self
            .layout
            .presentation
            .values()
            .any(|p| p.group.as_ref().is_some_and(|g| self.omitted.contains(g)))
        {
            return Err("Select the whole group or ungroup the selected items first.".into());
        }
        self.layout.validate().map_err(super::strerr)?;
        Ok(self.layout)
    }
}

pub(super) fn compare(baseline: Value, layout: ws::Layout, colours: bool) -> super::Answer {
    if baseline["separate_view"] != false
        || baseline["can_edit"] != true
        || baseline["revision"].as_i64().is_none_or(|r| r <= 0)
    {
        return Err("Open an editable full replica and accept a comparison revision first.".into());
    }
    let client: ws::Client =
        serde_json::from_value(baseline["client"].clone()).map_err(super::strerr)?;
    client.validate().map_err(super::strerr)?;
    let before: ws::Layout =
        serde_json::from_value(baseline["layout"].clone()).map_err(super::strerr)?;
    let mut selected = layout;
    if !colours {
        for item in &selected.elements {
            if let Some(style) = before
                .presentation
                .get(&item.id)
                .filter(|p| !p.tokens.is_empty())
            {
                selected
                    .presentation
                    .entry(item.id.clone())
                    .or_default()
                    .tokens
                    .clone_from(&style.tokens);
            }
        }
    }
    let change = before.compare_selection(&selected).map_err(super::strerr)?;
    Ok(serde_json::json!({"base_revision":baseline["revision"], "change":change}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn append(
        layout: &mut ws::Layout,
        snap: canvas::Snapshot,
        selected_only: bool,
    ) -> Result<(), String> {
        let mut draft = Projection {
            selected: selected_only,
            ..Default::default()
        };
        draft.append(snap)?;
        *layout = draft.finish()?;
        Ok(())
    }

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
                dynamics: Default::default(),
                environment: Default::default(),
                tiling: None,
                view: None,
            }],
            placements: vec![note, other],
        }
    }

    #[test]
    fn every_selected_id_must_match_once_across_capture_pages() {
        let mut page = flat();
        let [one, two] = std::array::from_fn(|i| page.placements[i].id.clone());
        let mut expected = BTreeSet::from([one.clone(), two.clone()]);
        assert!(check_selected(&page, &mut expected.clone()).is_err());
        page.next_offset = Some(1);
        check_selected(&page, &mut expected).unwrap();
        assert_eq!(expected, BTreeSet::from([two.clone()]));
        assert!(check_selected(&page, &mut expected).is_err());
        page.placements[0].selected = false;
        page.placements[1].selected = true;
        page.next_offset = None;
        assert!(check_selected(&page, &mut BTreeSet::from([one])).is_err());
        page.active_workspace = 3;
        assert!(check_selected(&page, &mut expected).is_err());
        page.active_workspace = 2;
        check_selected(&page, &mut expected).unwrap();
        assert!(expected.is_empty());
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
    #[test]
    fn projection_binds_ids_to_the_host_requires_whole_groups_and_compares_without_deleting() {
        let mut scene = flat();
        let mut two = scene.placements[0].clone();
        two.id = nucleus::new_uid("placement");
        let local_group = nucleus::new_uid("group");
        two.group = Some(local_group.clone());
        scene.placements[0].group = Some(local_group.clone());
        scene.placements[1] = two;
        let mut three = scene.placements[1].clone();
        three.id = nucleus::new_uid("placement");
        scene.placements.push(three);
        let host = nucleus::new_uid("r");
        let capture = |snapshot: canvas::Snapshot, target: &str| {
            let mut projection = Projection {
                host: target.into(),
                selected: true,
                ..Default::default()
            };
            projection.append(snapshot)?;
            projection.finish()
        };
        let before = capture(scene.clone(), &host).unwrap();
        assert_ne!(before.elements[0].id, scene.placements[0].id);
        let other = capture(scene.clone(), &nucleus::new_uid("r")).unwrap();
        assert_ne!(before.elements[0].id, other.elements[0].id);
        assert!(
            !serde_json::to_string(&before)
                .unwrap()
                .contains(&local_group)
        );
        scene.placements[1].selected = false;
        assert!(capture(scene.clone(), &host).is_err());
        scene.placements[1].selected = true;
        scene.placements[0].geometry.position = [95., 18.];
        let selected = capture(scene, &host).unwrap();
        let base = json!({"layout":before,"host":host,"revision":3,"separate_view":false,"can_edit":true,"client":ws::Client::default()});
        let update = compare(base.clone(), selected.clone(), false).unwrap();
        assert_eq!(update["change"]["operation"], "presentation");
        assert_eq!(update["change"]["edits"].as_array().unwrap().len(), 3);
        let mut filtered = base;
        filtered["separate_view"] = json!(true);
        assert!(compare(filtered, selected, false).is_err());
    }

    #[test]
    fn screen_pins_and_opted_in_static_note_colours_exclude_local_themes_and_dynamic_paint() {
        let mut scene = flat();
        scene.workspaces[0]
            .style
            .tokens
            .insert("SandBorder".into(), "#daeff0".into());
        let metadata = &mut scene.placements[0].metadata;
        metadata.pinned = Some(canvas::Pinned {
            anchor: [1., 0.],
            offset: [-5., 35.],
            scale: 1.25,
        });
        metadata
            .tokens
            .insert("SandBackground".into(), "#223344".into());
        let capture = |snapshot: canvas::Snapshot| {
            let mut projection = Projection {
                colours: true,
                selected: true,
                ..Default::default()
            };
            projection.append(snapshot)?;
            projection.finish()
        };
        let layout = capture(scene.clone()).unwrap();
        let value = json!(layout);
        let id = layout.elements[0].id.as_str();
        assert_eq!(
            value["presentation"][id]["pinned"]["offset"],
            json!([-5., 35.])
        );
        assert_eq!(
            value["presentation"][id]["tokens"]["SandBackground"],
            "#223344"
        );
        assert!(!value.to_string().contains("#daeff0"));
        scene.placements[0].metadata.paint.insert(
            "SandBorder".into(),
            canvas::style::Paint {
                input: "private".into(),
                choices: vec!["#aabbcc".into()],
                ttl_ms: 300,
                paused: false,
            },
        );
        assert!(capture(scene).is_err());
    }
}
