mod common;

use common::Rig;
use lince_content::harness::Wait;
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_content::vocab::CameraOp;
use lince_content::world::Location;
use lince_workspace::edit::{self, Tab};
use lince_workspace::model::{
    Op, PlacedItem, Setting, StoreGroup, StoreKind, TrashRow, WorkspaceRow,
};
use lince_workspace::{Env, Workspace, toolbar};
use std::sync::Arc;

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
                    Setting::Inspect(k, b) => {
                        v.inspect[lince_workspace::model::Inspect::ALL
                            .iter()
                            .position(|x| x == k)
                            .unwrap()] = *b
                    }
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
            Op::MoveWorkspace { id, target } => {
                let mut rows = rig.w().peek(m.workspaces).unwrap();
                let from = rows.iter().position(|r| r.id == *id).unwrap();
                let to = rows.iter().position(|r| r.id == *target).unwrap();
                let moved = rows.remove(from);
                rows.insert(to, moved);
                for (i, row) in rows.iter_mut().enumerate() {
                    row.number = Some(i as u32 + 1);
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
                let gone: Vec<WorkspaceRow> =
                    rows.iter().filter(|r| r.id == *id).cloned().collect();
                rows.retain(|r| r.id != *id);
                if !rows.iter().any(|r| r.active) {
                    rows[0].active = true;
                }
                rig.w().set(m.workspaces, rows);
                let mut t = rig.w().peek(m.trash).unwrap();
                t.extend(gone.into_iter().map(|r| TrashRow {
                    id: r.id,
                    name: r.name,
                    days_left: 10,
                }));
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
    rig.d
        .node_rect(n)
        .unwrap_or_else(|| panic!("{name:?} has no box"))
}

#[test]
fn edit_panel_usable_bounds() {
    for (size, scale) in [([360.0f32, 640.0f32], 1.0f32), ([1000.0, 1200.0], 1.25)] {
        let (mut rig, ws, _items) = start(size, scale);
        if scale == 1.0 {
            rig.click(Role::Button, toolbar::EDIT_OFF);
        } else {
            rig.w().set_edit_mode(true);
            rig.pump();
        }
        assert!(ws.edit_mode(&rig.d.c.w), "edit mode is on at {size:?}");
        rig.wait(Wait::Visible(Role::Group, "Edit panel".into()));
        let panel = rect(&rig, Role::Group, "Edit panel");
        let toggle = rect(&rig, Role::Button, toolbar::EDIT_ON);
        assert!(
            panel[0].abs() < 0.1 && (panel[1] - 40.0).abs() < 0.1,
            "panel inset {panel:?} at {size:?}"
        );
        assert!(
            (panel[1] + panel[3] - (toggle[1] - edit::GAP)).abs() < 0.1,
            "panel {panel:?} does not fill the usable height above {toggle:?}"
        );
        assert!(
            (panel[2] - 420.0f32.min(size[0])).abs() < 0.1,
            "panel width {panel:?}"
        );
        assert!(
            panel[0] + panel[2] <= size[0] + 0.1 && panel[1] + panel[3] <= toggle[1],
            "{panel:?}"
        );
        let t = rig.find(Role::Button, toolbar::EDIT_ON);
        assert!(rig.d.visible(t));
        let general = rig.find(Role::Button, "General");
        assert!(
            rig.d.visible(general),
            "the General tab's icon button shows"
        );
        rig.click(Role::Button, toolbar::EDIT_ON);
        assert!(!ws.edit_mode(&rig.d.c.w));
        rig.wait(Wait::Visible(Role::Button, toolbar::EDIT_OFF.into()));
        assert!(
            !rig.shown(_items.panel),
            "the panel goes with edit mode, at once"
        );
    }
}

#[test]
fn customization_unlocks_only_this_edit_session_and_keeps_the_entry_controls() {
    let (mut rig, ws, items) = start([1280.0, 900.0], 1.0);
    let model = ws.model();
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Customization");
    rig.click(Role::Button, edit::UNLOCK_CONTROLS);
    assert_eq!(rig.w().peek(model.editing_controls), Some(Some(0)));
    ws.ask_delete(rig.w(), vec![items.toolbar, items.panel, items.corner]);
    rig.pump();
    assert!(!rig.shown(items.dialog));
    assert!(model.take_ops().is_empty());
    rig.click(Role::Button, edit::LOCK_CONTROLS);
    assert_eq!(rig.w().peek(model.editing_controls), Some(None));
    rig.click(Role::Button, edit::UNLOCK_CONTROLS);
    rig.click(Role::Button, toolbar::EDIT_ON);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(rig.has(Role::Button, edit::UNLOCK_CONTROLS));
    assert_eq!(rig.w().peek(model.editing_controls), Some(None));
}

#[test]
fn toolbar_buttons_are_compact_with_light_edges_only_on_the_strip() {
    use lince_controls::look;
    use lince_controls::theme::Token;

    let (mut rig, _, _) = start([1280., 800.], 1.);
    let edge = look::mixed(Token::Surface, Token::Ink, 8);
    for (name, width) in [
        (toolbar::EDIT_OFF, 36.0),
        (toolbar::FOCUS, 72.0),
        (toolbar::VIEW, 54.0),
        ("Zoom in", 36.0),
        (toolbar::RESET_ZOOM, 57.6),
    ] {
        let n = rig.find(Role::Button, name);
        let [_, _, w, h] = rig.d.node_rect(n).unwrap();
        assert!(
            (w - width).abs() < 0.1 && (h - 36.).abs() < 0.1,
            "{name} {w}×{h}"
        );
        let world = &rig.d.c.w;
        let v = world.styles.v_src(world.rows.vstyle[n as usize]);
        assert_eq!(v.border_colour, edge, "{name}");
        assert_eq!(v.fill, look::CONTROL_FILL);
    }
    rig.click(Role::Button, toolbar::EDIT_OFF);
    let general = rig.find(Role::Button, "General");
    let world = &rig.d.c.w;
    let v = world.styles.v_src(world.rows.vstyle[general as usize]);
    assert_ne!(v.border_colour, edge);
}

#[test]
fn detaching_the_toolbar_buttons_preserves_the_original_edit_action() {
    use lince_content::vocab::{Lod, command};
    use lince_workspace::Kind;

    let (mut rig, ws, items) = start([1280.0, 900.0], 1.0);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Customization");
    rig.click(Role::Button, edit::UNLOCK_CONTROLS);
    rig.click(Role::Button, "Ungroup toolbar buttons");
    assert!(rig.commands.contains(&command::UNGROUP));
    let focus = lince_controls::screen::next_item();
    ws.declare(
        rig.w(),
        focus,
        Kind::ToolbarButton(toolbar::Control::Focus),
        "Focus",
        0,
    );
    rig.d.place(focus, [600.0, 400.0], [88.0, 48.0], Lod::Live);
    rig.pump();
    assert!(rig.has(Role::Button, "Regroup toolbar buttons"));
    let button = rig.find(Role::Button, toolbar::FOCUS);
    assert_eq!(rig.w().rows.item[button as usize], focus);
    assert!(!rig.has(Role::Button, toolbar::RESET_ZOOM));
    let edit = rig.find(Role::Button, toolbar::EDIT_ON);
    assert_eq!(rig.w().rows.item[edit as usize], items.toolbar);
    rig.click(Role::Button, toolbar::EDIT_ON);
    assert!(!ws.edit_mode(&rig.d.c.w));
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(ws.edit_mode(&rig.d.c.w));
    ws.close(rig.w(), focus);
    rig.pump();
    assert!(rig.has(Role::Button, toolbar::RESET_ZOOM));
}

#[test]
fn em_opening_gives_the_keyboard_to_the_tab_and_closing_to_the_toggle() {
    let (mut rig, ws, _) = start([1280.0, 800.0], 1.0);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(
        rig.focused_is(Role::Button, "General"),
        "focus on the General tab"
    );
    assert!(
        rig.has(Role::Label, "Always show controls: Off")
            || rig.has(Role::Button, "Always show controls: Off")
    );
    rig.click(Role::Button, "Close edit mode");
    assert!(!ws.edit_mode(&rig.d.c.w));
    assert!(
        rig.focused_is(Role::Button, toolbar::EDIT_OFF),
        "focus back on the Edit toggle"
    );
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Licenses and credits");
    rig.click(Role::Button, toolbar::EDIT_ON);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    let panel = ws.panel_state(rig.w());
    assert_eq!(rig.w().peek(panel.tab), Some(Tab::Licenses));
    assert!(rig.focused_is(Role::Button, "Licenses and credits"));
}

#[test]
fn selecting_the_default_controls_for_direct_edits_leaves_the_panel_clear() {
    use lince_workspace::item::{ItemControls, bar};

    let (mut rig, ws, items) = start([1280.0, 720.0], 1.0);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Customization");
    rig.click(Role::Button, edit::UNLOCK_CONTROLS);
    let controls = rig.w().ext::<ItemControls>().unwrap();
    for item in [items.panel, items.toolbar] {
        rig.select(&[item]);
        assert_eq!(controls.bar.item.get(), None);
        assert!(!controls.controls.is_shown());
        assert!(rig.has(Role::Button, "Close edit mode"));
    }
    rig.select_with(&[], &[3]);
    let full = controls.bar.item.get().unwrap();
    assert_ne!(full, items.panel);
    assert_ne!(full, items.toolbar);
    assert_eq!(rig.d.items[&full].size, bar::SIZE);
    assert!(
        rig.window_pins
            .iter()
            .any(|&(id, window, ..)| id == full && window == 3)
    );
    rig.select(&[items.panel]);
    assert_eq!(controls.bar.item.get(), None);
    assert!(!controls.controls.is_shown());
    rig.click(Role::Button, "Close edit mode");
    assert!(!ws.edit_mode(&rig.d.c.w));
}

#[test]
fn the_sand_palette_opens_customization_for_its_own_sand() {
    use lince_content::world::World;
    use lince_controls::theme::{self, Token, TokenValue};
    use lince_workspace::customization::{self, Scope};
    use lince_workspace::item::bar::CUSTOMIZE;
    use std::rc::Rc;

    let (mut rig, ws, _) = start([1280.0, 800.0], 1.0);
    for (item, title, x) in [(101, "First Square", 550.0), (102, "Second Square", 800.0)] {
        rig.item(
            item,
            title,
            [x, 300.0],
            [150.0, 120.0],
            Rc::new(|_: &mut World, _, _| {}),
        );
    }
    let background = "Sand background color, hex value";
    let section = "Workspace, canvas and interface";
    let themes = theme::themes(rig.w());
    let customization = customization::state(rig.w());
    let original = themes.resolve(None, Token::SandBackground).0;
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.select(&[101]);
    rig.click(Role::Button, CUSTOMIZE);
    let panel = ws.panel_state(rig.w());
    assert_eq!(rig.w().peek(panel.tab), Some(Tab::Customization));
    assert!(rig.d.visible(rig.find(Role::TextInput, background)));
    rig.set_value(Role::TextInput, background, "#4A90E2");

    rig.select(&[102]);
    rig.click(Role::Button, CUSTOMIZE);
    assert_eq!(rig.w().peek(customization.scope), Some(Scope::Item(102)));
    assert_eq!(
        themes.resolve(Some(101), Token::SandBackground).0,
        TokenValue::Color([74, 144, 226, 255])
    );
    assert_eq!(themes.resolve(None, Token::SandBackground).0, original);
    assert_eq!(rig.value(Role::TextInput, background), original.display());
    rig.click(Role::Button, section);
    assert!(!rig.has(Role::TextInput, background));
    rig.click(Role::Button, CUSTOMIZE);
    assert!(rig.d.visible(rig.find(Role::TextInput, background)));
}

#[test]
fn credit_disclosures_announce_and_keep_their_own_expansion() {
    use lince_workspace::model::Licence;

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
    for (off, on) in [
        ("Always show controls: Off", "Always show controls: On"),
        ("Physics: On", "Physics: Off"),
        ("Tiling off", "Tiling on"),
        ("Click: off", "Click: on"),
        ("Hidden: off", "Hidden: on"),
        ("Shader effects: On", "Shader effects: Off"),
        ("Shader reduced motion: Off", "Shader reduced motion: On"),
        ("Canvas items: ask", "Canvas items: do not ask"),
        ("Records: ask", "Records: do not ask"),
    ] {
        rig.click(Role::Button, off);
        let ops = program(&mut rig, &ws);
        assert!(matches!(ops.as_slice(), [Op::Set(_)]), "{off}: {ops:?}");
        assert!(rig.has(Role::Button, on), "{on}");
    }
    let m = ws.model();
    let mut s = m.settings_now(&rig.d.c.w);
    s.saving_deletion = true;
    rig.w().set(m.settings, s);
    rig.pump();
    assert_eq!(
        rig.value(Role::Label, "Deletion confirmation status"),
        "Saving settings…"
    );
    rig.click(Role::Button, "Canvas items: do not ask");
    assert!(program(&mut rig, &ws).is_empty(), "disabled while saving");
    let name = "Shadow radius (0–32 logical units)";
    rig.set_value(Role::TextInput, name, "40");
    let f = rig.find(Role::TextInput, name);
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(
        rig.value(Role::Label, &format!("{name} error")),
        "Enter a finite radius from 0 to 32."
    );
    assert!(program(&mut rig, &ws).is_empty());
    rig.press(keysym::ESCAPE);
    assert_eq!(rig.value(Role::TextInput, name), "12");
    rig.set_value(Role::TextInput, name, "20");
    rig.focus(f);
    rig.press(keysym::RETURN);
    assert_eq!(
        program(&mut rig, &ws),
        [Op::Set(Setting::ShadowRadius(20.0))]
    );
    assert!(rig.has(Role::Label, edit::NOTHING_SELECTED));
    rig.select(&[77]);
    rig.click(Role::Button, "Edit native component");
    assert_eq!(program(&mut rig, &ws), [Op::EditComponent(77)]);
}

#[test]
fn each_workspace_keeps_its_own_edit_toggle_and_panel_tab() {
    use lince_wire::UiEvent;
    use lince_workspace::Kind;

    let (mut rig, ws, items) = start([1600., 900.], 1.);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Sand store");
    let first = ws.panel_state(rig.w());
    rig.d.send(UiEvent::WorkspaceActive {
        output: 1,
        workspace: 7,
    });
    rig.item(
        102,
        "Second toolbar",
        [850., 600.],
        toolbar::SIZE,
        ws.builder_in(Kind::Toolbar, 7),
    );
    assert!(!ws.edit_mode(rig.w()));
    assert!(rig.w().is_editing(0));
    assert!(rig.shown(items.panel));
    assert_eq!(rig.find_all(Role::Button, toolbar::EDIT_OFF).len(), 1);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(ws.edit_mode(rig.w()));
    assert_eq!(rig.find_all(Role::Button, toolbar::EDIT_ON).len(), 2);
    let second = ws.panel_state(rig.w());
    assert_eq!(rig.w().peek(second.tab), Some(Tab::General));
    rig.w().set(second.tab, Tab::Workspaces);
    rig.w().set_edit_mode(false);
    rig.pump();
    assert!(!ws.edit_mode(rig.w()));
    assert!(rig.shown(items.panel));
    rig.d.send(UiEvent::WorkspaceActive {
        output: 0,
        workspace: 0,
    });
    rig.pump();
    assert!(ws.edit_mode(rig.w()));
    assert_eq!(rig.w().peek(first.tab), Some(Tab::Store));
    assert!(rig.has(Role::TextInput, "Filter Sand store"));
}

#[test]
fn em_area_interiors_are_edit_targets_only_in_edit_mode() {
    use lince_content::world::BodyHit;
    use lince_workspace::areas::{Areas, Outline, Spec, view};

    let (mut rig, _, _) = start([1280.0, 900.0], 1.0);
    let areas = Areas::of(rig.w());
    let entry = areas.insert(rig.w(), 102, 0, Spec::new(Outline::Square));
    rig.item(
        102,
        "Area",
        [800.0, 200.0],
        [320.0, 240.0],
        view::area(areas.clone(), entry),
    );
    let other = areas.insert(rig.w(), 103, 7, Spec::new(Outline::Square));
    rig.item(
        103,
        "Other area",
        [800.0, 500.0],
        [320.0, 240.0],
        view::area(areas, other),
    );
    assert_eq!(rig.w().items[&102].body, BodyHit::Band(view::BAND));
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert_eq!(rig.w().items[&102].body, BodyHit::Whole);
    assert_eq!(rig.w().items[&103].body, BodyHit::Band(view::BAND));
    rig.click(Role::Button, toolbar::EDIT_ON);
    assert_eq!(rig.w().items[&102].body, BodyHit::Band(view::BAND));
}

#[test]
fn em_castle_controls_and_delete_follow_the_selected_workspace() {
    use lince_wire::UiEvent;
    use lince_workspace::areas::{Areas, Outline, Spec};
    use lince_workspace::item::ItemControls;

    let (mut rig, ws, items) = start([1280.0, 900.0], 1.0);
    let m = ws.model();
    let areas = Areas::of(rig.w());
    areas.insert(rig.w(), 102, 7, Spec::new(Outline::Square));
    let castle = PlacedItem {
        item: 103,
        name: "Fiote".into(),
        size: [880.0, 660.0],
        has_text: false,
    };
    rig.w().set(m.shown, [(0, 0), (1, 7)].into_iter().collect());
    rig.w().set(m.placed, [(7, vec![castle])].into());
    rig.click(Role::Button, toolbar::EDIT_OFF);
    let selection = vec![103, 102];
    rig.d.send(UiEvent::Selection {
        items: selection.clone(),
        windows: Vec::new(),
        workspace: Some(7),
    });
    rig.pump();
    let controls = rig.w().ext::<ItemControls>().unwrap();
    assert!(controls.bar.item.get().is_none());
    rig.d.send(UiEvent::Mode {
        workspace: 7,
        edit: true,
    });
    rig.pump();
    let actions = controls.bar.item.get().unwrap();
    let panel = controls.controls.item.get().unwrap();
    assert!(rig.declares.contains(&(actions, 7)));
    assert!(rig.declares.contains(&(panel, 7)));
    rig.d.send(UiEvent::DeleteRequest {
        items: selection.clone(),
        windows: Vec::new(),
    });
    rig.pump();
    assert!(!rig.shown(items.dialog));
    assert!(rig.modal.is_empty());
    assert_eq!(m.take_ops(), [Op::DeleteItems(selection.clone())]);
    ws.forget_controls(rig.w(), &selection);
    rig.pump();
    assert!(!controls.controls.is_shown());
    assert!(controls.bar.item.get().is_none());
    assert!(!rig.w().items.contains_key(&panel));
    assert!(!rig.w().items.contains_key(&actions));
}

#[test]
fn em_the_panel_lists_the_selection_and_deletes_it_through_the_stage() {
    let (mut rig, ws, items) = start([1280.0, 1600.0], 1.0);
    let m = ws.model();
    let placed = (0..8)
        .map(|k| PlacedItem {
            item: 100 + k,
            name: format!("Todo {k}").into(),
            size: [320.0, 240.0],
            has_text: false,
        })
        .collect();
    rig.w().set(m.placed, [(0, placed)].into());
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(
        !rig.has(Role::Button, edit::DELETE_SELECTION),
        "nothing to delete"
    );
    rig.select(&[103, 101]);
    assert_eq!(rig.value(Role::Label, "Selection count"), "2 selected");
    assert!(rig.has(Role::ListItem, "Todo 3") && rig.has(Role::ListItem, "Todo 1"));
    let selection = rect(&rig, Role::Label, "Selection count");
    let settings = rect(&rig, Role::Button, "Save workspace now");
    assert!(selection[1] < settings[1]);
    assert!(
        !rig.has(Role::Button, "Edit native component"),
        "one item's actions need one item"
    );
    rig.select(&(100..108).collect::<Vec<_>>());
    assert_eq!(rig.value(Role::Label, "Selection count"), "8 selected");
    assert!(rig.has(Role::Label, "and 2 more"));
    rig.select(&[103, 101]);
    rig.click(Role::Button, edit::DELETE_SELECTION);
    assert_eq!(
        rig.commands,
        [lince_content::vocab::command::DELETE_SELECTION]
    );
    assert!(!rig.shown(items.dialog));
    assert_eq!(program(&mut rig, &ws), [Op::DeleteItems(vec![103, 101])]);
    rig.select(&[]);
    assert!(rig.has(Role::Label, edit::NOTHING_SELECTED));
    rig.click(Role::Button, "Sand store");
    rig.click(Role::Button, "Remove Todo 3");
    assert!(!rig.shown(items.dialog));
    assert_eq!(
        program(&mut rig, &ws),
        [Op::OpenGallery, Op::DeleteItems(vec![103])]
    );
}

#[test]
fn em_show_in_the_store_targets_the_sand_on_the_panels_workspace() {
    use lince_content::vocab::{Placed, command};
    use lince_wire::UiEvent;

    let (mut rig, ws, _) = start([1280.0, 900.0], 1.0);
    let m = ws.model();
    let sand = |item, name: &str| PlacedItem {
        item,
        name: name.into(),
        size: [320.0, 240.0],
        has_text: false,
    };
    for (output, workspace) in [(0, 1), (1, 0)] {
        rig.d.send(UiEvent::WorkspaceShown { output, workspace });
    }
    rig.d.send(UiEvent::WorkspaceActive {
        output: 0,
        workspace: 1,
    });
    rig.pump();
    assert_eq!(rig.w().location.output, 0);
    assert_eq!(rig.w().location.workspace, 1);
    rig.w().set(
        m.placed,
        [
            (1, vec![sand(101, "Primary")]),
            (0, vec![sand(103, "Fiote")]),
        ]
        .into(),
    );
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Sand store");
    assert!(!rig.has(Role::Button, "Show Primary"));
    assert!(rig.has(Role::Button, "Show Fiote"));
    rig.d.send(UiEvent::WorkspaceActive {
        output: 1,
        workspace: 0,
    });
    rig.pump();
    assert_eq!(rig.w().location.output, 1);
    assert_eq!(rig.w().location.workspace, 0);
    assert_eq!(
        rig.w().with(m.shown, |shown| shown.get(&0).copied()),
        Some(1)
    );
    assert_eq!(m.placed_in(rig.w(), 1)[0].item, 101);
    assert!(!rig.has(Role::Button, "Show Primary"));
    rig.click(Role::Button, "Show Fiote");
    assert_eq!(rig.commands, [command::BRING_TO_FRONT]);
    assert_eq!(rig.activated, [Placed::Item(103)]);
}

#[test]
fn em_workspaces_create_rename_remove_trash_and_restore() {
    let (mut rig, ws, _) = start([1280.0, 900.0], 1.0);
    let m = ws.model();
    let rows = vec![
        WorkspaceRow {
            id: 1,
            stage: None,
            number: Some(1),
            name: "Home".into(),
            active: true,
        },
        WorkspaceRow {
            id: 2,
            stage: None,
            number: Some(2),
            name: "Lab".into(),
            active: false,
        },
    ];
    rig.w().set(m.workspaces, rows);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Workspaces");
    assert!(!rig.has(Role::TextInput, "Workspace name"));
    for name in ["Home", "Lab"] {
        let pencil = rect(&rig, Role::Button, &format!("Rename {name}"));
        let close = rect(&rig, Role::Button, &format!("Remove {name}"));
        assert_eq!(pencil[0] + pencil[2], close[0]);
        assert_eq!(pencil[1], close[1]);
    }
    rig.click(Role::Button, "New workspace");
    assert_eq!(program(&mut rig, &ws), [Op::CreateWorkspace]);
    rig.click(Role::Button, "Rename Home");
    assert!(rig.focused_is(Role::TextInput, "Workspace name"));
    assert_eq!(rig.value(Role::TextInput, "Workspace name"), "Home");
    rig.text(" Home Base ");
    assert!(program(&mut rig, &ws).is_empty());
    rig.press(keysym::RETURN);
    assert_eq!(
        program(&mut rig, &ws),
        [Op::RenameWorkspace {
            id: 1,
            name: "Home Base".into()
        }]
    );
    assert!(rig.has(Role::Button, "Rename Home Base"));
    assert!(rig.has(Role::Button, "Remove Home Base"));
    rig.click(Role::Button, "Rename Lab");
    assert!(rig.focused_is(Role::TextInput, "Workspace name"));
    assert_eq!(rig.value(Role::TextInput, "Workspace name"), "Lab");
    rig.text("Discard");
    rig.press(keysym::ESCAPE);
    assert!(program(&mut rig, &ws).is_empty());
    rig.click(Role::Button, "Rename Lab");
    rig.set_value(Role::TextInput, "Workspace name", "   ");
    rig.press(keysym::RETURN);
    assert!(program(&mut rig, &ws).is_empty());
    rig.click(Role::Button, "Lab");
    assert_eq!(program(&mut rig, &ws), [Op::SwitchWorkspace(2)]);
    assert!(rig.has(Role::Label, "Lab"));
    rig.click(Role::Button, "Remove Lab");
    assert!(rig.has(
        Role::Label,
        "Remove Lab? It and its Sands will stay in Trash for 10 days."
    ));
    rig.click(Role::Button, "Keep workspace");
    assert!(!rig.has(
        Role::Label,
        "Remove Lab? It and its Sands will stay in Trash for 10 days."
    ));
    rig.click(Role::Button, "Remove Lab");
    rig.click(Role::Button, "Move workspace to Trash");
    assert_eq!(program(&mut rig, &ws), [Op::TrashWorkspace(2)]);
    assert!(rig.has(Role::Label, "Lab · 10 days left"));
    assert!(!rig.has(Role::Button, "Remove Home Base"));
    rig.click(Role::Button, "Rename Home Base");
    rig.text("Home");
    rig.click(Role::Button, "Save Home Base");
    assert_eq!(
        program(&mut rig, &ws),
        [Op::RenameWorkspace {
            id: 1,
            name: "Home".into()
        }]
    );
    rig.click(Role::Button, "Restore Lab");
    assert_eq!(program(&mut rig, &ws), [Op::RestoreWorkspace(2)]);
    assert_eq!(rig.value(Role::Label, "Trash"), "Trash · kept for 10 days");
    rig.click(Role::Button, "Keep 1 day more");
    assert_eq!(
        program(&mut rig, &ws),
        [Op::Set(Setting::RetentionDays(11))]
    );
    let mut s = m.settings_now(&rig.d.c.w);
    s.retention_days = 1;
    rig.w().set(m.settings, s);
    rig.pump();
    assert!(!rig.has(Role::Button, "Keep 1 day less"));
}

#[test]
fn workspaces_rename_another_row_without_opening_it() {
    let (mut rig, ws) = workspace_list();
    rig.click(Role::Button, "Rename Lab");
    rig.text("Café");
    rig.click(Role::Button, "Save Lab");
    assert_eq!(
        program(&mut rig, &ws),
        [Op::RenameWorkspace {
            id: 7,
            name: "Café".into()
        }]
    );
    assert!(rig.has(Role::Button, "Café"));
    assert!(rig.has(Role::Button, "Remove Café"));
    assert!(rig.has(Role::Label, "Home"));
    assert!(!rig.has(Role::TextInput, "Workspace name"));
}

fn workspace_list() -> (Rig, Workspace) {
    let (mut rig, ws, _) = start([1280., 590.], 1.);
    let rows = [(4, "Home"), (7, "Lab"), (2, "Reading"), (9, "Notes")]
        .into_iter()
        .enumerate()
        .map(|(i, (id, name))| WorkspaceRow {
            id,
            stage: None,
            number: Some(i as u32 + 1),
            name: name.into(),
            active: i == 0,
        })
        .collect();
    rig.w().set(ws.model().workspaces, rows);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Workspaces");
    (rig, ws)
}

#[test]
fn workspaces_drag_the_whole_row_and_only_commit_on_release() {
    use lince_wire::{Mods, PointerKind, PointerSource, UiEvent, button};

    let (mut rig, ws) = workspace_list();
    let centre = |r: [f32; 4]| [r[0] + r[2] / 2., r[1] + r[3] / 2.];
    let row = |rig: &Rig, name: &str| rect(rig, Role::ListItem, name);
    let drag = |rig: &mut Rig, at: [f32; 2], y: f32, cancel: bool, name: &str| {
        let (item, node, bind_gen, press, _) = rig.d.hit(at).unwrap();
        let [x0, y0] = rig.d.items[&item].pos;
        let pointer = |rig: &mut Rig, kind, local| {
            rig.d.send(UiEvent::Pointer {
                seq: 0,
                source: PointerSource::Mouse,
                item,
                node,
                bind_gen,
                kind,
                local,
                mods: Mods(0),
                pen: None,
                time: 0,
            });
            rig.pump();
        };
        let button = button::LEFT;
        pointer(rig, PointerKind::Press { button, clicks: 1 }, press);
        let local = [at[0] - x0, y - y0];
        pointer(rig, PointerKind::Motion, local);
        assert!(ws.model().take_ops().is_empty());
        let moved = centre(row(rig, name))[1];
        assert!((moved - y).abs() < 1., "{name} at {moved}, expected {y}");
        let end = if cancel {
            PointerKind::Cancel
        } else {
            PointerKind::Release { button }
        };
        pointer(rig, end, local);
    };
    let home = centre(row(&rig, "Home"));
    assert!(rig.d.wheel(home, 32.));
    rig.pump();
    let lab = centre(rect(&rig, Role::Button, "Lab"));
    let bottom = centre(row(&rig, "Notes"))[1];
    let top = centre(row(&rig, "Home"))[1];
    assert!(top < home[1]);
    drag(&mut rig, lab, bottom, false, "Lab");
    assert_eq!(
        program(&mut rig, &ws),
        [Op::MoveWorkspace { id: 7, target: 9 }]
    );
    assert_eq!(centre(row(&rig, "Lab"))[1], bottom);
    assert!(rig.has(Role::Label, "Home"));

    let number = [row(&rig, "Home")[0] + 3., top];
    drag(&mut rig, number, bottom, true, "Home");
    assert!(program(&mut rig, &ws).is_empty());
    assert_eq!(centre(row(&rig, "Home"))[1], top);
    drag(&mut rig, number, bottom, false, "Home");
    assert_eq!(
        program(&mut rig, &ws),
        [Op::MoveWorkspace { id: 4, target: 7 }]
    );
    let close = centre(rect(&rig, Role::Button, "Remove Lab"));
    drag(&mut rig, close, top, false, "Lab");
    assert_eq!(
        program(&mut rig, &ws),
        [Op::MoveWorkspace { id: 7, target: 2 }]
    );
    assert!(!rig.has(Role::Button, "Move workspace to Trash"));
    let at = centre(rect(&rig, Role::Button, "Lab"));
    drag(&mut rig, [at[0], at[1] + 2.], top, false, "Lab");
    assert_eq!(program(&mut rig, &ws), [Op::SwitchWorkspace(7)]);
}

#[test]
fn the_general_tab_keeps_an_unsubmitted_radius_across_tab_changes() {
    let (mut rig, _, _) = start([1280., 820.], 1.);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    let label = "Shadow radius (0–32 logical units)";
    rig.set_value(Role::TextInput, label, "22");
    let field = rig.find(Role::TextInput, label);
    rig.click(Role::Button, "Sand store");
    assert!(!rig.has(Role::TextInput, label));
    rig.click(Role::Button, "General");
    assert_eq!(rig.find(Role::TextInput, label), field);
    assert_eq!(rig.value(Role::TextInput, label), "22");
}

#[test]
fn em_store_wheel_reaches_workspace_actions_and_returns_to_sands() {
    use lince_component_hosts::WorkspacePresets;
    use edit::PresetAction;
    use std::rc::Rc;
    let preview = "Preview Scale";
    let add = "Add Scale to my workspaces";
    let (mut rig, ws, _) = start([1024., 720.], 1.);
    rig.w().set_ext(Rc::new(WorkspacePresets(|w, root, _| {
        let working = w.signal(false);
        edit::preset_row(w, root, "Scale", "Explore the Universe", working, |w, action| {
            w.set_ext(Rc::new(action));
        });
    })));
    rig.w().set(
        ws.model().store,
        (0..16)
            .map(|i| StoreKind {
                kind: format!("sand-{i}").into(),
                name: format!("Sand {i}").into(),
                description: "A sample Sand".into(),
                size: [250., 180.],
                group: StoreGroup::Sands,
            })
            .collect(),
    );
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Sand store");
    let filter = rect(&rig, Role::TextInput, "Filter Sand store");
    let first = rig.find(Role::Button, "Sand 0");
    let last = rig.find(Role::Button, add);
    assert!(rig.d.visible(first) && !rig.d.visible(last));
    let [x, y, width, height] = rect(&rig, Role::Button, "Sand 0");
    let at = [x + width * 0.5, y + height * 0.5];
    for delta in [64., -64.] {
        for _ in 0..60 {
            rig.d.wheel(at, delta);
            rig.pump();
        }
        assert_eq!(rect(&rig, Role::TextInput, "Filter Sand store"), filter);
        assert_eq!(rig.d.visible(last), delta > 0.);
        assert_eq!(rig.d.visible(first), delta < 0.);
    }
    rig.click(Role::Button, "All sands");
    assert!(!rig.has(Role::Button, "Sand 0"));
    assert!(rig.d.visible(last));
    let label = rect(&rig, Role::Label, "Scale");
    let eye = rect(&rig, Role::Button, preview);
    let copy = rect(&rig, Role::Button, add);
    assert!(label[0] + label[2] <= eye[0] && eye[0] + eye[2] <= copy[0]);
    assert_eq!(eye[1], copy[1]);
    assert!(label[1] >= eye[1] && label[1] + label[3] <= eye[1] + eye[3]);
    for (button, action) in [(preview, PresetAction::Preview), (add, PresetAction::Add)] {
        rig.click(Role::Button, button);
        assert_eq!(rig.w().ext::<PresetAction>().as_deref(), Some(&action));
    }
    rig.click(Role::Button, "All workspaces");
    assert!(!rig.has(Role::Button, preview) && !rig.has(Role::Button, add));
    rig.click(Role::Button, "All workspaces");
    assert!(rig.has(Role::Button, preview) && rig.has(Role::Button, add));
    assert!(!rig.has(Role::Button, "Sand 0"));
    rig.click(Role::Button, "All sands");
    assert!(rig.has(Role::Button, "Sand 0"));
}

#[test]
fn em_the_store_filters_adds_and_keeps_its_filter_across_tabs() {
    let (mut rig, ws, _) = start([1280.0, 900.0], 1.0);
    let m = ws.model();
    let kind = |k: &str, name: &str, d: &str, g| StoreKind {
        kind: k.into(),
        name: name.into(),
        description: d.into(),
        size: [248.0, 184.0],
        group: g,
    };
    rig.w().set(
        m.store,
        vec![
            kind("square", "Square", "An empty square.", StoreGroup::Sands),
            kind(
                "todo",
                "Todo",
                "Tasks from the focus queue.",
                StoreGroup::Sands,
            ),
            kind(
                "kanban",
                "Kanban",
                "Columns over a Protein.",
                StoreGroup::Castles,
            ),
        ],
    );
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, "Sand store");
    assert!(rig.has(Role::Label, "Sands") && rig.has(Role::Label, "Castles"));
    assert!(!rig.has(Role::Label, "Filter"));
    rig.set_value(Role::TextInput, "Filter Sand store", "  TASK ");
    assert!(rig.has(Role::Button, "Todo") && !rig.has(Role::Button, "Square"));
    assert!(
        !rig.has(Role::Label, "Castles"),
        "a group with no match hides its heading"
    );
    rig.click(Role::Button, "General");
    rig.click(Role::Button, "Sand store");
    assert_eq!(rig.value(Role::TextInput, "Filter Sand store"), "  TASK ");
    assert!(!rig.has(Role::Button, "Square"));
    rig.click(Role::Button, "Todo");
    m.push(Op::AddItem { kind: "square".into() });
    assert_eq!(
        m.take_routed_ops(),
        [
            (Op::OpenGallery, None),
            (Op::AddItem { kind: "todo".into() }, Some(Location::default())),
            (Op::AddItem { kind: "square".into() }, None),
        ]
    );
    rig.pump();
    assert_eq!(rig.value(Role::TextInput, "Filter Sand store"), "");
    assert!(rig.has(Role::Button, "Square"));
    assert!(rig.previews.is_empty());
    let gallery = lince_workspace::model::Gallery {
        workspace: 7,
        parts: vec![
            ("square".into(), [-124.0, -92.0, 248.0, 184.0]),
            ("todo".into(), [15_740.0, -270.0, 520.0, 540.0]),
        ],
    };
    rig.w().set(m.gallery, Some(gallery));
    rig.pump();
    let shown: Vec<(u32, [f32; 2], u8)> = rig
        .previews
        .iter()
        .map(|(&(_, key), &(_, rect, _, ws))| (key, [rect[2], rect[3]], ws))
        .collect();
    assert_eq!(shown, [(0, [68.0, 60.0], 7), (1, [68.0, 60.0], 7)]);
    assert!(m.take_ops().is_empty(), "the gallery is asked for once");
    for tab in Tab::ALL.into_iter().filter(|t| *t != Tab::Store) {
        rig.click(Role::Button, tab.name());
        assert!(rig.previews.is_empty(), "no store previews over {tab:?}");
        rig.click(Role::Button, Tab::Store.name());
        assert_eq!(rig.previews.len(), 2, "previews return after {tab:?}");
    }
    rig.set_value(Role::TextInput, "Filter Sand store", "Todo");
    rig.pump();
    assert_eq!(rig.previews.keys().map(|k| k.1).collect::<Vec<_>>(), [1]);
    assert_eq!(
        edit::cut("A very long store item name", edit::NAME_CHARS),
        "A very long store item…"
    );
}

