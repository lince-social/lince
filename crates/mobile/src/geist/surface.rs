//! Resolution always starts from the current native controls. An operator can
//! inspect the page underneath the editor, but only that page can take input.

use std::collections::{BTreeMap, VecDeque};

use bevy::{
    input_focus::{FocusCause, InputFocus},
    prelude::*,
    text::EditableText,
};
use engine::geist::Intent as Request;
use lince_mobile_presentation::controls::Editor as SharedEditor;
use nucleus::geist::{Call, Revision};
use serde_json::{Value, json};

use super::{
    bridge::{Dispatch, Envelope, Reply, ResultValue},
    catalog, digest, editor, error,
};
use crate::{
    app::{self, ButtonIntent, Input, Intent, Mobile, Modal},
    connection::Connection,
    navigation::Page,
};

const MAX_PAGE: usize = 100;
const MAX_RECEIPTS: usize = 512;

#[derive(Component)]
pub(crate) struct Context(pub String);

// A view can contain the same command several times, or expose a button
// without an intent. Never promote a display label or list position to a
// saved identity. Keep the opaque handle only for this mounted incarnation.
#[derive(Resource, Default)]
struct Incarnations(BTreeMap<Entity, String>);

#[derive(Resource, Default)]
struct State {
    epoch: String,
    generation: u64,
    history: VecDeque<Receipt>,
    awaiting: Option<Awaiting>,
    dispatch: Option<Dispatch>,
    fields: BTreeMap<String, Override>,
    transient: BTreeMap<Entity, Override>,
    focus: Option<(Entity, Revision)>,
    emitted: Option<String>,
}

struct Override {
    binding: Revision,
    baseline: Option<String>,
    value: String,
}
struct Receipt {
    ticket: String,
    signature: String,
    result: ResultValue,
}
struct Awaiting {
    id: String,
    ticket: String,
    signature: String,
    reply: Reply,
    dispatch: Option<Dispatch>,
}

pub(crate) fn dispatch(world: &World, request: &cell::ClientMessage) -> Option<Dispatch> {
    let cell::ClientMessage::Act { id, .. } = request else {
        return None;
    };
    let state = world.get_resource::<State>()?;
    state.dispatch.clone().or_else(|| {
        state
            .awaiting
            .as_ref()
            .filter(|waiting| &waiting.id == id)?
            .dispatch
            .clone()
    })
}

pub(crate) fn resume(world: &mut World, id: &str) {
    if let Some(mut state) = world.get_resource_mut::<State>() {
        state.dispatch = state
            .awaiting
            .as_ref()
            .filter(|waiting| waiting.id == id)
            .and_then(|waiting| waiting.dispatch.clone());
    }
}

pub(crate) fn change(world: &mut World) {
    if let Some(mut state) = world.get_resource_mut::<State>() {
        state.generation = state.generation.wrapping_add(1);
    }
}

pub(crate) fn reset(world: &mut World) {
    world.remove_resource::<Incarnations>();
    if let Some(state) = world.get_resource::<State>() {
        let mut owners: Vec<_> = state
            .fields
            .values()
            .chain(state.transient.values())
            .map(|field| field.binding.clone())
            .collect();
        owners.sort_unstable_by(|a, b| (&a.uid, a.revision).cmp(&(&b.uid, b.revision)));
        owners.dedup();
        for owner in owners {
            let _ = release(world, &owner);
        }
    }
    world.insert_resource(State {
        epoch: nucleus::new_uid("screen"),
        ..Default::default()
    });
    editor::reset(world);
}

pub(crate) fn edited(world: &mut World) {
    change(world);
    if world.contains_resource::<State>() {
        world.resource_scope(|world, mut state: Mut<State>| {
            let current = &world.resource::<Mobile>().drafts;
            state
                .fields
                .retain(|key, field| current.get(key) == Some(&field.value));
            state.focus = None;
        });
    }
}

/// Unsaved model overrides are leases. Restore the user's own draft in
/// persistence even if another field causes a save before release.
pub(crate) fn preserve_drafts(world: &World, drafts: &mut BTreeMap<String, String>) {
    let Some(state) = world.get_resource::<State>() else {
        return;
    };
    for (key, field) in &state.fields {
        if drafts.get(key) != Some(&field.value) {
            continue;
        }
        if let Some(before) = &field.baseline {
            drafts.insert(key.clone(), before.clone());
        } else {
            drafts.remove(key);
        }
    }
}

