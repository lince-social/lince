//! Content owns native rows. The worker receives bounded part descriptions, never
//! row handles, editable field values, Record bodies or the contents of a terminal.
use super::*;
use api::authoring::{Edits, Measure, PartInfo, TokenInfo, TokenValue};
use lince_content::{
    reactive::RtExt,
    rows::{Action, NodeIdx, NodeKind},
    style::{Align, Dir, LayoutStyle, Overflow, Sizing, Visual, rgba},
    vocab::ItemId,
    world::World,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    rc::Rc,
};

type Nodes = BTreeMap<String, NodeIdx>;
type Ids = BTreeMap<String, Option<String>>;
#[derive(Default)]
struct Mounted(RefCell<BTreeMap<ItemId, BTreeMap<String, (NodeIdx, u32)>>>);

/// Factory paths survive moves. A recycled slot or a newly private subtree
/// must never inherit the previous control's Canvas identity.
fn mounted_nodes(w: &World, item: ItemId, root: NodeIdx) -> Nodes {
    let Some(cache) = w.ext::<Mounted>() else {
        return nodes(w, root);
    };
    let mounted = cache.0.borrow();
    let Some(saved) = mounted.get(&item) else {
        return nodes(w, root);
    };
    let public: std::collections::BTreeSet<_> = nodes(w, root).into_values().collect();
    saved
        .iter()
        .filter_map(|(path, &(node, version))| {
            let i = node as usize;
            (public.contains(&node) && w.rows.item[i] == item && w.rows.ver[i] == version)
                .then(|| (path.clone(), node))
        })
        .collect()
}

fn nodes(w: &World, root: NodeIdx) -> Nodes {
    read_nodes(w, root, None)
}

fn read_nodes(w: &World, root: NodeIdx, organ: Option<NodeIdx>) -> Nodes {
    let mut found = BTreeMap::new();
    let mut pending = VecDeque::from([("root".to_owned(), root)]);
    while let Some((path, n)) = pending.pop_front() {
        if !w.rows.is_live(n) || path.len() > 400 || found.len() >= 1024 {
            continue;
        }
        if w.private_control_root(n, organ) {
            continue;
        }
        found.insert(path.clone(), n);
        if matches!(
            w.rows.kind[n as usize],
            NodeKind::Editable | NodeKind::List | NodeKind::Para
        ) {
            continue;
        }
        for (i, child) in w.rows.children(n).take(256).enumerate() {
            pending.push_back((format!("{path}/{i}"), child));
        }
    }
    found
}

/// Resolve Content identity using the same tree as inspection and replay.
/// A reparented part must keep its factory path after a rebuild.
pub(crate) fn part_id(w: &World, item: ItemId, node: NodeIdx) -> Option<String> {
    part_ids(w, item, None).remove(&node)
}

/// Resolve a whole page once per inspection, even when it has hundreds of controls.
pub(crate) fn part_ids(w: &World, item: ItemId, organ: Option<NodeIdx>) -> BTreeMap<NodeIdx, String> {
    let Some(row) = w.items.get(&item).filter(|row| row.is_live()) else {
        return BTreeMap::new();
    };
    organ.map(|body| read_nodes(w, row.root, Some(body)))
        .unwrap_or_else(|| mounted_nodes(w, item, row.root))
        .into_iter()
        .filter(|(_, n)| w.rows.is_live(*n) && w.rows.item[*n as usize] == item)
        .map(|(id, n)| (n, id))
        .collect()
}

