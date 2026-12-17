//! The Operation palette through the test protocol on the stage double (parity OP). The Stage's
//! part — showing it with the keyboard, hiding it and giving the keyboard back — is played by the
//! rig (`common`).

mod common;

use common::{Rig, receipt, row, snapshot};
use lince_content::bus::Value;
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_workspace::edit::Tab;
use lince_workspace::model::Op;
use lince_workspace::palette::{self, CommandRow, EXACT, FIELD_NAME, LOADING, NO_MATCHES, SETTING};
use lince_workspace::tutorial::{LessonPage, Mode, TutorialOp};
use lince_workspace::{Env, Workspace};
use std::sync::Arc;

const SUB: u32 = 0x00C0_0000;

fn start() -> (Rig, Workspace, common::Seeded) {
    let mut rig = Rig::new([1280.0, 800.0]);
    let ws = Workspace::install(rig.w(), Env::default());
    let items = rig.seed(&ws);
    rig.pump();
    rig.d.attach();
    rig.pump();
    (rig, ws, items)
}

fn catalogue(rig: &mut Rig) {
    let rows = vec![
        row(
            1,
            &[
                ("slug", Value::Text("apricot".into())),
                ("head", Value::Text("Apricot jam".into())),
                ("quantity", Value::Int(-2)),
            ],
        ),
        row(
            2,
            &[
                ("slug", Value::Text("apple".into())),
                ("head", Value::Text("Apple pie".into())),
                ("quantity", Value::Int(-1)),
            ],
        ),
        row(
            3,
            &[
                ("slug", Value::Text("@banana".into())),
                ("quantity", Value::Int(-1)),
            ],
        ),
        row(4, &[("head", Value::Text("No slug".into()))]),
        row(
            5,
            &[
                ("slug", Value::Text("Apex".into())),
                ("head", Value::Text("Capital".into())),
            ],
        ),
    ];
    snapshot(&mut rig.d, SUB, 1, rows);
    rig.pump();
}

fn status(rig: &Rig) -> String {
    rig.d
        .find(Role::Label, "Operation status")
        .map(|_| rig.value(Role::Label, "Operation status"))
        .unwrap_or_default()
}

fn rows(rig: &Rig) -> Vec<String> {
    let w = &rig.d.c.w;
    let Some(list) = rig.d.find(Role::List, "Operation suggestions") else {
        return Vec::new();
    };
    w.rows
        .children(list)
        .filter_map(|r| w.text_of(r).map(|t| t.to_string()))
        .collect()
}

#[test]
fn op_keys_typed_at_once_reach_the_palette_and_records_are_suggested_by_slug() {
    let (mut rig, ws, items) = start();
    ws.open_palette(rig.w(), items.palette);
    rig.d.focus = Some(items.palette);
    rig.d.type_keys("@ap");
    rig.pump();
    assert_eq!(rig.value(Role::TextInput, FIELD_NAME), "@ap");
    assert!(rig.shown(items.palette), "shown");
    assert_eq!(status(&rig), LOADING);
    assert!(rig.d.c.w.store.out.iter().any(|r| matches!(r, lince_content::bus::Request::Subscribe { sub: SUB, query, .. } if &**query == palette::CATALOGUE)));
    catalogue(&mut rig);
    assert_eq!(
        rows(&rig),
        ["› @apple — Apple pie", "@apricot — Apricot jam"]
    );
    rig.set_value(Role::TextInput, FIELD_NAME, "@");
    assert_eq!(
        rows(&rig),
        [
            "› @Apex — Capital",
            "@apple — Apple pie",
            "@apricot — Apricot jam",
            "@banana — banana"
        ],
        "a leading @ is ignored; no slug, no row; no head, the slug"
    );
    rig.set_value(Role::TextInput, FIELD_NAME, "@zz");
    assert_eq!(status(&rig), NO_MATCHES);
    assert!(rows(&rig).is_empty());
    rig.set_value(Role::TextInput, FIELD_NAME, "plain");
    assert_eq!(
        status(&rig),
        NO_MATCHES,
        "no suggestions for text without @ or /"
    );
    let f = rig.find(Role::TextInput, FIELD_NAME);
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(status(&rig), EXACT);
}