fn remember(world: &mut World, ticket: String, signature: String, result: ResultValue) {
    let mut state = world.resource_mut::<State>();
    if state.history.len() >= MAX_RECEIPTS {
        state.history.pop_front();
    }
    state.history.push_back(Receipt {
        ticket,
        signature,
        result,
    });
}

pub(crate) fn acknowledge(world: &mut World, id: &str, result: ResultValue) {
    let Some(mut state) = world.get_resource_mut::<State>() else {
        return;
    };
    state.dispatch = None;
    if state
        .awaiting
        .as_ref()
        .is_none_or(|waiting| waiting.id != id)
    {
        return;
    }
    let Some(mut waiting) = state.awaiting.take() else {
        return;
    };
    // The normal preview handler may immediately submit the checked commit.
    if result.is_ok()
        && id.starts_with("mobile_")
        && let Some(next) = world.resource::<Mobile>().pending_request()
        && next != id
    {
        waiting.id = next.into();
        world.resource_mut::<State>().awaiting = Some(waiting);
        return;
    }
    let answer =
        result.map(|owner| json!({"ticket":waiting.ticket,"status":"acknowledged","owner":owner}));
    remember(world, waiting.ticket, waiting.signature, answer.clone());
    let _ = waiting.reply.send(answer);
}

pub(crate) fn pump(world: &mut World, manual: bool) {
    if manual {
        change(world);
    }
    if let Some(mut state) = world.get_resource_mut::<State>()
        && state
            .awaiting
            .as_ref()
            .is_some_and(|waiting| waiting.reply.is_closed())
        && let Some(waiting) = state.awaiting.take()
    {
        remember(
            world,
            waiting.ticket,
            waiting.signature,
            Err("The Cell did not confirm delivery in time".into()),
        );
    }
    let Some(mut connection) = world.get_non_send_mut::<Connection>() else {
        return;
    };
    let Ok(envelope) = connection.owner.try_recv() else {
        return;
    };
    if !connection.owner.is_empty()
        && let Some(wake) = world.get_resource::<lince_mobile_presentation::wake::WakeSignal>()
    {
        wake.ring();
    }
    let Envelope {
        session,
        intent,
        reply,
        dispatch,
    } = envelope;
    if reply.is_closed() {
        return;
    }
    let mut response = Some(reply);
    let result = if session.active(world.resource::<Mobile>()) {
        world.init_resource::<State>();
        world.resource_mut::<State>().dispatch = dispatch;
        let result = handle(world, intent, manual, &mut response);
        world.resource_mut::<State>().dispatch = None;
        result
    } else {
        Err("The mobile session changed".into())
    };
    if let Some(sender) = response {
        let _ = sender.send(result);
    }
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Button(Entity),
    Shared(Entity),
    Field(Entity),
    Scroll(Entity),
    Focus(Entity),
    Page,
    Map,
    Move,
}

pub(super) struct Control {
    pub call: Call,
    pub title: String,
    kind: Kind,
}

fn address(member: &str, subject: &str, args: Value) -> Call {
    Call {
        owner: "mobile".into(),
        version: 1,
        subject: subject.into(),
        member: member.into(),
        part: Vec::new(),
        args,
    }
}

fn line(world: &World, entity: Entity) -> String {
    world
        .get::<Children>(entity)
        .into_iter()
        .flat_map(|children| children.iter())
        .filter_map(|child| world.get::<Text>(child))
        .flat_map(|text| text.0.chars())
        .take(160)
        .collect()
}

fn available(world: &World, entity: Entity, modal: Option<Entity>) -> bool {
    let mut next = Some(entity);
    let mut inside = modal.is_none();
    while let Some(node) = next {
        if world.get::<editor::WindowRoot>(node).is_some()
            || world.get::<bevy::ui::InteractionDisabled>(node).is_some()
            || world.get::<Visibility>(node) == Some(&Visibility::Hidden)
            || world
                .get::<Node>(node)
                .is_some_and(|node| node.display == Display::None)
        {
            return false;
        }
        if Some(node) == modal {
            inside = true;
        }
        next = world.get::<ChildOf>(node).map(ChildOf::parent);
    }
    inside
}

