use super::*;
use lince_content::{held::Held, rows::Handlers};
use lince_wire::{Mods, ValuePhase};
use std::{cell::RefCell, collections::HashMap};

#[derive(Default)]
pub(super) struct Names(RefCell<HashMap<NodeIdx, (u32, Pid)>>);

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
enum Operation {
    Activate,
    Drop {
        target: Option<String>,
        world: [f64; 2],
        output: u8,
    },
    Focus,
    Submit,
    Replace {
        text: String,
    },
    Insert {
        text: String,
    },
    Text {
        text: String,
    },
    Key {
        symbol: u32,
        #[serde(default)]
        modifiers: u32,
        #[serde(default)]
        repeat: bool,
    },
    Press {
        point: [f32; 2],
        #[serde(default)]
        modifiers: u32,
        #[serde(default = "once")]
        clicks: u8,
    },
    Set {
        fraction: [f32; 2],
    },
    Wheel {
        steps: [f32; 2],
    },
    Hover {
        inside: bool,
    },
    Hold {
        point: [f32; 2],
        travel: [f32; 2],
        #[serde(default)]
        cancel: bool,
    },
    Paste {
        mime: String,
        bytes: Vec<u8>,
    },
}

fn once() -> u8 {
    1
}

pub(super) fn verbs() -> Value {
    json!(schemars::schema_for!(Operation))
}

fn members(w: &World, n: NodeIdx, h: &Handlers) -> Vec<&'static str> {
    let field = w.fields.get(&n);
    [
        ("activate", h.click.is_some() && !h.pick),
        ("drop", h.drag_out.is_some()),
        ("focus", h.focusable || field.is_some()),
        ("submit", field.is_some_and(|s| s.on_submit.is_some())),
        ("replace", field.is_some()),
        ("insert", field.is_some()),
        ("text", h.text.is_some()),
        (
            "key",
            h.key.is_some() || h.key_mods.is_some() || h.key_release.is_some(),
        ),
        ("press", h.press.is_some()),
        ("set", h.value.is_some()),
        ("wheel", h.wheel.is_some()),
        ("hover", h.hover.is_some()),
        ("hold", h.held.is_some()),
        ("paste", h.paste.is_some()),
    ]
    .into_iter()
    .filter_map(|(name, on)| on.then_some(name))
    .collect()
}

pub(super) struct Part {
    pub(super) node: NodeIdx,
    pub(super) path: Vec<String>,
    pub(super) stamp: String,
    persistent: bool,
}

pub(super) fn catalog(w: &World, id: ItemId) -> Result<Vec<Part>, String> {
    read_controls(w, id, None)
}

fn read_controls(w: &World, id: ItemId, organ: Option<NodeIdx>) -> Result<Vec<Part>, String> {
    let it = w.items.get(&id).ok_or("Placement is gone")?;
    if !it.is_live() || !w.rows.is_live(it.root) || it.presentational {
        return Ok(Vec::new());
    }
    let map = w.ext::<Names>().ok_or("No native control registry")?;
    let mut names = map.0.borrow_mut();
    if names.len() > w.rows.ver.len() {
        names.retain(|&n, _| w.rows.is_live(n));
    }
    let mut stack = vec![(organ.unwrap_or(it.root), Vec::<String>::new())];
    let mut result = Vec::new();
    let mut counts = HashMap::<Vec<String>, usize>::new();
    while let Some((n, mut path)) = stack.pop() {
        if !w.rows.is_live(n) || w.rows.item[n as usize] != id {
            continue;
        }
        let sem = w.rows.semantics.get(&n);
        if w.private_control_root(n, organ) {
            continue;
        }
        let key = w.rows.part_keys.get(&n);
        if let Some(key) = key {
            path.push(format!("key/{key}"));
        }
        stack.extend(w.rows.children(n).map(|c| (c, path.clone())));
        if !w.rows.handlers.contains_key(&n) && sem.is_none() && !w.fields.contains_key(&n) {
            continue;
        }
        let version = w.rows.ver[n as usize];
        let entry = names.entry(n).or_insert_with(|| (version, Pid::generate()));
        if entry.0 != version {
            *entry = (version, Pid::generate());
        }
        let stamp = entry.1.ulid();
        let mut persistent = key.is_some();
        if key.is_none()
            && let Some(site) = w.rows.declarations.get(&n)
        {
            let role = sem.map(|s| format!("{:?}", s.role));
            let hash = nucleus::json::sha256_hex(&(site.file(), site.line(), site.column(), role))
                .map_err(|e| e.to_string())?;
            path.push(format!("site/{hash}"));
            persistent = sem.is_none_or(|s| s.set.is_none());
        }
        *counts.entry(path.clone()).or_default() += 1;
        result.push(Part {
            node: n,
            path,
            stamp,
            persistent,
        });
    }
    for p in &mut result {
        if !p.persistent || counts[&p.path] > 1 {
            p.path.push(format!("live/{}", p.stamp));
            p.persistent = false;
        }
    }
    Ok(result)
}

