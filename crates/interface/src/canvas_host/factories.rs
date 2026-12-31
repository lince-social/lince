use super::*;
use lince_scene::{Content, Placement};
use nucleus::component::{self, ComponentState};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

use api::declaration::fields::{self, keys, schema, slug};

fn registered(kind: &str) -> Option<&'static BTreeMap<String, api::Setting>> {
    static SCHEMAS: std::sync::OnceLock<BTreeMap<&'static str, BTreeMap<String, api::Setting>>> =
        std::sync::OnceLock::new();
    SCHEMAS
        .get_or_init(|| {
            crate::store::KINDS
                .iter()
                .map(|e| (e.kind, schema(e.kind)))
                .collect()
        })
        .get(kind)
}

pub(super) fn registry() -> Vec<api::Descriptor> {
    let mut out: Vec<_> = crate::store::KINDS
        .iter()
        .map(|e| api::Descriptor {
            kind: slug(e.kind),
            name: e.name.into(),
            description: e.description.into(),
            settings: registered(e.kind).cloned().unwrap_or_default(),
            max_bindings: if e.kind == crate::records::CASTLE {
                1
            } else {
                32
            },
            placeable: true,
            configurable: true,
            composable: false,
            unavailable_reason: None,
        })
        .collect();
    for (kind, name) in [
        ("area", "Area"),
        ("import", "Imported resource"),
        ("surface", "Canvas placement"),
        ("unavailable", "Unavailable component"),
        ("program", "External application slot"),
        ("room", "Room"),
        ("light", "Light"),
    ] {
        let settings = match kind {
            "unavailable" => BTreeMap::from([
                (
                    "owner".into(),
                    api::Setting::Text {
                        default: "missing".into(),
                        max_bytes: 128,
                    },
                ),
                (
                    "version".into(),
                    api::Setting::Integer {
                        default: 1,
                        min: 1,
                        max: u32::MAX.into(),
                    },
                ),
            ]),
            "program" => BTreeMap::from([(
                "app_id".into(),
                api::Setting::Text {
                    default: String::new(),
                    max_bytes: 255,
                },
            )]),
            "area" => BTreeMap::from([
                (
                    "configuration".into(),
                    api::Setting::Text {
                        default: "{}".into(),
                        max_bytes: 65536,
                    },
                ),
                ("activate".into(), api::Setting::Boolean { default: false }),
            ]),
            "import" => BTreeMap::from([
                (
                    "asset".into(),
                    api::Setting::Text {
                        default: String::new(),
                        max_bytes: 32,
                    },
                ),
                ("splat".into(), api::Setting::Boolean { default: false }),
            ]),
            _ => BTreeMap::new(),
        };
        out.push(api::Descriptor {
            kind: kind.into(),
            name: name.into(),
            description: name.into(),
            settings,
            max_bindings: 0,
            placeable: kind != "surface",
            configurable: !matches!(kind, "surface" | "program" | "unavailable"),
            composable: false,
            unavailable_reason: (kind == "surface")
                .then(|| "This placement is managed by its owner.".into()),
        });
    }
    out.sort_by(|a, b| a.kind.cmp(&b.kind));
    out.dedup_by(|a, b| a.kind == b.kind);
    out
}