fn sensitive(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    [
        "password",
        "secret",
        "organ/invite",
        "token",
        "enrol",
        "login",
        "credential",
        "geist/",
        "authenticate device",
        "authenticate this device",
    ]
    .iter()
    .any(|fragment| key.contains(fragment))
}

fn foreground(world: &mut World) -> Option<Entity> {
    world.query_filtered::<(Entity,Option<&GlobalZIndex>),(With<Modal>,Without<editor::WindowRoot>)>()
        .iter(world).max_by_key(|(entity,z)|(z.map_or(0,|z|z.0),entity.to_bits())).map(|(entity,_)|entity)
}

pub(super) fn controls(world: &mut World) -> Result<Vec<Control>, String> {
    let modal = foreground(world);
    let state = world.resource::<Mobile>();
    let page = state.navigation.current.clone();
    let context = modal
        .and_then(|entity| world.get::<Context>(entity))
        .map(|context| context.0.clone());
    let move_card = state.moving.is_some() && matches!(page, Page::Kanban);
    let mut rows = Vec::new();
    if modal.is_none()
        && !state.setup_required
        && state.deleting.is_none()
        && state.picker.is_none()
    {
        rows.push(Control {
            call: address("open", "navigation", json!({"page":Page::Records})),
            title: "Open a page".into(),
            kind: Kind::Page,
        });
        if move_card {
            rows.push(Control {
                call: address("move", "moving-card", json!({"column":0})),
                title: "Move the selected card".into(),
                kind: Kind::Move,
            });
        }
    }
    let mut seen = BTreeMap::<String, usize>::new();
    let mut candidates = Vec::new();
    for entity in world
        .query_filtered::<Entity, Or<(
            With<ButtonIntent>,
            With<bevy::ui_widgets::Button>,
            With<Input>,
            With<SharedEditor>,
            With<ScrollPosition>,
        )>>()
        .iter(world)
    {
        if !available(world, entity, modal) {
            continue;
        }
        let (member, key, title, kind, args) =
            if let Some(button) = world.get::<ButtonIntent>(entity) {
                if matches!(button.0, Intent::Geist(_)) {
                    continue;
                }
                let (name, key) = catalog::describe_intent(&button.0)?;
                (
                    name,
                    key,
                    line(world, entity),
                    Kind::Button(entity),
                    Value::Null,
                )
            } else if let Some(input) = world.get::<Input>(entity) {
                if sensitive(&input.key) {
                    continue;
                }
                (
                    "field".into(),
                    input.key.clone(),
                    input.title.clone(),
                    Kind::Field(entity),
                    json!({"value":""}),
                )
            } else if let Some(shared) = world.get::<SharedEditor>(entity) {
                if shared.secret || sensitive(&shared.title) {
                    continue;
                }
                (
                    "field".into(),
                    shared.title.clone(),
                    shared.title.clone(),
                    Kind::Field(entity),
                    json!({"value":""}),
                )
            } else if world.get::<bevy::ui_widgets::Button>(entity).is_some() {
                let label = line(world, entity);
                if label.is_empty() || sensitive(&label) {
                    continue;
                }
                (
                    "activate".into(),
                    label.clone(),
                    label,
                    Kind::Shared(entity),
                    Value::Null,
                )
            } else if world
                .get::<Node>(entity)
                .is_some_and(|node| node.overflow.y == bevy::ui::OverflowAxis::Scroll)
            {
                (
                    "scroll".into(),
                    "scroll".into(),
                    "Scroll the view".into(),
                    Kind::Scroll(entity),
                    json!({"pages":1.0}),
                )
            } else {
                continue;
            };
        let anonymous = match kind {
            Kind::Field(_) => world.get::<Input>(entity).is_none(),
            Kind::Shared(_) | Kind::Scroll(_) => true,
            _ => false,
        };
        let key = digest(&(&page, &context, &member, (!anonymous).then_some(key)))?;
        *seen.entry(key.clone()).or_default() += 1;
        candidates.push((entity, member, key, title, kind, args, anonymous));
    }
    let mut existing = world.remove_resource::<Incarnations>().unwrap_or_default();
    let mut mounted = Incarnations::default();
    for (entity, member, key, title, kind, args, anonymous) in candidates {
        let subject = if anonymous || seen[&key] > 1 {
            let stamp = existing
                .0
                .remove(&entity)
                .unwrap_or_else(|| nucleus::new_uid("part"));
            let handle = format!("live/{stamp}/{key}");
            mounted.0.insert(entity, stamp);
            handle
        } else {
            key
        };
        if matches!(kind, Kind::Field(_)) {
            rows.push(Control {
                call: address("focus", &subject, Value::Null),
                title: format!("Focus {title}"),
                kind: Kind::Focus(entity),
            });
        }
        rows.push(Control {
            call: address(&member, &subject, args),
            title,
            kind,
        });
    }
    world.insert_resource(mounted);
    if let Some(camera) = crate::map::geist_camera(world, modal) {
        for (member, title, args) in [
            ("map.pan", "Pan the map", json!({"delta":[0.0,64.0]})),
            ("map.zoom", "Zoom the map", json!({"amount":1.0})),
            (
                "map.zoom-at",
                "Zoom around a point",
                json!({"amount":1.0,"anchor":[0.5,0.5]}),
            ),
            (
                "map.area",
                "Select an area",
                json!({"start":[0.0,0.0],"end":[1.0,1.0]}),
            ),
            (
                "map.pick",
                "Select a map point",
                json!({"latitude":0.0,"longitude":0.0}),
            ),
        ] {
            if (member == "map.area" && camera["selecting_area"] != true)
                || (member == "map.pick" && camera["selecting_area"] == true)
            {
                continue;
            }
            rows.push(Control {
                call: address(member, "map", args),
                title: title.into(),
                kind: Kind::Map,
            });
        }
    }
    rows.sort_by(|a, b| (&a.title, &a.call.subject).cmp(&(&b.title, &b.call.subject)));
    Ok(rows)
}