fn describe(w: &World, p: &Part, modal: bool) -> Value {
    let n = p.node;
    let h = w.rows.handlers.get(&n).cloned().unwrap_or_default();
    let s = w.rows.semantics.get(&n).cloned().unwrap_or_default();
    let name = s
        .name
        .or_else(|| h.tooltip.clone())
        .or_else(|| w.rows.text.get(&n).map(|t| t.text.clone()));
    let value = if w
        .rows
        .part_keys
        .get(&n)
        .is_some_and(|key| &**key == "organ-pairing-code")
    {
        None
    } else {
        w.field_text(n).or(s.value.as_deref())
    };
    let available = w.control_permitted_with_modal(n,modal);
    let events = if available { super::events::names(&h) } else { Vec::new() };
    let bounds = w.layout_bounds(n);
    json!({"part":p.path,"persistent":p.persistent,"generation":p.stamp,
        "bounds":bounds.map(|b|b.0),"clipped_bounds":bounds.map(|b|b.1),"role":format!("{:?}",s.role),"name":name,
        "value":value,"checked":s.checked,"selected":s.selected,"expanded":s.expanded,"range":s.range,
        "available":available,"members":members(w,n,&h),"events":events,
        "track":h.value.map(|(v,_)|json!({"axes":v.axes,"steps":v.steps})),
        "paste_types":h.paste.map(|(types,_)|types),"focused":w.focus.is_some_and(|(_,f)|f==n)})
}

fn inspect(w: &World, p: &Part, modal: bool, canvas_part: Option<&String>) -> Value {
    let mut row = describe(w, p, modal);
    let i = p.node as usize;
    let layout = w.layout_of(p.node);
    let visual = w.styles.v(w.rows.vstyle[i]);
    let text = w.rows.text.get(&p.node).map(|t| {
        let style = w.styles.t(t.style);
        json!({"rgba":style.colour.to_le_bytes(),"size":style.size,"line_height":style.line_height})
    });
    row["canvas_part"] = json!(canvas_part);
    if crate::theme::live::bound(w, w.rows.item[i]) {
        return row;
    }
    row["style"] = json!({"background":visual.fill.to_le_bytes(),
        "border":visual.border_colour.to_le_bytes(),"border_width":visual.border,
        "radius":visual.radius,"padding":layout.padding,"gap":layout.gap,"text":text});
    row
}

pub(crate) fn pairing_pages(w: &World) -> Vec<Pid> {
    let Some(placed) = w.ext::<crate::areas::Placed>() else {
        return Vec::new();
    };
    w.items
        .keys()
        .filter(|id| super::sync::organ_body(w, **id).is_some())
        .filter_map(|id| placed.pid_of(*id))
        .collect()
}

pub(crate) fn pairing_controls(
    w: &mut World,
    id: ItemId,
    page: Option<&str>,
) -> Result<Value, String> {
    if super::sync::organ_body(w, id).is_none() {
        return Err("Reopen Add contact or Nearby in the approved Xeno.".into());
    }
    workspace_controls(w, id, page)
}