pub(super) fn saved_key<'a>(kind: &str, key: &'a str) -> &'a str {
    match (kind, key) {
        ("spaces.drawing", "state") => "drawing.strokes",
        ("spaces.shader", "slug") => "shader.castle",
        ("kanban", "state") => "kanban.blueprint",
        ("spaces.simulation", "state") => "simulation.castle",
        ("media.recorder", "state") => "media.recorder",
        ("instinct.reader", "page") => "instinct.page",
        ("records.protein-castle", "name") => "protein.name",
        ("records.protein-castle", "slug") => "protein.slug",
        ("records.protein-castle", "query") => "protein.query",
        (crate::records::RELATION | crate::records::ORBIT, "query") => crate::records::AREA_PROTEIN,
        _ => key,
    }
}
pub(super) fn references(v: &Json, ids: &mut BTreeSet<String>) {
    match v {
        Json::String(s) if nucleus::valid_uid(s, "r") => {
            ids.insert(s.clone());
        }
        Json::Array(list) => {
            for v in list {
                references(v, ids);
            }
        }
        Json::Object(map) => {
            for v in map.values() {
                references(v, ids);
            }
        }
        _ => (),
    }
}
pub(super) fn public_text(kind: &str, key: &str, raw: &str) -> Option<String> {
    match (kind, key) {
        ("spaces.shader", "slug") => serde_json::from_str::<Json>(raw)
            .ok()?
            .get("slug")?
            .as_str()
            .map(str::to_owned),
        ("spaces.drawing", "state") => {
            let drawing: nucleus::drawing::Drawing = serde_json::from_str(raw).ok()?;
            drawing.validate().ok()?;
            Some(raw.to_owned())
        }
        ("spaces.simulation", "state") => {
            use lince_spaces::simulation::Draft;
            let state: Draft = serde_json::from_str(raw).ok()?;
            let projected = json!(Draft {
                scenario: state.scenario,
                count: state.count,
                through: state.through,
                set_name: state.set_name,
                ..Default::default()
            });
            fields::simulation(&projected).then(|| projected.to_string())
        }
        ("media.recorder", "state") => {
            let settings = recorder(raw).ok()?;
            serde_json::to_string(&settings).ok()
        }
        ("sands.link", "link.url") => fields::safe_link(raw).then(|| raw.to_owned()),
        _ => Some(raw.to_owned()),
    }
}
fn recorder(raw: &str) -> Result<lince_media_components::recorder::Settings, String> {
    let data: lince_media_components::recorder::Settings =
        serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let path = crate::adapter::media::valid_path;
    if data.name.chars().count() > 180
        || !data.selected.is_empty() && !path(&data.selected)
        || data
            .effects
            .iter()
            .any(|(name, fx)| !path(name) || !fx.valid())
    {
        return Err("Invalid Recorder settings.".into());
    }
    Ok(data)
}

fn native(kind: &str, settings: BTreeMap<String, Json>, bindings: Vec<String>) -> api::Component {
    api::Component::Native {
        kind: kind.into(),
        settings,
        bindings,
    }
}

pub(super) fn capture(s: &Scene, p: &Placement) -> Result<api::Component, String> {
    if let Content::Native { kind } = &p.content
        && &**kind != balloon::KIND
        && registered(kind).is_none()
    {
        return Ok(native("surface", Default::default(), vec![]));
    }
    if let Some(encoded) = setting(s, p.pid, COMPONENT) {
        let mut component: api::Component =
            serde_json::from_str(encoded).map_err(|e| e.to_string())?;
        match &mut component {
            api::Component::Native { kind, .. } if kind == "unavailable" => return Ok(component),
            api::Component::Native { .. } => (),
            api::Component::Authored { base, .. }
                if matches!(base.as_ref(), api::Component::Native { .. }) =>
            {
                let live = capture_base(s, p)?;
                if matches!(&live,api::Component::Native{kind,..} if kind != "surface") {
                    **base = live;
                }
                return Ok(component);
            }
            _ => return Ok(component),
        }
    }
    capture_base(s, p)
}