fn screen(world: &mut World) -> Value {
    let modal = foreground(world);
    let state = world.resource::<Mobile>();
    json!({"page":state.navigation.current,"menu":state.navigation.menu_open,"confirming":state.deleting.is_some(),
        "picker":state.picker.is_some(),"modal":modal.is_some(),"busy":!app::action_idle(world),
        "column":state.kanban_column,"moving":state.moving,"sort":state.sort,"negative_only":state.negative_only})
}

fn discover(world: &mut World, options: Value) -> ResultValue {
    let start = options
        .get("after")
        .and_then(Value::as_u64)
        .unwrap_or_default() as usize;
    let filter = options.get("member").and_then(Value::as_str);
    let all = controls(world)?;
    let mut matches = all
        .iter()
        .filter(|control| filter.is_none_or(|member| control.call.member == member))
        .skip(start);
    let items:Vec<_>=matches.by_ref().take(MAX_PAGE).map(|control|{
        json!({"title":control.title,"call":control.call,"persistent":!control.call.subject.starts_with("live/"),
               "manual":catalog::operator_only(&control.call.member), "review":catalog::review(&control.call.member)})
    }).collect();
    Ok(
        json!({"screen":screen(world),"items":items,"next":matches.next().map(|_|start+items.len())}),
    )
}

fn resolve(world: &mut World, call: &Call) -> Result<Kind, String> {
    controls(world)?
        .into_iter()
        .find(|item| item.call.subject == call.subject && item.call.member == call.member)
        .map(|item| item.kind)
        .ok_or_else(|| "The control is no longer available on the active screen".into())
}

fn validate(call: &Call) -> Result<(), String> {
    call.validate()?;
    if call.owner != "mobile" || call.version != 1 || !call.part.is_empty() {
        return Err("Choose a version 1 native mobile control".into());
    }
    Ok(())
}