#[test]
fn em_save_now_stays_inside_the_panel_and_reports_the_current_workspace_file() {
    let name = "Save workspace now";
    for size in [[360., 640.], [1600., 900.]] {
        let (mut rig, ws, _) = start(size, 1.);
        let m = ws.model();
        rig.click(Role::Button, toolbar::EDIT_OFF);
        let panel = rect(&rig, Role::Group, "Edit panel");
        let reload = rig.find(Role::Button, name);
        for path in [format!("/scratch/{}/Workspace.lingua", "folder/".repeat(25)), "next.lingua".into()] {
            let mut settings = m.settings_now(&rig.d.c.w);
            settings.settings_path = path.clone().into();
            rig.w().set(m.settings, settings);
            rig.pump();
            let [x, y, w, h] = rect(&rig, Role::Button, name);
            assert!(rig.d.visible(reload));
            assert!(x >= panel[0] && x + w <= panel[0] + panel[2]);
            assert!(y >= panel[1] && y + h <= panel[1] + panel[3]);
            assert_eq!(rig.text_of(reload), name);
            let rows = &rig.d.c.w.rows;
            assert_eq!(rows.semantics[&reload].value.as_deref(), Some(path.as_str()));
            assert_eq!(
                rows.handlers[&reload].tooltip.as_deref(),
                Some(format!("Synchronize workspace changes with {path}").as_str())
            );
        }
        rig.click_node(reload);
        assert_eq!(program(&mut rig, &ws), [Op::SaveWorkspaceNow]);
    }
}

