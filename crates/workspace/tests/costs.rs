//! Step 6 of `05ah` for the workspace components: what one change computes is counted and kept under a
//! bound, and does not grow with the data behind it.

mod common;

use common::Rig;
use lince_content::bus::Value;
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_workspace::edit::Tab;
use lince_workspace::keys::{self, CommandDef, Scope};
use lince_workspace::palette::FIELD_NAME;
use lince_workspace::{Env, Workspace, toolbar};

fn start(size: [f32; 2]) -> (Rig, Workspace, common::Seeded) {
    let mut rig = Rig::new(size);
    let ws = Workspace::install(rig.w(), Env::default());
    let items = rig.seed(&ws);
    rig.d.attach();
    rig.pump();
    (rig, ws, items)
}

/// Computations `act` runs, from rest to rest.
fn cost(rig: &mut Rig, act: impl FnOnce(&mut Rig)) -> u64 {
    rig.pump();
    let r0 = rig.d.c.w.rt.stats.runs;
    act(rig);
    rig.pump();
    rig.d.c.w.rt.stats.runs - r0
}

/// One key typed into the palette over a catalogue of `n` Records, and one erased.
fn palette_key(n: u64) -> (u64, u64) {
    let (mut rig, ws, items) = start([1280.0, 800.0]);
    ws.open_palette(rig.w(), items.palette);
    rig.pump();
    let rows = (0..n)
        .map(|i| {
            common::row(
                i + 1,
                &[
                    ("slug", Value::Text(format!("rec{i:04}").into())),
                    ("head", Value::Text(format!("Record {i}").into())),
                    ("quantity", Value::Int(-1)),
                ],
            )
        })
        .collect();
    common::snapshot(&mut rig.d, 0x00C0_0000, 1, rows);
    rig.pump();
    rig.set_value(Role::TextInput, FIELD_NAME, "@rec0");
    let typed = cost(&mut rig, |rig| {
        rig.set_value(Role::TextInput, FIELD_NAME, "@rec00")
    });
    let erased = cost(&mut rig, |rig| {
        rig.set_value(Role::TextInput, FIELD_NAME, "@rec0")
    });
    (typed, erased)
}

/// Edit mode entered with the panel's rows kept, and left; a tab switched.
fn edit_mode() -> (u64, u64, u64) {
    let (mut rig, ws, _) = start([1280.0, 800.0]);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, toolbar::EDIT_ON);
    let enter = cost(&mut rig, |rig| rig.click(Role::Button, toolbar::EDIT_OFF));
    let tab = cost(&mut rig, |rig| {
        rig.click(Role::Button, Tab::Workspaces.name())
    });
    let leave = cost(&mut rig, |rig| rig.click(Role::Button, toolbar::EDIT_ON));
    assert!(!ws.edit_mode(&rig.d.c.w));
    (enter, leave, tab)
}

/// One key typed into the shortcut editor's search over `n` commands ("Command 1" to "Command 10").
fn shortcut_search(n: usize) -> u64 {
    let (mut rig, ws, _) = start([1280.0, 1600.0]);
    let table: Vec<CommandDef> = (0..n)
        .map(|i| CommandDef {
            id: format!("cmd.{i}").into(),
            name: format!("Command {i}").into(),
            scope: Scope::Desktop,
            default: keys::parse("Unbound").unwrap(),
            mouse: false,
        })
        .collect();
    let m = ws.model();
    rig.w().set(m.command_table, table);
    rig.pump();
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, Tab::Shortcuts.name());
    let search = "Search command names, scopes or key combinations";
    rig.set_value(Role::TextInput, search, "Command 1");
    cost(&mut rig, |rig| {
        rig.set_value(Role::TextInput, search, "Command 10")
    })
}

/// The deletion dialog asked for and cancelled; a tooltip shown and hidden.
fn dialogs() -> (u64, u64, u64, u64) {
    let (mut rig, ws, items) = start([1280.0, 800.0]);
    ws.request_delete(rig.w(), items.dialog, vec![900, 901]);
    rig.pump();
    rig.click(Role::Button, "Cancel");
    let ask = cost(&mut rig, |rig| {
        let ws = rig.ws.clone().unwrap();
        ws.request_delete(rig.w(), items.dialog, vec![900, 901]);
    });
    let cancel = cost(&mut rig, |rig| rig.click(Role::Button, "Cancel"));
    let n = rig.find(Role::Button, toolbar::EDIT_OFF);
    ws.tooltip(rig.w(), items.tooltip, Some((n, "Toggle edit mode", false)));
    ws.tooltip(rig.w(), items.tooltip, None);
    let show = cost(&mut rig, |rig| {
        let ws = rig.ws.clone().unwrap();
        ws.tooltip(rig.w(), items.tooltip, Some((n, "Toggle edit mode", false)));
    });
    let hide = cost(&mut rig, |rig| {
        let ws = rig.ws.clone().unwrap();
        ws.tooltip(rig.w(), items.tooltip, None);
    });
    (ask, cancel, show, hide)
}

#[test]
fn one_change_computes_a_bounded_amount_that_does_not_grow_with_the_data() {
    let ((t10, e10), (t1000, e1000)) = (palette_key(10), palette_key(1000));
    let (enter, leave, tab) = edit_mode();
    let (s1000, s10000) = (shortcut_search(1000), shortcut_search(10_000));
    let (ask, cancel, show, hide) = dialogs();
    eprintln!(
        "palette key {t10}/{e10} vs {t1000}/{e1000} (10 vs 1,000 Records); edit mode enter {enter}, leave {leave}, tab {tab}; shortcut search {s1000} vs {s10000}; delete ask {ask}, cancel {cancel}; tooltip show {show}, hide {hide}"
    );
    assert_eq!(
        (t10, e10),
        (t1000, e1000),
        "a palette key over 1,000 Records"
    );
    assert_eq!(s1000, s10000, "a search key over 10,000 commands");
    assert!(t10 <= 18 && e10 <= 18, "a palette key: {t10}, {e10}");
    assert!(
        enter <= 6 && leave <= 6,
        "edit mode entered ({enter}) and left ({leave}) with the panel's rows kept"
    );
    assert!(tab <= 17, "a tab switched: {tab}");
    assert!(
        s1000 <= 40,
        "a search key: {s1000} (one per row in view, and a few)"
    );
    assert!(
        ask <= 2 && cancel <= 2 && show <= 2 && hide <= 2,
        "the deletion dialog ({ask}, {cancel}), a tooltip ({show}, {hide})"
    );
}
