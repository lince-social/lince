//! The edit panel and the toolbar through the test protocol on the stage double (parity EM, CC).
//! The Program's part (seeding the default elements) and the Stage's (covering the usable
//! rectangle, showing the panel exactly while edit mode is on) are played by the rig (`common`).

mod common;

use common::Rig;
use lince_tools_workspace::edit::{self, Tab};
use lince_content::vocab::CameraOp;
use lince_tools_workspace::model::{Op, PlacedItem, Setting, StoreGroup, StoreKind, TrashRow, WorkspaceRow};
use lince_tools_workspace::{toolbar, Env, Workspace};
use lince_content::harness::Wait;
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use std::sync::Arc;

/// A rig over an output of `size` with a 40 px bar at the top, the tools installed and the default
/// elements seeded.
fn start(size: [f32; 2], scale: f32) -> (Rig, Workspace, common::Seeded) {
    let mut rig = Rig::new(size);
    rig.scale = scale;
    let ws = Workspace::install(rig.w(), Env::default());
    let items = rig.seed(&ws);
    rig.pump();
    rig.d.attach();
    rig.pump();
    (rig, ws, items)
}

/// Applies the tools' operations to the model, as the Program does.
fn program(rig: &mut Rig, ws: &Workspace) -> Vec<Op> {
    let m = ws.model();
    let ops = m.take_ops();
    for op in &ops {
        match op {
            Op::Set(s) => {
                let mut v = m.settings_now(&rig.d.c.w);
                match s {
                    Setting::AlwaysControls(b) => v.always_controls = *b,
                    Setting::Physics(b) => v.physics = *b,
                    Setting::Tiling(b) => v.tiling = *b,
                    Setting::Inspect(k, b) => v.inspect[lince_tools_workspace::model::Inspect::ALL.iter().position(|x| x == k).unwrap()] = *b,
                    Setting::ShaderEffects(b) => v.shader_effects = *b,
                    Setting::ReducedMotion(b) => v.reduced_motion = *b,
                    Setting::ShadowRadius(r) => v.shadow_radius = *r,
                    Setting::BlurRadius(r) => v.blur_radius = *r,
                    Setting::FadeMs(f) => v.fade_ms = *f,
                    Setting::ConfirmItems(b) => v.confirm_items = *b,
                    Setting::ConfirmRecords(b) => v.confirm_records = *b,
                    Setting::RetentionDays(d) => v.retention_days = *d,
                }
                rig.w().set(m.settings, v);
            }
            Op::RenameWorkspace { id, name } => {
                let mut rows = rig.w().peek(m.workspaces).unwrap();
                if let Some(r) = rows.iter_mut().find(|r| r.id == *id) {
                    r.name = name.clone();
                }
                rig.w().set(m.workspaces, rows);
            }
            Op::SwitchWorkspace(id) => {
                let mut rows = rig.w().peek(m.workspaces).unwrap();
                for r in rows.iter_mut() {
                    r.active = r.id == *id;
                }
                rig.w().set(m.workspaces, rows);
            }
            Op::SetSpatial { workspace, spatial } => {
                let mut s = rig.w().peek(m.spatial).unwrap();
                s.insert(*workspace, *spatial);
                rig.w().set(m.spatial, s);
            }
            Op::TrashWorkspace(id) => {
                let mut rows = rig.w().peek(m.workspaces).unwrap();
                let gone: Vec<WorkspaceRow> = rows.iter().filter(|r| r.id == *id).cloned().collect();
                rows.retain(|r| r.id != *id);
                if !rows.iter().any(|r| r.active) {
                    rows[0].active = true;
                }
                rig.w().set(m.workspaces, rows);
                let mut t = rig.w().peek(m.trash).unwrap();
                t.extend(gone.into_iter().map(|r| TrashRow { id: r.id, name: r.name, days_left: 10 }));
                rig.w().set(m.trash, t);
            }
            _ => {}
        }
    }
    rig.pump();
    ops
}

fn rect(rig: &Rig, role: Role, name: &str) -> [f32; 4] {
    let n = rig.find(role, name);
    rig.d.node_rect(n).unwrap_or_else(|| panic!("{name:?} has no box"))
}

#[test]
fn edit_panel_usable_bounds() {
    // The owner's requirement `edit-panel-geometry` (`05am` §6, parity EM31, EM97): two viewports,
    // 360 × 640 at scale 1 and 1,000 × 1,200 at scale 1.25, with 40 px of bar at the top.
    for (size, scale) in [([360.0f32, 640.0f32], 1.0f32), ([1000.0, 1200.0], 1.25)] {
        let (mut rig, ws, _items) = start(size, scale);
        if scale == 1.0 {
            // On the narrow viewport, Edit is entered by clicking its control, found by its name.
            rig.click(Role::Button, toolbar::EDIT_OFF);
        } else {
            // A binding (Alt+E) sets the Stage's flag.
            rig.w().set_edit_mode(true);
            rig.pump();
        }
        assert!(ws.edit_mode(&rig.d.c.w), "edit mode is on at {size:?}");
        rig.wait(Wait::Visible(Role::Group, "Edit panel".into()));
        let panel = rect(&rig, Role::Group, "Edit panel");
        let toggle = rect(&rig, Role::Button, toolbar::EDIT_ON);
        // Flush against the left edge of the usable rectangle, from its top.
        assert!(panel[0].abs() < 0.1 && (panel[1] - 40.0).abs() < 0.1, "panel inset {panel:?} at {size:?}");
        // Its bottom `edit::GAP` above the top of the workspace controls (the old panel's 64 px
        // from the bottom).
        assert!((panel[1] + panel[3] - (toggle[1] - edit::GAP)).abs() < 0.1, "panel {panel:?} does not fill the usable height above {toggle:?}");
        // 420 px wide, or the viewport's width where that is narrower.
        assert!((panel[2] - 420.0f32.min(size[0])).abs() < 0.1, "panel width {panel:?}");
        // Inside the viewport and above the controls.
        assert!(panel[0] + panel[2] <= size[0] + 0.1 && panel[1] + panel[3] <= toggle[1], "{panel:?}");
        // The controls stay visible and usable: the toggle is shown, readable, and closes edit mode.
        let t = rig.find(Role::Button, toolbar::EDIT_ON);
        // The old paintbrush icon button: shown, its name the mode's.
        assert!(rig.d.visible(t));
        let general = rig.find(Role::Button, "General");
        assert!(rig.d.visible(general), "the General tab's icon button shows");
        rig.click(Role::Button, toolbar::EDIT_ON);
        assert!(!ws.edit_mode(&rig.d.c.w));
        rig.wait(Wait::Visible(Role::Button, toolbar::EDIT_OFF.into()));
        assert!(!rig.shown(_items.panel), "the panel goes with edit mode, at once");
    }
}