fn read(world: &mut World, call: &Call) -> ResultValue {
    validate(call)?;
    match (call.member.as_str(), call.subject.as_str()) {
        ("screen", "") => return Ok(screen(world)),
        ("map.camera", "map") => {
            let modal = foreground(world);
            return crate::map::geist_camera(world, modal).ok_or_else(|| "Open the map".into());
        }
        _ => {}
    }
    match resolve(world, call)? {
        Kind::Field(entity) => {
            let text = world.get::<EditableText>(entity).ok_or("Field closed")?;
            if text.is_composing() {
                return Err("Finish composing text".into());
            }
            Ok(
                json!({"value":text.value().to_string(),"limit":text.max_characters,"multiline":text.allow_newlines}),
            )
        }
        Kind::Focus(entity) => Ok(json!(
            world.get_resource::<InputFocus>().and_then(InputFocus::get) == Some(entity)
        )),
        Kind::Scroll(entity) => Ok(json!(
            world
                .get::<ScrollPosition>(entity)
                .ok_or("View closed")?
                .0
                .y
        )),
        _ => Err("Choose a field, focus, scroll, map.camera or screen reading".into()),
    }
}

enum Operation {
    Native(Box<Intent>),
    Text(Entity, String),
    Shared(Entity),
    Focus(Entity),
    Scroll(Entity, f32),
    Pick(f64, f64),
    Zoom(f64, [f64; 2]),
    Area([f64; 2], [f64; 2]),
}

fn prepare(world: &mut World, call: &Call) -> Result<(Operation, Value), String> {
    validate(call)?;
    if catalog::operator_only(&call.member) {
        return Err("Only a person can authorize this operation".into());
    }
    let kind = resolve(world, call)?;
    let mut observed = Value::Null;
    let empty = call.args.is_null() || call.args == json!({});
    let op = match kind {
        Kind::Page => {
            let page: Page = serde_json::from_value(call.args["page"].clone()).map_err(error)?;
            if !Page::MENU.contains(&page)
                && !matches!(&page,Page::Record(uid) if nucleus::valid_uid(uid,"r"))
            {
                return Err("Select a page or a Record UID".into());
            }
            Operation::Native(Box::new(Intent::Open(page)))
        }
        Kind::Move => {
            let column = call.args["column"].as_u64().ok_or("Choose a column")?;
            let state = world.resource::<Mobile>();
            let changes = crate::kanban::changes(state, usize::try_from(column).map_err(error)?)?;
            observed = json!(changes);
            Operation::Native(Box::new(Intent::Move(
                state.moving.clone().ok_or("Select a card")?,
                column as usize,
            )))
        }
        Kind::Map => {
            let modal = foreground(world);
            observed = crate::map::geist_camera(world, modal).ok_or("Open the map first")?;
            match call.member.as_str() {
                "map.pan" => {
                    let delta: [f64; 2] =
                        serde_json::from_value(call.args["delta"].clone()).map_err(error)?;
                    if delta.iter().any(|v| !v.is_finite() || v.abs() > 4096.0) {
                        return Err("Pan by at most 4096 pixels".into());
                    }
                    Operation::Native(Box::new(Intent::Map(crate::map::Intent::Pan(delta))))
                }
                "map.zoom" => Operation::Native(Box::new(Intent::Map(crate::map::Intent::Zoom(
                    amount(&call.args["amount"], 20.)?,
                )))),
                "map.pick" => Operation::Pick(
                    amount(&call.args["latitude"], 85.)?,
                    amount(&call.args["longitude"], 180.)?,
                ),
                "map.zoom-at" => {
                    let anchor: [f64; 2] =
                        serde_json::from_value(call.args["anchor"].clone()).map_err(error)?;
                    if !anchor.iter().all(|v| (0.0..=1.0).contains(v)) {
                        return Err("Choose a point inside the map".into());
                    }
                    Operation::Zoom(amount(&call.args["amount"], 20.)?, anchor)
                }
                "map.area" => {
                    let point = |key: &str| -> Result<[f64; 2], String> {
                        let coords = call.args[key]
                            .as_array()
                            .filter(|v| v.len() == 2)
                            .ok_or("Use latitude, longitude")?;
                        Ok([amount(&coords[0], 85.)?, amount(&coords[1], 180.)?])
                    };
                    Operation::Area(point("start")?, point("end")?)
                }
                _ => return Err("Unsupported map operation".into()),
            }
        }
        Kind::Field(entity) => {
            let text = world.get::<EditableText>(entity).ok_or("Field closed")?;
            let value = call.args["value"]
                .as_str()
                .ok_or("Choose text for this field")?;
            if text.is_composing()
                || !text.pending_edits.is_empty()
                || text.pending_paste.is_some()
                || world
                    .get::<bevy::text::EditableTextFilter>(entity)
                    .is_some()
                || world
                    .get::<bevy::text::TextReadWriteMode>(entity)
                    .is_some_and(|mode| *mode != bevy::text::TextReadWriteMode::Editable)
                || (value.contains(['\n', '\r']) && !text.allow_newlines)
                || value.chars().count() > text.max_characters.unwrap_or(262_144)
                || value.contains('\0')
            {
                return Err("The field cannot accept this edit".into());
            }
            observed = json!(text.value().to_string());
            Operation::Text(entity, value.into())
        }
        Kind::Scroll(entity) => {
            observed = json!(
                world
                    .get::<ScrollPosition>(entity)
                    .ok_or("View closed")?
                    .0
                    .y
            );
            Operation::Scroll(entity, amount(&call.args["pages"], 10.)? as f32)
        }
        Kind::Focus(entity) if empty => Operation::Focus(entity),
        Kind::Button(entity) if empty => Operation::Native(Box::new(
            world
                .get::<ButtonIntent>(entity)
                .ok_or("Control closed")?
                .0
                .clone(),
        )),
        Kind::Shared(entity) if empty => Operation::Shared(entity),
        _ => return Err("The mobile button already supplies its arguments".into()),
    };
    let guard = digest(&(
        call,
        screen(world),
        observed,
        &world.resource::<State>().epoch,
        world.resource::<State>().generation,
    ))?;
    Ok((op, Value::String(guard)))
}

