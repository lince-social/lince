use super::*;
use crate::organ::testing::double;
use lince_content::{
    bus::{Body, Envelope, Progress, Receipt, Reply},
    harness::StageDouble,
    text::keys::keysym,
    vocab::{FileGrant, Lod},
};

type Calls = Rc<RefCell<Vec<(MutationId, Request)>>>;

fn stage(source: bool) -> (StageDouble, Calls) {
    let calls = Calls::default();
    let out = calls.clone();
    let d = double(move |w, item, root| {
        w.set_layout(root, look::column_layout().h(Sizing::Fill(1.)));
        w.set_file_picker(Rc::new(|_, ask| {
            assert_eq!(ask.scope, FileScope::Folder);
            assert_eq!(ask.mode, FileMode::ReadWrite);
            Some(9)
        }));
        let sent = out.clone();
        w.set_ext(Rc::new(Host(Rc::new(move |w, item, request| {
            let id = w.run(Some(item), None, "sync fixture");
            sent.borrow_mut().push((id, request));
            Ok(id)
        }))));
        w.set_ext(Rc::new(lince_component_hosts::SyncActivity {
            activity: Rc::new(|w, body| section(w, body, "Recent activity")),
            settings: Rc::new(|w, body| section(w, body, "History retention")),
        }));
        w.set_ext(Rc::new(lince_component_hosts::SyncSources(Rc::new(
            |w, body| {
                field(w, body, "Source address", "", 500);
            },
        ))));
        let panel = Panel::new(w, item, Page::Directory);
        panel.open_sources.set(source);
        (panel.builder(true))(w, item, root);
    });
    (d, calls)
}

fn folders() -> Value {
    json!({"config":{"enabled":true,"path":"/home/personal","checked":false},
    "proteins":[{"head":"Essays","uid":"r_protein"}],
    "directories":[
        {"settings":{"name":"Institute","uid":"institute","enabled":true,"format":"lingua","path":"/notes","interval_secs":12},
         "checked":true,"conflicts":[{"path":"doc.lingua","reason":"Both versions changed"}]},
        {"settings":{"name":"Research","uid":"research","enabled":false,"format":"markdown","path":"/lab","interval_secs":17}}
    ]})
}

fn plugins() -> Value {
    json!({"packages":[
        {"enabled":true,"manifest":{"id":"calendar","contributions":[
            {"feature":"sync","id":"events","name":"Events","incoming":true,"outgoing":true},
            {"feature":"action","id":"once","name":"One time"}]}},
        {"enabled":false,"manifest":{"id":"unused","contributions":[{"feature":"sync","id":"off","name":"Disabled sync"}]}}
    ],"bindings":[{"binding":{"name":"Schedule","uid":"events","provider":"calendar/events","enabled":true,"direction":"both"},
        "pending":1,"failed":0,"status":"Enabled"}]})
}

fn snapshot(d: &mut StageDouble, calls: &Calls, page: Page, data: Value) {
    let id = calls
        .borrow()
        .iter()
        .rev()
        .find(|(_, r)| matches!(r,Request::Watch(p) if *p==page))
        .unwrap()
        .0;
    let reply = Reply::new(Data(Arc::new(data)));
    d.w().apply_envelope(&Envelope {
        stamp: 0,
        body: Body::Progress {
            id,
            progress: Progress {
                partial: Some(reply),
                ..Default::default()
            },
        },
    });
    d.pump();
}

fn loaded() -> (StageDouble, Calls) {
    let (mut d, calls) = stage(false);
    snapshot(&mut d, &calls, Page::Directory, folders());
    snapshot(&mut d, &calls, Page::Plugins, plugins());
    (d, calls)
}

fn click(d: &mut StageDouble, name: &str) {
    d.click(Role::Button, name)
        .unwrap_or_else(|err| panic!("{name} · {err}"));
    d.pump();
}

fn choose(d: &mut StageDouble, trigger: &str, name: &str) {
    click(d, trigger);
    let id = *popup::open_popups().last().expect("menu opened");
    d.place(id, [600., 0.], [230., 360.], Lod::Live);
    d.pump();
    click(d, name);
    assert!(!popup::is_open(id));
}

#[test]
fn summary_distinguishes_checks_conflicts_and_paused_processes() {
    let (mut d, calls) = loaded();
    d.resize(1, [520., 540.]);
    d.pump();
    assert_eq!(calls.borrow().len(), 2);
    assert!(d.find(Role::Button, "Schedule").is_some());
    assert!(d.find(Role::Button, "Research").is_none());
    assert!(
        d.find(Role::Label, "Enabled · awaiting first check")
            .is_some()
    );
    assert!(d.find(Role::Label, "1 conflict").is_some());
    click(&mut d, "Institute");
    assert!(d.find(Role::Label, "Both versions changed").is_some());
    assert!(d.find(Role::Button, "Schedule").is_none());
    click(&mut d, "All activity");
    assert!(d.find(Role::Label, "Recent activity").is_some());
    assert!(d.find(Role::Label, "History retention").is_none());
    click(&mut d, "Back");
    click(&mut d, "Back");
    click(&mut d, "Paused syncs");
    click(&mut d, "Research");
    click(&mut d, "Resume");
    assert!(
        matches!(&calls.borrow().last().unwrap().1,Request::Directory(directory::Command::SetEnabled{uid,enabled:true}) if uid=="research")
    );
}

