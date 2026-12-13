//! The editor is an operator of the same Cell API as the other clients. It does
//! not hold a handle to the Engine, register code or select a Person.
mod author;
mod view;

use bevy::{input_focus::InputFocus, prelude::*};
use nucleus::geist::{Call, Catalogue, Change, Request, Revision};
use serde_json::{Value, json};

use super::{catalog, error};
use crate::{
    app::{self, Intent, Mobile},
    connection::Connection,
    session::Identity,
};

#[derive(Clone, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Editor {
    Open,
    Close,
    Targets(usize),
    Choose(Call),
    Options(usize),
    Pick(usize),
    More,
    AddReading,
    AddAction,
    Draft,
    Library,
    Laboratory,
    Karma,
    Requests,
    Response(usize),
    Owners,
    Describe,
    Discover,
    Read,
    Offer(bool),
    Coverage,
    List,
    Select(Revision, Option<String>),
    Inspect,
    Validate,
    Preview,
    Install,
    Replace,
    Change(Change),
    Invoke,
    Propose,
    Review(bool),
    Reconcile(bool),
    History,
    Replay,
    Jobs,
    Policies,
    Job(String),
    Publish,
    Train,
    Model,
    Runtime,
    Attach(bool),
    Site,
    Grant,
    Fiote(bool),
    Connect(bool),
    Consequence,
    Trigger,
    Submit,
    Confirm,
    Cancel,
}

#[derive(Component)]
pub(super) struct WindowRoot;

#[derive(Default, Clone, Copy)]
enum Tab {
    #[default]
    Targets,
    Draft,
    Library,
    Laboratory,
    Karma,
    Requests,
    Response,
}

#[derive(Resource, Default)]
struct Panel {
    open: bool,
    dirty: bool,
    tab: Tab,
    previous: Tab,
    pending: Option<String>,
    reopen: bool,
    load: bool,
    confirm: Option<Request>,
    message: String,
    targets: usize,
    browsing: Option<Request>,
    catalogue: Catalogue,
    options: usize,
    page: usize,
    response: String,
    bindings: Vec<(String, Revision, Option<String>)>,
}

const SCOPE: &str = "geist";
const DEFAULT_CALL: &str = r#"{"owner":"mobile","member":"screen","version":1}"#;
const DEFAULT_REQUEST: &str = r#"{"do":"discover","owner":"mobile","query":{}}"#;

fn read(state: &Mobile, key: &str, initial: &str) -> String {
    state.draft(SCOPE, key, initial)
}

fn put(world: &mut World, key: &str, value: String) {
    world
        .resource_mut::<Mobile>()
        .drafts
        .insert(format!("{SCOPE}/{key}"), value);
}

fn select(world: &mut World, revision: &Revision, ticket: Option<&str>) {
    put(world, "binding", revision.uid.clone());
    put(world, "revision", revision.revision.to_string());
    put(world, "ticket", ticket.unwrap_or_default().to_owned());
}

fn binding(state: &Mobile) -> Result<Revision, String> {
    let uid = read(state, "binding", "");
    let revision = read(state, "revision", "1").parse::<u64>().map_err(error)?;
    if uid.trim().is_empty() || revision == 0 {
        return Err("Choose a binding first".into());
    }
    Ok(Revision { uid, revision })
}

pub(super) fn draft(call: &Call) -> Value {
    json!({
        "name":format!("Mobile {}",call.member),
        "budget_ms":10000,
        "runtime":"rule",
        "reads":{"screen":{"owner":"mobile","member":"screen","version":1}},
        "actions":[{"call":call,"review":catalog::review(&call.member)}]
    })
}