#[test]
fn em_every_control_is_reachable_on_a_narrow_viewport() {
    let (mut rig, _ws, _) = start([360.0, 640.0], 1.0);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    for t in Tab::ALL {
        let n = rig.find(Role::Button, t.name());
        assert!(rig.d.visible(n), "tab {t:?}");
    }
    let last = rig.find(Role::Button, "Records: ask");
    let panel = rect(&rig, Role::Group, "Edit panel");
    let before = rig.d.node_rect(last).unwrap();
    assert!(
        before[1] > panel[1] + panel[3],
        "the page is taller than the panel"
    );
    for _ in 0..60 {
        rig.d
            .wheel([panel[0] + 100.0, panel[1] + panel[3] - 40.0], 48.0);
        rig.pump();
    }
    assert!(rig.d.visible(last), "scrolled into view");
    rig.click(Role::Button, "Records: ask");
}

#[test]
fn cc_the_toolbar_asks_the_stage_for_its_camera_actions() {
    let (mut rig, ws, _) = start([1280.0, 800.0], 1.0);
    for name in [
        "Recenter",
        "Bring Sands here",
        "Zoom out",
        "Zoom in",
        "Reset zoom to 100%",
    ] {
        rig.click(Role::Button, name);
    }
    assert_eq!(
        rig.camera,
        [
            CameraOp::Recenter,
            CameraOp::BringHere,
            CameraOp::Zoom(1.0 / 1.2),
            CameraOp::Zoom(1.2),
            CameraOp::ResetZoom
        ]
    );
    rig.d.send(lince_wire::UiEvent::CanvasView {
        workspace: 0,
        output: 0,
        zoom: 0.05,
        tiled: false,
    });
    rig.d.send(lince_wire::UiEvent::CanvasView {
        workspace: 3,
        output: 1,
        zoom: 2.0,
        tiled: true,
    });
    rig.pump();
    assert!(ws.model().is_tiled(rig.w(), 3));
    assert!(!ws.model().is_tiled(rig.w(), 0));
    assert_eq!(
        rig.text_of(rig.find(Role::Button, "Reset zoom to 100%")),
        "5.0%"
    );
    assert!(rect(&rig, Role::Button, "Tiling off")[2] < 100.0);
    rig.click(Role::Button, "Tiling off");
    assert_eq!(program(&mut rig, &ws), [Op::Set(Setting::Tiling(true))]);
    rig.d.send(lince_wire::UiEvent::CanvasView {
        workspace: 0,
        output: 0,
        zoom: 0.05,
        tiled: true,
    });
    rig.pump();
    assert!(rig.has(Role::Button, "Tiling on"));
    let _ = Arc::<str>::from("");
}