fn capture_base(s: &Scene, p: &Placement) -> Result<api::Component, String> {
    let value = match &p.content {
        Content::Record { record, .. } | Content::Member { record, .. }
            if nucleus::valid_uid(record, "r") =>
        {
            api::Component::Builtin {
                state: ComponentState::Record {
                    record: record.to_string(),
                    mode: Default::default(),
                    start_call: None,
                },
            }
        }
        Content::Native { kind } if registered(kind).is_some() => {
            if &**kind == "composition"
                && let Some(body) = setting(s, p.pid, crate::store::COMPOSITION_BODY)
                && let Ok(doc) = component::Document::decode(body)
            {
                return Ok(api::Component::Builtin {
                    state: ComponentState::Composition {
                        composition: doc.composition,
                    },
                });
            }
            let schema = registered(kind).ok_or("Missing component settings.")?;
            let mut settings: BTreeMap<String, Json> = keys(kind)
                .iter()
                .filter_map(|&key| {
                    let saved_key = saved_key(kind, key);
                    let val = match s.settings.get(&(p.pid, saved_key.into()))? {
                        Value::Text(t) if t.len() <= 65536 => json!(public_text(kind, key, t)?),
                        Value::List(pair) if key == "calendar.area" => {
                            let [Value::Text(name), Value::Text(query)] = pair.as_ref() else {
                                return None;
                            };
                            let query: Json = serde_json::from_str(query).ok()?;
                            json!(json!({"name":name.as_ref(),"query":query}).to_string())
                        }
                        Value::Float(f) => json!(f),
                        Value::Bool(b) => json!(b),
                        Value::Int(n) => json!(n),
                        _ => return None,
                    };
                    fields::accepts(key, schema.get(key)?, &val).then(|| (key.to_owned(), val))
                })
                .collect();
            if &**kind == "boards.calendar" {
                if settings.contains_key("calendar.year") != settings.contains_key("calendar.month")
                {
                    settings.remove("calendar.year");
                    settings.remove("calendar.month");
                }
                if let (Some(start), Some(end)) = (
                    settings.get("calendar.start").and_then(Json::as_i64),
                    settings.get("calendar.end").and_then(Json::as_i64),
                ) && start > end
                {
                    settings.remove("calendar.start");
                    settings.remove("calendar.end");
                }
            }
            let mut region_bindings = Vec::new();
            if &**kind == "kanban"
                && let Some((state, bindings)) = kanban::capture(s, p)?
            {
                settings.insert("state".into(), json!(state));
                region_bindings = bindings;
            }
            let binding = if &**kind == crate::records::CASTLE {
                setting(s, p.pid, "record.uid")
                    .filter(|u| nucleus::valid_uid(u, "r"))
                    .map(str::to_owned)
                    .into_iter()
                    .collect()
            } else {
                let mut ids: BTreeSet<_> = region_bindings.into_iter().collect();
                for (key, value) in &settings {
                    if kind.as_ref() == "kanban"
                        && (key == "state"
                            || (key == "kanban.query" && kanban::remote_query(&settings)))
                    {
                        continue;
                    }
                    if let Some(s) = value.as_str()
                        && matches!(key.as_str(), "todo.protein" | "kanban.query")
                        && nucleus::valid_uid(s, "r")
                    {
                        ids.insert(s.to_owned());
                    }
                    if let Some(s) = value.as_str()
                        && let Ok(v) = serde_json::from_str::<Json>(s)
                    {
                        references(&v, &mut ids);
                    }
                }
                ids.into_iter().collect()
            };
            native(&slug(kind), settings, binding)
        }
        Content::Empty if s.rooms.contains_key(&p.pid) => {
            native("room", Default::default(), Vec::new())
        }
        Content::Light => native("light", Default::default(), Vec::new()),
        Content::Area
            if matches!(
                s.settings.get(&(p.pid, crate::areas::DRAWN.into())),
                Some(Value::Bool(true))
            ) =>
        {
            area::capture(s, p)?
        }
        Content::Area
            if crate::store::store_relation(s, p.pid)
                && setting(s, p.pid, "area.layout") == Some("relation") =>
        {
            let kind = if s
                .settings
                .contains_key(&(p.pid, crate::areas::ORBIT.into()))
            {
                crate::records::ORBIT
            } else {
                crate::records::RELATION
            };
            let Some(raw) = setting(s, p.pid, crate::records::AREA_PROTEIN)
                .filter(|raw| !raw.trim().is_empty())
            else {
                return Ok(native(&slug(kind), Default::default(), Vec::new()));
            };
            let mut bindings = BTreeSet::new();
            let Ok(query) = serde_json::from_str::<Json>(raw) else {
                return Ok(native("surface", Default::default(), Vec::new()));
            };
            references(&query, &mut bindings);
            if raw.len() > 65536 || bindings.len() > 32 {
                return Ok(native("surface", Default::default(), Vec::new()));
            }
            native(
                &slug(kind),
                BTreeMap::from([("query".into(), json!(raw))]),
                bindings.into_iter().collect(),
            )
        }
        Content::Model { source } | Content::Splat { source }
            if lince_scene::spatial::is_asset_id(source) =>
        {
            native(
                "import",
                BTreeMap::from([
                    ("asset".into(), json!(source.as_ref())),
                    (
                        "splat".into(),
                        json!(matches!(p.content, Content::Splat { .. })),
                    ),
                ]),
                Vec::new(),
            )
        }
        _ => native("surface", Default::default(), Vec::new()),
    };
    Ok(value)
}