#[test]
fn em_opening_gives_the_keyboard_to_the_tab_and_closing_to_the_toggle() {
    // EM9, EM10, EM39 (changed: General first), EM6.
    let (mut rig, ws, _) = start([1280.0, 800.0], 1.0);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(rig.focused_is(Role::Button, "General"), "focus on the General tab");
    assert!(rig.has(Role::Label, "Always show controls: Off") || rig.has(Role::Button, "Always show controls: Off"));
    rig.click(Role::Button, "Close edit mode");
    assert!(!ws.edit_mode(&rig.d.c.w));
    assert!(rig.focused_is(Role::Button, toolbar::EDIT_OFF), "focus back on the Edit toggle");
    // Reopened: the page last shown.
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Licenses and credits");
    rig.click(Role::Button, toolbar::EDIT_ON);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert_eq!(Some(rig.d.c.w.peek(ws.panel_state().tab)), Some(Some(Tab::Licenses)));
    assert!(rig.focused_is(Role::Button, "Licenses and credits"));
}

#[test]
fn credit_disclosures_announce_and_keep_their_own_expansion() {
    use lince_tools_workspace::model::Licence;

    let (mut rig, ws, _) = start([1280.0, 1200.0], 1.0);
    let entries = ["First library", "Second library"].map(|name| Licence {
        name: Arc::from(name),
        author: Arc::from("Author"),
        text: Arc::from("Terms"),
    });
    rig.w().set(ws.model().licences, Vec::from(entries));
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Licenses and credits");
    let first = rig.find(Role::Button, "First library");
    let second = rig.find(Role::Button, "Second library");
    assert_eq!(rig.d.c.w.rows.semantics[&first].expanded, Some(false));
    rig.click_node(first);
    rig.click_node(second);
    rig.click_node(first);
    assert_eq!(rig.d.c.w.rows.semantics[&first].expanded, Some(false));
    assert_eq!(rig.d.c.w.rows.semantics[&second].expanded, Some(true));
}

#[test]
fn em_the_general_tabs_settings_follow_the_model_and_ask_the_program() {
    let (mut rig, ws, _) = start([1280.0, 1600.0], 1.0);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    for (off, on) in [("Always show controls: Off", "Always show controls: On"), ("Physics: On", "Physics: Off"), ("Tiling off", "Tiling on"), ("Click: off", "Click: on"), ("Hidden: off", "Hidden: on"), ("Shader effects: On", "Shader effects: Off"), ("Shader reduced motion: Off", "Shader reduced motion: On"), ("Canvas items: ask", "Canvas items: do not ask"), ("Records: ask", "Records: do not ask")] {
        rig.click(Role::Button, off);
        let ops = program(&mut rig, &ws);
        assert!(matches!(ops.as_slice(), [Op::Set(_)]), "{off}: {ops:?}");
        assert!(rig.has(Role::Button, on), "{on}");
    }
    // A saving deletion setting disables both and says so (EM49).
    let m = ws.model();
    let mut s = m.settings_now(&rig.d.c.w);
    s.saving_deletion = true;
    rig.w().set(m.settings, s);
    rig.pump();
    assert_eq!(rig.value(Role::Label, "Deletion confirmation status"), "Saving settings…");
    rig.click(Role::Button, "Canvas items: do not ask");
    assert!(program(&mut rig, &ws).is_empty(), "disabled while saving");
    // The appearance fields: Enter applies, a bad value keeps the old one and says why, Escape
    // restores (EM46).
    let name = "Shadow radius (0–32 logical units)";
    rig.set_value(Role::TextInput, name, "40");
    let f = rig.find(Role::TextInput, name);
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(rig.value(Role::Label, &format!("{name} error")), "Enter a finite radius from 0 to 32.");
    assert!(program(&mut rig, &ws).is_empty());
    rig.press(keysym::ESCAPE);
    assert_eq!(rig.value(Role::TextInput, name), "12");
    rig.set_value(Role::TextInput, name, "20");
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(program(&mut rig, &ws), [Op::Set(Setting::ShadowRadius(20.0))]);
    // With an item selected (EM47): the Stage's selection, as the panel hears it.
    assert!(rig.has(Role::Label, edit::NOTHING_SELECTED));
    rig.select(&[77]);
    rig.click(Role::Button, "Edit native component");
    assert_eq!(program(&mut rig, &ws), [Op::EditComponent(77)]);
}

