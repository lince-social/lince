use super::*;
use lince_content::{
    bus::{Body, Envelope, Progress, Receipt, Reply},
    harness::StageDouble,
    text::keys::keysym,
};

type Calls = Rc<RefCell<Vec<(MutationId, Request)>>>;

fn snapshot(d: &mut StageDouble, calls: &Calls, v: Value) {
    let id = calls
        .borrow()
        .iter()
        .rev()
        .find(|(_, r)| matches!(r, Request::Watch(Page::Organs)))
        .unwrap()
        .0;
    d.w().apply_envelope(&Envelope {
        stamp: 0,
        body: Body::Progress {
            id,
            progress: Progress {
                partial: Some(Reply::new(Data(Arc::new(v)))),
                ..Default::default()
            },
        },
    });
    d.pump();
}

fn loaded() -> (StageDouble, Calls) {
    let calls = Calls::default();
    let record = calls.clone();
    let mut d = testing::double(move |w, item, root| {
        w.set_layout(root, look::column_layout().h(Sizing::Fill(1.)));
        let record = record.clone();
        w.set_ext(Rc::new(Host(Rc::new(move |w, item, req| {
            let id = w.run(Some(item), None, "Organ fixture");
            record.borrow_mut().push((id, req));
            Ok(id)
        }))));
        let p = Panel::new(w, item, Page::Organs);
        let defaults = w.signal(Value::Null);
        let nav = Nav::new(w, defaults);
        let filter = field(w, root, "Find by name, address or UID", "", 2048);
        w.effect(move |w| {
            let q = w
                .field_value(filter)
                .map(|(v, _)| v.to_string())
                .unwrap_or_default();
            w.set(nav.search, q);
        });
        let body = w.node(
            root,
            NodeKind::Box,
            look::column_layout()
                .h(Sizing::Fill(1.))
                .pad(look::PANEL_PAD),
            Visual::NONE,
        );
        general(&p, w, body, nav, Actors::default());
    });
    snapshot(
        &mut d,
        &calls,
        json!({"organs":[{"uid":"a","head":"North","body":"https://north.example"},{"uid":"b","head":"South","contact":{"trust":"known","node_id":"12345678","proximity":1}},{"uid":"c","head":"Mine","slug":"local-organ"}]}),
    );
    (d, calls)
}

fn click(d: &mut StageDouble, label: &str) {
    if label == "Organs" && d.find(Role::Button, label).is_none() {
        for _ in 0..8 {
            if d.find(Role::Button, "Back").is_none() {
                break;
            }
            click(d, "Back");
        }
        return;
    }
    if label == "Nearby" && d.find(Role::Button, label).is_none() {
        open_page(d, "Nearby Cells");
        return;
    }
    if matches!(label, "Register Organ" | "Pair Organ") && d.find(Role::Button, label).is_none() {
        open_page(d, label);
        return;
    }
    d.click(Role::Button, label)
        .unwrap_or_else(|e| panic!("{label}: {e}"));
    d.pump();
}

fn finish(d: &mut StageDouble, calls: &Calls, value: Value) {
    let id = calls.borrow().last().unwrap().0;
    let result = Reply::new(ResultData {
        value,
        message: "Request completed".into(),
    });
    d.w().apply_envelope(&Envelope {
        stamp: 0,
        body: Body::Receipt(Receipt::Done {
            id,
            result: Ok(Some(result)),
        }),
    });
    d.pump();
}