fn tokens(w: &World, n: NodeIdx) -> BTreeMap<String, TokenValue> {
    let i = n as usize;
    let v = w.styles.visual[w.rows.vstyle[i].0 as usize];
    let l = w.styles.layout[w.rows.lstyle[i].0 as usize];
    let mut out = BTreeMap::from([
        ("background".into(), TokenValue::Color(v.fill.to_le_bytes())),
        (
            "border".into(),
            TokenValue::Color(v.border_colour.to_le_bytes()),
        ),
        ("spacing".into(), TokenValue::Number(l.gap[0])),
        ("padding".into(), TokenValue::Number(l.padding[0])),
        ("radius".into(), TokenValue::Number(v.radius)),
    ]);
    if let Some(t) = w.rows.text.get(&n) {
        let style = w.styles.text[t.style.0 as usize];
        out.insert("text".into(), TokenValue::Color(style.colour.to_le_bytes()));
        out.insert("font-size".into(), TokenValue::Number(style.size));
    }
    out
}
pub(crate) fn describe(w: &World, item: ItemId) -> Vec<PartInfo> {
    let Some(it) = w.items.get(&item) else {
        return vec![];
    };
    if !it.is_live() {
        return vec![];
    }
    let mounted = mounted_nodes(w, item, it.root);
    let reverse: BTreeMap<_, _> = mounted.iter().map(|(id, n)| (*n, id)).collect();
    mounted
        .iter()
        .filter(|(_, n)| w.rows.is_live(**n))
        .map(|(id, &n)| {
            let i = n as usize;
            let b = w.rows.lbox[i];
            let role = format!("{:?}", w.rows.kind[i]);
            let (uses, style) = (tokens(w, n), w.styles.layout[w.rows.lstyle[i].0 as usize]);
            let mut authored = api::authoring::Style::default();
            authored.choices.insert(
                "direction".into(),
                match style.dir {
                    Dir::Row => "row",
                    Dir::Column => "column",
                    Dir::Grid { .. } => "grid",
                    Dir::Free => "free",
                    Dir::Wrap => "wrap",
                }
                .into(),
            );
            let mut hints = Vec::new();
            for (name, value) in uses {
                hints.push(TokenInfo {
                    token: name.clone(),
                    name: name.clone(),
                    range: None,
                    authored: None,
                    effective: value,
                    source: "Native".into(),
                    source_part: None,
                    uses: vec![name],
                });
            }
            let name = w
                .rows
                .semantics
                .get(&n)
                .map(|s| format!("{:?}", s.role))
                .unwrap_or_else(|| role.clone());
            PartInfo {
                id: id.clone(),
                parent: reverse.get(&w.rows.parent[i]).map(|p| (*p).clone()),
                name,
                role,
                style: authored,
                measured_size: [b.w, b.h],
                geometry: Some(api::Geometry {
                    position: [b.x.into(), b.y.into()],
                    size: [b.w.into(), b.h.into()],
                }),
                group: None,
                layout: None,
                layout_parent: None,
                tokens: hints,
                text: None,
                settings: serde_json::json!({}),
                removed: false,
                structural_reason: None,
            }
        })
        .collect()
}

fn parents(parts: &[PartInfo], edits: &Edits) -> Result<Ids, String> {
    let mut ids: Ids = parts
        .iter()
        .map(|p| (p.id.clone(), p.parent.clone()))
        .collect();
    for (id, added) in &edits.added {
        ids.insert(id.clone(), Some(added.parent.clone()));
    }
    for (id, edit) in &edits.parts {
        let parent = ids.get_mut(id).ok_or_else(|| {
            format!("Native part {id} is unavailable. Inspect the mounted component again.")
        })?;
        if let Some(new) = edit.layout_parent.as_ref().or(edit.parent.as_ref()) {
            *parent = Some(new.clone());
        }
        if id == "root" && (edit.removed || parent.is_some()) {
            return Err("Keep the native root on its placement.".into());
        }
        if edit
            .style
            .numbers
            .keys()
            .any(|s| s != "flex-grow" && s != "aspect-ratio")
            || edit.layout.is_some()
            || !edit.settings.is_empty()
        {
            return Err(
                "This native part uses dimensions, layout parents, tokens and event bindings."
                    .into(),
            );
        }
        for name in edit.style.dimensions.keys() {
            if !matches!(
                name.as_str(),
                "width"
                    | "height"
                    | "min-width"
                    | "min-height"
                    | "max-width"
                    | "max-height"
                    | "left"
                    | "top"
                    | "row-gap"
                    | "column-gap"
                    | "padding-top"
                    | "padding-right"
                    | "padding-bottom"
                    | "padding-left"
            ) {
                return Err(format!("Unsupported native dimension {name}."));
            }
        }
    }
    for id in ids.keys() {
        let mut chain = BTreeSet::new();
        let mut cursor = id;
        loop {
            if !chain.insert(cursor) {
                return Err("Native part parents must be acyclic.".into());
            }
            match ids.get(cursor) {
                Some(Some(parent)) => cursor = parent,
                Some(None) => break,
                None => return Err(format!("Unknown native parent {cursor}.")),
            }
        }
    }
    let active = |id: &str| ids.contains_key(id) && !edits.parts.get(id).is_some_and(|e| e.removed);
    for b in edits.behaviors.values() {
        if !active(&b.part) {
            return Err("Choose a mounted event source.".into());
        }
    }
    for l in edits.links.values() {
        if !active(&l.from) || !active(&l.to) {
            return Err("Choose mounted endpoints for the event link.".into());
        }
    }
    Ok(ids)
}