#[test]
fn op_arrows_tab_and_clicks_complete_without_running() {
    let (mut rig, ws, items) = start();
    ws.open_palette(rig.w(), items.palette);
    catalogue(&mut rig);
    rig.set_value(Role::TextInput, FIELD_NAME, "@a");
    let f = rig.find(Role::TextInput, FIELD_NAME);
    rig.focus(f);
    rig.press(keysym::DOWN);
    assert_eq!(
        rows(&rig),
        ["@apple — Apple pie", "› @apricot — Apricot jam"]
    );
    rig.press(keysym::DOWN);
    assert_eq!(rows(&rig)[0], "› @apple — Apple pie");
    rig.press(keysym::UP);
    assert_eq!(rows(&rig)[1], "› @apricot — Apricot jam");
    rig.press(keysym::TAB);
    assert_eq!(rig.value(Role::TextInput, FIELD_NAME), "@apricot");
    assert!(rig.focused_is(Role::TextInput, FIELD_NAME));
    assert_eq!(
        rig.d.c.w.store.peek(1, common::field("quantity")),
        Value::Int(-2)
    );
    rig.set_value(Role::TextInput, FIELD_NAME, "@ap");
    rig.click(Role::Button, "@apple — Apple pie");
    assert_eq!(rig.value(Role::TextInput, FIELD_NAME), "@apple");
    assert!(rig.focused_is(Role::TextInput, FIELD_NAME));
}

#[test]
fn completion_names_the_consequence_and_only_enter_changes_quantity() {
    let (mut rig, ws, items) = start();
    ws.open_palette(rig.w(), items.palette);
    catalogue(&mut rig);
    let quantity = common::field("quantity");
    rig.set_value(Role::TextInput, FIELD_NAME, "@apri");
    let field = rig.find(Role::TextInput, FIELD_NAME);
    rig.focus(field);
    rig.press(keysym::TAB);
    assert_eq!(rig.value(Role::TextInput, FIELD_NAME), "@apricot");
    assert_eq!(status(&rig), "Enter sets the quantity of @apricot to zero.");
    assert_eq!(rig.d.c.w.store.peek(1, quantity), Value::Int(-2));
    rig.press(keysym::RETURN);
    assert_eq!(rig.d.c.w.store.peek(1, quantity), Value::Int(0));
    assert_eq!(rig.d.c.w.store.peek(2, quantity), Value::Int(-1));
    let id = common::last_mutation(&rig);
    receipt(&mut rig.d, 2, id, Some("Refused"));
    rig.pump();
    assert_eq!(rig.d.c.w.store.peek(1, quantity), Value::Int(-2));
    assert_eq!(rig.value(Role::TextInput, FIELD_NAME), "@apricot");
}

#[test]
fn op_enter_on_an_exact_slug_sets_its_quantity_to_zero_at_once() {
    let (mut rig, ws, items) = start();
    ws.open_palette(rig.w(), items.palette);
    catalogue(&mut rig);
    let q = common::field("quantity");
    rig.set_value(Role::TextInput, FIELD_NAME, "@apricot");
    let f = rig.find(Role::TextInput, FIELD_NAME);
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(rig.d.c.w.store.peek(1, q), Value::Int(0));
    assert_eq!(status(&rig), SETTING);
    assert_eq!(rig.value(Role::TextInput, FIELD_NAME), "@apricot");
    let id = common::last_mutation(&rig);
    receipt(&mut rig.d, 2, id, None);
    rig.pump();
    assert_eq!(status(&rig), "@apricot: quantity set to zero.");
    rig.set_value(Role::TextInput, FIELD_NAME, "@apple");
    rig.focus(f);
    rig.press(keysym::RETURN);
    let id = common::last_mutation(&rig);
    receipt(&mut rig.d, 3, id, Some("Disconnected"));
    rig.pump();
    assert_eq!(status(&rig), "Change not confirmed: Disconnected");
    assert_eq!(rig.d.c.w.store.peek(2, q), Value::Int(-1));
    rig.set_value(Role::TextInput, FIELD_NAME, "@appl");
    assert_ne!(status(&rig), "Change not confirmed: Disconnected");
}