#[test]
fn nearby_grows_upwards_and_saved_organs_keep_their_own_scroll() {
    let (mut d, calls) = loaded();
    d.resize(1, [880., 720.]);
    d.pump();
    let disclosure = |d: &StageDouble, name: &str| {
        let n = d
            .find(Role::Button, name)
            .unwrap_or_else(|| panic!("missing {name}"));
        let [_, top, _, height] = d.node_rect(n).unwrap();
        top + height
    };
    let boundary = disclosure(&d, "› Nearby · 0");
    assert!(boundary > 630. && boundary <= 720., "{boundary}");
    let update = |d: &mut StageDouble, count: usize| {
        let devices = (0..count)
            .map(|i| json!({"node_id":format!("node-{i}"),"name":format!("Peer {i}")}))
            .collect::<Vec<_>>();
        snapshot(
            d,
            &calls,
            json!({"organs":[{"uid":"a","head":"Mine","slug":"local-organ"}],"nearby":devices}),
        );
    };
    update(&mut d, 1);
    let first = d.find(Role::Button, "Peer 0").unwrap();
    let top = d.node_rect(first).unwrap()[1];
    assert!((disclosure(&d, "⌄ Nearby · 1") - boundary).abs() <= 1.);
    update(&mut d, 25);
    let first = d.find(Role::Button, "Peer 0").unwrap();
    let scroll = d.c.w.rows.parent[first as usize];
    let [_, expanded, _, height] = d.node_rect(scroll).unwrap();
    assert!(
        expanded < top && (height - (3. * 112. + 2. * look::PANEL_GAP)).abs() <= 1.,
        "{expanded} {top} {height}"
    );
    assert!((disclosure(&d, "⌄ Nearby · 25") - boundary).abs() <= 1.);
    let last = d.find(Role::Button, "Peer 24").unwrap();
    d.w().scroll_into_view(last, 2.);
    d.pump();
    assert!((disclosure(&d, "⌄ Nearby · 25") - boundary).abs() <= 1.);
    let query = d
        .find(Role::TextInput, "Find by name, address or UID")
        .unwrap();
    d.w().set_field_text(query, "Peer 24");
    d.pump();
    assert!((disclosure(&d, "⌄ Nearby · 1") - boundary).abs() <= 1.);
    click(&mut d, "⌄ Nearby · 1");
    d.w().set_field_text(query, "");
    d.pump();
    update(&mut d, 2);
    assert!((disclosure(&d, "› Nearby · 2") - boundary).abs() <= 1.);
    assert!(d.find(Role::Button, "Peer 0").is_none());
}

#[test]
fn overview_opens_only_the_requested_record_and_never_retargets_a_draft() {
    let (mut d, calls) = loaded();
    assert!(d.find(Role::Label, "Organ overview").is_some());
    assert!(d.find(Role::TextInput, "Address").is_none());
    assert!(d.find(Role::Button, "Delete Organ").is_none());
    click(&mut d, "North");
    let name = d.find(Role::TextInput, "Name").unwrap();
    d.w().set_field_text(name, "Draft");
    click(&mut d, "Nearby");
    assert!(d.find(Role::TextInput, "Name").is_none());
    click(&mut d, "Back");
    assert_eq!(d.c.w.field_text(name), Some("Draft"));
    snapshot(
        &mut d,
        &calls,
        json!({"organs":[{"uid":"b","head":"South"},{"uid":"a","head":"External","body":"https://north.example"}]}),
    );
    assert_eq!(d.c.w.field_text(name), Some("Draft"));
    click(&mut d, "Save Organ");
    assert_eq!(calls.borrow().len(), 1);
    click(&mut d, "Confirm");
    assert!(
        matches!(&calls.borrow().last().unwrap().1,Request::Organ(Command::Act(v)) if v["target"]=="a" && v["head"]=="Draft" && v["expected_address"]["head"]=="External")
    );
    finish(&mut d, &calls, json!({}));
    click(&mut d, "Delete Organ");
    click(&mut d, "Cancel");
    assert_eq!(calls.borrow().len(), 2);
    snapshot(
        &mut d,
        &calls,
        json!({"organs":[{"uid":"b","head":"South"}]}),
    );
    assert!(d.find(Role::Button, "Delete Organ").is_none());
    assert!(d.find(Role::Button, "Save Organ").is_none());
}