fn amount(value: &Value, maximum: f64) -> Result<f64, String> {
    value
        .as_f64()
        .filter(|n| n.is_finite() && n.abs() <= maximum)
        .ok_or_else(|| "The requested distance is outside this control's limits".into())
}

// Shared presentation controls publish typed requests during their native
// Activate observer. Capture only messages from this activation, never an
// earlier background poll for the same panel.
fn watch<M: Message>(
    world: &World,
    id: fn(&M) -> &str,
) -> impl FnOnce(&World) -> Option<String> + use<M> {
    let mut cursor = world
        .get_resource::<Messages<M>>()
        .map(Messages::get_cursor_current);
    move |world: &World| {
        Some(
            id(cursor
                .as_mut()?
                .read(world.get_resource::<Messages<M>>()?)
                .next()?)
            .into(),
        )
    }
}

fn activate(world: &mut World, entity: Entity) {
    use lince_mobile_presentation::{location, visibility};
    let location = watch::<location::Request>(world, |msg| &msg.id);
    let saved = watch::<location::SavedLocationRequest>(world, |msg| &msg.id);
    let place = watch::<location::SavePlaceRequest>(world, |msg| &msg.id);
    let visibility = watch::<visibility::Request>(world, |msg| &msg.id);
    world.trigger(bevy::ui_widgets::Activate { entity });
    world.flush();
    let emitted = location(world)
        .or_else(|| saved(world))
        .or_else(|| place(world))
        .or_else(|| visibility(world));
    world.resource_mut::<State>().emitted = emitted;
}