pub(crate) fn workspace_controls(
    w: &mut World,
    id: ItemId,
    page: Option<&str>,
) -> Result<Value, String> {
    const PAGES: [(&str, &str); 3] = [
        ("Organs", "organ-page-1"),
        ("Nearby", "organ-page-2"),
        ("Add contact", "organ-page-3"),
    ];
    let organ = super::sync::organ_body(w, id);
    let parts = read_controls(w, id, organ)?;
    if let Some(page) = page {
        if organ.is_none() {
            return Err("The approved Organ is no longer mounted".into());
        }
        let key = PAGES
            .iter()
            .find(|(name, _)| *name == page)
            .ok_or("Only verified Organ tabs can be visited")?
            .1;
        let node = parts
            .iter()
            .find(|p| w.rows.part_keys.get(&p.node).is_some_and(|v| &**v == key))
            .ok_or("Tab is unavailable")?
            .node;
        let click = w
            .rows
            .handlers
            .get(&node)
            .and_then(|h| h.click.clone())
            .ok_or("Missing navigation action")?;
        if !w.control_permitted(node) || !w.perform_action(&click, node) {
            return Err("Navigation is unavailable".into());
        }
        return Ok(json!({"visited":page,"next":"Inspect again for the new page"}));
    }
    let modal = w.has_live_modal();
    let ids = crate::canvas_host::native_parts::part_ids(w, id, organ);
    Ok(Value::Array(
        parts
            .iter()
            .take(160)
            .map(|p| {
                let mut v = inspect(w, p, modal, ids.get(&p.node));
                if let Some(object) = v.as_object_mut() {
                    for key in ["members", "events", "paste_types"] {
                        object.remove(key);
                    }
                    if organ.is_some() && object.get("name").and_then(Value::as_str) != Some("Local contact name") {
                        object.remove("value");
                    }
                }
                if let Some((name, _)) = PAGES
                    .iter()
                    .find(|(_, key)| w.rows.part_keys.get(&p.node).is_some_and(|v| &**v == *key))
                {
                    v["navigate"] = json!(name);
                }
                v
            })
            .collect(),
    ))
}

pub(crate) fn list(w: &World, id: ItemId) -> Result<Value, String> {
    let modal = w.has_live_modal();
    let ids = crate::canvas_host::native_parts::part_ids(w, id, None);
    Ok(Value::Array(
        catalog(w, id)?
            .iter()
            .map(|p| inspect(w, p, modal, ids.get(&p.node)))
            .collect(),
    ))
}

pub(super) fn resolve(w: &World, call: &Call) -> Result<Part, String> {
    if call.version != 1 || call.part.is_empty() {
        return Err("Choose a live part with its published revision".into());
    }
    let id = item(w, &call.subject)?;
    catalog(w, id)?
        .into_iter()
        .find(|p| p.path == call.part)
        .ok_or("Control moved or was replaced. Rediscover the item".into())
}

pub(super) fn read(w: &World, call: &Call) -> Result<Value, String> {
    let part = resolve(w, call)?;
    let id = w.rows.item[part.node as usize];
    let key = crate::canvas_host::native_parts::part_id(w, id, part.node);
    Ok(inspect(w, &part, w.has_live_modal(), key.as_ref()))
}

fn pair(v: [f32; 2]) -> bool {
    v.into_iter()
        .all(|x| x.is_finite() && x.abs() <= 1_000_000.)
}

