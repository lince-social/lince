use std::sync::Arc;

use bevy::{prelude::*, text::EditableText};
use engine::geist::Intent as Request;
use lince_mobile_presentation::wake::WakeSignal;
use nucleus::geist::{Call, Draft, Revision};
use serde_json::{Value, json};

use super::{Attachment, Editor, catalog, editor, surface};
use crate::app::{ButtonIntent, Input, Intent, Mobile};

fn ready() -> World {
    let directory = tempfile::tempdir().unwrap();
    let mut state = Mobile::new(directory.path().into());
    state.ready = true;
    state.dirty = false;
    let mut world = World::new();
    world.insert_resource(state);
    world
}

fn ask(world: &mut World, request: Request) -> Result<Value, String> {
    surface::handle(world, request, false, &mut None)
}

fn control(world: &mut World, name: &str) -> Call {
    surface::controls(world)
        .unwrap()
        .into_iter()
        .find(|row| row.call.member == name)
        .unwrap()
        .call
}

fn binding() -> Revision {
    Revision {
        uid: "forecast".into(),
        revision: 1,
    }
}

fn action(world: &mut World, call: Call, ticket: &str) -> Request {
    let check = ask(world, Request::Check(call.clone())).unwrap();
    Request::Apply {
        binding: binding(),
        ticket: ticket.into(),
        expires_at_ms: i64::MAX,
        guard: check["guard"].clone(),
        call,
    }
}

#[test]
fn schema_includes_all_native_families_and_the_operator_can_pick_a_rule() {
    let catalog = catalog::describe(None).unwrap();
    for family in ["app", "knowledge", "map", "workflows", "transport"] {
        assert!(catalog["schemas"][family].is_object());
    }
    for member in [
        "open",
        "map.pan",
        "workflow.step",
        "transport.panel",
        "knowledge.inspect",
        "geist.confirm",
        "map.pick",
    ] {
        assert!(
            catalog["members"]
                .as_array()
                .unwrap()
                .contains(&json!(member)),
            "{member}"
        );
    }
    assert!(catalog::operator_only("geist.confirm"));
    let mut world = ready();
    let call = control(&mut world, "open");
    editor::apply(&mut world, Editor::Open).unwrap();
    editor::apply(&mut world, Editor::Choose(call.clone())).unwrap();
    let draft: Draft =
        serde_json::from_str(&world.resource::<Mobile>().draft("geist", "draft", "")).unwrap();
    draft.validate().unwrap();
    assert_eq!(draft.actions[0].call, call);
    world
        .resource_mut::<Mobile>()
        .drafts
        .insert("geist/fiote".into(), "example-thread".into());
    for allow in [true, true, false] {
        editor::apply(&mut world, Editor::Fiote(allow)).unwrap();
        let draft: Draft =
            serde_json::from_str(&world.resource::<Mobile>().draft("geist", "draft", "")).unwrap();
        assert_eq!(draft.fiotes.len(), usize::from(allow));
        assert_eq!(draft.fiotes.contains(&"example-thread".into()), allow);
    }
    assert!(catalog::operator_only("geist.fiote"));
    editor::apply(&mut world, Editor::Install).unwrap();
    assert!(world.resource::<Mobile>().pending_request().is_none());
    assert!(editor::opened(&world));
    editor::reset(&mut world);
    assert!(!editor::opened(&world));
    assert!(world.resource::<Mobile>().drafts.is_empty());
}

#[test]
fn native_button_rechecks_input_priority_and_replays_only_the_original_ticket() {
    let mut world = ready();
    world.spawn(ButtonIntent(Intent::ColumnSettings));
    world.spawn(ButtonIntent(Intent::Confirm));
    let confirm = control(&mut world, "confirm");
    assert!(ask(&mut world, Request::Check(confirm)).is_err());
    let call = control(&mut world, "column-settings");
    let request = action(&mut world, call.clone(), "once");
    assert!(surface::handle(&mut world, request.clone(), true, &mut None).is_err());
    assert!(!world.resource::<Mobile>().column_settings);
    surface::change(&mut world);
    assert!(ask(&mut world, request).is_err());
    let next = action(&mut world, call, "next");
    let accepted = ask(&mut world, next.clone()).unwrap();
    assert!(world.resource::<Mobile>().column_settings);
    assert_eq!(accepted, ask(&mut world, next).unwrap());
    assert!(world.resource::<Mobile>().column_settings);
}