#[test]
fn em_the_panel_lists_the_selection_and_deletes_it_through_the_stage() {
    // `05al` §2 (the edit panel reads the selection), CF1–CF2 (the shared request), CF10. The
    // General tab's selection section is below its settings: a tall output shows it.
    let (mut rig, ws, items) = start([1280.0, 1600.0], 1.0);
    let m = ws.model();
    let placed = (0..8).map(|k| PlacedItem { item: 100 + k, name: format!("Todo {k}").into(), size: [320.0, 240.0], has_text: false }).collect();
    rig.w().set(m.placed, placed);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(!rig.has(Role::Button, edit::DELETE_SELECTION), "nothing to delete");
    rig.select(&[103, 101]);
    assert_eq!(rig.value(Role::Label, "Selection count"), "2 selected");
    assert!(rig.has(Role::ListItem, "Todo 3") && rig.has(Role::ListItem, "Todo 1"));
    assert!(!rig.has(Role::Button, "Edit native component"), "one item's actions need one item");
    // Eight selected: six named, then how many more.
    rig.select(&(100..108).collect::<Vec<_>>());
    assert_eq!(rig.value(Role::Label, "Selection count"), "8 selected");
    assert!(rig.has(Role::Label, "and 2 more"));
    // Delete runs the Stage's command, which gathers the selection and asks (the rig plays it).
    rig.select(&[103, 101]);
    rig.click(Role::Button, edit::DELETE_SELECTION);
    assert_eq!(rig.commands, [lince_content::vocab::command::DELETE_SELECTION]);
    assert!(rig.shown(items.dialog), "the deletion dialog asks");
    rig.click(Role::Button, "Delete");
    assert_eq!(program(&mut rig, &ws), [Op::DeleteItems(vec![103, 101])]);
    // Cleared: the panel says so again.
    rig.select(&[]);
    assert!(rig.has(Role::Label, edit::NOTHING_SELECTED));
    // The store's Remove asks the same dialog (CF2).
    rig.click(Role::Button, "Sand store");
    rig.click(Role::Button, "Remove Todo 3");
    assert!(rig.shown(items.dialog));
    rig.click(Role::Button, "Delete");
    // The store asked for its gallery when it first showed.
    assert_eq!(program(&mut rig, &ws), [Op::OpenGallery, Op::DeleteItems(vec![103])]);
}

#[test]
fn em_workspaces_create_rename_remove_trash_and_restore() {
    // EM50–EM56, CF22–CF27.
    let (mut rig, ws, _) = start([1280.0, 900.0], 1.0);
    let m = ws.model();
    let rows = vec![WorkspaceRow { id: 1, number: Some(1), name: "Home".into(), active: true }, WorkspaceRow { id: 2, number: Some(2), name: "Lab".into(), active: false }];
    rig.w().set(m.workspaces, rows);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Workspaces");
    assert_eq!(rig.value(Role::TextInput, "Workspace name"), "Home");
    rig.click(Role::Button, "New workspace");
    assert_eq!(program(&mut rig, &ws), [Op::CreateWorkspace]);
    // Typing renames at once; a blank name is not applied.
    let f = rig.find(Role::TextInput, "Workspace name");
    rig.focus(f);
    rig.text(" Base");
    assert_eq!(program(&mut rig, &ws), [Op::RenameWorkspace { id: 1, name: "Home Base".into() }]);
    // The field keeps its caret and focus while the list follows the rename.
    assert!(rig.focused_is(Role::TextInput, "Workspace name"));
    rig.set_value(Role::TextInput, "Workspace name", "   ");
    assert!(program(&mut rig, &ws).is_empty());
    // Another workspace: its button switches to it.
    rig.click(Role::Button, "Lab");
    assert_eq!(program(&mut rig, &ws), [Op::SwitchWorkspace(2)]);
    assert_eq!(rig.value(Role::TextInput, "Workspace name"), "Lab");
    // Removing asks first, with the retention.
    rig.click(Role::Button, "Remove Lab");
    assert!(rig.has(Role::Label, "Remove Lab? It and its Sands will stay in Trash for 10 days."));
    rig.click(Role::Button, "Keep workspace");
    assert!(!rig.has(Role::Label, "Remove Lab? It and its Sands will stay in Trash for 10 days."));
    rig.click(Role::Button, "Remove Lab");
    rig.click(Role::Button, "Move workspace to Trash");
    assert_eq!(program(&mut rig, &ws), [Op::TrashWorkspace(2)]);
    assert!(rig.has(Role::Label, "Lab · 10 days left"));
    assert!(!rig.has(Role::Button, "Remove   "), "one workspace left: no removal");
    rig.click(Role::Button, "Restore Lab");
    assert_eq!(program(&mut rig, &ws), [Op::RestoreWorkspace(2)]);
    // The retention: 1–365 days.
    assert_eq!(rig.value(Role::Label, "Trash"), "Trash · kept for 10 days");
    rig.click(Role::Button, "Keep 1 day more");
    assert_eq!(program(&mut rig, &ws), [Op::Set(Setting::RetentionDays(11))]);
    let mut s = m.settings_now(&rig.d.c.w);
    s.retention_days = 1;
    rig.w().set(m.settings, s);
    rig.pump();
    assert!(!rig.has(Role::Button, "Keep 1 day less"));
}