fn commit(world: &mut World, operation: Operation, binding: &Revision) -> Result<(), String> {
    match operation {
        Operation::Native(intent) => {
            let link = matches!(intent.as_ref(),Intent::OpenLink(link) if !link.starts_with("https://") && !link.starts_with("http://") && nucleus::location::Invitation::parse(link).is_err());
            app::apply_intent(world, *intent)?;
            if link {
                world.resource_mut::<State>().emitted = Some("mobile/link".into());
            }
            Ok(())
        }
        Operation::Shared(entity) => {
            activate(world, entity);
            Ok(())
        }
        Operation::Pick(latitude, longitude) => crate::map::geist_pick(world, latitude, longitude),
        Operation::Zoom(amount, anchor) => crate::map::geist_zoom(world, amount, anchor),
        Operation::Area(start, end) => crate::map::geist_area(world, start, end),
        Operation::Focus(entity) => {
            world.init_resource::<InputFocus>();
            world
                .resource_mut::<InputFocus>()
                .set(entity, FocusCause::Navigated);
            world.resource_mut::<State>().focus = Some((entity, binding.clone()));
            Ok(())
        }
        Operation::Scroll(entity, pages) => {
            let node = world.get::<ComputedNode>(entity).ok_or("Wait for layout")?;
            let distance = pages * node.size().y * node.inverse_scale_factor();
            let maximum =
                ((node.content_size().y - node.size().y) * node.inverse_scale_factor()).max(0.);
            let mut scroll = world
                .get_mut::<ScrollPosition>(entity)
                .ok_or("View closed")?;
            scroll.0.y = (scroll.0.y + distance).clamp(0., maximum);
            Ok(())
        }
        Operation::Text(entity, value) => {
            if let Some(input) = world.get::<Input>(entity).cloned() {
                let current = world.resource::<Mobile>().drafts.get(&input.key).cloned();
                let mut state = world.resource_mut::<State>();
                let mut baseline = current.clone();
                if let Some(previous) = state.fields.get(&input.key) {
                    if previous.binding != *binding || current.as_ref() != Some(&previous.value) {
                        return Err("A person or another binding changed this field".into());
                    }
                    baseline.clone_from(&previous.baseline);
                } else if state.fields.len() >= 256 {
                    return Err("Release an existing edit first".into());
                }
                state.fields.insert(
                    input.key.clone(),
                    Override {
                        binding: binding.clone(),
                        baseline,
                        value: value.clone(),
                    },
                );
                world
                    .resource_mut::<Mobile>()
                    .drafts
                    .insert(input.key, value.clone());
            } else {
                let current = world
                    .get::<EditableText>(entity)
                    .ok_or("Field closed")?
                    .value()
                    .to_string();
                world.resource_scope(|world, mut state: Mut<State>| {
                    state.transient.retain(|key, field| {
                        world
                            .get::<EditableText>(*key)
                            .is_some_and(|text| text.value() == field.value.as_str())
                    });
                });
                let mut state = world.resource_mut::<State>();
                let baseline = if let Some(previous) = state.transient.get(&entity) {
                    if previous.binding != *binding {
                        return Err("Another binding controls this field".into());
                    }
                    previous.baseline.clone()
                } else if state.transient.len() >= 256 {
                    return Err("Release an existing edit first".into());
                } else {
                    Some(current)
                };
                state.transient.insert(
                    entity,
                    Override {
                        binding: binding.clone(),
                        baseline,
                        value: value.clone(),
                    },
                );
            }
            world
                .get_mut::<EditableText>(entity)
                .ok_or("Field closed")?
                .editor
                .set_text(&value);
            Ok(())
        }
    }
}

fn release(world: &mut World, binding: &Revision) -> ResultValue {
    let fields: Vec<_> = world
        .resource::<State>()
        .fields
        .iter()
        .filter(|(_, field)| &field.binding == binding)
        .map(|(key, _)| key.clone())
        .collect();
    let mut restored = 0;
    world.resource_scope(|world, mut state: Mut<State>| {
        if let Some((entity, owner)) = &state.focus
            && owner == binding
        {
            if let Some(mut focus) = world.get_resource_mut::<InputFocus>()
                && focus.get() == Some(*entity)
            {
                focus.clear();
            }
            state.focus = None;
        }
        state.transient.retain(|entity, field| {
            if &field.binding != binding {
                return true;
            }
            if let Some(mut text) = world.get_mut::<EditableText>(*entity)
                && !text.is_composing()
                && text.value() == field.value.as_str()
                && let Some(before) = &field.baseline
            {
                text.editor.set_text(before);
                restored += 1;
            }
            false
        });
    });
    for key in fields {
        let Some(field) = world.resource_mut::<State>().fields.remove(&key) else {
            continue;
        };
        if world.resource::<Mobile>().drafts.get(&key) != Some(&field.value) {
            continue;
        }
        let mut state = world.resource_mut::<Mobile>();
        match field.baseline.as_ref() {
            Some(before) => {
                state.drafts.insert(key.clone(), before.clone());
            }
            None => {
                state.drafts.remove(&key);
            }
        }
        for (input, mut text) in world.query::<(&Input, &mut EditableText)>().iter_mut(world) {
            if input.key == key && !text.is_composing() && text.value() == field.value.as_str() {
                text.editor
                    .set_text(field.baseline.as_ref().unwrap_or(&input.initial));
            }
        }
        restored += 1;
    }
    change(world);
    Ok(json!({"released":binding,"fields":restored}))
}