#[test]
fn secret_and_underlying_controls_are_hidden_and_release_honors_edits() {
    let mut world = ready();
    world.spawn(ButtonIntent(Intent::ColumnSettings));
    let modal = world.spawn(crate::app::Modal).id();
    world.spawn((
        ChildOf(modal),
        Input {
            key: "login/password".into(),
            initial: "".into(),
            title: "Private".into(),
        },
        EditableText::new("hidden"),
    ));
    let field = world
        .spawn((
            ChildOf(modal),
            Input {
                key: "r/body".into(),
                initial: "seed".into(),
                title: "Body".into(),
            },
            EditableText::new("seed"),
        ))
        .id();
    let discovery = ask(&mut world, Request::Discover(json!({}))).unwrap();
    let rows = discovery["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(!discovery.to_string().contains("Private"));
    let mut call = control(&mut world, "field");
    assert_eq!(
        ask(&mut world, Request::Read(call.clone())).unwrap()["value"],
        "seed"
    );
    call.args = json!({"value":"proposal"});
    // EditableText::new queues a cursor-position edit. The normal text
    // system consumes it before the mobile mailbox runs each frame.
    assert!(ask(&mut world, Request::Check(call.clone())).is_err());
    world
        .get_mut::<EditableText>(field)
        .unwrap()
        .pending_edits
        .clear();
    let request = action(&mut world, call.clone(), "edit");
    ask(&mut world, request).unwrap();
    assert_eq!(
        ask(&mut world, Request::Read(call.clone())).unwrap()["value"],
        "proposal"
    );
    ask(&mut world, Request::Release(binding())).unwrap();
    assert_eq!(
        ask(&mut world, Request::Read(call.clone())).unwrap()["value"],
        "seed"
    );
    let request = action(&mut world, call.clone(), "edit-again");
    ask(&mut world, request).unwrap();
    world
        .get_mut::<EditableText>(field)
        .unwrap()
        .editor
        .set_text("mine");
    crate::app::capture(&mut world);
    ask(&mut world, Request::Release(binding())).unwrap();
    assert_eq!(
        ask(&mut world, Request::Read(call)).unwrap()["value"],
        "mine"
    );
}

#[tokio::test]
async fn lease_is_scoped_to_a_live_session_and_mailbox_has_backpressure() {
    let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
    let (queue, mut incoming) = tokio::sync::mpsc::channel(1);
    let wake = WakeSignal::new(|| {});
    let lease = Attachment::attach(&engine, &queue, &wake, "local", None).unwrap();
    let owner = engine.behaviors.owner("mobile").unwrap();
    assert!(
        owner
            .handle(Some("other"), Request::Describe(None))
            .await
            .is_err()
    );
    let first = owner.clone();
    let read = tokio::spawn(async move { first.handle(None, Request::Discover(json!({}))).await });
    while incoming.is_empty() && !read.is_finished() {
        tokio::task::yield_now().await;
    }
    assert!(!read.is_finished());
    assert!(
        owner
            .handle(None, Request::Discover(json!({})))
            .await
            .is_err()
    );
    let envelope = incoming.recv().await.unwrap();
    let _ = envelope.reply.send(Ok(json!("available")));
    assert_eq!(read.await.unwrap().unwrap(), "available");
    drop(lease);
    assert!(engine.behaviors.owner("mobile").is_err());
    assert!(owner.handle(None, Request::Describe(None)).await.is_err());
}

#[test]
fn karma_panel_sets_a_valid_typed_consequence_without_saving() {
    let mut world = ready();
    {
        let mut state = world.resource_mut::<Mobile>();
        state.navigation.open(crate::navigation::Page::Karma);
        state.karma = Some(Default::default());
        state
            .drafts
            .insert("geist/binding".into(), "forecast".into());
        state.drafts.insert("geist/target".into(), "plans".into());
    }
    editor::apply(&mut world, Editor::Karma).unwrap();
    editor::apply(&mut world, Editor::Consequence).unwrap();
    assert!(!editor::opened(&world));
    let text = world.resource::<Mobile>().draft("karma/new", "2", "");
    let effect = nucleus::karma::rule_field::RuleConsequence::parse(&text).unwrap();
    assert_eq!(effect.target, "plans");
    assert!(
        matches!(effect.consequences.as_slice(),[nucleus::karma::Consequence::InvokeGeist{binding}] if binding.uid=="forecast" && binding.review)
    );
    assert!(world.resource::<Mobile>().pending_request().is_none());
}

#[test]
fn duplicate_buttons_cannot_retarget_a_saved_subject() {
    let mut world = ready();
    let a = world.spawn(ButtonIntent(Intent::ColumnSettings)).id();
    let b = world.spawn(ButtonIntent(Intent::ColumnSettings)).id();
    let old = control(&mut world, "column-settings");
    assert!(old.subject.starts_with("live/"));
    let proposal = action(&mut world, old.clone(), "button");
    world.despawn(a);
    world.despawn(b);
    world.spawn(ButtonIntent(Intent::ColumnSettings));
    world.spawn(ButtonIntent(Intent::ColumnSettings));
    assert_ne!(control(&mut world, "column-settings").subject, old.subject);
    assert!(ask(&mut world, proposal).is_err());
    assert!(!world.resource::<Mobile>().column_settings);
}

#[test]
fn append_a_foreign_reading_without_replacing_the_selected_screen_action() {
    let mut world = ready();
    let current = control(&mut world, "open");
    editor::apply(&mut world, Editor::Open).unwrap();
    editor::apply(&mut world, Editor::Choose(current.clone())).unwrap();
    world.resource_mut::<Mobile>().drafts.insert(
        "geist/call".into(),
        json!({"owner":"meter","member":"height","version":7,"subject":"pillar","part":["top"]})
            .to_string(),
    );
    editor::apply(&mut world, Editor::AddReading).unwrap();
    let draft: Draft =
        serde_json::from_str(&world.resource::<Mobile>().draft("geist", "draft", "")).unwrap();
    assert_eq!(draft.reads["input"].version, 7);
    assert_eq!(draft.reads["input"].part, ["top"]);
    assert_eq!(draft.actions[0].call, current);
    assert!(world.resource::<Mobile>().pending_request().is_none());
}
