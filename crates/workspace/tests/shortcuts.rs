mod common;

use common::Rig;
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_workspace::edit::Tab;
use lince_workspace::keys::{self, Chord, CommandDef, Scope, m};
use lince_workspace::model::Op;
use lince_workspace::shortcuts::{ADDED, CANCELLED, CAPTURE, REVIEW, UNBOUND_MSG};
use lince_workspace::{Env, Workspace, toolbar};

fn table() -> Vec<CommandDef> {
    let c = |id: &str, name: &str, scope, d: &str| CommandDef {
        id: id.into(),
        name: name.into(),
        scope,
        default: keys::parse(d).unwrap(),
        mouse: false,
    };
    vec![
        c(
            "focus.left",
            "Focus the item on the left",
            Scope::Desktop,
            "Mod+H",
        ),
        c(
            "focus.down",
            "Focus the item below",
            Scope::Desktop,
            "Mod+J",
        ),
        c("edit.toggle", "Toggle edit mode", Scope::Interface, "Alt+E"),
        c("session.lock", "Lock the session", Scope::Park, "Unbound"),
        CommandDef {
            id: "pointer.move".into(),
            name: "Move an item with the mouse".into(),
            scope: Scope::Desktop,
            default: keys::parse("Mod+MouseLeft").unwrap(),
            mouse: true,
        },
    ]
}

fn start() -> (Rig, Workspace, common::Seeded) {
    let mut rig = Rig::new([1280.0, 1600.0]);
    let ws = Workspace::install(rig.w(), Env::default());
    let items = rig.seed(&ws);
    let model = ws.model();
    rig.w().set(model.command_table, table());
    rig.pump();
    rig.d.attach();
    rig.pump();
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, Tab::Shortcuts.name());
    (rig, ws, items)
}

fn status(rig: &Rig) -> String {
    rig.value(Role::Label, "Shortcuts status")
}

#[test]
fn sk_capture_checks_the_rules_and_conflicts_then_the_draft_saves_together() {
    let (mut rig, ws, items) = start();
    let model = ws.model();
    assert!(rig.has(Role::Button, "Change Focus the item on the left: Mod+H"));
    assert!(rig.has(Role::Button, "Change Lock the session: Unbound"));
    rig.click(Role::Button, "Change Focus the item on the left: Mod+H");
    assert_eq!(rig.capture, [items.panel]);
    assert!(status(&rig).ends_with(CAPTURE));
    ws.capture_key(rig.w(), Chord::new(m::CTRL | m::ALT, "F3"));
    rig.pump();
    assert!(
        status(&rig).contains("Ctrl+Alt+F1–F12 is reserved for switching Linux virtual terminals.")
    );
    ws.capture_key(rig.w(), Chord::new(0, "Left"));
    rig.pump();
    assert!(status(&rig).contains("Desktop shortcuts need Ctrl, Alt or Super."));
    ws.capture_key(rig.w(), Chord::new(m::MOD, "Y"));
    rig.pump();
    assert!(status(&rig).ends_with(REVIEW));
    assert!(rig.has(Role::Label, "Focus the item on the left: Mod+Y"));
    ws.capture_key(rig.w(), Chord::new(m::MOD, "J"));
    rig.pump();
    assert!(status(&rig).ends_with("Combination also used by: Focus the item below. Validate to resolve these together in the draft."));
    rig.click(Role::Button, "Validate combination");
    assert!(rig.capture.is_empty());
    assert!(status(&rig).contains(ADDED) && status(&rig).ends_with("showing affected commands"));
    assert!(status(&rig).starts_with(
        "Focus the item on the left has a conflicting shortcut: Focus the item below"
    ));
    assert!(rig.has(Role::Label, "Conflicts with: Focus the item below"));
    rig.click(Role::Button, "Save all changes");
    assert!(model.take_ops().is_empty());
    let line = rig
        .d
        .node_rect(rig.find(Role::Button, "Change Focus the item below: Mod+J"))
        .unwrap();
    let unbind = rig
        .find_all(Role::Button, "Unbind")
        .into_iter()
        .find(|n| {
            rig.d
                .node_rect(*n)
                .is_some_and(|r| (r[1] - line[1]).abs() < 4.0)
        })
        .expect("its Unbind");
    rig.click_node(unbind);
    assert!(status(&rig).contains(UNBOUND_MSG));
    rig.click(Role::Button, "Save all changes");
    let ops = model.take_ops();
    let [Op::SaveBindings(saved)] = ops.as_slice() else {
        panic!("{ops:?}")
    };
    assert_eq!(
        saved.set.get("focus.left").cloned(),
        Some(Some(Chord::new(m::MOD, "J")))
    );
    assert_eq!(
        saved.set.get("focus.down").cloned(),
        Some(None),
        "an explicit Unbound (SK57)"
    );
}