#[test]
fn cc_the_view_turns_the_workspace_flat_or_3d_from_the_toolbar_and_the_general_page() {
    let (mut rig, ws, _) = start([1280.0, 1600.0], 1.0);
    let m = ws.model();
    let tooltip = |rig: &Rig, n| {
        rig.d
            .c
            .w
            .rows
            .handlers
            .get(&n)
            .and_then(|h| h.tooltip.clone())
    };
    let flags = |rig: &mut Rig, name: &str| {
        let n = rig.find(Role::Button, name);
        let r = rig.d.node_rect(n).expect("laid out");
        rig.d
            .hit([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5])
            .map(|h| h.4)
            .expect("its region")
    };
    let view = rig.find(Role::Button, toolbar::VIEW);
    assert_eq!(rig.text_of(view), toolbar::VIEW);
    assert_eq!(tooltip(&rig, view).as_deref(), Some(toolbar::VIEW_TIP));
    assert_ne!(
        flags(&mut rig, toolbar::VIEW) & lince_wire::hit_flags::NAVIGATE,
        0,
        "it navigates"
    );
    rig.w().set(m.spatial, [(3u8, true)].into_iter().collect());
    rig.pump();
    rig.click(Role::Button, toolbar::VIEW);
    assert_eq!(
        m.take_ops(),
        [Op::SetSpatial {
            workspace: 0,
            spatial: true
        }]
    );
    rig.pump();
    rig.click(Role::Button, toolbar::VIEW);
    assert_eq!(
        program(&mut rig, &ws),
        [Op::SetSpatial {
            workspace: 0,
            spatial: true
        }]
    );
    let view = rig.find(Role::Button, toolbar::VIEW);
    assert_eq!(rig.text_of(view), toolbar::VIEW, "the caption stays in 3D");
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(rig.has(Role::Button, edit::VIEW_3D));
    assert_ne!(
        flags(&mut rig, edit::VIEW_3D) & lince_wire::hit_flags::NAVIGATE,
        0,
        "it navigates"
    );
    rig.click(Role::Button, edit::VIEW_3D);
    assert_eq!(
        program(&mut rig, &ws),
        [Op::SetSpatial {
            workspace: 0,
            spatial: false
        }]
    );
    assert!(
        rig.has(Role::Button, edit::VIEW_FLAT) && rig.has(Role::Button, toolbar::VIEW),
        "the page follows"
    );
    rig.w()
        .set(m.spatial, [(0u8, true), (3, true)].into_iter().collect());
    rig.pump();
    assert!(rig.has(Role::Button, edit::VIEW_3D) && rig.has(Role::Button, toolbar::VIEW));
    assert!(m.take_ops().is_empty());
}