pub(super) fn token_usage(name: &str) -> &str {
    match name {
        "Width" => "width",
        "Height" => "height",
        "FontSize" => "font-size",
        "Background" | "BackgroundColor" => "background",
        "TextColor" => "text",
        "BorderColor" => "border",
        "Radius" | "BorderRadius" => "radius",
        "Padding" => "padding",
        "Gap" | "Spacing" => "spacing",
        other => other,
    }
}

pub(super) fn validate(parts: &[PartInfo], edits: &Edits) -> Result<(), String> {
    parents(parts, edits)?;
    for (id, added) in &edits.added {
        if let Some(c) = &added.component {
            let g = api::Geometry {
                position: [0.; 2],
                size: added.size,
            };
            let doc = authoring::composition(c, &g)?;
            let body = nucleus::component::Document::encode(doc)?;
            lince_components::composition::decode(&body).map_err(|e| format!("Part {id}: {e}"))?;
        }
    }
    for (id, e) in &edits.parts {
        let hints = parts.iter().find(|p| p.id == *id);
        if e.text.is_some()
            && !edits.added.contains_key(id)
            && hints.is_none_or(|p| p.role != "Text")
        {
            return Err("Choose a static text part.".into());
        }
        for key in e.token_uses.keys().chain(
            e.tokens
                .keys()
                .filter(|k| !e.token_uses.values().any(|used| used == *k)),
        ) {
            if !matches!(
                token_usage(key),
                "width"
                    | "height"
                    | "background"
                    | "border"
                    | "spacing"
                    | "padding"
                    | "radius"
                    | "text"
                    | "font-size"
            ) {
                return Err(format!("Unsupported native token usage {key}."));
            }
        }
        for (usage, token) in &e.token_uses {
            if !e.tokens.contains_key(token)
                && hints.is_none_or(|p| !p.tokens.iter().any(|t| &t.token == token))
            {
                return Err(format!("Unknown token {token} for {usage}."));
            }
        }
        for (k, v) in &e.style.choices {
            let ok = match k.as_str() {
                "direction" => matches!(v.as_str(), "row" | "column"),
                "display" => matches!(v.as_str(), "flex" | "grid" | "none"),
                "wrap" => matches!(v.as_str(), "wrap" | "no-wrap"),
                "position" => v == "absolute",
                "overflow-x" | "overflow-y" => true,
                "align-items" | "justify-content" => matches!(
                    v.as_str(),
                    "start" | "end" | "flex-start" | "flex-end" | "center" | "stretch"
                ),
                _ => false,
            };
            if !ok {
                return Err(format!("Unsupported native layout choice {k}={v}."));
            }
        }
    }
    Ok(())
}

