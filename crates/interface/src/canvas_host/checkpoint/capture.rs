use super::super::{View, api, placement_id, setting, snapshot, uid};
use api::declaration::{Definition, Item, Layout};
use lince_scene::{Content, HeightSpec, Pid, Scene, TileMode, Value, WidthSpec};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet};

fn width(spec: WidthSpec) -> Json {
    match spec {
        WidthSpec::Third => json!("third"),
        WidthSpec::Half => json!("half"),
        WidthSpec::TwoThirds => json!("two-thirds"),
        WidthSpec::Full => json!("full"),
        WidthSpec::Fraction(n) => json!({"fraction":n}),
        WidthSpec::Px(n) => json!({"px":n}),
    }
}

fn tiling(scene: &Scene, pid: Pid, included: &BTreeSet<Pid>) -> Option<Json> {
    let arrangement = &scene.workspaces.get(&pid)?.arrangement;
    let mode = match arrangement.mode {
        TileMode::Off => return None,
        TileMode::Columns => "columns",
        TileMode::Row => "row",
        TileMode::Grid => "grid",
        TileMode::Column => "column",
    };
    let columns: Vec<_> = arrangement
        .columns
        .iter()
        .map(|column| {
            let tiles: Vec<_> = column
                .tiles
                .iter()
                .map(|tile| {
                    let members: Vec<_> = tile
                        .members
                        .iter()
                        .filter(|id| included.contains(*id))
                        .map(|id| placement_id(scene, *id))
                        .collect();
                    let height = match tile.height {
                        HeightSpec::Auto(n) => json!({"auto":n}),
                        HeightSpec::Px(n) => json!({"px":n}),
                    };
                    json!({"members":members,"height":height})
                })
                .collect();
            json!({"width":width(column.width),"tiles":tiles})
        })
        .collect();
    Some(json!({"mode":mode,"gap":arrangement.gap,"columns":columns}))
}

fn background(scene: &Scene, pid: Pid) -> BTreeMap<String, Json> {
    let canvas = crate::background::Canvas::of(scene, pid);
    [
        ("color", json!(canvas.background)),
        ("grid", json!(canvas.grid)),
        ("spacing", json!(canvas.spacing)),
        ("thickness", json!(canvas.thickness)),
        ("pattern", json!(canvas.pattern)),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_null())
    .map(|(key, value)| (key.into(), value))
    .collect()
}

fn item(
    scene: &Scene,
    pid: Pid,
    mut placement: api::Placement,
    included: &BTreeSet<Pid>,
) -> Result<Item, String> {
    let native = scene.placements.get(&pid);
    placement.metadata.target = None;
    let mut visibility = placement.metadata.visibility.take();
    if matches!(
        visibility,
        Some(api::declaration::Visibility::Reveal { .. })
    ) && !matches!(native.map(|p|p.visibility),Some(lince_scene::Visibility::Reveal {trigger,..}) if included.contains(&trigger))
    {
        visibility = Some(api::declaration::Visibility::OnDemand);
    }
    let mut result = Item {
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
            && matches!(
                kind.as_ref(),
                crate::sands::SQUARE | crate::sands::TEXT | crate::sands::EDITABLE
            )
        {
            if let Some(text) = setting(scene, pid, crate::sands::key::AREAS) {
                result.state.insert(
                    "areas".into(),
                    serde_json::from_str(text).unwrap_or_else(|_| json!(text)),
                );
            }
            if let Some(Value::Pid(target)) = scene
                .settings
                .get(&(pid, crate::sands::key::LOCAL_TARGET.into()))
                && included.contains(target)
                && *target != pid
            {
                result.target = Some(placement_id(scene, *target));
            }
        }
    }
    let component = &placement.component;
    if component.origin().is_some() {
        result.kind = "managed-composition".into();
        return Ok(result);
    }
    if let Some(edits) = api::authoring::edits_ref(component) {
        let mut public = edits.clone();
        public.defaults.clear();
        public.behaviors.clear();
        public.added.retain(|_, part| part.component.is_none());
        result.parts = Some(serde_json::to_value(public).map_err(|e| e.to_string())?);
    }
    match api::authoring::base(component) {
        api::Component::Native {
            kind,
            settings,
            bindings,
        } => {
            result.kind.clone_from(kind);
            result.bindings.clone_from(bindings);
            for (name, value) in settings {
                if name == "sand.areas" {
                    continue;
                }
                if name == "state" {
                    let state = value
                        .as_str()
                        .and_then(|raw| serde_json::from_str(raw).ok())
                        .unwrap_or_else(|| value.clone());
                    result.state.insert("data".into(), state);
                } else {
                    let key = name
                        .split_once('.')
                        .map_or(name.as_str(), |(_, suffix)| suffix);
                    result.config.insert(key.into(), value.clone());
                }
            }
        }
        api::Component::Builtin { state } => {
            use nucleus::component::ComponentState as State;
            match state {
                State::Record { record, mode, .. } => {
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
                State::Composition { .. } => result.kind = "composition".into(),
                _ => {
                    result.kind = "builtin".into();
                    result.state.insert("data".into(), json!(state));
                }
            }
        }
        api::Component::Composition { .. } => result.kind = "composition".into(),
        api::Component::Authored { .. } => {
            return Err("Nested authoring layers cannot be checkpointed.".into());
        }
    }
    Ok(result)
}

pub(super) fn definitions(scene: &Scene) -> Result<Vec<(Pid, u64, Definition)>, String> {
    let index = snapshot::Index::new(scene)?;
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
                    physics: workspace.dynamics.physics,
                    rules: workspace.dynamics.rules,
                    themes: workspace.style.themes,
                    theme: workspace.style.theme,
                    tokens: workspace.style.tokens,
                    items,
                    tiling: tiling(scene, pid, &included),
                    background: background(scene, pid),
                },
            },
        ));
    }
    Ok(definitions)
}