#[test]
fn em_the_store_filters_adds_and_keeps_its_filter_across_tabs() {
    // EM68–EM72; EM40 (changed: what was typed stays when the tab is chosen again).
    let (mut rig, ws, _) = start([1280.0, 900.0], 1.0);
    let m = ws.model();
    let kind = |k: &str, name: &str, d: &str, g| StoreKind { kind: k.into(), name: name.into(), description: d.into(), size: [248.0, 184.0], group: g };
    rig.w().set(m.store, vec![kind("square", "Square", "An empty square.", StoreGroup::Sands), kind("todo", "Todo", "Tasks from the focus queue.", StoreGroup::Sands), kind("kanban", "Kanban", "Columns over a Protein.", StoreGroup::Castles)]);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Sand store");
    assert!(rig.has(Role::Label, "Sands") && rig.has(Role::Label, "Castles"));
    rig.set_value(Role::TextInput, "Filter Sand store", "  TASK ");
    assert!(rig.has(Role::Button, "Todo") && !rig.has(Role::Button, "Square"));
    assert!(!rig.has(Role::Label, "Castles"), "a group with no match hides its heading");
    // What is typed stays when another tab is shown and this one again.
    rig.click(Role::Button, "General");
    rig.click(Role::Button, "Sand store");
    assert_eq!(rig.value(Role::TextInput, "Filter Sand store"), "  TASK ");
    assert!(!rig.has(Role::Button, "Square"));
    // An entry pressed places it; the store stays open with its filter cleared (the old store's).
    rig.click(Role::Button, "Todo");
    // The store asked once for its gallery (the miniatures), the first time it showed.
    assert_eq!(program(&mut rig, &ws), [Op::OpenGallery, Op::AddItem { kind: "todo".into() }]);
    assert_eq!(rig.value(Role::TextInput, "Filter Sand store"), "");
    assert!(rig.has(Role::Button, "Square"));
    // Once the Program made it, each row with a copy there shows it live in its 68 × 60
    // miniature, keyed by the kind's place in the catalogue; a kind without one shows none.
    assert!(rig.previews.is_empty());
    let gallery = lince_tools_workspace::model::Gallery { workspace: 7, parts: vec![("square".into(), [-124.0, -92.0, 248.0, 184.0]), ("todo".into(), [15_740.0, -270.0, 520.0, 540.0])] };
    rig.w().set(m.gallery, Some(gallery));
    rig.pump();
    let shown: Vec<(u32, [f32; 2], u8)> = rig.previews.iter().map(|(&(_, key), &(_, rect, _, ws))| (key, [rect[2], rect[3]], ws)).collect();
    assert_eq!(shown, [(0, [68.0, 60.0], 7), (1, [68.0, 60.0], 7)]);
    assert!(m.take_ops().is_empty(), "the gallery is asked for once");
    // Filtered: the rows that went take their previews with them.
    rig.set_value(Role::TextInput, "Filter Sand store", "Todo");
    rig.pump();
    assert_eq!(rig.previews.keys().map(|k| k.1).collect::<Vec<_>>(), [1]);
    assert_eq!(edit::cut("A very long store item name", edit::NAME_CHARS), "A very long store item…");
}

#[test]
fn em_every_control_is_reachable_on_a_narrow_viewport() {
    // `edit-panel-geometry`: "with all controls reachable on narrow viewports".
    let (mut rig, _ws, _) = start([360.0, 640.0], 1.0);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    // Every tab is on screen.
    for t in Tab::ALL {
        let n = rig.find(Role::Button, t.name());
        assert!(rig.d.visible(n), "tab {t:?}");
    }
    // The page scrolls to its last control.
    let last = rig.find(Role::Button, "Records: ask");
    let panel = rect(&rig, Role::Group, "Edit panel");
    let before = rig.d.node_rect(last).unwrap();
    assert!(before[1] > panel[1] + panel[3], "the page is taller than the panel");
    for _ in 0..60 {
        rig.d.wheel([panel[0] + 100.0, panel[1] + panel[3] - 40.0], 48.0);
        rig.pump();
    }
    assert!(rig.d.visible(last), "scrolled into view");
    rig.click(Role::Button, "Records: ask");
}

#[test]
fn cc_the_toolbar_asks_the_stage_for_its_camera_actions() {
    // CC14–CC17.
    let (mut rig, ws, _) = start([1280.0, 800.0], 1.0);
    for name in ["Recenter", "Bring Sands here", "Zoom out", "Zoom in", "Reset zoom to 100%"] {
        rig.click(Role::Button, name);
    }
    assert_eq!(rig.camera, [CameraOp::Recenter, CameraOp::BringHere, CameraOp::Zoom(1.0 / 1.2), CameraOp::Zoom(1.2), CameraOp::ResetZoom]);
    // The Stage reports the zoom of each workspace's canvas; the toolbar shows its own (CC17).
    rig.d.send(lince_wire::UiEvent::CanvasZoom { workspace: 3, output: 0, zoom: 2.0 });
    rig.d.send(lince_wire::UiEvent::CanvasZoom { workspace: 0, output: 0, zoom: 0.05 });
    rig.pump();
    assert_eq!(rig.text_of(rig.find(Role::Button, "Reset zoom to 100%")), "5.0%");
    rig.click(Role::Button, "Tiling off");
    assert_eq!(program(&mut rig, &ws), [Op::Set(Setting::Tiling(true))]);
    assert!(rig.has(Role::Button, "Tiling on"));
    let _ = Arc::<str>::from("");
}