pub(super) fn build(
    component: &api::Component,
    pid: Pid,
    ws: Pid,
    g: &api::Geometry,
) -> Result<NewItem, String> {
    let mut p = Placement::new(
        pid,
        ws,
        Content::Empty,
        lince_scene::WorldPos::from_units([g.position[0], g.position[1], 0.]),
        g.size.map(|n| n as f32),
    );
    let mut area = None;
    let mut settings = Vec::new();
    match component {
        api::Component::Authored { base, .. }
            if matches!(base.as_ref(), api::Component::Native { .. }) =>
        {
            let mut item = build(base, pid, ws, g)?;
            item.settings.retain(|(k, _)| k.as_ref() != COMPONENT);
            p = item.placement;
            settings = item.settings;
            area = item.area;
        }
        api::Component::Native {
            kind,
            settings: fields,
            bindings,
        } if kind == "unavailable" => {
            let owner = fields
                .get("owner")
                .and_then(Json::as_str)
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 128
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                })
                .ok_or("Missing component identity.")?;
            let version = fields
                .get("version")
                .and_then(Json::as_u64)
                .filter(|v| (1..=u64::from(u32::MAX)).contains(v))
                .ok_or("Missing component version.")?;
            if !bindings.is_empty() || fields.len() != 2 {
                return Err("An inactive slot has no settings or bindings.".into());
            }
            let fallback = api::Component::Builtin {
                state: ComponentState::Text {
                    text: format!("Unavailable component · {owner} v{version}"),
                },
            };
            let mut item = build(&fallback, pid, ws, g)?;
            item.settings.retain(|(k, _)| k.as_ref() != COMPONENT);
            p = item.placement;
            p.summary.title = "Unavailable component".into();
            settings = item.settings;
        }
        api::Component::Native {
            kind,
            settings: fields,
            ..
        } if kind == "program" => {
            let app_id = fields
                .get("app_id")
                .and_then(Json::as_str)
                .filter(|app| api::declaration::application_id(app))
                .ok_or("Choose an application id.")?;
            p.content = Content::Program {
                app_id: app_id.into(),
                command: None,
            };
            p.summary.title = app_id.into();
        }
        api::Component::Native { kind, .. } if kind == "room" || kind == "light" => {
            if kind == "light" {
                p.content = Content::Light;
                p.summary.title = "Light".into();
            } else {
                p.summary.title = "Room".into();
            }
        }
        api::Component::Native {
            kind,
            settings: fields,
            bindings: _,
        } if kind == "area" => {
            let (a, options, name) = area::decode(pid, p.natural, fields)?;
            p.content = Content::Area;
            p.summary.title = name.into();
            area = Some(a);
            settings = options;
        }
        api::Component::Native {
            kind,
            settings: fields,
            ..
        } if kind == "import" => {
            let id = fields
                .get("asset")
                .and_then(Json::as_str)
                .filter(|s| lince_scene::spatial::is_asset_id(s))
                .ok_or("Choose an existing local asset package.")?;
            p.content = if fields.get("splat") == Some(&Json::Bool(true)) {
                Content::Splat { source: id.into() }
            } else {
                Content::Model { source: id.into() }
            };
            p.summary.title = "Imported resource".into();
        }
        api::Component::Native {
            kind,
            settings: fields,
            bindings,
        } => {
            let e = crate::store::KINDS
                .iter()
                .find(|e| slug(e.kind) == *kind)
                .ok_or("This component has no native factory.")?;
            if matches!(e.kind, crate::records::RELATION | crate::records::ORBIT) {
                let mut item = crate::store::single_item(e);
                let mut graph = item.area.take().ok_or("Missing relation area.")?;
                graph.pid = pid;
                if let Some(raw) = fields
                    .get("query")
                    .and_then(Json::as_str)
                    .filter(|q| !q.is_empty())
                {
                    let value: Json =
                        serde_json::from_str(raw).map_err(|_| "Invalid relation query.")?;
                    let mut ids = BTreeSet::new();
                    references(&value, &mut ids);
                    if ids.iter().any(|id| !bindings.contains(id)) {
                        return Err("Include the relation query's Record UIDs in bindings.".into());
                    }
                    let query: protein::Protein =
                        serde_json::from_value(value).map_err(|_| "Invalid relation Protein.")?;
                    if query.source != protein::Source::Record || query.aggregate.is_some() {
                        return Err("Use a local Record query for the relation graph.".into());
                    }
                    protein::validate(&query).map_err(|e| e.to_string())?;
                    item.settings
                        .retain(|(k, _)| k.as_ref() != crate::records::AREA_PROTEIN);
                    item.settings
                        .push((crate::records::AREA_PROTEIN.into(), Value::Text(raw.into())));
                }
                p.content = Content::Area;
                p.summary.title = e.name.into();
                return Ok(NewItem {
                    placement: p,
                    area: Some(graph),
                    settings: item.settings,
                });
            }
            p.content = Content::Native {
                kind: e.kind.into(),
            };
            p.summary.title = e.name.into();
            settings = crate::store::starting_settings(e.kind);
            if e.kind == "kanban" {
                settings.push(("kanban.authored".into(), Value::Bool(true)));
            }
            let schema = registered(e.kind).ok_or("Missing component settings.")?;
            for (key, val) in fields {
                if !schema
                    .get(key)
                    .is_some_and(|setting| fields::accepts(key, setting, val))
                {
                    return Err(format!("Invalid {} field {}.", kind, fields::field(key)));
                }
                let saved_key = saved_key(e.kind, key);
                let value = match val {
                    Json::String(raw) if key == "calendar.area" => {
                        let area: Json = serde_json::from_str(raw).map_err(|e| e.to_string())?;
                        let mut ids = BTreeSet::new();
                        references(&area, &mut ids);
                        if ids.iter().any(|id| !bindings.contains(id)) {
                            return Err(
                                "Include the Calendar Area's Record UIDs in bindings.".into()
                            );
                        }
                        let name = area["name"]
                            .as_str()
                            .ok_or("Expected a Calendar Area name.")?;
                        let query: protein::Protein = serde_json::from_value(area["query"].clone())
                            .map_err(|_| "Invalid Calendar Area query.")?;
                        if query.source != protein::Source::Record || query.aggregate.is_some() {
                            return Err("Use a local Record query for the Calendar Area.".into());
                        }
                        protein::validate(&query).map_err(|e| e.to_string())?;
                        Value::List(Arc::from([
                            Value::Text(name.into()),
                            Value::Text(area["query"].to_string().into()),
                        ]))
                    }
                    Json::String(raw) => {
                        let mut text = raw.clone();
                        if key == "state" && raw == "{}" {
                            continue;
                        }
                        match (e.kind, key.as_str()) {
                            ("sands.square" | "sands.text" | "sands.editable", "sand.areas") => {
                                let areas: Vec<Json> =
                                    serde_json::from_str(raw).map_err(|e| e.to_string())?;
                                if areas.len() != lince_sands::sand::areas_from_json(raw).len()
                                    || areas.iter().any(|a| {
                                        !a.is_object()
                                            || a.get("text").is_none_or(|v| !v.is_string())
                                    })
                                {
                                    return Err("Invalid Sand text or text area.".into());
                                }
                            }
                            ("kanban", "kanban.query") | ("todo", "todo.protein")
                                if nucleus::valid_uid(raw, "r") && !bindings.contains(raw) =>
                            {
                                return Err("Include the saved Protein UID in bindings.".into());
                            }
                            ("kanban", "state") => {
                                kanban::validate(raw, bindings)?;
                            }
                            ("spaces.drawing", "state") => {
                                let d: nucleus::drawing::Drawing =
                                    serde_json::from_str(raw).map_err(|e| e.to_string())?;
                                d.validate()?;
                            }
                            ("media.recorder", "state") => {
                                recorder(raw)?;
                            }
                            ("spaces.simulation", "state") => {
                                let data: Json =
                                    serde_json::from_str(raw).map_err(|e| e.to_string())?;
                                if !fields::simulation(&data) {
                                    return Err(
                                        "Review private Simulation inputs with their owner.".into(),
                                    );
                                }
                            }
                            ("spaces.shader", "slug") => {
                                text = json!({"slug":raw,"drafts":[]}).to_string()
                            }
                            ("sands.link", "link.url")
                                if !raw.is_empty()
                                    && !(raw.starts_with("https://")
                                        || raw.starts_with("http://")) =>
                            {
                                return Err("Use an HTTP or HTTPS link.".into());
                            }
                            ("records.protein-castle", "query") => {
                                let _: Json =
                                    serde_json::from_str(raw).map_err(|e| e.to_string())?;
                            }
                            _ => (),
                        }
                        if !(e.kind == "kanban"
                            && (key == "state"
                                || key == "kanban.query" && kanban::remote_query(fields)))
                            && let Ok(v) = serde_json::from_str::<Json>(raw)
                        {
                            let mut ids = BTreeSet::new();
                            references(&v, &mut ids);
                            if ids.iter().any(|id| !bindings.contains(id)) {
                                return Err(
                                    "Include the referenced Record UIDs in bindings.".into()
                                );
                            }
                        }
                        Value::Text(text.into())
                    }
                    Json::Bool(b) => Value::Bool(*b),
                    Json::Number(n) if key == "document.zoom" => {
                        Value::Float(n.as_f64().ok_or("Invalid zoom.")?)
                    }
                    Json::Number(n) => {
                        Value::Int(n.as_i64().ok_or("Expected an integer setting.")?)
                    }
                    _ => return Err("Expected a scalar setting.".into()),
                };
                let key = saved_key;
                settings.retain(|(k, _)| k.as_ref() != key);
                settings.push((key.into(), value));
            }
            if e.kind == crate::records::CASTLE
                && let Some(uid) = bindings.first()
            {
                settings.push(("record.uid".into(), Value::Text(uid.as_str().into())));
            }
        }
        _ => {
            let composition = super::authoring::composition(component, g)?;
            let name = composition.name.clone();
            let body = component::Document::encode(composition).map_err(|e| e.to_string())?;
            lince_components::composition::decode(&body)?;
            p.content = Content::Native {
                kind: balloon::KIND.into(),
            };
            p.summary.title = name.into();
            settings.push((
                crate::store::COMPOSITION_BODY.into(),
                Value::Text(body.into()),
            ));
        }
    }
    let encoded = serde_json::to_string(component).map_err(|e| e.to_string())?;
    settings.push((COMPONENT.into(), Value::Text(encoded.into())));
    Ok(NewItem {
        placement: p,
        area,
        settings,
    })
}

