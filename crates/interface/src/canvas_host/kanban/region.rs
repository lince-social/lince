//! Converts the original Area and layout vocabulary to the saved scene forms.
//! Keep the full authored configuration, including Protein bindings and targets,
//! with its placement so edits and a subsequent copy do not erase other fields.
use super::*;
use crate::areas;
use lince_scene::{Area, Reach, Shape};
use lince_wire::container::{AxisRule, Flow, LayoutRules, Overflow, Sizing};

pub(super) fn config(r: &Region) -> Result<Json, String> {
    let cfg: Json = serde_json::from_str(
        r.settings
            .get("configuration")
            .and_then(Json::as_str)
            .unwrap_or("{}"),
    )
    .map_err(|e| e.to_string())?;
    if !cfg.is_object() {
        return Err("A Kanban Area configuration must be an object.".into());
    }
    Ok(cfg)
}
pub(super) fn query(protein: &Json) -> Option<String> {
    if protein["enabled"] == false {
        return None;
    }
    let q = protein.get("draft")?.get("query")?;
    if let Some(raw) = q.as_str() {
        Some(raw.to_owned())
    } else if q.is_object() {
        Some(q.to_string())
    } else {
        None
    }
}
pub(super) fn default_layout(size: [f64; 2]) -> Json {
    json!({"axes":size.into_iter().enumerate().map(|(i,n)|json!({"sizing":"Fixed","size":n,"min":1.,"max":100000.,"overflow":if i==1{"Scroll"}else{"Clip"}})).collect::<Vec<_>>(),
        "arrangement":"Column","columns":2,"wrap":true,"padding":12.,"gap":12.})
}
pub(super) fn layout(raw: &Json) -> Result<LayoutRules, String> {
    let mut rules = LayoutRules::default();
    let axes = raw["axes"]
        .as_array()
        .filter(|a| a.len() == 2)
        .ok_or("Expected two layout axes")?;
    for (i, a) in axes.iter().enumerate() {
        let num = |v: &str| {
            a[v].as_f64()
                .map(|n| n as f32)
                .ok_or("Missing layout dimension")
        };
        let min = num("min")?;
        let max = num("max")?;
        let size = num("size")?;
        if !(min..=max).contains(&size) {
            return Err("Kanban layout dimensions exceed their bounds".into());
        }
        let sizing = match a["sizing"].as_str() {
            Some("Fixed") => Sizing::Fixed,
            Some("Fit") => Sizing::Fit,
            Some("Fill") => Sizing::Fill,
            _ => return Err("Unknown Kanban sizing".into()),
        };
        rules.axes[i] = AxisRule { sizing, min, max };
        rules.overflow[i] = match a["overflow"].as_str() {
            Some("Clip" | "Scroll") if a["scene_visible"] == true => Overflow::Visible,
            Some("Scroll") => Overflow::Scroll,
            Some("Clip") => Overflow::Clip,
            _ => return Err("Unknown Kanban overflow".into()),
        };
    }
    rules.flow = match raw["arrangement"].as_str() {
        Some("Free") => Flow::Free,
        Some("Row") => Flow::Row,
        Some("Column") => Flow::Column,
        Some("Grid") => Flow::Grid,
        _ => return Err("Unknown Kanban arrangement".into()),
    };
    rules.columns = raw["columns"]
        .as_u64()
        .and_then(|c| u16::try_from(c).ok())
        .ok_or("Missing Kanban layout columns")?;
    rules.padding = raw["padding"].as_f64().ok_or("Invalid layout padding")? as f32;
    rules.gap = raw["gap"].as_f64().ok_or("Invalid layout gap")? as f32;
    if !rules.valid() {
        return Err("Kanban layout exceeds the container's limits.".into());
    }
    Ok(rules)
}