#[test]
fn address_drafts_follow_the_uid_and_reload_discards_only_the_selected_one() {
    let (mut d, calls) = loaded();
    click(&mut d, "North");
    let name = d.find(Role::TextInput, "Name").unwrap();
    d.w().set_field_text(name, "First draft");
    d.pump();
    click(&mut d, "Organs");
    snapshot(
        &mut d,
        &calls,
        json!({"organs":[{"uid":"b","head":"South"},{"uid":"a","head":"Revised","body":"https://north.example"}]}),
    );
    click(&mut d, "South");
    let name = d.find(Role::TextInput, "Name").unwrap();
    assert_eq!(d.c.w.field_text(name), Some("South"));
    d.w().set_field_text(name, "Second draft");
    d.pump();
    click(&mut d, "Organs");
    click(&mut d, "Revised");
    let name = d.find(Role::TextInput, "Name").unwrap();
    assert_eq!(d.c.w.field_text(name), Some("First draft"));
    click(&mut d, "Save Organ");
    assert!(d.find(Role::Button, "Confirm").is_some());
    click(&mut d, "Cancel");
    click(&mut d, "Reload");
    click(&mut d, "Reload saved settings");
    let name = d.find(Role::TextInput, "Name").unwrap();
    assert_eq!(d.c.w.field_text(name), Some("Revised"));
    click(&mut d, "Organs");
    click(&mut d, "South");
    let name = d.find(Role::TextInput, "Name").unwrap();
    assert_eq!(d.c.w.field_text(name), Some("Second draft"));
    assert_eq!(calls.borrow().len(), 1);
}

#[test]
fn a_save_completed_away_from_the_organ_becomes_the_next_edit_base() {
    let (mut d, calls) = loaded();
    click(&mut d, "North");
    let name = d.find(Role::TextInput, "Name").unwrap();
    d.w().set_field_text(name, "Updated");
    d.pump();
    click(&mut d, "Save Organ");
    click(&mut d, "Organs");
    finish(&mut d, &calls, json!({}));
    snapshot(
        &mut d,
        &calls,
        json!({"organs":[{"uid":"a","head":"Updated","body":"https://north.example"}]}),
    );
    click(&mut d, "Updated");
    let name = d.find(Role::TextInput, "Name").unwrap();
    d.w().set_field_text(name, "Next");
    click(&mut d, "Save Organ");
    assert!(d.find(Role::Button, "Confirm").is_none());
    assert_eq!(calls.borrow().len(), 3);
}

#[test]
fn same_names_keep_their_uid_after_filtering_and_reordering() {
    let (mut d, calls) = loaded();
    let first = json!({"uid":"abc1","head":"Lúcia","body":"https://north.example"});
    let second = json!({"uid":"abc2","head":"Lúcia","body":"https://south.example"});
    snapshot(&mut d, &calls, json!({"organs":[first,second]}));
    let find = d
        .find(Role::TextInput, "Find by name, address or UID")
        .unwrap();
    for term in ["ABC2", "south.example", "LÚCIA"] {
        d.w().set_field_text(find, term);
        d.pump();
        assert_eq!(
            d.find(Role::Button, "Lúcia · abc1").is_some(),
            term == "LÚCIA"
        );
        assert!(d.find(Role::Button, "Lúcia · abc2").is_some());
    }
    d.w().set_field_text(find, "unknown");
    d.pump();
    d.w().set_field_text(find, "");
    d.pump();
    assert_eq!(d.c.w.field_text(find), Some(""));
    snapshot(&mut d, &calls, json!({"organs":[second,first]}));
    click(&mut d, "Lúcia · abc2");
    let field = d.find(Role::TextInput, "Address").unwrap();
    assert_eq!(d.c.w.field_text(field), Some("https://south.example"));
    click(&mut d, "Delete Organ");
    click(&mut d, "Confirm");
    assert!(
        matches!(&calls.borrow().last().unwrap().1,Request::Organ(Command::Act(v))
        if v["target"]=="abc2" && v["expected_address"]["body"]=="https://south.example")
    );
}