#[test]
fn sync_identity_stacks_when_narrow_and_actions_fit_after_folder_validation() {
    let (mut d, calls) = loaded();
    click(&mut d, "Add sync");
    click(&mut d, "Named folder");
    let name = d.find(Role::TextInput, "Name").unwrap();
    let origin = d.find(Role::TextInput, "File origin (optional)").unwrap();
    click(&mut d, "Create and start");
    assert_eq!(d.c.w.focus, Some((1, name)));
    d.w().set_field_text(name, "Field notes");
    d.w().set_field_text(origin, "a b");
    click(&mut d, "Create paused");
    assert_eq!(d.c.w.focus, Some((1, origin)));
    d.w().set_field_text(origin, "field-notes");
    click(&mut d, "Create and start");
    assert_eq!(calls.borrow().len(), 2);
    let chooser = d.find(Role::Button, "Sync directory").unwrap();
    assert_eq!(d.c.w.focus, Some((1, chooser)));
    for width in [520., 363., 520.] {
        d.resize(1, [width, 540.]);
        d.pump();
        let [x, y, a, b] = d.node_rect(name).unwrap();
        let [u, v, c, _] = d.node_rect(origin).unwrap();
        assert!(x >= 0. && x + a <= width && u >= 0. && u + c <= width);
        if width == 520. {
            assert!(x + a < u && (y - v).abs() <= 1.);
            for label in ["Create paused", "Create and start", "Cancel"] {
                let node = d.find(Role::Button, label).unwrap();
                let [_, top, _, height] = d.node_rect(node).unwrap();
                assert!(top + height <= 540.);
            }
        } else {
            assert!(v > y + b);
        }
        assert_eq!(d.c.w.field_text(origin), Some("field-notes"));
    }
}

#[test]
fn add_only_offers_real_sync_types_and_carries_the_folder_grant() {
    let (mut d, calls) = loaded();
    click(&mut d, "Add sync");
    assert!(d.find(Role::Button, "Events").is_some());
    assert!(d.find(Role::Button, "One time").is_none());
    assert!(d.find(Role::Button, "Disabled sync").is_none());
    click(&mut d, "Named folder");
    d.click(Role::TextInput, "Name").unwrap();
    d.text("Field notes");
    click(&mut d, "Create and start");
    assert_eq!(calls.borrow().len(), 2);
    click(&mut d, "Sync directory");
    d.w().shell_event(&ShellEvent::FileGranted {
        item: 1,
        grants: vec![FileGrant {
            name: "Notes".into(),
            source: "file:sample".into(),
            mode: FileMode::ReadWrite,
            scope: FileScope::Folder,
        }],
    });
    d.pump();
    choose(&mut d, "Sync menu", "General settings");
    assert!(d.find(Role::Label, "History retention").is_some());
    assert!(d.find(Role::Label, "Recent activity").is_none());
    click(&mut d, "Back");
    click(&mut d, "Create and start");
    assert!(matches!(&calls.borrow().last().unwrap().1,
        Request::Directory(directory::Command::Binding {name,folder:Some(grant),create:true,enabled:true,..}) if name=="Field notes"&&grant=="file:sample"));
}

#[test]
fn draft_and_late_rejection_stay_with_the_original_editor() {
    let (mut d, calls) = loaded();
    click(&mut d, "Institute");
    click(&mut d, "Edit settings");
    let field = d.find(Role::TextInput, "Check interval (seconds)").unwrap();
    d.w().set_field_text(field, "49");
    d.pump();
    snapshot(&mut d, &calls, Page::Directory, folders());
    click(&mut d, "Save changes");
    let id = calls.borrow().last().unwrap().0;
    assert!(
        matches!(&calls.borrow().last().unwrap().1, Request::Directory(directory::Command::Binding{
        uid,create:false,folder:None,interval,..}) if uid=="institute" && interval=="49")
    );
    choose(&mut d, "Sync menu", "Sync activity");
    d.w().apply_envelope(&Envelope {
        stamp: 0,
        body: Body::Receipt(Receipt::Done {
            id,
            result: Err("Save refused".into()),
        }),
    });
    d.pump();
    assert!(d.find(Role::Label, "Sync status").is_none());
    d.resize(1, [420., 540.]);
    d.pump();
    click(&mut d, "Back");
    assert_eq!(
        d.find(Role::TextInput, "Check interval (seconds)"),
        Some(field)
    );
    assert_eq!(d.c.w.field_text(field), Some("49"));
    let status = d.find(Role::Label, "Sync status").unwrap();
    assert_eq!(d.c.w.text_of(status).as_deref(), Some("Save refused"));
    assert_eq!(calls.borrow().len(), 3);
}