pub(super) fn declare_layout(
    w: &mut lince_content::world::World,
    item: lince_wire::ItemId,
    n: &NewItem,
    region: &Region,
) -> LayoutRules {
    let authored = region.layout.as_ref().and_then(|raw| layout(raw).ok());
    let mut settings = std::borrow::Cow::Borrowed(n.settings.as_slice());
    let mut initial = authored.unwrap_or_default();
    if let Some(index) = settings
        .iter()
        .position(|(k, _)| k.as_ref() == crate::containers::RULES_KEY)
        && let Value::Text(text) = &settings[index].1
        && let Some(rules) =
            LayoutRules::from_text_with_overflow(text, authored.map(|r| r.overflow))
    {
        initial = rules;
        if LayoutRules::from_text(text) != Some(rules) {
            settings.to_mut()[index].1 = Value::Text(rules.to_text().into());
        }
    } else if let Some(rules) = authored {
        settings
            .to_mut()
            .retain(|(k, _)| k.as_ref() != crate::containers::RULES_KEY);
        settings.to_mut().push((
            crate::containers::RULES_KEY.into(),
            Value::Text(rules.to_text().into()),
        ));
    }
    crate::containers::declared(w, item, n.placement.pid, &settings);
    initial
}

pub(super) fn arrange_cards(
    w: &mut lince_content::world::World,
    item: lince_wire::ItemId,
    width: f32,
    initial: LayoutRules,
    planar_column: bool,
    plane: bool,
    has_layout: bool,
) {
    use lince_content::{place::Arrangement, reactive::RtExt};
    let container = lince_workspace::layout_container::Containers::of(w);
    let mut previous = None;
    w.effect(move |w| {
        let rules = container.current(w, item).unwrap_or(initial);
        let columns = match rules.flow {
            Flow::Row => u16::MAX,
            Flow::Grid => rules.columns,
            _ => 1,
        };
        let arrangement = if plane {
            let authored = has_layout || rules != LayoutRules::default();
            let rules = if authored {
                rules
            } else {
                LayoutRules {
                    flow: Flow::Column,
                    ..rules
                }
            };
            Arrangement::Plane {
                rules,
                card_width: (!authored).then_some(width),
            }
        } else if planar_column && (has_layout || rules != LayoutRules::default()) {
            Arrangement::Container(rules)
        } else {
            Arrangement::Grid {
                columns,
                card_width: width,
                gap: rules.gap,
                inset: rules.padding,
                min_height: 48.,
                max_height: 4000.,
            }
        };
        if previous.as_ref() != Some(&arrangement) {
            w.arrange(item, arrangement.clone());
            previous = Some(arrangement);
        }
    });
}

fn capture_layout(raw: &mut Json, now: LayoutRules) -> Result<(), String> {
    let original = layout(raw)?;
    if original.flow != now.flow {
        raw["arrangement"] = json!(format!("{:?}", now.flow));
    }
    if original.columns != now.columns {
        raw["columns"] = json!(now.columns);
    }
    if original.gap != now.gap {
        raw["gap"] = json!(now.gap);
    }
    if original.padding != now.padding {
        raw["padding"] = json!(now.padding);
    }
    for (i, axis) in now.axes.iter().enumerate() {
        let prior = original.axes[i];
        let a = &mut raw["axes"][i];
        if prior.sizing != axis.sizing {
            a["sizing"] = json!(format!("{:?}", axis.sizing));
        }
        if prior.min != axis.min {
            a["min"] = json!(axis.min);
        }
        if prior.max != axis.max {
            a["max"] = json!(axis.max);
        }
        if (prior.min, prior.max) != (axis.min, axis.max)
            && let Some(size) = a["size"].as_f64()
            && !(f64::from(axis.min)..=f64::from(axis.max)).contains(&size)
        {
            a["size"] = json!(size.clamp(axis.min.into(), axis.max.into()));
        }
        if original.overflow[i] != now.overflow[i] {
            a["overflow"] = json!(if now.overflow[i] == Overflow::Scroll {
                "Scroll"
            } else {
                "Clip"
            });
            if now.overflow[i] == Overflow::Visible {
                a["scene_visible"] = json!(true);
            } else if let Some(axis) = a.as_object_mut() {
                axis.remove("scene_visible");
            }
        }
    }
    Ok(())
}