#[test]
fn a_changed_address_or_draft_invalidates_review_and_keeps_the_edit() {
    let (mut d, calls) = loaded();
    click(&mut d, "North");
    let name = d.find(Role::TextInput, "Name").unwrap();
    d.w().set_field_text(name, "   ");
    click(&mut d, "Save Organ");
    assert_eq!(calls.borrow().len(), 1);
    d.w().set_field_text(name, "Draft");
    click(&mut d, "Delete Organ");
    snapshot(
        &mut d,
        &calls,
        json!({"organs":[{"uid":"a","head":"North","body":"changed"}]}),
    );
    click(&mut d, "Confirm");
    assert_eq!(calls.borrow().len(), 1);
    click(&mut d, "Save Organ");
    d.w().set_field_text(name, "New draft");
    click(&mut d, "Confirm");
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(d.c.w.field_text(name), Some("New draft"));
    click(&mut d, "Save Organ");
    click(&mut d, "Confirm");
    d.w().set_field_text(name, "More edits");
    finish(&mut d, &calls, json!({}));
    snapshot(
        &mut d,
        &calls,
        json!({"organs":[{"uid":"a","head":"New draft","body":"https://north.example"}]}),
    );
    assert_eq!(d.c.w.field_text(name), Some("More edits"));
    click(&mut d, "Save Organ");
    assert_eq!(calls.borrow().len(), 3);
    assert!(d.find(Role::Button, "Confirm").is_none());
}

#[test]
fn access_and_device_settings_stay_with_their_organ() {
    let (mut d, calls) = loaded();
    click(&mut d, "Lince");
    assert!(d.find(Role::Button, "My devices").is_some());
    assert!(d.find(Role::Button, "Delete Organ").is_none());
    click(&mut d, "Organs");
    click(&mut d, "South");
    assert!(d.find(Role::Button, "Grant login").is_none());
    click(&mut d, "Login access");
    assert!(d.find(Role::Button, "Grant login").is_some());
    assert!(d.find(Role::Button, "Save delivery choice").is_none());
    click(&mut d, "Open live Organ");
    assert!(
        matches!(&calls.borrow().last().unwrap().1,Request::Workspace(workspace::Command::Connect{host,catalogue:false}) if host=="b")
    );
}

#[test]
fn registered_address_fits_at_default_width_and_stacks_without_losing_edits() {
    let (mut d, _) = loaded();
    click(&mut d, "North");
    let name = d.find(Role::TextInput, "Name").unwrap();
    let address = d.find(Role::TextInput, "Address").unwrap();
    d.w().set_field_text(name, "North draft");
    for width in [520., 363., 520.] {
        d.resize(1, [width, 540.]);
        d.pump();
        let [x, y, a, b] = d.node_rect(name).unwrap();
        let [u, v, c, _] = d.node_rect(address).unwrap();
        assert!(x >= 0. && x + a <= width && u >= 0. && u + c <= width);
        if width == 520. {
            assert!(x + a < u && (y - v).abs() <= 1.);
            for label in ["Save Organ", "Delete Organ"] {
                let node = d.find(Role::Button, label).unwrap();
                let [_, top, _, height] = d.node_rect(node).unwrap();
                assert!(top + height <= 540.);
            }
        } else {
            assert!(v > y + b);
        }
        assert_eq!(d.c.w.field_text(name), Some("North draft"));
    }
}

#[test]
fn pairing_preserves_the_draft_and_only_submits_on_explicit_commit() {
    let (mut d, calls) = loaded();
    click(&mut d, "Pair Organ");
    let name = d.find(Role::TextInput, "Local Organ name").unwrap();
    d.w().set_field_text(name, "Luna");
    for width in [364., 363., 364., 520.] {
        d.resize(1, [width, 540.]);
        d.pump();
        for label in [
            "Scan with camera",
            "Read QR image",
            "Confirm pairing",
            "Back",
        ] {
            let n = d.find(Role::Button, label).unwrap();
            let [x, y, a, b] = d.node_rect(n).unwrap();
            assert!(
                x >= 0. && y >= 0. && x + a <= width && y + b <= 540.,
                "{label}: {x}, {y}, {a}, {b}"
            );
        }
    }
    click(&mut d, "Nearby");
    click(&mut d, "Pair Organ");
    assert_eq!(d.c.w.field_text(name), Some("Luna"));
    click(&mut d, "Scan with camera");
    click(&mut d, "Cancel");
    assert!(d.find(Role::TextInput, "Camera number").is_none());
    assert_eq!(calls.borrow().len(), 1);
    click(&mut d, "Scan with camera");
    click(&mut d, "Scan");
    assert!(matches!(
        &calls.borrow().last().unwrap().1,
        Request::Organ(Command::ScanCamera(0))
    ));
    finish(&mut d, &calls, json!({"scanned":"lince1|fixture"}));
    let code = d.find(Role::TextInput, "Pairing code").unwrap();
    assert_eq!(d.c.w.field_text(code), Some("lince1|fixture"));
    d.w().set_focus(Some(code));
    d.press(keysym::RETURN);
    d.pump();
    assert_eq!(d.c.w.focus, Some((1, name)));
    d.press(keysym::RETURN);
    d.pump();
    assert_eq!(calls.borrow().len(), 2);
    click(&mut d, "Confirm pairing");
    assert!(
        matches!(&calls.borrow().last().unwrap().1,Request::Organ(Command::Act(v)) if v["name"]=="Luna" && v["invite"]=="lince1|fixture")
    );
}

