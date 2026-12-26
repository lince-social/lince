use super::super::{View, api, placement_id, snapshot, uid};
use api::declaration::{Definition, Item, Layout, fields};
use lince_scene::{Content, Pid, Scene, Value};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn capture_composition(item: &mut Item, state: &nucleus::component::ComponentState) {
    item.kind = "composition".into();
    if let Ok(records) = api::declaration::passive_bindings(state) {
        item.bindings = records;
        item.state.insert("data".into(), json!(state));
    } else {
        item.requires_owner = true;
    }
}

fn item(
    scene: &Scene,
    pid: Pid,
    mut placement: api::Placement,
    included: &BTreeSet<Pid>,
) -> Result<Item, String> {
    let native = scene.placements.get(&pid);
    placement.metadata.target = None;
    let mut requires_owner = false;
    let mut visibility = placement.metadata.visibility.take();
    if let Some(lince_scene::Visibility::Reveal { trigger, .. }) = native.map(|p| p.visibility)
        && !included.contains(&trigger)
    {
        requires_owner = true;
        visibility = Some(api::declaration::Visibility::OnDemand);
    }
    let mut result = Item {
        schema: api::declaration::fields::version(),
        requires_owner,
        id: placement.id,
        center: placement.geometry.position,
        size: placement.geometry.size,
        group: placement.group,
        kind: "surface".into(),
        tokens: std::mem::take(&mut placement.metadata.tokens),
        metadata: placement.metadata,
        config: BTreeMap::new(),
        bindings: vec![],
        state: BTreeMap::new(),
        parts: None,
        visibility,
        target: None,
    };
    if let Some(p) = native {
        if let Content::Program { app_id, .. } = &p.content {
            result.kind = "program".into();
            if api::declaration::application_id(app_id) {
                result
                    .config
                    .insert("app_id".into(), json!(app_id.as_ref()));
            }
            result.config.insert("restore".into(), json!("match"));
            return Ok(result);
        }
        if let Content::Portal { workspace } = &p.content {
            result.kind = "portal".into();
            result
                .config
                .insert("workspace".into(), json!(uid("r", *workspace)));
            return Ok(result);
        }
        if matches!(
            p.content,
            Content::Member { .. } | Content::Record { owner: Some(_), .. }
        ) || scene.settings.contains_key(&(pid, "backend.area".into()))
        {
            return Ok(result);
        }
        if let Content::Native { kind } = &p.content
            && &**kind != super::super::balloon::KIND
            && !crate::store::KINDS.iter().any(|e| e.kind == &**kind)
        {
            let slug = fields::slug(kind);
            if !slug.is_empty()
                && slug.len() <= 128
                && slug
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            {
                result.kind = slug;
            }
            result.requires_owner = true;
            return Ok(result);
        }
        if let Content::Native { kind } = &p.content
            && matches!(
                kind.as_ref(),
                crate::sands::SQUARE | crate::sands::TEXT | crate::sands::EDITABLE
            )
        {
            if let Some(Value::Pid(target)) = scene
                .settings
                .get(&(pid, crate::sands::key::LOCAL_TARGET.into()))
                && *target != Pid::NIL
            {
                if included.contains(target) && *target != pid {
                    result.target = Some(placement_id(scene, *target));
                } else {
                    result.requires_owner = true;
                }
            }
        }
    }
    let component = &placement.component;
    if component.origin().is_some() {
        result.kind = "managed-composition".into();
        return Ok(result);
    }
    if let Some(edits) = api::authoring::edits_ref(component) {
        result.requires_owner |= !edits.behaviors.is_empty()
            || edits.added.values().any(|p| p.component.is_some())
            || edits.parts.values().any(|p| !p.settings.is_empty());
        let mut public = edits.clone();
        public.defaults.clear();
        public.behaviors.clear();
        for edit in public.parts.values_mut() {
            edit.settings.clear();
        }
        public.added.retain(|_, part| part.component.is_none());
        result.parts = Some(serde_json::to_value(public).map_err(|e| e.to_string())?);
    }
    match api::authoring::base(component) {
        api::Component::Native {
            kind,
            settings,
            bindings,
        } => {
            if kind == "unavailable" {
                result.kind = settings
                    .get("owner")
                    .and_then(serde_json::Value::as_str)
                    .ok_or("Missing component identity.")?
                    .to_owned();
                result.schema = settings
                    .get("version")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or("Missing component version.")?;
                result.requires_owner = true;
                return Ok(result);
            }
            result.kind.clone_from(kind);
            result.bindings.clone_from(bindings);
            for (name, value) in settings {
                let key = fields::field(name);
                let Ok(mut value) = fields::for_file(name, value) else {
                    result.requires_owner = true;
                    continue;
                };
                if kind == "area" && name == "configuration" {
                    let Ok(mut configuration) = fields::area_fields(&value, true) else {
                        result.requires_owner = true;
                        continue;
                    };
                    result.requires_owner |= !super::super::factories::area_effects::project(
                        scene,
                        pid,
                        &mut configuration,
                    );
                    value = configuration;
                }
                if kind == "kanban" && name == "state" {
                    let Ok(board) = fields::board_fields(&value, true) else {
                        result.requires_owner = true;
                        continue;
                    };
                    value = board;
                }
                let fields = if fields::section(name) == fields::Section::State {
                    &mut result.state
                } else {
                    &mut result.config
                };
                fields.insert(key.into(), value);
            }
            if let Some(Content::Native { kind }) = native.map(|p| &p.content) {
                for &name in fields::keys(kind) {
                    if scene
                        .settings
                        .contains_key(&(pid, super::super::factories::saved_key(kind, name).into()))
                        && !settings.contains_key(name)
                    {
                        result.requires_owner = true;
                    }
                }
            }
        }
        api::Component::Builtin { state } => {
            use nucleus::component::ComponentState as State;
            match state {
                State::Record {
                    record,
                    mode,
                    start_call,
                } => {
                    result.requires_owner |= start_call.is_some();
                    result.kind = "record".into();
                    result.bindings.push(record.clone());
                    result.config.insert("mode".into(), json!(mode));
                }
                State::Text { text } => {
                    result.kind = "text".into();
                    result.state.insert("text".into(), json!(text));
                }
                State::Button { label, .. } => {
                    result.kind = "button".into();
                    result.state.insert("label".into(), json!(label));
                }
                State::Composition { .. } => capture_composition(&mut result, state),
                _ => {
                    result.kind = "builtin".into();
                    result.state.insert("data".into(), json!(state));
                }
            }
        }
        base @ api::Component::Composition { .. } => {
            result.kind = "composition".into();
            if let Ok(composition) = super::super::authoring::composition(base, &placement.geometry)
            {
                capture_composition(
                    &mut result,
                    &nucleus::component::ComponentState::Composition { composition },
                );
            }
        }
        api::Component::Authored { .. } => {
            return Err("Nested authoring layers cannot be checkpointed.".into());
        }
    }
    Ok(result)
}