#[test]
fn op_commands_open_the_edit_panel_or_run_and_escape_closes() {
    let (mut rig, ws, items) = start();
    let m = ws.model();
    rig.w().set(
        m.commands,
        vec![
            CommandRow {
                path: "/launch/terminal".into(),
                label: "Open the chosen terminal".into(),
                binding: "Mod+N".into(),
                scope: "Canvas and desktop".into(),
                unavailable: None,
            },
            CommandRow {
                path: "/session/lock".into(),
                label: "Lock the session".into(),
                binding: "Unbound".into(),
                scope: "Park session".into(),
                unavailable: Some("This command requires a Park session.".into()),
            },
        ],
    );
    ws.open_palette(rig.w(), items.palette);
    rig.pump();
    rig.set_value(Role::TextInput, FIELD_NAME, "/");
    assert_eq!(rows(&rig).len(), 7);
    assert!(rig.has(
        Role::Button,
        "/selection/delete — Delete selected Sands or Castles · Delete"
    ));
    assert!(rig.has(
        Role::Button,
        "/launch/terminal — Open the chosen terminal · Mod+N"
    ));
    let f = rig.find(Role::TextInput, FIELD_NAME);
    rig.set_value(Role::TextInput, FIELD_NAME, "/he");
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(status(&rig), EXACT);
    rig.set_value(Role::TextInput, FIELD_NAME, "/session/lock");
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(status(&rig), "This command requires a Park session.");
    rig.set_value(Role::TextInput, FIELD_NAME, "/launch/terminal");
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(
        m.take_ops(),
        [Op::RunCommand(Arc::from("/launch/terminal"))]
    );
    assert!(!rig.shown(items.palette), "closed");
    ws.open_palette(rig.w(), items.palette);
    rig.pump();
    assert_eq!(
        rig.value(Role::TextInput, FIELD_NAME),
        "",
        "nothing is kept (OP34)"
    );
    rig.text("/help");
    let f = rig.find(Role::TextInput, FIELD_NAME);
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert!(ws.edit_mode(&rig.d.c.w));
    assert_eq!(rig.d.c.w.peek(ws.panel_state().tab), Some(Tab::Shortcuts));
    assert!(!rig.shown(items.palette));
    ws.open_palette(rig.w(), items.palette);
    rig.pump();
    rig.press(keysym::ESCAPE);
    assert!(!rig.shown(items.palette));
}

#[test]
fn op_practice_rows_start_a_lesson_in_free() {
    let (mut rig, ws, items) = start();
    let m = ws.model();
    rig.w().set(
        m.commands,
        vec![CommandRow {
            path: "/help/practice/areas".into(),
            label: "Practice: Areas".into(),
            binding: "Unbound".into(),
            scope: "Interface".into(),
            unavailable: None,
        }],
    );
    rig.w().set(
        m.lesson_pages,
        vec![
            LessonPage {
                page: "areas".into(),
                title: "Areas of influence".into(),
            },
            LessonPage {
                page: "canvas".into(),
                title: "Canvas navigation".into(),
            },
        ],
    );
    ws.open_palette(rig.w(), items.palette);
    rig.pump();
    rig.set_value(Role::TextInput, FIELD_NAME, palette::PRACTICE);
    assert_eq!(
        rows(&rig),
        [
            "› /help/practice/areas — Practice: Areas of influence",
            "/help/practice/canvas — Practice: Canvas navigation"
        ],
        "the first highlighted; the interim command listed once"
    );
    let f = rig.find(Role::TextInput, FIELD_NAME);
    rig.set_value(Role::TextInput, FIELD_NAME, "/help/practice/nowhere");
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(status(&rig), EXACT);
    rig.set_value(Role::TextInput, FIELD_NAME, "/help/practice/canvas");
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(
        m.take_ops(),
        [Op::Tutorial(TutorialOp::Start {
            page: "canvas".into(),
            mode: Mode::Free
        })]
    );
    assert!(!rig.shown(items.palette), "closed");
}

#[test]
fn op_the_delete_command_runs_on_the_stage_and_asks_before_deleting() {
    let (mut rig, ws, items) = start();
    let m = ws.model();
    rig.w().set(
        m.commands,
        vec![CommandRow {
            path: "/selection/delete".into(),
            label: "Delete selected Sands or Castles".into(),
            binding: "Delete".into(),
            scope: "Interface".into(),
            unavailable: None,
        }],
    );
    rig.select(&[7, 8]);
    ws.open_palette(rig.w(), items.palette);
    rig.pump();
    rig.set_value(Role::TextInput, FIELD_NAME, "/sel");
    assert_eq!(rows(&rig).len(), 1, "listed once");
    let f = rig.find(Role::TextInput, FIELD_NAME);
    rig.set_value(Role::TextInput, FIELD_NAME, "/selection/delete");
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(
        rig.commands,
        [lince_content::vocab::command::DELETE_SELECTION]
    );
    assert!(!rig.shown(items.palette), "closed");
    assert!(m.take_ops().is_empty(), "nothing for the Program yet");
    assert!(
        rig.shown(items.dialog),
        "the dialog asks about the gathered selection"
    );
    rig.click(Role::Button, "Delete");
    assert_eq!(m.take_ops(), [Op::DeleteItems(vec![7, 8])]);
}