#[test]
fn sk_escape_cancels_search_filters_and_mod_switches() {
    let (mut rig, ws, _) = start();
    let model = ws.model();
    rig.click(Role::Button, "Change Toggle edit mode: Alt+E");
    ws.capture_key(rig.w(), Chord::new(0, "Escape"));
    rig.pump();
    assert!(status(&rig).ends_with(CANCELLED));
    rig.click(Role::Button, "Change Toggle edit mode: Alt+E");
    ws.capture_key(rig.w(), Chord::new(m::SHIFT, "Tab"));
    rig.pump();
    assert!(status(&rig).contains("That key is reserved for focus, activation or cancellation."));
    ws.capture_key(rig.w(), Chord::new(m::CTRL, "Z"));
    rig.pump();
    assert!(status(&rig).contains("That shortcut is reserved for text editing."));
    rig.click(Role::Button, "Cancel capture");
    rig.set_value(
        Role::TextInput,
        "Search command names, scopes or key combinations",
        "park SESSION",
    );
    assert!(rig.has(Role::Button, "Change Lock the session: Unbound"));
    assert!(!rig.has(Role::Button, "Change Focus the item on the left: Mod+H"));
    rig.set_value(
        Role::TextInput,
        "Search command names, scopes or key combinations",
        "mod+h",
    );
    assert!(rig.has(Role::Button, "Change Focus the item on the left: Mod+H"));
    rig.set_value(
        Role::TextInput,
        "Search command names, scopes or key combinations",
        " ",
    );
    rig.click(Role::Button, "Mod: Super");
    assert!(rig.has(Role::Button, "Mod: Alt"));
    assert!(rig.has(Role::Button, "Change Toggle edit mode: Unbound"));
    assert!(rig.has(Role::Label, "Was Super+H · changed in draft"));
    rig.click(Role::Button, "Reload active bindings");
    assert!(rig.has(Role::Button, "Mod: Super"));
    assert!(model.take_ops().is_empty());
}

#[test]
fn park_grid_captures_in_the_popup_and_shares_its_draft_with_the_panel() {
    use lince_content::text::keys::keysym;
    use lince_content::vocab::Mods;

    let mut rig = Rig::new([1280., 900.]);
    let ws = Workspace::install(rig.w(), Env::default());
    let items = rig.seed(&ws);
    let model = ws.model();
    let mut cmds = table();
    for i in 1..=3 {
        cmds.push(CommandDef {
            id: format!("session.other-{i}").into(),
            name: format!("Session command {i}").into(),
            scope: Scope::Park,
            default: None,
            mouse: false,
        });
    }
    rig.w().set(model.command_table, cmds);
    rig.pump();
    rig.d.attach();
    rig.pump();
    rig.click(Role::Button, "Park shortcuts");
    assert!(!ws.edit_mode(&rig.d.c.w));
    let dialog = rig.find(Role::Dialog, "Park shortcuts");
    let popup = rig.d.c.w.rows.item[dialog as usize];
    assert!(!rig.has(Role::Button, "Change Focus the item below: Mod+J"));
    let position = |rig: &Rig, name: &str| rig.d.node_rect(rig.find(Role::ListItem, name)).unwrap();
    let first = position(&rig, "Lock the session");
    let third = position(&rig, "Session command 2");
    let fourth = position(&rig, "Session command 3");
    assert!(third[0] > first[0] && third[1] == first[1]);
    assert!(fourth[0] == first[0] && fourth[1] > first[1]);
    rig.click(Role::Button, "Change Lock the session: Unbound");
    assert_eq!(rig.capture, [popup]);
    rig.key(0x79, Mods(Mods::SUPER));
    assert!(rig.has(Role::Label, "Lock the session: Mod+Y"));
    rig.press(keysym::RETURN);
    assert!(rig.capture.is_empty());
    rig.click(Role::Button, "Change Lock the session: Mod+Y");
    rig.press(keysym::ESCAPE);
    assert!(rig.capture.is_empty());
    assert!(rig.shown(popup));
    rig.click(Role::Button, "Change Lock the session: Mod+Y");
    rig.click(Role::Button, "Close Park shortcuts");
    assert!(!rig.shown(popup));
    assert!(rig.capture.is_empty());
    assert!(model.take_ops().is_empty());

    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, Tab::Shortcuts.name());
    let a = position(&rig, "Lock the session");
    let b = position(&rig, "Session command 1");
    assert!(b[0] == a[0] && b[1] > a[1]);
    rig.click(Role::Button, "Change Lock the session: Mod+Y");
    assert_eq!(rig.capture, [items.panel]);
    rig.press(keysym::ESCAPE);
    rig.click(Role::Button, "Save all changes");
    let ops = model.take_ops();
    let [Op::SaveBindings(saved)] = ops.as_slice() else {
        panic!("{ops:?}")
    };
    assert_eq!(saved.set["session.lock"], Some(Chord::new(m::MOD, "Y")));
    rig.w().set(model.bindings, saved.clone());
    rig.pump();
    assert_eq!(status(&rig), "Shortcuts saved.");
}