#[test]
fn removal_is_explicit_and_scoped_to_the_selected_process() {
    let (mut d, calls) = loaded();
    choose(&mut d, "Actions for Schedule", "Remove");
    click(&mut d, look::tr(look::Tr::Cancel));
    assert_eq!(calls.borrow().len(), 2);
    choose(&mut d, "Actions for Personal folder", "Remove");
    click(&mut d, "Confirm removal");
    assert!(matches!(&calls.borrow().last().unwrap().1,
        Request::Directory(directory::Command::Remove(id)) if id=="personal"));
}

#[test]
fn changed_folder_or_delivery_queue_requires_a_new_removal_review() {
    let (mut d, calls) = loaded();
    choose(&mut d, "Actions for Institute", "Remove");
    let mut data = folders();
    data["directories"][0]["settings"]["path"] = json!("/renamed");
    snapshot(&mut d, &calls, Page::Directory, data);
    let button = d.find(Role::Button, "Confirm removal").unwrap();
    assert!(d.c.w.rows.semantics[&button].disabled);
    assert!(
        d.find(
            Role::Label,
            "This sync changed. Go back and review it before removing it."
        )
        .is_some()
    );
    click(&mut d, "Back");
    choose(&mut d, "Actions for Schedule", "Remove");
    let mut data = plugins();
    data["bindings"][0]["pending"] = json!(3);
    snapshot(&mut d, &calls, Page::Plugins, data);
    let button = d.find(Role::Button, "Confirm removal").unwrap();
    assert!(d.c.w.rows.semantics[&button].disabled);
    assert_eq!(calls.borrow().len(), 2);
    click(&mut d, "Back");
    choose(&mut d, "Actions for Institute", "Remove");
    click(&mut d, "Confirm removal");
    assert!(matches!(&calls.borrow().last().unwrap().1,
        Request::Directory(directory::Command::Remove(id)) if id=="institute"));
}

#[test]
fn repeated_process_names_keep_their_own_commands_and_paused_conflicts() {
    let (mut d, calls) = loaded();
    let mut data = folders();
    data["directories"][1]["settings"]["name"] = json!("Institute");
    data["directories"][1]["conflicts"] = json!([{"path":"paper.md","reason":"Changed twice"}]);
    snapshot(&mut d, &calls, Page::Directory, data);
    assert!(d.find(Role::Button, "Institute · institute").is_some());
    click(&mut d, "Paused syncs");
    assert!(d.find(Role::Label, "Paused · 1 conflict").is_some());
    choose(&mut d, "Actions for Institute · research", "Resume");
    assert!(matches!(&calls.borrow().last().unwrap().1,
        Request::Directory(directory::Command::SetEnabled {uid,enabled:true}) if uid=="research"));
}

#[test]
fn source_handoff_survives_activity_and_escape() {
    let (mut d, calls) = stage(true);
    d.click(Role::TextInput, "Source address").unwrap();
    d.text("sample");
    let input = d.find(Role::TextInput, "Source address").unwrap();
    choose(&mut d, "Sync menu", "Sync activity");
    d.press(keysym::ESCAPE);
    assert_eq!(d.find(Role::TextInput, "Source address"), Some(input));
    assert_eq!(d.c.w.field_text(input), Some("sample"));
    assert_eq!(calls.borrow().len(), 2);
}

fn finish(d: &mut StageDouble, calls: &Calls, value: Value) {
    let id = calls.borrow().last().unwrap().0;
    let reply = Reply::new(ResultData {
        value,
        message: "Request completed".into(),
    });
    d.w().apply_envelope(&Envelope {
        stamp: 0,
        body: Body::Receipt(Receipt::Done {
            id,
            result: Ok(Some(reply)),
        }),
    });
    d.pump();
}