#[test]
fn em_delete_in_edit_mode_deletes_the_selection_unless_a_field_has_the_keyboard() {
    use lince_content::vocab::{Mods, command::DELETE_SELECTION};
    let (mut rig, ws, items) = start([1280.0, 1600.0], 1.0);
    rig.select(&[103, 101]);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(
        rig.focused_is(Role::Button, "General"),
        "the panel holds the keyboard"
    );
    rig.press(keysym::DELETE);
    assert_eq!(rig.commands, [DELETE_SELECTION]);
    assert!(rig.shown(items.dialog), "the deletion dialog asks");
    rig.click(Role::Button, "Delete");
    assert_eq!(program(&mut rig, &ws), [Op::DeleteItems(vec![103, 101])]);
    let general = rig.find(Role::Button, "General");
    rig.focus(general);
    rig.key(keysym::DELETE, Mods(Mods::CTRL));
    assert_eq!(rig.commands.len(), 1, "Ctrl+Delete is another chord");
    rig.key(edit::KP_DELETE, Mods(Mods::NUM_LOCK));
    assert_eq!(rig.commands.len(), 2);
    rig.click(Role::Button, "Cancel");
    rig.click(Role::Button, "Workspaces");
    let tab = rig.find(Role::Button, "Workspaces");
    rig.focus(tab);
    rig.press(keysym::DELETE);
    assert_eq!(rig.commands.len(), 3);
    rig.click(Role::Button, "Cancel");
    let tab = rig.find(Role::Button, "Workspaces");
    rig.focus(tab);
    rig.press(keysym::ESCAPE);
    assert_eq!(rig.focused(), None);
    rig.press(keysym::DELETE);
    assert_eq!(rig.commands.len(), 4);
    rig.click(Role::Button, "Cancel");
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
    use lince_content::vocab::Mods;
    use lince_workspace::keys::{self, CommandDef, Scope};
    let (mut rig, ws, items) = start([1280.0, 1600.0], 1.0);
    let def = |id: &str, name: &str, d: &str| CommandDef {
        id: id.into(),
        name: name.into(),
        scope: Scope::Desktop,
        default: keys::parse(d).unwrap(),
        mouse: false,
    };
    rig.w().set(
        ws.model().command_table,
        vec![
            def("focus.left", "Focus the item on the left", "Mod+H"),
            def("focus.down", "Focus the item below", "Mod+J"),
        ],
    );
    rig.select(&[103]);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.click(Role::Button, Tab::Shortcuts.name());
    rig.click(Role::Button, "Change Focus the item on the left: Mod+H");
    assert_eq!(rig.capture, [items.panel]);
    rig.key(0x79, Mods(Mods::SUPER));
    assert!(
        rig.has(Role::Label, "Focus the item on the left: Mod+Y"),
        "Super+y while Mod is Super"
    );
    rig.key(keysym::DELETE, Mods(Mods::SUPER));
    assert!(rig.has(Role::Label, "Focus the item on the left: Mod+Delete"));
    assert!(rig.commands.is_empty(), "no deletion while capturing");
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
    let (rig, _ws, _) = start([400.0, 700.0], 1.0);
    for name in [
        toolbar::EDIT_OFF,
        toolbar::FOCUS,
        "Tiling off",
        toolbar::VIEW,
        "Recenter",
        "Zoom out",
        toolbar::RESET_ZOOM,
        "Zoom in",
    ] {
        assert!(rig.has(Role::Button, name), "{name}");
    }
    let edit = rect(&rig, Role::Button, toolbar::EDIT_OFF);
    assert!(edit[0] + edit[2] <= 400.0, "the Edit toggle at {edit:?}");
    let zoom_in = rect(&rig, Role::Button, "Zoom in");
    assert!(
        zoom_in[0] + zoom_in[2] > 400.0,
        "Zoom in past the edge at {zoom_in:?}"
    );
    assert!(
        !rig.has(Role::Button, "More controls"),
        "no popup of the rest"
    );
}