#[cfg(test)]
pub(super) fn definitions(scene: &Scene) -> Result<Vec<(Pid, u64, Definition)>, String> {
    changed(scene, |_| true)
}

pub(super) fn changed(
    scene: &Scene,
    mut dirty: impl FnMut(Pid) -> bool,
) -> Result<Vec<(Pid, u64, Definition)>, String> {
    let mut index = snapshot::Index::new(scene)?;
    index.spaces.retain(|_, pid| dirty(*pid));
    if index.spaces.is_empty() {
        return Ok(vec![]);
    }
    let snapshot = snapshot::capture(
        scene,
        &index,
        &View {
            active: None,
            selected: BTreeSet::new(),
            locked: false,
        },
    )?;
    let mut by_space = BTreeMap::<u64, Vec<api::Placement>>::new();
    for placement in snapshot.placements {
        by_space
            .entry(placement.workspace)
            .or_default()
            .push(placement);
    }
    let mut definitions = Vec::new();
    for workspace in snapshot.workspaces {
        let pid = index.spaces[&workspace.id];
        let protected: BTreeSet<_> = crate::elements::saved(scene, pid)
            .into_iter()
            .map(|e| e.pid)
            .collect();
        let mut placements = by_space.remove(&workspace.id).unwrap_or_default();
        placements.retain(|p| {
            let id=index.items[&p.id];
            !protected.contains(&id) && !matches!(scene.placements.get(&id).map(|p|&p.content),Some(Content::Native{kind}) if crate::store::COMPONENTS.iter().any(|c|(c.is_default)(kind)))
        });
        let included: BTreeSet<_> = placements.iter().map(|p| index.items[&p.id]).collect();
        let items = placements
            .into_iter()
            .map(|p| item(scene, index.items[&p.id], p, &included))
            .collect::<Result<Vec<_>, _>>()?;
        let mut tiling = workspace.tiling;
        if let Some(layout) = &mut tiling {
            layout.retain(|id| {
                index
                    .items
                    .get(id)
                    .is_some_and(|pid| included.contains(pid))
            });
        }
        definitions.push((
            pid,
            workspace.id,
            Definition {
                uid: uid("r", pid),
                slug: format!("workspace-{}", pid.ulid().to_lowercase()),
                name: workspace.name,
                description: String::new(),
                layout: Layout {
                    version: 1,
                    environment: workspace.environment,
                    physics: workspace.dynamics.physics,
                    rules: workspace.dynamics.rules,
                    themes: workspace.style.themes,
                    theme: workspace.style.theme,
                    tokens: workspace.style.tokens,
                    items,
                    tiling,
                },
            },
        ));
    }
    Ok(definitions)
}