fn apply_style(w: &mut World, n: NodeIdx, e: &api::authoring::PartEdit, extent: [f32; 2]) {
    let i = n as usize;
    let mut layout = w.styles.layout[w.rows.lstyle[i].0 as usize];
    let mut visual = w.styles.visual[w.rows.vstyle[i].0 as usize];
    let mut text = w
        .rows
        .text
        .get(&n)
        .map(|t| w.styles.text[t.style.0 as usize]);
    let mut all = tokens(w, n);
    all.extend(e.tokens.clone());
    let mut usage = e.tokens.clone();
    for (key, token) in &e.token_uses {
        if let Some(v) = all.get(token) {
            usage.insert(key.clone(), *v);
        }
    }
    for (k, v) in usage {
        match (token_usage(&k), v) {
            ("width", TokenValue::Number(a)) => layout.size[0] = Sizing::Fixed(a.max(0.)),
            ("height", TokenValue::Number(a)) => layout.size[1] = Sizing::Fixed(a.max(0.)),
            ("background", TokenValue::Color([r, g, b, a])) => visual.fill = rgba(r, g, b, a),
            ("border", TokenValue::Color([r, g, b, a])) => {
                visual.border_colour = rgba(r, g, b, a);
                visual.border = visual.border.max(1.);
            }
            ("text", TokenValue::Color([r, g, b, a])) => {
                if let Some(t) = &mut text {
                    t.colour = rgba(r, g, b, a);
                }
            }
            ("font-size", TokenValue::Number(a)) => {
                if let Some(t) = &mut text {
                    t.size = a.clamp(1., 512.);
                }
            }
            ("spacing", TokenValue::Number(a)) => layout.gap = [a.max(0.); 2],
            ("radius", TokenValue::Number(a)) => visual.radius = a.max(0.),
            ("padding", TokenValue::Number(a)) => layout.padding = [a.max(0.); 4],
            _ => (),
        }
    }
    if let Some(g) = &e.geometry {
        layout.free_pos = g.position.map(|n| n as f32);
        layout.size = g.size.map(|n| Sizing::Fixed(n as f32));
    }
    for (key, v) in &e.style.dimensions {
        let axis = usize::from(matches!(
            key.as_str(),
            "height"
                | "min-height"
                | "max-height"
                | "top"
                | "row-gap"
                | "padding-top"
                | "padding-bottom"
        ));
        let length = match v {
            Measure::Auto => None,
            Measure::Px(n) => Some(*n),
            Measure::Percent(n) => Some(extent[axis] * n / 100.),
            Measure::Vw(n) => Some(extent[0] * n / 100.),
            Measure::Vh(n) => Some(extent[1] * n / 100.),
            Measure::Vmin(n) => Some(extent[0].min(extent[1]) * n / 100.),
            Measure::Vmax(n) => Some(extent[0].max(extent[1]) * n / 100.),
        };
        match key.as_str() {
            "width" | "height" => layout.size[axis] = length.map_or(Sizing::Fit, Sizing::Fixed),
            "min-width" | "min-height" => layout.min[axis] = length.unwrap_or(0.),
            "max-width" | "max-height" => layout.max[axis] = length.unwrap_or(f32::INFINITY),
            "left" | "top" => layout.free_pos[axis] = length.unwrap_or(0.),
            "row-gap" | "column-gap" => layout.gap[axis] = length.unwrap_or(0.),
            key => {
                if let Some(i) = [
                    "padding-left",
                    "padding-top",
                    "padding-right",
                    "padding-bottom",
                ]
                .iter()
                .position(|k| *k == key)
                {
                    layout.padding[i] = length.unwrap_or(0.);
                }
            }
        }
    }
    if let Some(v) = e.style.numbers.get("aspect-ratio") {
        if let Sizing::Fixed(width) = layout.size[0] {
            layout.size[1] = Sizing::Fixed(width / v);
        }
    }
    if let Some(v) = e.style.numbers.get("flex-grow") {
        layout.size[0] = Sizing::Fill(*v);
    }
    for (k, v) in &e.style.choices {
        match k.as_str() {
            "direction" => layout.dir = if v == "row" { Dir::Row } else { Dir::Column },
            "wrap" if v == "wrap" => layout.dir = Dir::Wrap,
            "wrap" if matches!(layout.dir, Dir::Wrap) => layout.dir = Dir::Row,
            "position" => layout.dir = Dir::Free,
            "display" if v == "grid" => layout.dir = Dir::Grid { cols: 2 },
            "align-items" | "justify-content" => {
                let cross = usize::from(match layout.dir {
                    Dir::Row => k == "align-items",
                    _ => k == "justify-content",
                });
                layout.align[cross] = match v.as_str() {
                    "end" | "flex-end" => Align::End,
                    "center" => Align::Centre,
                    "stretch" => Align::Stretch,
                    _ => Align::Start,
                };
            }
            "overflow-x" | "overflow-y" => {
                layout.overflow[usize::from(k == "overflow-y")] = match v.as_str() {
                    "scroll" => Overflow::Scroll,
                    "clip" | "hidden" => Overflow::Clip,
                    _ => Overflow::Visible,
                }
            }
            _ => (),
        }
    }
    // Preserve the part's identity and inspector path while collapsed.
    // A later Show can reach the same part without fabricating a new row.
    if e.style
        .choices
        .get("display")
        .is_some_and(|mode| mode == "none")
    {
        layout = LayoutStyle::column().fixed(0., 0.).clip();
        layout.max = [0., 0.];
        visual = Visual::NONE;
    }
    w.set_layout(n, layout);
    w.set_visual(n, visual);
    if let Some(style) = text {
        let style = w.styles.intern_text(style);
        w.set_text_style(n, style);
    }
    if let Some(t) = &e.text {
        w.set_text(n, t.as_str().into());
    }
}