#[test]
fn listing_cameras_keeps_manual_entry_and_requires_a_separate_scan() {
    let (mut d, calls) = loaded();
    click(&mut d, "Pair Organ");
    click(&mut d, "Scan with camera");
    let camera = d.find(Role::TextInput, "Camera number").unwrap();
    d.w().set_field_text(camera, "2");
    click(&mut d, "List cameras");
    assert!(matches!(
        &calls.borrow().last().unwrap().1,
        Request::Organ(Command::Cameras)
    ));
    finish(&mut d, &calls, json!([]));
    assert_eq!(d.c.w.field_text(camera), Some("2"));
    click(&mut d, "List cameras");
    finish(
        &mut d,
        &calls,
        json!([{"name":"Desk","index":3},{"name":"Desk","index":8}]),
    );
    assert_eq!(d.c.w.field_text(camera), Some("2"));
    click(&mut d, "Desk · 8");
    assert_eq!(d.c.w.field_text(camera), Some("8"));
    assert_eq!(calls.borrow().len(), 3);
    click(&mut d, "Scan");
    assert!(matches!(
        &calls.borrow().last().unwrap().1,
        Request::Organ(Command::ScanCamera(8))
    ));
    finish(&mut d, &calls, json!({"scanned":"lince1|desk"}));
    let code = d.find(Role::TextInput, "Pairing code").unwrap();
    assert_eq!(d.c.w.field_text(code), Some("lince1|desk"));
    assert_eq!(calls.borrow().len(), 4);
}

#[test]
fn late_camera_result_cannot_replace_a_typed_code() {
    let (mut d, calls) = loaded();
    click(&mut d, "Pair Organ");
    click(&mut d, "Scan with camera");
    click(&mut d, "Scan");
    let code = d.find(Role::TextInput, "Pairing code").unwrap();
    d.w().set_field_text(code, "edited");
    finish(&mut d, &calls, json!({"scanned":"stale"}));
    assert_eq!(d.c.w.field_text(code), Some("edited"));
}

#[test]
fn escape_and_navigation_close_camera_options_without_losing_the_draft() {
    let (mut d, calls) = loaded();
    click(&mut d, "Pair Organ");
    click(&mut d, "Scan with camera");
    d.press(keysym::ESCAPE);
    d.pump();
    let trigger = d.find(Role::Button, "Scan with camera").unwrap();
    assert_eq!(d.c.w.focus, Some((1, trigger)));
    assert!(d.find(Role::TextInput, "Camera number").is_none());
    click(&mut d, "Scan with camera");
    click(&mut d, "Scan");
    let scan = calls.borrow().last().unwrap().0;
    click(&mut d, "Nearby");
    assert!(matches!(d.w().run_state(scan), Some(RunState::Stopping(_))));
    finish(&mut d, &calls, json!({"scanned":"cancelled"}));
    click(&mut d, "Pair Organ");
    let code = d.find(Role::TextInput, "Pairing code").unwrap();
    assert_eq!(d.c.w.field_text(code), Some(""));
}