pub(super) fn handle(
    world: &mut World,
    request: Request,
    manual: bool,
    reply: &mut Option<Reply>,
) -> ResultValue {
    world.init_resource::<State>();
    match request {
        Request::Describe(member) => catalog::describe(member),
        Request::Discover(options) => discover(world, options),
        Request::Read(call) => read(world, &call),
        Request::Release(binding) => release(world, &binding),
        Request::Check(call) => {
            let (_, guard) = prepare(world, &call)?;
            Ok(json!({"guard":guard,"review":catalog::review(&call.member)}))
        }
        Request::Apply {
            call,
            guard,
            binding,
            ticket,
            expires_at_ms,
        } => {
            let signature = digest(&(&binding, &call))?;
            if let Some(old) = world
                .resource::<State>()
                .history
                .iter()
                .find(|r| r.ticket == ticket)
            {
                return if signature == old.signature {
                    old.result.clone()
                } else {
                    Err("Ticket already used for another control".into())
                };
            }
            if ticket.is_empty()
                || ticket.len() > 256
                || binding.revision == 0
                || binding.uid.is_empty()
            {
                return Err("Missing binding or ticket".into());
            }
            if manual
                || !app::action_idle(world)
                || world.resource::<Mobile>().dirty
                || world.resource::<Mobile>().suspended
                || editor::opened(world)
                || world.resource::<State>().awaiting.is_some()
                || crate::workflows::pending_request(world).is_some()
                || crate::map::pending_save(world).is_some()
                || world
                    .get_resource::<crate::kanban::Dragging>()
                    .is_some_and(|d| d.0)
                || world
                    .get_resource::<Touches>()
                    .is_some_and(|touches| touches.iter().next().is_some())
                || world
                    .query::<&Window>()
                    .iter(world)
                    .any(|window| !window.focused)
                || world
                    .get_resource::<InputFocus>()
                    .and_then(InputFocus::get)
                    .is_some_and(|entity| {
                        world.get::<EditableText>(entity).is_some()
                            && !world
                                .resource::<State>()
                                .focus
                                .as_ref()
                                .is_some_and(|(owned, owner)| *owned == entity && owner == &binding)
                    })
                || world
                    .query::<&EditableText>()
                    .iter(world)
                    .any(EditableText::is_composing)
            {
                return Err("Mobile is busy or a person is editing".into());
            }
            let (operation, current) = prepare(world, &call)?;
            if guard != current || expires_at_ms <= nucleus::execution::now().timestamp_millis() {
                return Err("The mobile request expired or its control changed".into());
            }
            if reply.as_ref().is_some_and(Reply::is_closed) {
                return Err("The caller withdrew this mobile request".into());
            }
            let result = commit(world, operation, &binding);
            let sent = world.resource_mut::<State>().emitted.take();
            let request = sent
                .as_deref()
                .or_else(|| world.resource::<Mobile>().pending_request())
                .or_else(|| crate::workflows::pending_request(world))
                .or_else(|| crate::map::pending_save(world));
            if result.is_ok()
                && let Some(id) = request.map(str::to_owned)
                && let Some(reply) = reply.take()
            {
                let dispatch = world.resource::<State>().dispatch.clone();
                world.resource_mut::<State>().awaiting = Some(Awaiting {
                    id,
                    ticket,
                    signature,
                    reply,
                    dispatch,
                });
                return Ok(Value::Null);
            }
            let result = result
                .map(|()| json!({"ticket":ticket,"status":"accepted","screen":screen(world)}));
            remember(world, ticket, signature, result.clone());
            result
        }
    }
}