fn route(w: &mut World, edits: &Edits, part: &str, event: &str) {
    let mut todo = VecDeque::from([(part.to_owned(), event.to_owned())]);
    let mut seen = BTreeSet::new();
    while let Some((p, e)) = todo.pop_front() {
        if seen.len() >= 128
            || !seen.insert((p.clone(), e.clone()))
            || edits.parts.get(&p).is_some_and(|x| x.removed)
        {
            continue;
        }
        for b in edits
            .behaviors
            .values()
            .filter(|b| b.enabled && b.part == p && b.event == e)
        {
            w.action(None, &b.action.to_string());
        }
        for l in edits
            .links
            .values()
            .filter(|l| l.enabled && l.from == p && l.event == e)
        {
            todo.push_back((l.to.clone(), l.receive.clone()));
        }
    }
}

pub(crate) fn decorate(w: &mut World, item: ItemId, new: &NewItem) {
    let Some(component) = new.settings.iter().find_map(|(k, v)| match v {
        Value::Text(t) if k.as_ref() == COMPONENT => serde_json::from_str::<api::Component>(t).ok(),
        _ => None,
    }) else {
        return;
    };
    let api::Component::Authored { base, edits } = component else {
        return;
    };
    if !matches!(&*base, api::Component::Native { .. }) {
        return;
    }
    let Some(build) = w.items.get(&item).and_then(|it| it.builder.clone()) else {
        return;
    };
    let cache = w.ext::<Mounted>().unwrap_or_else(|| {
        let cache = Rc::new(Mounted::default());
        w.set_ext(cache.clone());
        cache
    });
    let edits = Rc::new(edits);
    w.set_builder(
        item,
        Rc::new(move |w, item, root| {
            build(w, item, root);
            let mut parts = nodes(w, root);
            for (id, a) in &edits.added {
                let n = w.node(
                    root,
                    NodeKind::Box,
                    LayoutStyle::column().fixed(a.size[0] as f32, a.size[1] as f32),
                    Visual::NONE,
                );
                if a.component.is_none() {
                    w.semantics(
                        n,
                        lince_content::rows::Semantics {
                            role: lince_content::rows::Role::Group,
                            name: Some(format!("Flow group {id}").into()),
                            ..Default::default()
                        },
                    );
                }
                if let Some(c) = &a.component
                    && let Ok(doc) = authoring::composition(
                        c,
                        &api::Geometry {
                            position: [0.; 2],
                            size: a.size,
                        },
                    )
                    && let Ok(body) = nucleus::component::Document::encode(doc)
                    && let Ok(compiled) = lince_components::composition::decode(&body)
                {
                    lince_components::composition::composition(Arc::new(compiled))(w, item, n);
                }
                parts.insert(id.clone(), n);
            }
            let extent = w.items.get(&item).map_or([1.; 2], |it| it.size);
            let mut order: Vec<_> = parts.iter().collect();
            order.sort_by_key(|(id, _)| {
                edits
                    .parts
                    .get(id.as_str())
                    .and_then(|e| e.order)
                    .unwrap_or(usize::MAX)
            });
            let mut moved = BTreeMap::new();
            for &(id, &n) in &order {
                if id == "root" {
                    continue;
                }
                let e = edits.parts.get(id);
                let original = w.rows.parent[n as usize];
                if e.is_some_and(|e| e.removed) {
                    w.rows.detach(n);
                    continue;
                }
                let target = e
                    .and_then(|e| e.layout_parent.as_ref().or(e.parent.as_ref()))
                    .or_else(|| edits.added.get(id).map(|a| &a.parent))
                    .and_then(|id| parts.get(id).copied())
                    .unwrap_or(original);
                if w.rows.is_live(target)
                    && (target != original || e.is_some_and(|e| e.order.is_some()))
                {
                    moved.insert(n, target);
                    w.rows.detach(n);
                }
            }
            for (id, &n) in order {
                let e = edits.parts.get(id);
                if e.is_some_and(|e| e.removed) {
                    continue;
                }
                if let Some(&parent) = moved.get(&n) {
                    let next = e
                        .and_then(|e| e.order)
                        .and_then(|ord| w.rows.children(parent).nth(ord));
                    if let Some(next) = next {
                        w.rows.insert_before(parent, n, next);
                    } else {
                        w.rows.append(parent, n);
                    }
                }
                if let Some(e) = e {
                    apply_style(w, n, e, extent);
                }
                let names: BTreeSet<_> = edits
                    .behaviors
                    .values()
                    .filter(|b| b.enabled && b.part == *id)
                    .map(|b| b.event.clone())
                    .chain(
                        edits
                            .links
                            .values()
                            .filter(|l| l.enabled && l.from == *id)
                            .map(|l| l.event.clone()),
                    )
                    .collect();
                if e.is_some_and(|e| e.native_actions_enabled == Some(false)) {
                    w.rows.handlers.remove(&n);
                }
                for name in names {
                    let routes = edits.clone();
                    let part = id.clone();
                    if matches!(name.as_str(), "click" | "pressed" | "activate") {
                        let old = w.rows.handlers.get(&n).and_then(|h| h.click.clone());
                        w.on_click(
                            n,
                            Action::Fn(Rc::new(move |w, n| {
                                match &old {
                                    Some(Action::Fn(f)) => f(w, n),
                                    Some(Action::Id(id, args)) => {
                                        if let Some(f) = w.actions.get(*id as usize).cloned() {
                                            f(w, n, *args)
                                        }
                                    }
                                    None => (),
                                }
                                route(w, &routes, &part, &name);
                            })),
                        );
                    } else {
                        let key = w.rt.event_name(&name);
                        w.listen(key, move |w, _| route(w, &routes, &part, &name));
                    }
                }
            }
            let snapshot = parts
                .into_iter()
                .map(|(key, n)| (key, (n, w.rows.ver[n as usize])))
                .collect();
            cache.0.borrow_mut().insert(item, snapshot);
            let cache = cache.clone();
            w.on_cleanup(move |_| {
                cache.0.borrow_mut().remove(&item);
            });
        }),
    );
}