fn crossing(cfg: &Json, settings: &mut Vec<(Text, Value)>, key: &str) -> Result<(), String> {
    if cfg.is_null() {
        return Ok(());
    }
    let changes: engine::area_transition::RecordChanges =
        serde_json::from_value(cfg.clone()).map_err(|e| e.to_string())?;
    if !changes.validate() {
        return Err("Invalid Kanban entry or exit rule".into());
    }
    let values = [
        changes.quantity.unwrap_or_default(),
        changes.assert.join(", "),
        changes.retract.join(", "),
        changes.assign.join(", "),
        changes.unassign.join(", "),
    ];
    if values.iter().any(|v| !v.is_empty()) {
        settings.push((
            key.into(),
            Value::List(
                values
                    .into_iter()
                    .map(|s| Value::Text(s.into()))
                    .collect::<Vec<_>>()
                    .into(),
            ),
        ));
    }
    Ok(())
}
fn native(
    cfg: &Json,
    pid: Pid,
    size: [f32; 2],
    activate: bool,
) -> Result<(Area, Vec<(Text, Value)>, String), String> {
    let mut projected = json!({});
    for key in [
        "shape",
        "reach",
        "depth",
        "right_edge_outside",
        areas::NAME,
        areas::FORCE,
        areas::TARGET,
        areas::SORT,
        areas::SCALE,
        areas::IMMUNITY,
        areas::FILTER,
    ] {
        if let Some(v) = cfg.get(key) {
            projected[key] = v.clone();
        }
    }
    if let Some(point) = cfg["target"].get("Point") {
        projected[areas::TARGET] = point.clone();
    }
    if let Some(name) = cfg.get("name") {
        projected[areas::NAME] = name.clone();
    }
    if let Some(edge) = cfg["include_right_edge"].as_bool() {
        projected["right_edge_outside"] = json!(!edge);
    }
    match cfg["shape"].as_str() {
        Some("Square") => projected["shape"] = json!("box"),
        Some("Circle") => projected["shape"] = json!("ellipse"),
        _ => {}
    }
    if let Some(points) = cfg["shape"].get("Polygon") {
        let mut pts: Vec<[f32; 2]> =
            serde_json::from_value(points.clone()).map_err(|e| e.to_string())?;
        for point in &mut pts {
            point[0] *= size[0];
            point[1] *= size[1];
        }
        projected["shape"] = json!({"polygon":pts});
    }
    if cfg["reach"]["mode"] == "Unlimited" {
        projected["reach"] = json!("unlimited");
    }
    if cfg["reach"]["mode"] == "Limited" {
        let r = &cfg["reach"]["radius"];
        projected["reach"] = if cfg["reach"]["shape"] == "Square" {
            json!({"square":r})
        } else {
            json!({"shape":r})
        };
    }
    if let Some(strength) = cfg["strength"]
        .as_f64()
        .filter(|n| *n > 0. && cfg["attraction_enabled"] != false)
    {
        projected[areas::FORCE] = json!(format!(
            "{} {} {strength}",
            if cfg["direction"] == "Repel" {
                "repel"
            } else {
                "attract"
            },
            if cfg["force_mode"] == "Newtonian" {
                "newtonian"
            } else {
                "simple"
            }
        ));
    }
    if let Some(target) = cfg["target"].get("Point") {
        projected[areas::TARGET] = target.clone();
    }
    if let Some(sort) = cfg.get("sorting").filter(|s| s.is_object()) {
        projected[areas::SORT] = json!(format!(
            "{} {} {}",
            if sort["horizontal"] == true {
                "horizontal"
            } else {
                "vertical"
            },
            if sort["reverse"] == true {
                "reversed"
            } else {
                "forward"
            },
            sort["strength"]
                .as_f64()
                .ok_or("Invalid sorting strength")?
        ));
    }
    if let Some(mode) = cfg["immunity"].as_str() {
        projected[areas::IMMUNITY] = json!(mode.to_ascii_lowercase());
    }
    if let Some(scale) = cfg.get("scale") {
        projected[areas::SCALE] = scale.clone();
    }
    if let Some(filter) = query(&cfg["filter"]) {
        projected[areas::FILTER] = json!(filter);
    }
    let fields = BTreeMap::from([
        ("configuration".into(), json!(projected.to_string())),
        ("activate".into(), json!(activate)),
    ]);
    let (mut area, mut options, _) = factories::area::decode(pid, size, &fields)?;
    crossing(&cfg["changes"]["enter"], &mut options, areas::ENTER)?;
    crossing(&cfg["changes"]["leave"], &mut options, areas::LEAVE)?;
    if cfg["changes_enabled"] == false {
        options.push((areas::CHANGES_OFF.into(), Value::Bool(true)));
    }
    if let Some(colour) = cfg["color"].as_array().filter(|c| c.len() == 3) {
        let mut rgba = Vec::new();
        for c in colour {
            let n = c
                .as_u64()
                .filter(|n| *n <= 255)
                .ok_or("Invalid Kanban colour")?;
            rgba.push(Value::Int(n as i64));
        }
        let opacity = cfg["opacity"]
            .as_f64()
            .filter(|n| (0.0..=1.0).contains(n))
            .ok_or("Invalid Kanban opacity")?;
        rgba.push(Value::Int((255. * opacity).round() as i64));
        options.push((areas::BACKGROUND.into(), Value::List(rgba.into())));
    }
    if let Some(q) = query(&cfg["change_filter"]) {
        options.push(("kanban.change-filter".into(), Value::Text(q.into())));
    }
    if let Some(sound) = cfg.get("sound").filter(|s| s.is_object()) {
        for key in ["enter", "leave"] {
            let path = sound[key].as_str().unwrap_or("");
            if !path.is_empty() {
                if !crate::adapter::media::valid_path(path) {
                    return Err("Choose a sound in this installation's sound library.".into());
                }
                options.push((format!("area.sound.{key}").into(), Value::Text(path.into())));
            }
        }
        let gain = sound["volume"]
            .as_f64()
            .filter(|n| (0.0..=1.0).contains(n))
            .ok_or("Invalid Kanban sound volume")?;
        options.push(("area.sound.volume".into(), Value::Float(gain)));
    }
    if let Some(origin) = cfg["creation"]["file_origin"].as_str() {
        options.push((areas::ORIGIN.into(), Value::Text(origin.into())));
    }
    if let Some(overrides) = cfg["scene_area"].as_object() {
        for (key, v) in overrides {
            match key.as_str() {
                "shape" => area.shape = serde_shape(v)?,
                "depth" => {
                    area.depth = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?
                }
                "reach" => area.reach = serde_reach(v)?,
                "right_edge_outside" => {
                    area.right_edge_outside = v.as_bool().ok_or("Expected an edge flag")?
                }
                _ if AREA_KEYS.contains(&key.as_str()) => {
                    options.retain(|(k, _)| k.as_ref() != key);
                    if !v.is_null() {
                        options.push((key.as_str().into(), scene_value(v)?));
                    }
                }
                _ => return Err("Unknown Kanban Area override".into()),
            }
        }
    }
    let name = options
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(s) if k.as_ref() == areas::NAME => Some(s.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| "Kanban Area".into());
    Ok((area, options, name))
}
const AREA_KEYS: &[&str] = &[
    areas::NAME,
    areas::FORCE,
    areas::TARGET,
    areas::SORT,
    areas::SCALE,
    areas::IMMUNITY,
    areas::FILTER,
    areas::ENTER,
    areas::LEAVE,
    areas::CHANGES_OFF,
    areas::ORIGIN,
    areas::ASSERTIONS,
    areas::EVERYWHERE,
    areas::BACKGROUND,
    "area.sound.enter",
    "area.sound.leave",
    "area.sound.enabled",
    "area.sound.volume",
];
pub(super) fn owned_setting(key: &str) -> bool {
    AREA_KEYS.contains(&key)
        || matches!(
            key,
            OWNER
                | SLOT
                | SOURCE
                | REMOTE
                | areas::DRAWN
                | crate::containers::RULES_KEY
                | "kanban.change-filter"
        )
}
fn scene_value(v: &Json) -> Result<Value, String> {
    match v {
        Json::String(s) => Ok(Value::Text(s.as_str().into())),
        Json::Bool(b) => Ok(Value::Bool(*b)),
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(Value::Int(i))
            } else {
                Ok(Value::Float(n.as_f64().ok_or("Invalid Area number")?))
            }
        }
        Json::Array(a) => Ok(Value::List(
            a.iter()
                .map(scene_value)
                .collect::<Result<Vec<_>, _>>()?
                .into(),
        )),
        _ => Err("Invalid Area setting".into()),
    }
}
fn encoded(v: &Value) -> Json {
    match v {
        Value::Text(s) => json!(s.as_ref()),
        Value::Bool(b) => json!(b),
        Value::Int(n) => json!(n),
        Value::Float(n) => json!(n),
        Value::List(l) => json!(l.iter().map(encoded).collect::<Vec<_>>()),
        _ => Json::Null,
    }
}
fn shape(s: &Shape) -> Json {
    match s {
        Shape::Box => json!("box"),
        Shape::Ellipse => json!("ellipse"),
        Shape::Polygon(p) => json!({"polygon":p.as_ref()}),
        Shape::Freehand(p) => json!({"freehand":p.as_ref()}),
    }
}
fn serde_shape(v: &Json) -> Result<Shape, String> {
    if v == "box" {
        return Ok(Shape::Box);
    }
    if v == "ellipse" {
        return Ok(Shape::Ellipse);
    }
    let pts: Vec<[f32; 2]> = serde_json::from_value(
        v.get("polygon")
            .or_else(|| v.get("freehand"))
            .ok_or("Unknown outline")?
            .clone(),
    )
    .map_err(|e| e.to_string())?;
    if !(3..=128).contains(&pts.len()) {
        return Err("Invalid outline".into());
    }
    Ok(if v.get("polygon").is_some() {
        Shape::Polygon(pts.into())
    } else {
        Shape::Freehand(pts.into())
    })
}
fn reach(s: Reach) -> Json {
    match s {
        Reach::Unlimited => json!("unlimited"),
        Reach::Square { radius } => json!({"square":radius}),
        Reach::Shape { radius } => json!({"shape":radius}),
    }
}
fn serde_reach(v: &Json) -> Result<Reach, String> {
    if v == "unlimited" {
        return Ok(Reach::Unlimited);
    }
    let radius = v
        .get("square")
        .or_else(|| v.get("shape"))
        .and_then(Json::as_f64)
        .filter(|n| *n >= 0.)
        .ok_or("Invalid reach")? as f32;
    Ok(if v.get("square").is_some() {
        Reach::Square { radius }
    } else {
        Reach::Shape { radius }
    })
}
pub(super) fn decode(r: &Region, pid: Pid) -> Result<(Area, Vec<(Text, Value)>, String), String> {
    let cfg = config(r)?;
    let activate = r
        .settings
        .get("activate")
        .and_then(Json::as_bool)
        .unwrap_or(false);
    for key in ["filter", "change_filter", "protein"] {
        remote::organ(&cfg[key])?;
    }
    let (area, mut options, name) = native(&cfg, pid, r.geometry.size.map(|n| n as f32), activate)?;
    if let Some(raw) = &r.layout {
        options.push((
            crate::containers::RULES_KEY.into(),
            Value::Text(layout(raw)?.to_text().into()),
        ));
    }
    Ok((area, options, name))
}
pub(super) fn capture(s: &Scene, p: &Placement, r: &mut Region) -> Result<(), String> {
    let (original, settings, _) = decode(r, p.pid)?;
    let area = s.areas.get(&p.pid).ok_or("Kanban Area was removed")?;
    let mut cfg = config(r)?;
    let mut changed = cfg["scene_area"].as_object().cloned().unwrap_or_default();
    for key in AREA_KEYS {
        let old = settings
            .iter()
            .find(|(k, _)| k.as_ref() == *key)
            .map(|(_, v)| v);
        let now = s.settings.get(&(p.pid, (*key).into()));
        if old != now {
            changed.insert(key.to_string(), now.map_or(Json::Null, encoded));
        }
    }
    if original.shape != area.shape {
        changed.insert("shape".into(), shape(&area.shape));
    }
    if original.reach != area.reach {
        changed.insert("reach".into(), reach(area.reach));
    }
    if original.depth != area.depth {
        changed.insert("depth".into(), json!(area.depth));
    }
    if original.right_edge_outside != area.right_edge_outside {
        changed.insert("right_edge_outside".into(), json!(area.right_edge_outside));
    }
    if !changed.is_empty() {
        cfg["scene_area"] = Json::Object(changed);
    }
    r.settings.insert("activate".into(), json!(area.enabled));
    r.settings
        .insert("configuration".into(), json!(cfg.to_string()));
    let rules = s
        .settings
        .get(&(p.pid, crate::containers::RULES_KEY.into()));
    if let Some(Value::Text(text)) = rules {
        let authored = r.layout.as_ref().map(layout).transpose()?;
        let now = LayoutRules::from_text_with_overflow(text, authored.map(|r| r.overflow))
            .ok_or("Invalid saved Kanban layout")?;
        if authored != Some(now) {
            let raw = r
                .layout
                .get_or_insert_with(|| default_layout(p.natural.map(f64::from)));
            capture_layout(raw, now)?;
        }
    } else {
        r.layout = None;
    }
    Ok(())
}
