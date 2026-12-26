use super::*;
use lince_components::composition::{CompositionDef, composition_in};
use lince_content::{
    reactive::RtExt,
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::World,
};
use lince_controls::look;
use lince_scene::{Area, Content, NewPlacement, Placement, PlacementValue, ZAt};
use nucleus::component::{ComponentState, Presentation};
use std::rc::Rc;

pub(crate) struct LocalIds(pub Arc<std::sync::Mutex<crate::adapter::rows::Interner>>);
pub(crate) fn call(w: &mut World, owner: ItemId, call: nucleus::component::CallStart) {
    use lince_boards::communication::{Intent, MediaHost};
    if w.cell_source(owner).is_some() || !w.items.contains_key(&owner) {
        return;
    }
    let (Some(host), Some(ids)) = (w.ext::<MediaHost>(), w.ext::<LocalIds>()) else {
        return;
    };
    if host.0.active(w) {
        return;
    }
    let (thread, person) = {
        let mut book = ids
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (book.id(&call.thread), book.id(&call.person))
    };
    host.0.start(
        w,
        owner,
        thread,
        person,
        match call.media {
            nucleus::component::CallMedia::Audio => Intent::Audio,
            nucleus::component::CallMedia::Video => Intent::Video,
        },
    );
}
pub(super) fn calls<'a>(
    state: &'a ComponentState,
    out: &mut Vec<&'a nucleus::component::CallStart>,
) {
    match state {
        ComponentState::Record {
            start_call: Some(c),
            ..
        } => out.push(c),
        ComponentState::Composition { composition } => {
            for p in &composition.parts {
                calls(&p.component, out);
            }
        }
        _ => (),
    }
}
pub const KIND: &str = "canvas.interaction";
fn add(item: NewItem) -> SceneOp {
    SceneOp::AddPlacement(Box::new(NewPlacement {
        placement: item.placement,
        area: item.area,
        settings: item.settings,
        at: ZAt::Top,
    }))
}

pub(super) fn plan(
    s: &Scene,
    active: Pid,
    message: Presentation,
) -> Result<(Vec<SceneOp>, Vec<NewItem>), String> {
    message.component.validate()?;
    if message.slot.is_empty() || message.slot.len() > 300 {
        return Err("Invalid presentation slot.".into());
    }
    if crate::trash::trashed_at(s, active).is_some()
        || setting(s, active, crate::practice::KEY).is_some()
    {
        return Err("Choose a local workspace for backend components.".into());
    }
    let mut ops = Vec::new();
    let area = s
        .placements
        .values()
        .find(|p| p.workspace == active && setting(s, p.pid, "backend.area") == Some("true"));
    let ws = s.workspaces.get(&active).ok_or("Workspace closed.")?;
    let anchor = area.map(|p| p.pos).unwrap_or(ws.cameras.flat.centre);
    let existing = s.placements.values().find(|p| {
        p.workspace == active && setting(s, p.pid, "backend.slot") == Some(&message.slot)
    });
    let count = s
        .placements
        .values()
        .filter(|p| p.workspace == active && setting(s, p.pid, "backend.slot").is_some())
        .count();
    let [cx, cy, _] = anchor.to_units();
    let (title, size) = match &message.component {
        ComponentState::Record {
            mode: nucleus::component::RecordMode::Call,
            ..
        } => ("Call Castle", [520., 640.]),
        ComponentState::Record { .. } => ("Record Castle", [520., 640.]),
        ComponentState::Composition { composition } => (composition.name.as_str(), [1000., 900.]),
        _ => (message.component.kind(), [640., 480.]),
    };
    let pid = existing.map(|p| p.pid).unwrap_or_else(Pid::generate);
    let position = existing
        .map(|p| {
            let [x, y, _] = p.pos.to_units();
            [x, y]
        })
        .unwrap_or([
            cx + (count % 2) as f64 * 1040.,
            cy + (count / 2) as f64 * 740.,
        ]);
    let ap = area.map(|a| a.pid).unwrap_or_else(Pid::generate);
    let dimensions = [
        ((position[0] - cx).abs() * 2. + size[0] + 80.) as f32,
        ((position[1] - cy).abs() * 2. + size[1] + 80.) as f32,
    ];
    match area {
        None => {
            let mut p = Placement::new(ap, active, Content::Area, anchor, dimensions);
            p.summary.title = "Backend components".into();
            let mut a = Area::new(ap);
            a.enabled = false;
            ops.push(add(NewItem {
                placement: p,
                area: Some(a),
                settings: vec![
                    (crate::areas::DRAWN.into(), Value::Bool(true)),
                    ("backend.area".into(), Value::Text("true".into())),
                ],
            }));
        }
        Some(old) => {
            let expanded = [
                old.natural[0].max(dimensions[0]),
                old.natural[1].max(dimensions[1]),
            ];
            if expanded != old.natural {
                ops.push(SceneOp::SetPlacement {
                    pid: ap,
                    value: PlacementValue::Natural(expanded),
                });
            }
        }
    }
    let c = api::Component::Builtin {
        state: message.component.clone(),
    };
    if existing.is_some()
        && setting(s, pid, COMPONENT)
            .and_then(|s| serde_json::from_str::<api::Component>(s).ok())
            .as_ref()
            == Some(&c)
    {
        return Ok((ops, Vec::new()));
    }
    let mut n = factories::build(&c, pid, active, &api::Geometry { position, size })?;
    n.settings
        .push(("backend.slot".into(), Value::Text(message.slot.into())));
    n.placement.summary.title = title.into();
    if let Some(old) = existing {
        let summary = n.placement.summary.clone();
        n.placement = old.clone();
        n.placement.summary = summary.clone();
        ops.push(SceneOp::SetPlacement {
            pid,
            value: PlacementValue::Summary(summary),
        });
        ops.extend(n.settings.iter().map(|(key, v)| SceneOp::Setting {
            pid,
            key: key.clone(),
            value: Some(v.clone()),
        }));
        return Ok((ops, vec![n]));
    }
    ops.push(add(n));
    Ok((ops, Vec::new()))
}