/// Flat and 3D from the interface (the shape agreed with the Program): the toolbar's View control
/// and the General page's entry both ask the Program to turn the workspace they belong to, show
/// its mode as the Program sets it, and only navigate.
#[test]
fn cc_the_view_turns_the_workspace_flat_or_3d_from_the_toolbar_and_the_general_page() {
    let (mut rig, ws, _) = start([1280.0, 1600.0], 1.0);
    let m = ws.model();
    let tooltip = |rig: &Rig, n| rig.d.c.w.rows.handlers.get(&n).and_then(|h| h.tooltip.clone());
    let flags = |rig: &mut Rig, name: &str| {
        let n = rig.find(Role::Button, name);
        let r = rig.d.node_rect(n).expect("laid out");
        rig.d.hit([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]).map(|h| h.4).expect("its region")
    };
    // The old "2D / 3D" control: the same caption and name in either view, its tooltip saying
    // what a press does.
    let view = rig.find(Role::Button, toolbar::VIEW);
    assert_eq!(rig.text_of(view), toolbar::VIEW);
    assert_eq!(tooltip(&rig, view).as_deref(), Some(toolbar::VIEW_TIP));
    assert_ne!(flags(&mut rig, toolbar::VIEW) & lince_wire::hit_flags::NAVIGATE, 0, "it navigates");
    // A press asks the Program to turn its own workspace, whatever another one shows.
    rig.w().set(m.spatial, [(3u8, true)].into_iter().collect());
    rig.pump();
    rig.click(Role::Button, toolbar::VIEW);
    assert_eq!(m.take_ops(), [Op::SetSpatial { workspace: 0, spatial: true }]);
    rig.pump();
    rig.click(Role::Button, toolbar::VIEW);
    assert_eq!(program(&mut rig, &ws), [Op::SetSpatial { workspace: 0, spatial: true }]);
    let view = rig.find(Role::Button, toolbar::VIEW);
    assert_eq!(rig.text_of(view), toolbar::VIEW, "the caption stays in 3D");
    // The General page shows the mode and turns it back.
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(rig.has(Role::Button, edit::VIEW_3D));
    assert_ne!(flags(&mut rig, edit::VIEW_3D) & lince_wire::hit_flags::NAVIGATE, 0, "it navigates");
    rig.click(Role::Button, edit::VIEW_3D);
    assert_eq!(program(&mut rig, &ws), [Op::SetSpatial { workspace: 0, spatial: false }]);
    assert!(rig.has(Role::Button, edit::VIEW_FLAT) && rig.has(Role::Button, toolbar::VIEW), "the page follows");
    // The Program turning it from elsewhere (its commands `view.spatial`, `view.flat`).
    rig.w().set(m.spatial, [(0u8, true), (3, true)].into_iter().collect());
    rig.pump();
    assert!(rig.has(Role::Button, edit::VIEW_3D) && rig.has(Role::Button, toolbar::VIEW));
    assert!(m.take_ops().is_empty());
}

#[test]
fn em_delete_in_edit_mode_deletes_the_selection_unless_a_field_has_the_keyboard() {
    // EM9 gives the panel the keyboard in edit mode, so the Stage's own Delete binding (which acts
    // only while no element has the keyboard) never fires there: the panel's controls run the
    // Stage's DELETE_SELECTION themselves (EL-38).
    use lince_content::vocab::{command::DELETE_SELECTION, Mods};
    let (mut rig, ws, items) = start([1280.0, 1600.0], 1.0);
    rig.select(&[103, 101]);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(rig.focused_is(Role::Button, "General"), "the panel holds the keyboard");
    rig.press(keysym::DELETE);
    assert_eq!(rig.commands, [DELETE_SELECTION]);
    assert!(rig.shown(items.dialog), "the deletion dialog asks");
    rig.click(Role::Button, "Delete");
    assert_eq!(program(&mut rig, &ws), [Op::DeleteItems(vec![103, 101])]);
    // Another chord is not Delete; the keypad's Delete with Num Lock on is.
    let general = rig.find(Role::Button, "General");
    rig.focus(general);
    rig.key(keysym::DELETE, Mods(Mods::CTRL));
    assert_eq!(rig.commands.len(), 1, "Ctrl+Delete is another chord");
    rig.key(edit::KP_DELETE, Mods(Mods::NUM_LOCK));
    assert_eq!(rig.commands.len(), 2);
    rig.click(Role::Button, "Cancel");
    // A control of a page built later has the panel's keys too.
    rig.click(Role::Button, "Workspaces");
    let tab = rig.find(Role::Button, "Workspaces");
    rig.focus(tab);
    rig.press(keysym::DELETE);
    assert_eq!(rig.commands.len(), 3);
    rig.click(Role::Button, "Cancel");
    // With nothing in the panel focused (Escape gave the focus up) the panel still takes Delete.
    let tab = rig.find(Role::Button, "Workspaces");
    rig.focus(tab);
    rig.press(keysym::ESCAPE);
    assert_eq!(rig.focused(), None);
    rig.press(keysym::DELETE);
    assert_eq!(rig.commands.len(), 4);
    rig.click(Role::Button, "Cancel");
    // In a text field Delete is the field's: it deletes the character after the caret.
    rig.click(Role::Button, "General");
    let name = "Shadow radius (0–32 logical units)";
    let f = rig.find(Role::TextInput, name);
    rig.focus(f);
    rig.press(keysym::HOME);
    rig.press(keysym::DELETE);
    assert_eq!(rig.commands.len(), 4, "a field keeps its Delete");
    assert_eq!(rig.value(Role::TextInput, name), "2");
}