pub(super) fn invoke(w: &mut World, call: &Call, apply: bool) -> Result<Value, String> {
    let p = resolve(w, call)?;
    let n = p.node;
    if !w.control_permitted(n) {
        return Err("The control is busy, disabled or gated".into());
    }
    let h = w.rows.handlers.get(&n).cloned().unwrap_or_default();
    if !members(w, n, &h).contains(&call.member.as_str()) {
        return Err("Control has no such operation".into());
    }
    let mut payload = json!({"op":call.member});
    if !call.args.is_null() {
        payload["args"] = call.args.clone();
    }
    let op: Operation = serde_json::from_value(payload).map_err(|e| e.to_string())?;
    use Operation::*;
    let valid = match &op {
        Drop { target, world, .. } => {
            target.as_ref().is_none_or(|uid| item(w, uid).is_ok())
                && world.iter().all(|v| v.is_finite())
        }
        Press { point, clicks, .. } => pair(*point) && (1..=3).contains(clicks),
        Hold { point, travel, .. } => pair(*point) && pair(*travel),
        Wheel { steps } => pair(*steps),
        Set { fraction } => fraction.iter().all(|x| (0.0..=1.0).contains(x)),
        Text { text } | Insert { text } | Replace { text } => text.len() <= 1 << 20,
        Paste { mime, bytes } => {
            bytes.len() <= 1 << 20
                && h.paste
                    .as_ref()
                    .is_some_and(|(types, _)| types.iter().any(|t| t.as_ref() == mime))
        }
        _ => true,
    };
    if !valid {
        return Err("Outside the control's domain".into());
    }
    let review = matches!(op, Drop { .. })
        || !matches!(
            op,
            Set { .. } | Hover { .. } | Focus | Wheel { .. } | Insert { .. } | Replace { .. }
        ) && !h.navigates;
    if !apply {
        let mut state = describe(w, &p, w.has_live_modal());
        if let Some(fields) = state.as_object_mut() {
            fields.remove("focused");
        }
        let guard = nucleus::json::sha256_hex(&(&p.stamp, state)).map_err(|e| e.to_string())?;
        return Ok(json!({"guard":guard,"review":review}));
    }
    let version = w.rows.ver[n as usize];
    let live = |w: &World| w.rows.is_live(n) && w.rows.ver[n as usize] == version;
    let missing = "The control no longer handles this operation";
    match op {
        Activate => {
            if !w.perform_action(h.click.as_ref().ok_or(missing)?, n) {
                return Err(missing.into());
            }
        }
        Drop {
            target,
            world,
            output,
        } => {
            let over_item = target.as_deref().map(|uid| item(w, uid)).transpose()?;
            w.drop_control(
                n,
                lince_wire::DropAt {
                    over_item,
                    world,
                    output,
                },
            )?;
        }
        Focus => w.set_focus(Some(n)),
        Submit => {
            let action = w
                .fields
                .get(&n)
                .and_then(|f| f.on_submit.clone())
                .ok_or(missing)?;
            if !w.perform_action(&action, n) {
                return Err(missing.into());
            }
        }
        Replace { text } => w.enter_field(n, &text, true)?,
        Insert { text } => w.enter_field(n, &text, false)?,
        Text { text } => {
            if !h.text.ok_or(missing)?(w, n, &text) {
                return Err("Text was declined".into());
            }
        }
        Key {
            symbol,
            modifiers,
            repeat,
        } => {
            let used = h
                .key_mods
                .is_some_and(|f| f(w, n, symbol, Mods(modifiers), repeat))
                || (live(w) && h.key.is_some_and(|f| f(w, n, symbol, repeat)));
            if live(w)
                && let Some(f) = h.key_release
            {
                f(w, n, symbol);
            } else if !used {
                return Err("Key was declined".into());
            }
        }
        Press {
            point,
            modifiers,
            clicks,
        } => h.press.ok_or(missing)?(w, n, point, clicks, Mods(modifiers)),
        Set { fraction } => {
            let (_, f) = h.value.ok_or(missing)?;
            for phase in [ValuePhase::Begin, ValuePhase::Move, ValuePhase::End] {
                if !live(w) {
                    break;
                }
                f(w, n, fraction, phase);
            }
        }
        Wheel { steps } => h.wheel.ok_or(missing)?(w, n, steps),
        Hover { inside } => h.hover.ok_or(missing)?(w, n, inside),
        Hold {
            point,
            travel,
            cancel,
        } => {
            let f = h.held.ok_or(missing)?;
            f(w, n, Held::Begin { point });
            if live(w) {
                f(w, n, Held::Move { travel });
            }
            if live(w) {
                f(w, n, Held::End { released: !cancel });
            }
        }
        Paste { mime, bytes } => h.paste.ok_or(missing)?.1(w, n, &mime, bytes.into()),
    }
    Ok(json!({"applied":true,"readback":live(w).then(||describe(w,&p,w.has_live_modal()))}))
}