fn request(state: &Mobile, action: Editor) -> Result<Request, String> {
    let owner = || read(state, "owner", "mobile");
    let ticket = || read(state, "ticket", "");
    let parse_draft = || serde_json::from_str(&read(state, "draft", "")).map_err(error);
    let event = || serde_json::from_str(&read(state, "event", "{}")).map_err(error);
    Ok(match action {
        Editor::Owners => Request::Describe {
            owner: None,
            member: None,
        },
        Editor::Describe => {
            let member = read(state, "member", "");
            Request::Describe {
                owner: Some(owner()),
                member: (!member.is_empty()).then_some(member),
            }
        }
        Editor::Discover => Request::Discover {
            owner: owner(),
            query: serde_json::from_str(&read(state, "query", "{}")).map_err(error)?,
        },
        Editor::Coverage => Request::Coverage,
        Editor::Read => Request::Read {
            call: serde_json::from_str(&read(state, "call", DEFAULT_CALL)).map_err(error)?,
        },
        Editor::Offer(write) => Request::Offer {
            call: serde_json::from_str(&read(state, "call", DEFAULT_CALL)).map_err(error)?,
            write,
        },
        Editor::List => Request::List,
        Editor::Inspect => Request::Inspect {
            binding: binding(state)?,
        },
        Editor::Validate => Request::Validate {
            draft: parse_draft()?,
        },
        Editor::Preview => Request::Preview {
            draft: parse_draft()?,
            event: event()?,
        },
        Editor::Install | Editor::Replace => Request::Install {
            draft: parse_draft()?,
            replace: if matches!(action, Editor::Replace) {
                Some(binding(state)?)
            } else {
                None
            },
        },
        Editor::Change(change) => Request::Change {
            binding: binding(state)?,
            change,
        },
        Editor::Invoke | Editor::Propose => Request::Invoke {
            binding: binding(state)?,
            ticket: nucleus::new_uid("mobile"),
            event: event()?,
            review: matches!(action, Editor::Propose),
        },
        Editor::Review(accept) => Request::Review {
            binding: binding(state)?,
            ticket: ticket(),
            accept,
        },
        Editor::Reconcile(applied) => Request::Reconcile {
            binding: binding(state)?,
            ticket: ticket(),
            applied,
            evidence: read(state, "evidence", ""),
        },
        Editor::History => Request::History {
            binding: binding(state)?,
            after: read(state, "after", "0").parse().map_err(error)?,
        },
        Editor::Replay => Request::Replay {
            binding: binding(state)?,
            ticket: ticket(),
        },
        Editor::Policies => Request::Read {
            call: Call {
                owner: "laboratory".into(),
                member: "library".into(),
                version: 1,
                part: Vec::new(),
                subject: String::new(),
                args: serde_json::from_str(&read(state, "library", "{}")).map_err(error)?,
            },
        },
        Editor::Jobs => Request::Train {
            provider: None,
            operation: json!("List"),
        },
        Editor::Train => {
            let provider = read(state, "provider", "");
            Request::Train {
                provider: (!provider.is_empty()).then_some(provider),
                operation: serde_json::from_str(&read(state, "operation", r#""List""#))
                    .map_err(error)?,
            }
        }
        Editor::Model => Request::Model {
            task: serde_json::from_str(&read(state, "task", "{}")).map_err(error)?,
        },
        Editor::Submit => {
            serde_json::from_str(&read(state, "request", DEFAULT_REQUEST)).map_err(error)?
        }
        _ => return author::request(state, action),
    })
}

fn send(world: &mut World, request: Request) -> Result<(), String> {
    let id = nucleus::new_uid("mobile");
    let identity = world.resource::<Mobile>().identity.clone();
    let load = matches!(request, Request::Inspect { .. });
    // The owner must see only the real screen while resolving an invocation.
    let reopen = matches!(
        request,
        Request::Invoke { .. } | Request::Review { accept: true, .. }
    );
    let trigger = matches!(request, Request::Trigger { .. });
    let browsing = Catalogue::tracks(&request).then(|| request.clone());
    world
        .get_non_send::<Connection>()
        .ok_or("The Cell is offline")?
        .geist(id.clone(), identity, request)?;
    let mut panel = world.resource_mut::<Panel>();
    panel.load = load;
    panel.browsing = browsing;
    panel.catalogue = Catalogue::default();
    panel.options = 0;
    panel.pending = Some(id);
    panel.reopen = reopen;
    panel.open = !reopen && !trigger;
    panel.message = "Waiting for the Cell…".into();
    Ok(())
}

fn dispatch(world: &mut World, action: Editor) -> Result<(), String> {
    let mut panel = world.resource_mut::<Panel>();
    panel.dirty = true;
    panel.message.clear();
    if matches!(action, Editor::Open | Editor::Close) {
        panel.open = matches!(action, Editor::Open);
        panel.reopen = false;
        panel.confirm = None;
        return Ok(());
    }
    if matches!(action, Editor::Karma) && !panel.open && panel.pending.is_none() {
        panel.open = true;
        panel.tab = Tab::Karma;
        if let Some(rule) = world
            .resource::<Mobile>()
            .karma
            .as_ref()
            .and_then(|draft| draft.rule.clone())
        {
            put(world, "program", rule);
        }
        return Ok(());
    }
    if !panel.open || panel.pending.is_some() {
        return Err("Finish the current request first".into());
    }
    if panel.confirm.is_some()
        && !matches!(
            action,
            Editor::Confirm | Editor::Cancel | Editor::Response(_)
        )
    {
        return Err("Confirm or cancel the current request".into());
    }
    match action {
        Editor::Targets(page) => {
            panel.tab = Tab::Targets;
            panel.targets = page;
        }
        Editor::Draft => panel.tab = Tab::Draft,
        Editor::Library => panel.tab = Tab::Library,
        Editor::Laboratory => panel.tab = Tab::Laboratory,
        Editor::Karma => panel.tab = Tab::Karma,
        Editor::Grant
        | Editor::Runtime
        | Editor::Fiote(_)
        | Editor::AddReading
        | Editor::AddAction => {
            panel.tab = Tab::Draft;
            author::edit(world, action)?;
        }
        Editor::Consequence => {
            author::consequence(world)?;
            world.resource_mut::<Panel>().open = false;
        }
        Editor::Requests => panel.tab = Tab::Requests,
        Editor::Response(page) => {
            panel.tab = Tab::Response;
            panel.page = page;
        }
        Editor::Options(first) => {
            panel.options = first.min(panel.catalogue.choices.len().saturating_sub(1));
            panel.tab = Tab::Response;
        }
        Editor::Pick(index) => {
            let (_, choice) = panel
                .catalogue
                .choices
                .get(index)
                .ok_or("Rediscover this feature")?;
            if let Some(artifact) = choice["artifact"].as_str() {
                let runtime = json!({"model":{"artifact":artifact,"inputs":[],"outputs":[]}});
                panel.tab = Tab::Draft;
                panel.message = "Map inputs and outputs before setting the draft runtime.".into();
                put(
                    world,
                    "runtime",
                    serde_json::to_string_pretty(&runtime).map_err(error)?,
                );
                return Ok(());
            }
            if let Some(provider) = choice["provider"].as_str() {
                let runtime = json!({"service":{"provider":provider,"inputs":[],"outputs":[]}});
                let name = provider.to_owned();
                panel.tab = Tab::Draft;
                panel.message = "Choose service or structured, then map inputs and outputs.".into();
                put(world, "provider", name);
                put(
                    world,
                    "runtime",
                    serde_json::to_string_pretty(&runtime).map_err(error)?,
                );
                return Ok(());
            }
            let choice = choice.clone();
            panel.tab = Tab::Requests;
            let previous = read(world.resource::<Mobile>(), "call", "");
            let choice = Catalogue::select_subject(&previous, &choice);
            let owner = choice["owner"].as_str().ok_or("Missing owner")?.to_owned();
            let member = choice["member"].as_str().unwrap_or_default().to_owned();
            let call = serde_json::to_string_pretty(&choice).map_err(error)?;
            put(world, "owner", owner);
            put(world, "member", member);
            put(world, "call", call);
        }
        Editor::More => {
            let request = panel.catalogue.next.clone().ok_or("No more results")?;
            return send(world, request);
        }
        Editor::Choose(call) => {
            if catalog::operator_only(&call.member) {
                return Err("This control needs a person".into());
            }
            panel.tab = Tab::Draft;
            put(
                world,
                "call",
                serde_json::to_string_pretty(&call).map_err(error)?,
            );
            put(
                world,
                "draft",
                serde_json::to_string_pretty(&draft(&call)).map_err(error)?,
            );
        }
        Editor::Select(revision, ticket) => {
            panel.tab = Tab::Library;
            select(world, &revision, ticket.as_deref());
        }
        Editor::Cancel => {
            panel.confirm = None;
            panel.tab = panel.previous;
            panel.response.clear();
        }
        Editor::Confirm => {
            let request = panel.confirm.take().ok_or("No request to confirm")?;
            panel.tab = panel.previous;
            return send(world, request);
        }
        _ => {
            let request = request(world.resource::<Mobile>(), action)?;
            if matches!(
                &request,
                Request::Describe { .. }
                    | Request::Discover { .. }
                    | Request::Coverage
                    | Request::List
                    | Request::Inspect { .. }
                    | Request::Read { .. }
                    | Request::Offer { .. }
                    | Request::History { .. }
                    | Request::Replay { .. }
                    | Request::Validate { .. }
            ) || matches!(&request,Request::Train{operation,provider:None} if operation=="List")
            {
                return send(world, request);
            }
            let mut panel = world.resource_mut::<Panel>();
            panel.response = serde_json::to_string_pretty(&request).map_err(error)?;
            panel.page = 0;
            panel.previous = panel.tab;
            panel.confirm = Some(request);
            panel.tab = Tab::Response;
        }
    }
    Ok(())
}

pub(crate) fn apply(world: &mut World, action: Editor) -> Result<(), String> {
    let state = world.resource::<Mobile>();
    if !state.ready || state.setup_required || state.identity == Identity::Locked {
        return Err("Sign in to use Geist".into());
    }
    world.init_resource::<Panel>();
    if let Err(error) = dispatch(world, action) {
        world.resource_mut::<Panel>().message = error;
    }
    Ok(())
}

pub(crate) fn handle_response(world: &mut World, id: String, answer: Result<Value, String>) {
    let Some(mut panel) = world.get_resource_mut::<Panel>() else {
        return;
    };
    if panel.pending.as_ref() != Some(&id) {
        return;
    }
    panel.pending = None;
    panel.open = panel.open || panel.reopen;
    panel.reopen = false;
    panel.dirty = true;
    panel.message.clear();
    panel.page = 0;
    panel.tab = Tab::Response;
    let value = match answer {
        Ok(value) => value,
        Err(reason) => {
            panel.response = reason;
            return;
        }
    };
    if let Some(request) = panel.browsing.take() {
        panel.catalogue = Catalogue::from_reply(&request, &value);
    }
    if let Some(items) = value.as_array() {
        panel.bindings = items
            .iter()
            .filter_map(|record| {
                let revision = serde_json::from_value(record["binding"].clone()).ok()?;
                let title = format!(
                    "{} · {}",
                    record["name"].as_str()?,
                    record["status"].as_str()?
                );
                Some((
                    title,
                    revision,
                    record["pending"].as_str().map(str::to_owned),
                ))
            })
            .collect();
        if !panel.bindings.is_empty() {
            panel.tab = Tab::Library;
        }
    }
    let load = panel.load;
    panel.response = serde_json::to_string_pretty(&value).unwrap_or_else(error);
    if let Some(id) = value["id"].as_str()
        && value["status"].is_string()
    {
        put(world, "job", id.into());
    }
    if let Some(artifact) = value["artifact"].as_str() {
        let runtime = json!({"model":{"artifact":artifact,"inputs":[{"read":"/event/value"}],"outputs":["value"]}});
        put(
            world,
            "runtime",
            serde_json::to_string_pretty(&runtime).unwrap_or_else(error),
        );
    }
    if let Ok(revision) = serde_json::from_value::<Revision>(value["binding"].clone()) {
        select(
            world,
            &revision,
            value["ticket"]
                .as_str()
                .or_else(|| value["pending"].as_str()),
        );
        if load && value["draft"].is_object() {
            put(
                world,
                "draft",
                serde_json::to_string_pretty(&value["draft"]).unwrap_or_else(error),
            );
            world.resource_mut::<Panel>().tab = Tab::Draft;
        }
    }
}

fn clear(world: &mut World) {
    let entities: Vec<_> = world
        .query_filtered::<Entity, With<WindowRoot>>()
        .iter(world)
        .collect();
    if !entities.is_empty()
        && let Some(mut focus) = world.get_resource_mut::<InputFocus>()
    {
        focus.clear();
    }
    for entity in entities {
        world.despawn(entity);
    }
}

pub(super) fn reset(world: &mut World) {
    clear(world);
    world.remove_resource::<Panel>();
    world
        .resource_mut::<Mobile>()
        .drafts
        .retain(|key, _| !key.starts_with("geist/"));
}

pub(crate) fn opened(world: &World) -> bool {
    world.get_resource::<Panel>().is_some_and(|p| p.open)
}

pub(crate) fn launch(world: &mut World, parent: Entity) {
    app::button(world, parent, "Geist", Intent::Geist(Editor::Open));
}

pub(crate) fn render(world: &mut World) {
    if !world.get_resource::<Panel>().is_some_and(|p| p.dirty) {
        return;
    }
    clear(world);
    world.resource_scope(|world, panel: Mut<Panel>| {
        let mut panel = panel;
        panel.dirty = false;
        if panel.open {
            view::draw(world, &panel);
        }
    });
}