#[test]
fn sk_a_key_the_stage_gives_the_capturing_editor_is_its_candidate() {
    // SK29–SK32 on the real path: while capturing, the Stage gives the panel every key
    // (`CaptureKeys`) and the panel's keys make it the candidate, Mod written as Mod; Delete is a
    // candidate then, not a deletion.
    use lince_content::vocab::Mods;
    use lince_tools_workspace::keys::{self, CommandDef, Scope};
    let (mut rig, ws, items) = start([1280.0, 1600.0], 1.0);
    let def = |id: &str, name: &str, d: &str| CommandDef { id: id.into(), name: name.into(), scope: Scope::Desktop, default: keys::parse(d).unwrap(), mouse: false };
    rig.w().set(ws.model().command_table, vec![def("focus.left", "Focus the item on the left", "Mod+H"), def("focus.down", "Focus the item below", "Mod+J")]);
    rig.select(&[103]);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, Tab::Shortcuts.name());
    rig.click(Role::Button, "Change Focus the item on the left: Mod+H");
    assert_eq!(rig.capture, [items.panel]);
    rig.key(0x79, Mods(Mods::SUPER));
    assert!(rig.has(Role::Label, "Focus the item on the left: Mod+Y"), "Super+y while Mod is Super");
    rig.key(keysym::DELETE, Mods(Mods::SUPER));
    assert!(rig.has(Role::Label, "Focus the item on the left: Mod+Delete"));
    assert!(rig.commands.is_empty(), "no deletion while capturing");
    // Enter on the focused combination button validates the candidate rather than pressing it.
    rig.key(0x6b, Mods(Mods::SUPER));
    assert!(rig.has(Role::Label, "Focus the item on the left: Mod+K"));
    rig.press(keysym::RETURN);
    assert!(rig.capture.is_empty(), "Enter validated the candidate");
    assert!(rig.has(Role::Button, "Change Focus the item on the left: Mod+K"));
    rig.click(Role::Button, "Change Focus the item on the left: Mod+K");
    rig.press(keysym::ESCAPE);
    assert!(rig.capture.is_empty(), "plain Escape cancels the capture");
}

#[test]
fn cc_on_a_narrow_output_the_toolbar_scrolls_its_controls_sideways() {
    // The toolbar's box is kept inside the usable rectangle (a 400 px output): the Edit toggle
    // stays, the controls after it are one row that scrolls sideways (the old toolbar's), so every
    // control is there, the last ones past the output's edge until the row scrolls.
    let (rig, _ws, _) = start([400.0, 700.0], 1.0);
    for name in [toolbar::EDIT_OFF, toolbar::FOCUS, "Tiling off", toolbar::VIEW, "Recenter", "Zoom out", toolbar::RESET_ZOOM, "Zoom in"] {
        assert!(rig.has(Role::Button, name), "{name}");
    }
    let edit = rect(&rig, Role::Button, toolbar::EDIT_OFF);
    assert!(edit[0] + edit[2] <= 400.0, "the Edit toggle at {edit:?}");
    let zoom_in = rect(&rig, Role::Button, "Zoom in");
    assert!(zoom_in[0] + zoom_in[2] > 400.0, "Zoom in past the edge at {zoom_in:?}");
    assert!(!rig.has(Role::Button, "More controls"), "no popup of the rest");
    // Scrolled into reach by the wheel, it zooms: `null_stage::on_a_narrow_output_the_toolbar_scrolls_its_controls_sideways`.
}

/// Program windows in the selection (stage DS-48), under main's one-off for Content: the panel
/// lists them by title after the items, and deleting the selection asks about both, removing the
/// items through the Program and closing the windows through the Stage.
#[test]
fn em_the_panel_lists_selected_windows_and_the_dialog_closes_them() {
    let (mut rig, ws, items) = start([1280.0, 1600.0], 1.0);
    let m = ws.model();
    rig.w().set(m.placed, vec![PlacedItem { item: 103, name: "Todo 3".into(), size: [320.0, 240.0], has_text: false }]);
    rig.w().set(m.windows, vec![(11, "Firefox".into()), (12, "Terminal".into())]);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.select_with(&[103], &[12, 11]);
    assert_eq!(rig.value(Role::Label, "Selection count"), "3 selected");
    assert!(rig.has(Role::ListItem, "Todo 3") && rig.has(Role::ListItem, "Terminal") && rig.has(Role::ListItem, "Firefox"));
    // Windows alone are a selection too.
    rig.select_with(&[], &[11]);
    assert_eq!(rig.value(Role::Label, "Selection count"), "1 selected");
    rig.select_with(&[103], &[12, 11]);
    rig.click(Role::Button, edit::DELETE_SELECTION);
    assert!(rig.shown(items.dialog), "the deletion dialog asks");
    assert_eq!(rig.value(Role::Label, "Delete question"), "Delete 1 canvas item(s) and close 2 window(s)?");
    assert_eq!(rig.value(Role::Label, "Windows to close"), "Windows to close: Terminal, Firefox. A program may ask to save first.");
    assert!(rig.closed_windows.is_empty(), "nothing closed before Delete");
    rig.click(Role::Button, "Delete");
    assert_eq!(program(&mut rig, &ws), [Op::DeleteItems(vec![103])]);
    assert_eq!(rig.closed_windows, vec![12, 11], "the windows' programs are asked to close");
    // Windows only, with "Canvas items: do not ask": closed at once, nothing for the Program.
    let mut s = m.settings_now(&rig.d.c.w);
    s.confirm_items = false;
    rig.w().set(m.settings, s);
    rig.closed_windows.clear();
    ws.request_delete_all(rig.w(), items.dialog, Vec::new(), vec![11]);
    rig.pump();
    assert!(!rig.shown(items.dialog));
    assert!(program(&mut rig, &ws).is_empty());
    assert_eq!(rig.closed_windows, vec![11]);
}