#[test]
fn em_the_panel_lists_selected_windows_and_the_dialog_closes_them() {
    let (mut rig, ws, items) = start([1280.0, 1600.0], 1.0);
    let m = ws.model();
    let item = PlacedItem {
        item: 103,
        name: "Todo 3".into(),
        size: [320.0, 240.0],
        has_text: false,
    };
    rig.w().set(m.placed, [(0, vec![item])].into());
    rig.w().set(
        m.windows,
        vec![(11, "Firefox".into()), (12, "Terminal".into())],
    );
    rig.click(Role::Button, toolbar::EDIT_OFF);
    rig.select_with(&[103], &[12, 11]);
    assert_eq!(rig.value(Role::Label, "Selection count"), "3 selected");
    assert!(
        rig.has(Role::ListItem, "Todo 3")
            && rig.has(Role::ListItem, "Terminal")
            && rig.has(Role::ListItem, "Firefox")
    );
    rig.select_with(&[], &[11]);
    assert_eq!(rig.value(Role::Label, "Selection count"), "1 selected");
    rig.select_with(&[103], &[12, 11]);
    rig.click(Role::Button, edit::DELETE_SELECTION);
    assert!(rig.shown(items.dialog), "the deletion dialog asks");
    assert_eq!(
        rig.value(Role::Label, "Delete question"),
        "Delete 1 canvas item(s) and close 2 window(s)?"
    );
    assert_eq!(
        rig.value(Role::Label, "Windows to close"),
        "Windows to close: Terminal, Firefox. A program may ask to save first."
    );
    assert!(
        rig.closed_windows.is_empty(),
        "nothing closed before Delete"
    );
    rig.click(Role::Button, "Delete");
    assert_eq!(program(&mut rig, &ws), [Op::DeleteItems(vec![103])]);
    assert_eq!(
        rig.closed_windows,
        vec![12, 11],
        "the windows' programs are asked to close"
    );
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

#[test]
fn em_the_information_tab_hosts_the_page_another_component_builds() {
    use std::cell::Cell;
    use std::rc::Rc;
    let (mut rig, ws, _items) = start([1000.0, 900.0], 1.0);
    rig.w().set_edit_mode(true);
    rig.pump();
    rig.click(Role::Button, "Information");
    let panel = ws.panel_state(rig.w());
    assert_eq!(rig.w().peek(panel.tab), Some(Tab::Information));
    assert!(rig.has(Role::Label, "Information"));
    assert!(!rig.has(Role::Label, "Version 1.2.3"));
    rig.click(Role::Button, "General");
    let built = Rc::new(Cell::new(0u32));
    let pressed = Rc::new(Cell::new(0u32));
    let (b, p) = (built.clone(), pressed.clone());
    rig.w()
        .set_ext(Rc::new(lince_component_hosts::InformationPage(Rc::new(
            move |w: &mut lince_content::world::World, page| {
                b.set(b.get() + 1);
                lince_controls::look::label(
                    w,
                    page,
                    14.0,
                    lince_controls::look::INK,
                    "Version 1.2.3",
                );
                let p = p.clone();
                lince_controls::look::button(w, page, "Check for updates", move |_w| {
                    p.set(p.get() + 1)
                });
            },
        ))));
    rig.click(Role::Button, "Information");
    assert_eq!(built.get(), 1);
    let (heading, version, frame) = (
        rect(&rig, Role::Label, "Information"),
        rect(&rig, Role::Label, "Version 1.2.3"),
        rect(&rig, Role::Group, "Edit panel"),
    );
    assert!(
        heading[1] + heading[3] <= version[1],
        "the page's rows come under its heading: {heading:?} {version:?}"
    );
    assert!(
        version[0] >= frame[0] && version[0] + version[2] <= frame[0] + frame[2],
        "inside the panel's frame: {version:?} in {frame:?}"
    );
    rig.click(Role::Button, "Check for updates");
    assert_eq!(
        pressed.get(),
        1,
        "its controls take presses like the panel's own"
    );
    rig.click(Role::Button, "General");
    assert!(!rig.has(Role::Label, "Version 1.2.3"));
    rig.click(Role::Button, "Information");
    assert_eq!(built.get(), 2);
    assert!(rig.has(Role::Button, "Check for updates"));
}

#[test]
fn em_the_general_page_hosts_inspections_toggles_and_the_influence_report() {
    use std::cell::RefCell;
    use std::rc::Rc;
    let (mut rig, ws, _items) = start([1000.0, 1200.0], 1.0);
    rig.w().set_edit_mode(true);
    rig.pump();
    for kind in lince_workspace::model::Inspect::ALL {
        assert!(
            rig.has(Role::Button, &format!("{}: off", kind.label())),
            "{}",
            kind.label()
        );
    }
    rig.click(Role::Button, "Hover: off");
    assert_eq!(
        program(&mut rig, &ws),
        vec![Op::Set(Setting::Inspect(
            lince_workspace::model::Inspect::Hover,
            true
        ))]
    );
    assert!(rig.has(Role::Button, "Hover: on"));
    assert!(rig.has(Role::Label, edit::INFLUENCE) && rig.has(Role::Label, edit::NO_SUBJECT));
    let asked: Rc<RefCell<Vec<(&'static str, u8)>>> = Rc::default();
    let (a, b) = (asked.clone(), asked.clone());
    rig.w()
        .set_ext(Rc::new(lince_component_hosts::InspectionToggles(Rc::new(
            move |w: &mut lince_content::world::World, row, workspace| {
                a.borrow_mut().push(("toggles", workspace));
                let m = a.clone();
                lince_controls::look::button(w, row, "Click: off (Inspection)", move |_w| {
                    m.borrow_mut().push(("pressed", workspace))
                });
            },
        ))));
    rig.w()
        .set_ext(Rc::new(lince_component_hosts::InfluenceReport(Rc::new(
            move |w: &mut lince_content::world::World, section, workspace| {
                b.borrow_mut().push(("report", workspace));
                lince_controls::look::paragraph(
                    w,
                    section,
                    14.0,
                    lince_controls::look::INK,
                    "Inspected Sand",
                );
                lince_controls::look::button(w, section, "Pause workspace rules", |_w| {});
            },
        ))));
    rig.click(Role::Button, "Workspaces");
    rig.click(Role::Button, "General");
    assert_eq!(
        *asked.borrow(),
        [("toggles", 0), ("report", 0)],
        "each built once, in the page's order, for the panel's workspace"
    );
    assert!(
        !rig.has(Role::Button, "Hover: on") && !rig.has(Role::Button, "Click: off"),
        "the panel's own toggles gave way"
    );
    assert!(!rig.has(Role::Label, edit::NO_SUBJECT));
    let y = |rig: &Rig, role, name: &str| rect(rig, role, name)[1];
    assert!(
        y(&rig, Role::Button, edit::VIEW_FLAT) < y(&rig, Role::Button, "Click: off (Inspection)")
    );
    assert!(
        y(&rig, Role::Button, "Click: off (Inspection)")
            < y(&rig, Role::Button, "Shader effects: On")
    );
    assert!(y(&rig, Role::Label, edit::INFLUENCE) < y(&rig, Role::Label, "Inspected Sand"));
    assert!(
        y(&rig, Role::Button, "Pause workspace rules")
            < y(&rig, Role::Label, "Deletion confirmation")
    );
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
    assert_eq!(
        rig.commands,
        [command::GROUP, command::UNGROUP, command::DETACH]
    );
    rig.d.send(lince_wire::UiEvent::CommandRefused {
        command: command::GROUP,
        reason: "Select at least two items to group them.".into(),
    });
    rig.pump();
    assert_eq!(
        rig.value(Role::Label, "Group refused"),
        "Select at least two items to group them."
    );
    rig.select(&[101]);
    assert_eq!(
        rig.value(Role::Label, "Group refused"),
        "",
        "a new selection clears it"
    );
}

#[test]
fn wrapped_tabs_stay_visible_and_stationary() {
    let (mut rig, _ws, _) = start([1280.0, 800.0], 1.0);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    let general = rig.find(Role::Button, "General");
    let item = rig.d.c.w.rows.item[general as usize];
    rig.w().set_focus(None);
    rig.pump();
    let hover = |rig: &mut Rig, on: bool| {
        let bind_gen = rig.d.c.w.rows.ver[general as usize];
        rig.d.send(lince_wire::UiEvent::Hover {
            item,
            node: lince_wire::NodeRef(general),
            bind_gen,
            on,
        });
        rig.pump();
        rig.pump();
    };
    let glyphs_show = |rig: &Rig| -> Vec<bool> {
        ["Areas of influence", "Licenses and credits"]
            .iter()
            .map(|name| {
                let b = rig.find(Role::Button, name);
                let glyph = rig.d.c.w.rows.children(b).next().expect("a glyph");
                let slot = rig.d.c.w.rows.inner[glyph as usize];
                let prims = rig.d.prims(item);
                let (p, o) = prims
                    .iter()
                    .find(|(p, _)| {
                        p.node == slot && p.kind_bits() == lince_wire::Kind::Image as u32
                    })
                    .expect("the glyph's picture");
                rig.d.clip_shows(
                    item,
                    p.clip,
                    [o[0] + p.a[0] + p.a[2] * 0.5, o[1] + p.a[1] + p.a[3] * 0.5],
                )
            })
            .collect()
    };
    let bounds = rect(&rig, Role::Group, "Edit panel tabs");
    let last = rect(&rig, Role::Button, "Licenses and credits");
    assert!(last[1] > rect(&rig, Role::Button, "General")[1]);
    assert!(last[1] + last[3] <= bounds[1] + bounds[3] + 0.1);
    assert_eq!(glyphs_show(&rig), [true, true]);
    for on in [true, false] {
        hover(&mut rig, on);
        assert_eq!(glyphs_show(&rig), [true, true]);
        assert_eq!(rect(&rig, Role::Group, "Edit panel tabs"), bounds);
        assert_eq!(rect(&rig, Role::Button, "Licenses and credits"), last);
    }
}

#[test]
fn cc_the_focus_control_says_unfocus_while_the_keyboard_is_held() {
    let (mut rig, _ws, _) = start([1280.0, 800.0], 1.0);
    let focus = rig.find(Role::Button, toolbar::FOCUS);
    let bounds = rect(&rig, Role::Button, toolbar::FOCUS);
    let plus = rect(&rig, Role::Button, "Zoom in");
    assert_eq!(rig.text_of(focus), "Focus");
    rig.d.send(lince_wire::UiEvent::KeyboardHeld { on: true });
    rig.pump();
    assert_eq!(rig.text_of(focus), "Unfocus");
    assert_eq!(rect(&rig, Role::Button, toolbar::FOCUS), bounds);
    assert_eq!(rect(&rig, Role::Button, "Zoom in"), plus);
    rig.d.send(lince_wire::UiEvent::KeyboardHeld { on: false });
    rig.pump();
    assert_eq!(rig.text_of(focus), "Focus");
    let [x, y, w, h] = bounds;
    let (_, _, _, _, flags) = rig.d.hit([x + w / 2.0, y + h / 2.0]).unwrap();
    assert_ne!(flags & lince_wire::hit_flags::KEEP_FOCUS, 0);
    let before = rig.focused();
    rig.click_node(focus);
    assert_eq!(rig.focused(), before);
    rig.focus(focus);
    assert_eq!(rig.focused(), Some(focus));
}

#[test]
fn orbit_physics_edits_the_same_area_without_entering_edit_mode() {
    use lince_content::vocab::{GraphLayout, OrbitForces};
    use lince_workspace::areas::{Areas, Outline, Spec, page};
    let (mut rig, _, _) = start([1280., 900.], 1.);
    let areas = Areas::of(rig.w());
    let mut spec = Spec::new(Outline::Circle);
    spec.graph = Some(GraphLayout {
        orbit: Some(OrbitForces::default()),
        ..Default::default()
    });
    let entry = areas.insert(rig.w(), 102, 0, spec);
    let a = areas.clone();
    rig.item(
        102,
        "Orbit",
        [400., 200.],
        [300., 300.],
        std::rc::Rc::new(move |w, _, root| {
            let a = a.clone();
            lince_controls::popup::side_panel_button(
                w,
                root,
                "Physics",
                page::ORBIT_PANEL_SIZE,
                std::rc::Rc::new(move |w, _, body| page::graph_controls(w, body, &a, 102)),
            );
        }),
    );
    rig.click(Role::Button, "Physics");
    rig.click(Role::TextInput, "Charge value");
    rig.set_value(Role::TextInput, "Charge value", "-483.5");
    rig.press(keysym::RETURN);
    assert_eq!(
        rig.w()
            .peek(entry.spec)
            .unwrap()
            .graph
            .unwrap()
            .orbit
            .unwrap()
            .charge,
        -483.5
    );
    assert!(!rig.w().is_editing(entry.workspace));
    let slider = rig.find(Role::Slider, "Link distance");
    rig.focus(slider);
    rig.press(keysym::END);
    let graph = rig
        .w()
        .peek(entry.spec)
        .unwrap()
        .graph
        .unwrap()
        .orbit
        .unwrap();
    assert_eq!(graph.link_distance, 240.);
    assert_eq!(graph.charge, -483.5);
    assert_eq!(rig.value(Role::TextInput, "Link distance value"), "240");
    assert_eq!(rig.value(Role::TextInput, "Duration value"), "625 ms");
    let duration = rig.find(Role::Slider, "Duration");
    rig.focus(duration);
    rig.press(keysym::HOME);
    let cfg = rig.w().peek(entry.spec).unwrap().graph.unwrap().orbit.unwrap();
    assert_eq!(cfg.page_ms, 0);
    assert!(cfg.center_selected);
    assert_eq!(cfg.link_distance, 240.);
    assert_eq!(cfg.charge, -483.5);
    rig.click(Role::Button, "Center selected record · On");
    let cfg = rig.w().peek(entry.spec).unwrap().graph.unwrap().orbit.unwrap();
    assert!(!cfg.center_selected);
    assert_eq!(cfg.page_ms, 0);
    rig.click(Role::Button, page::GRAPH_RESTORE);
    assert_eq!(
        rig.w().peek(entry.spec).unwrap().graph.unwrap().orbit,
        Some(OrbitForces::default())
    );
}