fn open_page(d: &mut StageDouble, title: &str) {
    click(d, "Organ tools");
    let id = *lince_controls::popup::open_popups().last().unwrap();
    d.place(
        id,
        [550., 0.],
        [230., 350.],
        lince_content::vocab::Lod::Live,
    );
    d.pump();
    click(d, title);
}

#[test]
fn page_menu_opens_secondary_tools_and_restores_the_previous_page() {
    let (mut d, _calls) = loaded();
    for title in [
        "Mail",
        "My devices",
        "Connect by UID",
        "Public profile",
        "Discovery",
        "About Xeno",
        "Local settings",
    ] {
        open_page(&mut d, title);
        assert!(d.find(Role::Label, title).is_some(), "{title}");
        click(&mut d, "Back");
        assert!(d.find(Role::Label, "Organ overview").is_some());
    }
}

#[test]
fn selected_page_and_commit_stay_readable_across_presets() {
    use lince_controls::theme::{self, ColorScheme, ThemeSettings, Token, TokenValue};
    let (mut d, _) = loaded();
    let themes = theme::themes(d.w());
    click(&mut d, "Pair Organ");
    d.resize(1, [363., 540.]);
    for scheme in ColorScheme::ALL {
        themes.set(
            d.w(),
            ThemeSettings {
                scheme,
                ..Default::default()
            },
        );
        d.pump();
        for label in [
            "Pair Organ",
            "Scan with camera",
            "Read QR image",
            "Confirm pairing",
        ] {
            let node = d.find(Role::Button, label).unwrap();
            let reading = d.readable(node);
            assert_eq!(
                reading.verdict,
                Ok(()),
                "{scheme:?} {label}, contrast {}",
                reading.min_contrast
            );
        }
    }
    themes.update(d.w(), |s| {
        s.global
            .set(Token::Accent, TokenValue::Color([249, 249, 249, 255]));
    });
    d.pump();
    let node = d.find(Role::Button, "Confirm pairing").unwrap();
    assert_eq!(d.readable(node).verdict, Ok(()));
}

#[test]
fn registration_requires_an_address_and_deletion_requires_a_second_press() {
    let (mut d, calls) = loaded();
    click(&mut d, "Register Organ");
    let name = d.find(Role::TextInput, "Name").unwrap();
    let address = d.find(Role::TextInput, "Address").unwrap();
    d.w().set_field_text(name, "East");
    click(&mut d, "Save Organ");
    assert_eq!(calls.borrow().len(), 1);
    assert_eq!(d.c.w.focus, Some((1, address)));
    d.w().set_field_text(address, "https://east.example");
    click(&mut d, "Save Organ");
    assert!(
        matches!(&calls.borrow().last().unwrap().1,Request::Organ(Command::Act(v)) if v==&json!({"action":"register-organ","head":"East","body":"https://east.example"}))
    );
    d.w().set_field_text(name, "Next");
    finish(&mut d, &calls, json!({"created":"e"}));
    assert_eq!(d.c.w.field_text(name), Some("Next"));
    assert!(d.find(Role::Button, "Open registered Organ").is_none());
    snapshot(
        &mut d,
        &calls,
        json!({"organs":[{"uid":"e","head":"East","body":"https://east.example"}]}),
    );
    click(&mut d, "Open registered Organ");
    click(&mut d, "Delete Organ");
    assert_eq!(calls.borrow().len(), 2);
    click(&mut d, "Confirm");
    assert!(
        matches!(&calls.borrow().last().unwrap().1,Request::Organ(Command::Act(v)) if v==&json!({"action":"delete-record","target":"e","expected_address":{"head":"East","body":"https://east.example"}}))
    );
    finish(&mut d, &calls, json!({}));
    snapshot(&mut d, &calls, json!({"organs":[]}));
    click(&mut d, "Back to overview");
    assert!(d.find(Role::Button, "East").is_none());
}