/// Group, Ungroup and Detach run the Stage's commands (stage DS-50), under main's one-off for
/// Content; a refusal's reason shows in the panel until the selection changes.
#[test]
fn em_the_information_tab_hosts_the_page_another_tool_builds() {
    // The Information tab's page is another tool crate's (Records' IF), built through the key the
    // Program installs (`lince_tool_hosts::InformationPage`); the panel depends on no tool crate
    // (EL-57).
    use std::cell::Cell;
    use std::rc::Rc;
    let (mut rig, ws, _items) = start([1000.0, 900.0], 1.0);
    rig.w().set_edit_mode(true);
    rig.pump();
    // With no page installed the tab shows its heading only.
    rig.click(Role::Button, "Information");
    assert_eq!(Some(rig.d.c.w.peek(ws.panel_state().tab)), Some(Some(Tab::Information)));
    assert!(rig.has(Role::Label, "Information"));
    assert!(!rig.has(Role::Label, "Version 1.2.3"));
    rig.click(Role::Button, "General");
    // Installed: the page's rows are the provider's, under the heading, inside the panel.
    let built = Rc::new(Cell::new(0u32));
    let pressed = Rc::new(Cell::new(0u32));
    let (b, p) = (built.clone(), pressed.clone());
    rig.w().set_ext(Rc::new(lince_tool_hosts::InformationPage(Rc::new(move |w: &mut lince_content::world::World, page| {
        b.set(b.get() + 1);
        lince_controls::look::label(w, page, 14.0, lince_controls::look::INK, "Version 1.2.3");
        let p = p.clone();
        lince_controls::look::button(w, page, "Check for updates", move |_w| p.set(p.get() + 1));
    }))));
    rig.click(Role::Button, "Information");
    assert_eq!(built.get(), 1);
    let (heading, version, frame) = (rect(&rig, Role::Label, "Information"), rect(&rig, Role::Label, "Version 1.2.3"), rect(&rig, Role::Group, "Edit panel"));
    assert!(heading[1] + heading[3] <= version[1], "the page's rows come under its heading: {heading:?} {version:?}");
    assert!(version[0] >= frame[0] && version[0] + version[2] <= frame[0] + frame[2], "inside the panel's frame: {version:?} in {frame:?}");
    rig.click(Role::Button, "Check for updates");
    assert_eq!(pressed.get(), 1, "its controls take presses like the panel's own");
    // Another tab: its rows go. Back: it is built again (a page is built when its tab is chosen).
    rig.click(Role::Button, "General");
    assert!(!rig.has(Role::Label, "Version 1.2.3"));
    rig.click(Role::Button, "Information");
    assert_eq!(built.get(), 2);
    assert!(rig.has(Role::Button, "Check for updates"));
}