pub(super) mod area_effects;

pub(super) mod area {
    use super::*;
    use crate::areas::*;
    use lince_scene::{Area, Reach, Shape};

    pub fn capture(s: &Scene, p: &Placement) -> Result<api::Component, String> {
        let a = s.areas.get(&p.pid).ok_or("Area record missing.")?;
        let shape = match &a.shape {
            Shape::Box => json!("box"),
            Shape::Ellipse => json!("ellipse"),
            Shape::Polygon(x) => json!({"polygon":x.as_ref()}),
            Shape::Freehand(x) => json!({"freehand":x.as_ref()}),
        };
        let reach = match a.reach {
            Reach::Unlimited => json!("unlimited"),
            Reach::Square { radius } => json!({"square":radius}),
            Reach::Shape { radius } => json!({"shape":radius}),
        };
        let mut config = json!({"shape":shape,"reach":reach,"depth":a.depth,"right_edge_outside":a.right_edge_outside});
        for (key, value) in s.settings_of(p.pid).filter(|(k, _)| {
            [NAME, FORCE, TARGET, SORT, SCALE, IMMUNITY, FILTER].contains(&k.as_ref())
        }) {
            config[key.as_ref()] = match value {
                Value::Text(t) => json!(t.as_ref()),
                Value::Float(n) => json!(n),
                Value::Int(n) => json!(n),
                Value::List(l) => json!(
                    l.iter()
                        .filter_map(|v| if let Value::Float(f) = v {
                            Some(f)
                        } else {
                            None
                        })
                        .collect::<Vec<_>>()
                ),
                _ => continue,
            };
        }
        Ok(native(
            "area",
            BTreeMap::from([
                ("activate".into(), json!(a.enabled)),
                ("configuration".into(), json!(config.to_string())),
            ]),
            Vec::new(),
        ))
    }