pub(crate) fn declare(w: &mut World, item: ItemId, n: &NewItem) -> bool {
    if !matches!(&n.placement.content,Content::Native{kind} if kind.as_ref()==KIND) {
        return false;
    }
    let Some(body) = n.settings.iter().find_map(|(k, v)| match v {
        Value::Text(t) if k.as_ref() == crate::store::COMPOSITION_BODY => Some(t.clone()),
        _ => None,
    }) else {
        return false;
    };
    let Some(components) = w.ext::<crate::store::Placing>() else {
        return false;
    };
    let Ok(doc) = nucleus::component::Document::decode(&body) else {
        return false;
    };
    let contents = composition_in(
        CompositionDef { body: body.clone() },
        components.components.compositions.clone(),
    );
    let organ = components.components.organ.clone();
    let title = n.placement.summary.title.clone();
    w.add_item(
        item,
        &title,
        Rc::new(move |w, item, root| {
            let parent = w
                .ext::<lince_component_hosts::FioteBalloon>()
                .map(|balloon| (balloon.0)(w, root))
                .unwrap_or(root);
            controls(w, parent, item, &doc.composition, &body, organ.clone());
            if doc.composition.parts.iter().any(|p| {
                matches!(
                    p.component,
                    ComponentState::Record {
                        mode: nucleus::component::RecordMode::Call,
                        ..
                    }
                )
            }) && let Some(call) = w.ext::<lince_boards::communication::MediaHost>()
            {
                call.0.controls(w, parent);
            }
            let layout = w.node(
                parent,
                lince_content::rows::NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.)),
                lince_content::style::Visual::NONE,
            );
            contents(w, item, layout);
        }),
    );
    true
}

fn controls(
    w: &mut World,
    root: NodeIdx,
    item: ItemId,
    composition: &nucleus::component::Composition,
    body: &Text,
    organ: Rc<lince_components::organ::Organ>,
) {
    let name = look::input(
        w,
        root,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        "Component name",
        &composition.name,
        80,
    );
    let row = look::row(w, root, 4.);
    let status = w.signal(Arc::<str>::from(""));
    let pending = w.signal(false);
    let body = body.clone();
    look::button(w, row, "Save component", move |w| {
        if w.peek(pending) == Some(true) {
            return;
        }
        let name = look::field_text(w, name);
        let current = native_parts::portable_body(w, item);
        match organ.save(w, &name, current.as_ref().unwrap_or(&body)) {
            Ok(id) => {
                w.set(pending, true);
                w.set(status, "Saving component…".into());
                w.on_receipt(id, move |w, result| {
                    if w.rt.signal_alive(status.id) {
                        w.set(pending, false);
                        w.set(
                            status,
                            result
                                .map(|_| "Saved to the Organ".into())
                                .unwrap_or_else(|e| e),
                        );
                    }
                });
            }
            Err(e) => w.set(status, e),
        }
    });
    if let Some(origin) = composition.origin.clone() {
        look::button(w, row, "Open originating conversation", move |w| {
            crate::fiote::open(w, &origin.agent, &origin.thread, None, false)
        });
    }
    look::button(w, row, "Close", move |w| w.remove(&[item]));
    look::status(w, root, "Component interaction", move |w| w.get(status));
}