#[test]
fn em_the_general_page_hosts_inspections_toggles_and_the_influence_report() {
    // EM45, EM48 with EL-57: Inspection's five toggles and the influence report are another tool
    // crate's parts of the General page (Records' IN1, IR1), built through the keys the Program
    // installs; each is given the Stage workspace of the panel. Not installed, the panel shows its
    // own toggles over the Program's settings and the report's line for no subject.
    use std::cell::RefCell;
    use std::rc::Rc;
    let (mut rig, ws, _items) = start([1000.0, 1200.0], 1.0);
    rig.w().set_edit_mode(true);
    rig.pump();
    // Not installed: the panel's own five toggles ask the Program; the section says its line.
    for kind in lince_tools_workspace::model::Inspect::ALL {
        assert!(rig.has(Role::Button, &format!("{}: off", kind.label())), "{}", kind.label());
    }
    rig.click(Role::Button, "Hover: off");
    assert_eq!(program(&mut rig, &ws), vec![Op::Set(Setting::Inspect(lince_tools_workspace::model::Inspect::Hover, true))]);
    assert!(rig.has(Role::Button, "Hover: on"));
    assert!(rig.has(Role::Label, edit::INFLUENCE) && rig.has(Role::Label, edit::NO_SUBJECT));
    // Installed: the provider's rows, each for the panel's workspace (0 here).
    let asked: Rc<RefCell<Vec<(&'static str, u8)>>> = Rc::default();
    let (a, b) = (asked.clone(), asked.clone());
    rig.w().set_ext(Rc::new(lince_tool_hosts::InspectionToggles(Rc::new(move |w: &mut lince_content::world::World, row, workspace| {
        a.borrow_mut().push(("toggles", workspace));
        let m = a.clone();
        lince_controls::look::button(w, row, "Click: off (Inspection)", move |_w| m.borrow_mut().push(("pressed", workspace)));
    }))));
    rig.w().set_ext(Rc::new(lince_tool_hosts::InfluenceReport(Rc::new(move |w: &mut lince_content::world::World, section, workspace| {
        b.borrow_mut().push(("report", workspace));
        lince_controls::look::paragraph(w, section, 14.0, lince_controls::look::INK, "Inspected Sand");
        lince_controls::look::button(w, section, "Pause workspace rules", |_w| {});
    }))));
    // The page is built when its tab is chosen: another tab and back.
    rig.click(Role::Button, "Workspaces");
    rig.click(Role::Button, "General");
    assert_eq!(*asked.borrow(), [("toggles", 0), ("report", 0)], "each built once, in the page's order, for the panel's workspace");
    assert!(!rig.has(Role::Button, "Hover: on") && !rig.has(Role::Button, "Click: off"), "the panel's own toggles gave way");
    assert!(!rig.has(Role::Label, edit::NO_SUBJECT));
    // The toggles sit where the panel's were, between the view entry and the shader settings; the
    // report under the panel's heading and note, before the deletion confirmation (IR1).
    let y = |rig: &Rig, role, name: &str| rect(rig, role, name)[1];
    assert!(y(&rig, Role::Button, edit::VIEW_FLAT) < y(&rig, Role::Button, "Click: off (Inspection)"));
    assert!(y(&rig, Role::Button, "Click: off (Inspection)") < y(&rig, Role::Button, "Shader effects: On"));
    assert!(y(&rig, Role::Label, edit::INFLUENCE) < y(&rig, Role::Label, "Inspected Sand"));
    assert!(y(&rig, Role::Button, "Pause workspace rules") < y(&rig, Role::Label, "Deletion confirmation"));
    // Their controls take presses like the panel's own, and ask the Program nothing.
    rig.click(Role::Button, "Click: off (Inspection)");
    assert_eq!(asked.borrow().last(), Some(&("pressed", 0)));
    assert!(program(&mut rig, &ws).is_empty());
}

#[test]
fn em_group_buttons_run_the_stages_commands_and_say_why_one_was_refused() {
    use lince_content::vocab::command;
    let (mut rig, _ws, _items) = start([1280.0, 1600.0], 1.0);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.select(&[101, 102]);
    rig.commands.clear();
    rig.click(Role::Button, edit::GROUP);
    rig.click(Role::Button, edit::UNGROUP);
    rig.click(Role::Button, edit::DETACH);
    assert_eq!(rig.commands, [command::GROUP, command::UNGROUP, command::DETACH]);
    rig.d.send(lince_wire::UiEvent::CommandRefused { command: command::GROUP, reason: "Select at least two items to group them.".into() });
    rig.pump();
    assert_eq!(rig.value(Role::Label, "Group refused"), "Select at least two items to group them.");
    rig.select(&[101]);
    assert_eq!(rig.value(Role::Label, "Group refused"), "", "a new selection clears it");
}

/// The tab row's second line (Areas of influence, Licenses and credits) shows while a tab is
/// pointed at; once the pointer leaves, the row collapses to one line and those tabs' glyphs are
/// clipped away with it, never drawn over the page's heading under the row.
#[test]
fn em_the_collapsed_tab_rows_hidden_glyphs_draw_nothing() {
    let (mut rig, _ws, _) = start([1280.0, 800.0], 1.0);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    let general = rig.find(Role::Button, "General");
    let item = rig.d.c.w.rows.item[general as usize];
    // The keyboard off the tabs: a focused tab keeps the row open too.
    rig.w().set_focus(None);
    rig.pump();
    let hover = |rig: &mut Rig, on: bool| {
        let bind_gen = rig.d.c.w.rows.ver[general as usize];
        rig.d.send(lince_wire::UiEvent::Hover { item, node: lince_wire::NodeRef(general), bind_gen, on });
        rig.pump();
        rig.pump();
    };
    // Whether each second-line tab's glyph draws at its middle.
    let glyphs_show = |rig: &Rig| -> Vec<bool> {
        ["Areas of influence", "Licenses and credits"]
            .iter()
            .map(|name| {
                let b = rig.find(Role::Button, name);
                let glyph = rig.d.c.w.rows.children(b).next().expect("a glyph");
                let slot = rig.d.c.w.rows.inner[glyph as usize];
                let prims = rig.d.prims(item);
                let (p, o) = prims.iter().find(|(p, _)| p.node == slot && p.kind_bits() == lince_wire::Kind::Image as u32).expect("the glyph's picture");
                rig.d.clip_shows(item, p.clip, [o[0] + p.a[0] + p.a[2] * 0.5, o[1] + p.a[1] + p.a[3] * 0.5])
            })
            .collect()
    };
    assert_eq!(glyphs_show(&rig), [false, false], "at rest: one line");
    hover(&mut rig, true);
    assert_eq!(glyphs_show(&rig), [true, true], "pointed at: the second line shows");
    hover(&mut rig, false);
    assert_eq!(glyphs_show(&rig), [false, false], "left: its glyphs are clipped away");
    hover(&mut rig, true);
    hover(&mut rig, false);
    assert_eq!(glyphs_show(&rig), [false, false], "and again");
}

/// The toolbar's Focus control says "Unfocus" while anything holds the keyboard and "Focus"
/// otherwise, as the old focus control did, following what the Stage says.
#[test]
fn cc_the_focus_control_says_unfocus_while_the_keyboard_is_held() {
    let (mut rig, _ws, _) = start([1280.0, 800.0], 1.0);
    let focus = rig.find(Role::Button, toolbar::FOCUS);
    assert_eq!(rig.text_of(focus), "Focus");
    rig.d.send(lince_wire::UiEvent::KeyboardHeld { on: true });
    rig.pump();
    assert_eq!(rig.text_of(focus), "Unfocus");
    rig.d.send(lince_wire::UiEvent::KeyboardHeld { on: false });
    rig.pump();
    assert_eq!(rig.text_of(focus), "Focus");
}