#[test]
fn recovery_retries_only_the_chosen_local_envelope_and_reads_the_new_status() {
    let (mut d, calls) = loaded();
    open_page(&mut d, "Mail");
    click(&mut d, "Check saved message recovery");
    assert!(
        matches!(&calls.borrow().last().unwrap().1, Request::Organ(Command::Act(v))
        if v["action"] == "mailbox-saved-status")
    );
    finish(
        &mut d,
        &calls,
        json!({"saved_mail":[
            {"uid":"gone","state":"expired","attempts":4},
            {"uid":"recover","state":"quarantine","attempts":8,"error":"Try again"}
        ]}),
    );
    click(&mut d, "Retry recovery");
    assert!(
        matches!(&calls.borrow().last().unwrap().1, Request::Organ(Command::Act(v))
        if v == &json!({"action":"mailbox-retry-saved", "uid":"recover"}))
    );
    finish(&mut d, &calls, json!({"imported":1,"saved_mail":[]}));
    assert!(d.find(Role::Button, "Retry recovery").is_none());
    assert!(d.find(Role::Label, "Imported locally · 1").is_some());
}

#[test]
fn mail_keeps_one_target_and_rechecks_it_at_confirmation() {
    let (mut d, calls) = loaded();
    open_page(&mut d, "Mail");
    click(&mut d, "Carriers and pickup points");
    let target = d.find(Role::TextInput, "Organ UID").unwrap();
    click(&mut d, "Send mail now");
    assert_eq!(calls.borrow().len(), 1);
    d.w().set_field_text(target, "a");
    click(&mut d, "Stop carrying");
    d.w().set_field_text(target, "b");
    click(&mut d, "Confirm");
    assert_eq!(calls.borrow().len(), 1);
    click(&mut d, "Back");
    click(&mut d, "Carriers and pickup points");
    assert_eq!(d.c.w.field_text(target), Some("b"));
    click(&mut d, "Send mail now");
    assert!(
        matches!(&calls.borrow().last().unwrap().1, Request::Organ(Command::Act(v))
        if v == &json!({"action":"mailbox-mail-now", "organ_uid":"b"}))
    );
}

#[test]
fn discovery_keeps_search_terms_and_the_selected_kind_across_independent_tools() {
    let (mut d, calls) = loaded();
    open_page(&mut d, "Discovery");
    let words = d.find(Role::TextInput, "Words to find").unwrap();
    d.w().set_field_text(words, "tools");
    click(&mut d, "Needs");
    click(&mut d, "Ask Organs and saved searches");
    assert!(
        matches!(&calls.borrow().last().unwrap().1, Request::Organ(Command::Act(v))
        if v["request"]["command"] == "overview")
    );
    finish(
        &mut d,
        &calls,
        json!({"can_manage_services":false, "asks":{}}),
    );
    let saved = d
        .find(Role::Button, "Saved searches and notification settings")
        .unwrap();
    assert!(d.c.w.rows.semantics[&saved].disabled);
    click(&mut d, "Back");
    assert_eq!(d.c.w.field_text(words), Some("tools"));
    click(&mut d, "Search discovery");
    assert!(
        matches!(&calls.borrow().last().unwrap().1, Request::Organ(Command::Act(v))
        if v["request"]["query"]["direction"] == "need" && v["request"]["query"]["text"] == "tools"
        && v["request"]["services"] == json!([]))
    );
}

#[test]
fn public_profile_reads_the_published_name_without_promoting_a_read_only_viewer() {
    let (mut d, calls) = loaded();
    open_page(&mut d, "Public profile");
    assert!(
        matches!(&calls.borrow().last().unwrap().1, Request::Organ(Command::Act(v))
        if v["request"]["command"] == "overview")
    );
    finish(
        &mut d,
        &calls,
        json!({"profile":{
            "editor":{"can_edit":false, "fields":null},
            "published":{"fields":{"name":"Community garden","description":"Tools","claims":[]}}
        }}),
    );
    let name = d.find(Role::TextInput, "Public display name").unwrap();
    assert_eq!(d.c.w.field_text(name), Some("Community garden"));
    let save = d.find(Role::Button, "Save shared public profile").unwrap();
    assert!(d.c.w.rows.semantics[&save].disabled);
    click(&mut d, "Back");
    assert_eq!(calls.borrow().len(), 2);
}