#[test]
fn plugin_publication_requires_a_preview_matching_the_current_fields() {
    let (mut d, calls) = loaded();
    click(&mut d, "Schedule");
    click(&mut d, "Edit settings");
    click(&mut d, "Save binding");
    assert_eq!(calls.borrow().len(), 2);
    click(&mut d, "Preview binding");
    assert!(matches!(&calls.borrow().last().unwrap().1,
        Request::Plugin(plugins::Command::Operation(v)) if v["operation"] == "preview"));
    finish(&mut d, &calls, json!({"preview":"first"}));
    let name = d.find(Role::TextInput, "Binding name").unwrap();
    d.w().set_field_text(name, "Revised schedule");
    d.pump();
    click(&mut d, "Save binding");
    assert_eq!(calls.borrow().len(), 3);
    click(&mut d, "Preview binding");
    finish(&mut d, &calls, json!({"preview":"second"}));
    click(&mut d, "Save binding");
    assert!(
        matches!(&calls.borrow().last().unwrap().1, Request::Plugin(plugins::Command::Operation(v))
        if v["operation"]=="save_binding" && v["binding"]["name"]=="Revised schedule" && v["preview"]=="second")
    );
    finish(&mut d, &calls, json!({}));
    assert!(d.find(Role::Button, "Edit settings").is_some());
}

#[test]
fn scroll_and_focus_return_to_the_editor_after_a_detour() {
    let (mut d, calls) = loaded();
    d.resize(1, [390., 390.]);
    d.pump();
    click(&mut d, "Add sync");
    click(&mut d, "Named folder");
    d.click(Role::TextInput, "Name").unwrap();
    d.text("Draft");
    let input = d.find(Role::TextInput, "Name").unwrap();
    let mut scroll = input;
    while !matches!(d.c.w.rows.kind[scroll as usize], NodeKind::Scroll) {
        scroll = d.c.w.rows.parent[scroll as usize];
    }
    let slot = d.c.w.rows.inner[scroll as usize];
    assert!(d.wheel([145., 224.], 110.));
    d.pump();
    let offset = d.scroll_offset(1, slot).unwrap();
    assert!(offset > 0.);
    choose(&mut d, "Sync menu", "Sync activity");
    click(&mut d, "Back");
    assert_eq!(d.c.w.focus, Some((1, input)));
    assert_eq!(d.scroll_offset(1, slot), Some(offset));
    assert_eq!(d.c.w.field_text(input), Some("Draft"));
    assert_eq!(calls.borrow().len(), 2);
}

#[test]
fn a_save_while_reading_activity_does_not_change_pages_or_duplicate_an_editor() {
    let (mut d, calls) = loaded();
    click(&mut d, "Institute");
    click(&mut d, "Edit settings");
    click(&mut d, "Save changes");
    choose(&mut d, "Sync menu", "Sync activity");
    finish(&mut d, &calls, json!({}));
    assert!(d.find(Role::Label, "Recent activity").is_some());
    click(&mut d, "Back");
    assert!(d.find(Role::Button, "Edit settings").is_some());
    assert!(d.find(Role::Button, "Save changes").is_none());
    assert_eq!(calls.borrow().len(), 3);
}

#[test]
fn all_secondary_destinations_open_only_once_and_return_to_the_list() {
    let (mut d, calls) = loaded();
    for _ in 0..2 {
        for page in [
            "Sources",
            "File exchange",
            "Pending offers",
            "Plugins",
            "Shared workspaces",
        ] {
            choose(&mut d, "Sync menu", page);
            assert!(d.find(Role::Label, page).is_some(), "{page}");
            click(&mut d, "Back");
            assert!(d.find(Role::Button, "Institute").is_some());
        }
    }
    assert_eq!(calls.borrow().len(), 5);
}

#[test]
fn editing_a_paused_folder_preserves_the_saved_location_and_pause() {
    let (mut d, calls) = loaded();
    click(&mut d, "Paused syncs");
    choose(&mut d, "Actions for Research", "Edit");
    let interval = d.find(Role::TextInput, "Check interval (seconds)").unwrap();
    d.w().set_field_text(interval, "0");
    d.pump();
    click(&mut d, "Save and stay paused");
    assert_eq!(calls.borrow().len(), 2);
    d.w().set_field_text(interval, "55");
    d.pump();
    click(&mut d, "Save and stay paused");
    assert!(
        matches!(&calls.borrow().last().unwrap().1,Request::Directory(directory::Command::Binding {
        uid, interval, folder:None, enabled:false, create:false, format, ..
    }) if uid=="research" && interval=="55" && format=="markdown")
    );
}

#[test]
fn a_folder_that_needs_setup_is_not_reported_as_checked() {
    let (mut d, calls) = loaded();
    let mut data = folders();
    data["config"] = json!({"enabled":true,"path":""});
    snapshot(&mut d, &calls, Page::Directory, data.clone());
    assert!(
        d.find(Role::Label, "Choose a folder to finish setup")
            .is_some()
    );
    data["config"] = json!({"enabled":true,"path":"/personal","checked":true,"conflicts":[]});
    snapshot(&mut d, &calls, Page::Directory, data);
    assert!(d.find(Role::Label, "Checked · no conflicts").is_some());
    click(&mut d, "Personal folder");
    click(&mut d, "Pause");
    assert!(matches!(
        calls.borrow().last().unwrap().1,
        Request::Directory(directory::Command::Enable(false))
    ));
}