    pub fn decode(
        pid: Pid,
        size: [f32; 2],
        fields: &BTreeMap<String, Json>,
    ) -> Result<(Area, Vec<(Text, Value)>, String), String> {
        let cfg: Json = serde_json::from_str(
            fields
                .get("configuration")
                .and_then(Json::as_str)
                .unwrap_or("{}"),
        )
        .map_err(|e| e.to_string())?;
        let mut a = Area::new(pid);
        a.enabled = fields
            .get("activate")
            .and_then(Json::as_bool)
            .unwrap_or(false);
        let mut options = vec![(DRAWN.into(), Value::Bool(true))];
        for (k, v) in cfg
            .as_object()
            .ok_or("Expected Area configuration object.")?
        {
            match k.as_str() {
                "shape" => {
                    a.shape = if v == "box" {
                        Shape::Box
                    } else if v == "ellipse" {
                        Shape::Ellipse
                    } else {
                        let points: Vec<[f32; 2]> = serde_json::from_value(
                            v.get("polygon")
                                .or_else(|| v.get("freehand"))
                                .ok_or("Unknown Area shape.")?
                                .clone(),
                        )
                        .map_err(|e| e.to_string())?;
                        if points.len() < 3
                            || points.len() > 128
                            || points.iter().flatten().any(|n| !n.is_finite())
                        {
                            return Err("Invalid Area outline.".into());
                        }
                        if v.get("polygon").is_some() {
                            Shape::Polygon(points.into())
                        } else {
                            Shape::Freehand(points.into())
                        }
                    }
                }
                "reach" => {
                    a.reach = if v == "unlimited" {
                        Reach::Unlimited
                    } else {
                        let radius =
                            v.get("square")
                                .or_else(|| v.get("shape"))
                                .and_then(Json::as_f64)
                                .filter(|n| n.is_finite() && *n >= 0.)
                                .ok_or("Invalid reach radius.")? as f32;
                        if v.get("square").is_some() {
                            Reach::Square { radius }
                        } else {
                            Reach::Shape { radius }
                        }
                    }
                }
                "depth" => {
                    a.depth = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?
                }
                "right_edge_outside" => {
                    a.right_edge_outside = v.as_bool().ok_or("Expected edge exclusion flag.")?
                }
                ENTER | LEAVE => {
                    if a.enabled {
                        return Err("Review and enable Record changes with the Area owner.".into());
                    }
                    options.push((k.as_str().into(), area_effects::decode(v)?));
                }
                CHANGES_OFF => {
                    if v != true {
                        return Err("Review and enable Record changes with the Area owner.".into());
                    }
                }
                NAME | FORCE | SORT | IMMUNITY | FILTER => options.push((
                    k.as_str().into(),
                    Value::Text(v.as_str().ok_or("Expected Area text.")?.into()),
                )),
                SCALE => options.push((
                    k.as_str().into(),
                    Value::Float(v.as_f64().ok_or("Expected Area scale.")?),
                )),
                TARGET => {
                    let xy: [f64; 2] =
                        serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
                    options.push((k.as_str().into(), Value::List(xy.map(Value::Float).into())));
                }
                _ => return Err(format!("Unknown or owned Area field {k}.")),
            }
        }
        if [ENTER, LEAVE, CHANGES_OFF]
            .iter()
            .any(|key| cfg.get(*key).is_some())
        {
            options.push((CHANGES_OFF.into(), Value::Bool(true)));
        }
        let spec = from_saved("Area", size, Some(&a), &options);
        Ok((a, options, spec.name.to_string()))
    }
}

#[cfg(test)]
mod tests;
