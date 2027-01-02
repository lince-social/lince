use super::*;
use lince_content::{
    bus::{Body, Envelope, Receipt, Reply, Request as Bus},
    rows::Role,
    vocab::Lod,
    world::ShellEvent,
};
use lince_fiote_castle::session::{Panel, assistant, voice as audio};
use lince_wire::{FileGrant, FileMode, FileScope};

const ITEM: ItemId = 391;
const VIEW: &str = "synthetic-voice-session";
const PRIVATE: &str = "synthetic reply kept inside the Assistant";
const GRANT: &str = "file:0123456789abcdef0123456789abcdef";
const CHOOSE: &str = "Allow one voice action";
const CANCEL: &str = "Cancel voice permission";
const IMPORT: &str = "Choose one wake reference for import";
const CHECK: &str = "Allow one microphone check";

fn reply(w: &mut World, id: u64, value: Reply) {
    w.apply_envelope(&Envelope {
        stamp: 0,
        body: Body::Receipt(Receipt::Done {
            id,
            result: Ok(Some(value)),
        }),
    });
    w.flush();
}

fn click(d: &mut StageDouble, label: &str) {
    d.click(Role::Button, label)
        .unwrap_or_else(|e| panic!("Assistant button {label}: {e:?}"));
    d.pump();
}

fn click_menu_item(d: &mut StageDouble, label: &str, left: f32) {
    let popup = *lince_controls::popup::open_popups().last().unwrap();
    d.place(popup, [left, 12.], [340., 480.], Lod::Live);
    d.pump();
    click(d, label);
}

fn stopped(w: &mut World, run: u64) {
    assert!(w.run_state(run).is_none());
    assert_eq!(
        w.store
            .out
            .iter()
            .filter(|r| matches!(r, Bus::Stop { id } if *id == run))
            .count(),
        1,
        "A cancelled voice action must send exactly one stop to the adapter"
    );
    reply(
        w,
        run,
        Reply::new(audio::Feedback::Note("Late audio result".into())),
    );
    assert!(w.run_state(run).is_none());
}

fn open_section(d: &mut StageDouble, label: &str) {
    let w = d.w();
    let n = w
        .rows
        .semantics
        .iter()
        .find(|(n, s)| {
            w.rows.is_live(**n)
                && s.role == Role::Button
                && s.expanded == Some(false)
                && s.name.as_deref() == Some(label)
        })
        .map(|(n, _)| *n)
        .unwrap_or_else(|| panic!("No closed section {label}"));
    let r = d.node_rect(n).expect("The closed section has no box");
    assert!(d.click_at([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]));
    d.pump();
}

fn protected(d: &mut StageDouble, label: &str) {
    protected_control(d, Role::Button, label);
}

fn protected_control(d: &mut StageDouble, role: Role, label: &str) {
    let node = d
        .find(role, label)
        .unwrap_or_else(|| panic!("No protected Fiote control {label}"));
    let w = d.w();
    let mut root = node;
    let mut restore = Vec::new();
    loop {
        if w.rows
            .part_keys
            .get(&root)
            .is_some_and(|k| k.as_ref() == "geist-authority")
        {
            restore.push((root, w.rows.part_keys.remove(&root).unwrap()));
        }
        if root == w.items[&ITEM].root {
            break;
        }
        let parent = w.rows.parent[root as usize];
        assert_ne!(parent, root);
        root = parent;
    }
    assert!(!restore.is_empty(), "Missing authority marker for {label}");
    let stale = control::catalog(w, ITEM).unwrap();
    for (row, key) in restore {
        w.rows.part_keys.insert(row, key);
    }
    assert!(
        control::catalog(w, ITEM)
            .unwrap()
            .iter()
            .all(|p| p.node != node)
    );
    let path = &stale.iter().find(|p| p.node == node).unwrap().path;
    for (op, args) in [
        ("activate", Value::Null),
        ("press", json!({"point":[0,0]})),
        ("key", json!({"symbol":65293})),
        ("focus", Value::Null),
    ] {
        let call = Call {
            subject: subject(w, ITEM).unwrap(),
            part: path.clone(),
            ..desktop(op, args)
        };
        assert!(handle(w, Intent::Check(call.clone()), true).is_err());
        assert!(handle(w, apply(&call, Value::Null), true).is_err());
    }
}

#[test]
fn private_fiote_tokens_decisions_and_confirmations_deny_even_stale_controls() {
    use lince_content::bus::Progress;
    use lince_fiote_castle::session::{Status, WATCH};
    for thread_tools in [true, false] {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(content, block, [1340., 2520.]);
        install(d.w());
        let scope = d.w().kept_scope(ITEM);
        let panel = d
            .w()
            .within(scope, |w| Panel::new(w, ITEM, "reference", "thread", VIEW));
        if thread_tools {
            d.w().add_item(
                ITEM,
                "Conversation",
                Rc::new(move |w, _, root| {
                    let body = lince_controls::look::stack(w, root);
                    panel.watch(w);
                    panel.thread_controls(w, body);
                    panel.asking(w, body, |_, _| ());
                }),
            );
        } else {
            d.w().add_item(ITEM, "Fiote", panel.builder());
        }
        d.place(ITEM, [0., 0.], [1300., 2480.], Lod::Live);
        d.attach();
        d.pump();
        if !thread_tools {
            let open = d.find(Role::Button, "Settings").unwrap();
            assert!(
                control::catalog(d.w(), ITEM)
                    .unwrap()
                    .iter()
                    .any(|p| p.node == open)
            );
            click(&mut d, "Settings");
            click(&mut d, "AI");
            show_account(
                &mut d,
                json!({"id":"agent-program","route":"harness",
                        "provider_label":"Synthetic agent","used_by":["reference"],"state":"ready"}),
            );
            click(&mut d, "Synthetic agent");
            open_section(&mut d, "Advanced for this account");
        }
        let id = d
            .w()
            .store
            .out
            .drain(..)
            .filter_map(|row| match row {
                Bus::Run { id, spec, .. } if spec.starts_with(WATCH) => Some(id),
                _ => None,
            })
            .last()
            .unwrap();
        let status = Status {
            visible: json!({
                "record":"reference",
                "tool_connections":[{"thread":"thread","url":"https://fixture.invalid"}],
                "fiotes":[{"record":"reference","title":"Design"},{"record":"other","title":"Research"}],
                "questions":[{"record":"reference","thread":"thread","request":{"id":"q","url":"https://fixture.invalid/",
                    "prompt":"Synthetic private choice"}}],
                "agent_activity":[{"record":"other","thread":"thread","permission":{"id":"g",
                    "options":[{"id":"yes","label":"Allow synthetic choice"}]}}],
                "agent":{"command":"test-agent","directory":"/work","args":[],"additional_directories":[]},
                "agent_info":{"loginUrl":"https://fixture.invalid/login",
                    "agentCapabilities":{"auth":{"logout":{}}}}
            }),
            tokens: BTreeMap::from([("thread".into(), Arc::from("synthetic-credential"))]),
        };
        let publish = |d: &mut StageDouble, pending: bool| {
            let mut update = status.clone();
            update.visible["agent_info"]["loginPending"] = pending.into();
            d.w().apply_envelope(&Envelope {
                stamp: 0,
                body: Body::Progress {
                    id,
                    progress: Progress {
                        partial: Some(Reply::new(Arc::new(update))),
                        ..Default::default()
                    },
                },
            });
            d.pump();
        };
        publish(&mut d, true);
        if thread_tools {
            for label in [
                "Close the connection",
                "Copy connection",
                "Copy private token",
                "Allow synthetic choice",
                "Dismiss permission request",
            ] {
                protected(&mut d, label);
            }
            assert!(d.find(Role::Label, "Research asks permission").is_some());
            assert!(d.find(Role::Button, "Decline").is_none());
            click(&mut d, "Next request");
            assert!(d.find(Role::Label, "Design asks you privately").is_some());
            assert!(d.find(Role::Button, "Allow synthetic choice").is_none());
            for label in [
                "Copy requested URL",
                "Continue after browser interaction",
                "Decline",
                "Cancel",
            ] {
                protected(&mut d, label);
            }
        } else {
            for label in [
                "Save agent",
                "Copy agent sign-in link",
                "Cancel agent login",
                "Browse and add directory",
            ] {
                protected(&mut d, label);
            }
            assert!(d.find(Role::Button, "Log out of agent").is_none());
            publish(&mut d, false);
            for label in ["Copy agent sign-in link", "Cancel agent login"] {
                assert!(d.find(Role::Button, label).is_none());
            }
            protected(&mut d, "Log out of agent");
            click(&mut d, "Log out of agent");
            protected(&mut d, "Confirm Log out of agent");
        }
        assert!(
            !d.w()
                .store
                .out
                .iter()
                .any(|row| matches!(row, Bus::Run { .. }))
        );
    }
}

#[test]
fn project_grants_and_coding_preferences_stay_local_including_the_open_menu() {
    use lince_content::bus::Progress;
    use lince_fiote_castle::session::{PREFIX, Status, WATCH};
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut d = StageDouble::new(content, block, [1720., 2800.]);
    install(d.w());
    d.w().set_ext(Rc::new(lince_fiote_castle::session::ThreadPage {
        show: Rc::new(|_, controls, _, record, thread, _| {
            assert_eq!((record, thread), ("dev", "thread"));
            Some(lince_component_hosts::ThreadHandle {
                controls,
                thread: 1,
                delete: Rc::new(|_| panic!("unexpected deletion")),
                attach: Rc::new(|_, _| panic!("unexpected attachment")),
                submit: Rc::new(|_, _| panic!("unexpected send")),
                focus: Rc::new(|_| {}),
                open: Rc::new(|_, _| panic!("unexpected navigation")),
                call: Rc::new(|_, _| {}),
                live_call: Rc::new(|_, _| {}),
                draft_bytes: Rc::new(|_| 0),
                draft: Rc::new(|_, _| panic!("unexpected draft")),
            })
        }),
        record: Rc::new(|_, _, _| None),
    }));
    let scope = d.w().kept_scope(ITEM);
    let panel = d
        .w()
        .within(scope, |w| Panel::new(w, ITEM, "dev", "thread", VIEW));
    d.w().add_item(ITEM, "Development", panel.builder());
    d.place(ITEM, [0., 0.], [1350., 2700.], Lod::Live);
    d.attach();
    d.pump();
    let id = d
        .w()
        .store
        .out
        .iter()
        .rev()
        .find_map(|row| match row {
            Bus::Run { id, spec, .. } if spec.starts_with(WATCH) => Some(*id),
            _ => None,
        })
        .unwrap();
    let status = Status {
        visible: json!({"record":"dev","thread":"thread","project":{
            "directory":"/fixture","access":"edit",
            "policy":{"goal":"investigate","budget":"short"}
        }}),
        tokens: BTreeMap::new(),
    };
    d.w().apply_envelope(&Envelope {
        stamp: 0,
        body: Body::Progress {
            id,
            progress: Progress {
                partial: Some(Reply::new(Arc::new(status))),
                ..Default::default()
            },
        },
    });
    d.pump();
    click(&mut d, "Thread menu");
    click_menu_item(&mut d, "Thread details", 1360.);
    for label in [
        "Read files",
        "Choose project folder",
        "Allow commands",
        "Use Fiote folder",
    ] {
        protected(&mut d, label);
    }
    open_section(&mut d, "Coding preferences");
    for label in ["Coding goal", "Reply budget"] {
        protected_control(&mut d, Role::ComboBox, label);
        d.click(Role::ComboBox, label).unwrap();
        d.pump();
        let popup = *lince_controls::popup::open_popups().last().unwrap();
        assert!(control::catalog(d.w(), popup).unwrap().is_empty());
        assert!(crate::canvas_host::native_parts::part_ids(d.w(), popup, None).is_empty());
        lince_controls::popup::close(d.w(), popup);
        d.pump();
    }
    protected(&mut d, "Save coding preferences");
    let submissions = |d: &mut StageDouble| {
        d.w()
            .store
            .out
            .iter()
            .filter_map(|row| {
                let Bus::Run { spec, .. } = row else {
                    return None;
                };
                let body: Value = serde_json::from_str(spec.strip_prefix(PREFIX)?).ok()?;
                body.get("ThreadProject").cloned()
            })
            .collect::<Vec<_>>()
    };
    assert!(submissions(&mut d).is_empty());
    click(&mut d, "Save coding preferences");
    assert_eq!(
        submissions(&mut d),
        vec![json!({"thread":"thread", "record":"dev",
        "directory":"", "access":"policy", "policy":{"goal":"investigate","budget":"short"}})]
    );
}

fn show_account(d: &mut StageDouble, value: Value) {
    use lince_fiote_castle::session::{PREFIX, Status};
    let request = d
        .w()
        .store
        .out
        .drain(..)
        .filter_map(|row| match row {
            Bus::Run { id, spec, .. } if *spec == *format!("{PREFIX}\"Accounts\"") => Some(id),
            _ => None,
        })
        .last()
        .unwrap();
    reply(
        d.w(),
        request,
        Reply::new(Arc::new(Status {
            visible: json!({"accounts":[value]}),
            tokens: BTreeMap::new(),
        })),
    );
    d.pump();
}

#[test]
fn fiote_chat_only_is_a_personal_choice_in_a_narrow_new_thread() {
    use lince_content::bus::Progress;
    use lince_content::lang::Language;
    use lince_fiote_castle::session::{Status, WATCH};
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut d = StageDouble::new(content, block, [800., 580.]);
    install(d.w());
    let scope = d.w().kept_scope(ITEM);
    let panel = d
        .w()
        .within(scope, |w| Panel::new(w, ITEM, "Design", "", VIEW));
    panel.restore(
        d.w(),
        "",
        "",
        false,
        r#"{"include":"list","include_list":["Design"]}"#,
    );
    d.w().add_item(ITEM, "Fiote", panel.builder());
    d.place(ITEM, [0., 0.], [420., 520.], Lod::Live);
    d.attach();
    d.pump();
    let id = d
        .w()
        .store
        .out
        .iter()
        .rev()
        .find_map(|row| match row {
            Bus::Run { id, spec, .. } if spec.starts_with(WATCH) => Some(*id),
            _ => None,
        })
        .unwrap();
    let status = Status {
        visible: json!({"record":"Design","fiotes":[{"record":"Design","title":"Design"}]}),
        tokens: BTreeMap::new(),
    };
    d.w().apply_envelope(&Envelope {
        stamp: 0,
        body: Body::Progress {
            id,
            progress: Progress {
                partial: Some(Reply::new(Arc::new(status))),
                ..Default::default()
            },
        },
    });
    d.pump();
    show_account(
        &mut d,
        json!({"id":"local","route":"model",
            "provider_label":"Local model","used_by":["Design"],"state":"ready"}),
    );
    for (language, label) in [
        (Language::English, "Chat only for Design"),
        (Language::PortugueseBrazil, "Só conversa para Design"),
    ] {
        d.w().set_language(language);
        d.pump();
        click(&mut d, "Fiote settings");
        click_menu_item(&mut d, "Reply options", 430.);
        protected_control(&mut d, Role::CheckBox, label);
        let node = d.find(Role::CheckBox, label).unwrap();
        let [x, y, width, height] = d.node_rect(node).unwrap();
        assert!(x >= 0. && x + width <= 420.);
        assert!(height >= 30. && y >= 0. && y + height <= 520.);
    }
    d.w().set_language(Language::English);
}

fn mounted() -> StageDouble {
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut d = StageDouble::new(content, block, [1420., 2800.]);
    install(d.w());
    d.w().set_file_picker(Rc::new(|_, ask| {
        assert_eq!(ask.requester, ITEM);
        assert_eq!(ask.mode, FileMode::Read);
        assert_eq!(ask.scope, FileScope::File);
        Some(ITEM + 1)
    }));
    let scope = d.w().kept_scope(ITEM);
    let panel = d
        .w()
        .within(scope, |w| Panel::new(w, ITEM, "reference", "thread", VIEW));
    panel.restore(
        d.w(),
        "",
        "",
        false,
        r#"{"automatic":"local","last_to":{"":["automatic"]}}"#,
    );
    d.w().add_item(ITEM, "Fiote", panel.builder());
    d.place(ITEM, [0., 0.], [1390., 2730.], Lod::Live);
    d.attach();
    d.pump();
    click(&mut d, "New thread");
    let mut inspect = None;
    for row in d.w().store.out.drain(..) {
        if let Bus::Run { id, spec, .. } = row {
            assert!(!spec.starts_with(audio::INPUT));
            if let Some(body) = spec.strip_prefix(assistant::PREFIX)
                && matches!(
                    serde_json::from_str::<assistant::Command>(body).unwrap(),
                    assistant::Command::Inspect { .. }
                )
            {
                assert!(inspect.replace(id).is_none());
            }
        }
    }
    reply(
        d.w(),
        inspect.unwrap(),
        Reply::new(assistant::Answer::Receipt {
            receipt: json!({"state":"completed","request_id":"private-test"}),
            reply: PRIVATE.into(),
        }),
    );
    d.pump();
    click(&mut d, "Settings");
    click(&mut d, "AI");
    no_audio(d.w());
    for label in [
        "Check microphone (3 seconds)",
        "Test speaker",
        "Record wake example",
        "Import wake reference",
        "Check wake reference",
        "Clear wake reference",
    ] {
        protected(&mut d, label);
    }
    for (label, operation) in [
        ("Check microphone (3 seconds)", json!("Check")),
        (
            "Test speaker",
            json!({"Read":{
                "text":"This is Fiote. Your speaker is playing a test.",
                "voice":"",
                "volume":100
            }}),
        ),
    ] {
        click(&mut d, label);
        let run = take(d.w(), &operation);
        click(&mut d, "Stop test");
        stopped(d.w(), run);
        no_audio(d.w());
    }
    for gone in [
        "Listen for Hey Fiote",
        "End voice conversation",
        "Read last reply aloud",
        "Choose audio devices",
        "Dictate",
        "Stop and transcribe",
        "Insert recognized text",
        "Speech settings",
    ] {
        assert!(d.find(Role::Button, gone).is_none(), "{gone} is on the Voice page");
    }
    click(&mut d, "Advanced");
    take(d.w(), &json!("Forget"));
    protected(&mut d, CHOOSE);
    click(&mut d, CHOOSE);
    d
}

fn address(w: &World, member: &str) -> Call {
    Call {
        subject: subject(w, ITEM).unwrap(),
        ..desktop(&format!("fiote-voice/{member}"), Value::Null)
    }
}

fn picked(w: &mut World) {
    w.shell_event(&ShellEvent::FileGranted {
        item: ITEM,
        grants: vec![FileGrant {
            source: GRANT.into(),
            name: "synthetic".into(),
            scope: FileScope::File,
            mode: FileMode::Read,
        }],
    });
    w.file_picker_closed(ITEM + 1);
    w.flush();
}

fn no_audio(w: &World) {
    assert!(
        !w.store
            .out
            .iter()
            .any(|row| matches!(row,Bus::Run{spec,..} if spec.starts_with(audio::INPUT)))
    );
}

fn take(w: &mut World, expected: &Value) -> u64 {
    let mut rows = w.store.out.drain(..).filter_map(|request| match request {
        Bus::Run { id, spec, .. } => spec
            .strip_prefix(audio::INPUT)
            .map(|body| (id, serde_json::from_str::<audio::Command>(body).unwrap())),
        _ => None,
    });
    let (id, command) = rows.next().expect("Missing native Assistant voice command");
    assert!(rows.next().is_none(), "Duplicate voice operation");
    assert_eq!(command.owner, ITEM.to_string());
    assert_eq!(command.view, VIEW);
    assert!(command.microphone.is_none() && command.speaker.is_none());
    assert_eq!(json!(command.op), *expected);
    id
}

pub(super) fn exercise(cases: &mut Cases) {
    let mut d = mounted();
    let check = address(d.w(), "Check");
    click(&mut d, IMPORT);
    click(&mut d, CANCEL);
    picked(d.w());
    let import = address(d.w(), "Import");
    assert!(handle(d.w(), Intent::Check(import), true).is_err());
    no_audio(d.w());
    click(&mut d, CHECK);
    let stale = handle(d.w(), Intent::Check(check.clone()), true).unwrap();
    click(&mut d, CANCEL);
    click(&mut d, CHECK);
    assert!(handle(d.w(), apply(&check, stale["guard"].clone()), true).is_err());
    click(&mut d, CANCEL);
    let mut current_listener = None;
    for (member, label, op) in [
        ("Devices", "Allow one device scan", json!("Devices")),
        ("Check", CHECK, json!("Check")),
        ("Example", "Allow one wake recording", json!("Example")),
        (
            "SaveExamples",
            "Allow saving wake examples",
            json!("SaveExamples"),
        ),
        ("Forget", "Allow discarding wake examples", json!("Forget")),
        ("Import", IMPORT, json!({"Import":{"path":GRANT}})),
        (
            "Read",
            "Allow reading the last reply aloud",
            json!({"Read":{"text":PRIVATE,"voice":"","volume":100}}),
        ),
        (
            "Listen",
            "Allow wake listening",
            json!({"Listen":{"mode":"Wake","target":null,"routing":true}}),
        ),
        (
            "EndConversation",
            "Allow ending this conversation",
            json!("EndConversation"),
        ),
    ] {
        let call = address(d.w(), member);
        assert!(handle(d.w(), Intent::Check(call.clone()), true).is_err());
        protected(&mut d, label);
        click(&mut d, label);
        if member == "Import" {
            assert!(handle(d.w(), Intent::Check(call.clone()), true).is_err());
            picked(d.w());
        }
        let w = d.w();
        let other = if member == "Check" {
            "Devices"
        } else {
            "Check"
        };
        let changed = address(w, other);
        for invalid in [
            changed,
            Call {
                args: json!({"text":"replacement"}),
                ..call.clone()
            },
            Call {
                subject: Pid::generate().ulid(),
                ..call.clone()
            },
            Call {
                part: vec!["unauthorized".into()],
                ..call.clone()
            },
        ] {
            assert!(handle(w, Intent::Check(invalid), true).is_err());
        }
        if !matches!(member, "Forget" | "SaveExamples" | "Import") {
            assert!(handle(w, Intent::Check(call.clone()), false).is_err());
        }
        let checked = handle(w, Intent::Check(call.clone()), true)
            .unwrap_or_else(|e| panic!("Voice check {member}: {e}"));
        assert_eq!(checked["review"], true);
        if member == "Read" {
            for args in [json!({"voice":"replacement"}), json!({"volume":0})] {
                let altered = Call { args, ..call.clone() };
                assert!(handle(w, Intent::Check(altered.clone()), true).is_err());
                assert!(handle(w, apply(&altered, checked["guard"].clone()), true).is_err());
            }
        }
        assert!(handle(w, apply(&call, Value::Null), true).is_err());
        no_audio(w);
        let request = apply(&call, checked["guard"].clone());
        let result = handle(w, request.clone(), true).unwrap();
        assert_eq!(
            result["outcome"],
            json!({"queued":true,"member":call.member})
        );
        for private in [VIEW, GRANT, PRIVATE] {
            assert!(
                !result.to_string().contains(private) && !checked.to_string().contains(private)
            );
        }
        let id = take(w, &op);
        assert!(handle(w, request, true).is_err());
        no_audio(w);
        if member == "Listen" {
            current_listener = Some(id);
        } else {
            reply(
                w,
                id,
                Reply::new(audio::Feedback::Note("Synthetic receipt".into())),
            );
        }
        cases.save("fiote-voice",member,json!({
            "kind":"mounted local Fiote Assistant with synthetic outbox",
            "queued":true,"review":true,"hardware":false,
            "receipt":nucleus::json::sha256_hex(&(&call,&result)).unwrap(),
            "refusal":"No direct permission, other voice action, substituted arguments or grant, wrong guard and replay were refused"
        }));
    }
    let release = |revision| {
        Intent::Release(Revision {
            uid: "mounted".into(),
            revision,
        })
    };
    assert_eq!(
        handle(d.w(), release(2), true).unwrap()["released_voice"],
        0
    );
    assert!(d.w().run_state(current_listener.unwrap()).is_some());
    assert_eq!(
        handle(d.w(), release(1), true).unwrap()["released_voice"],
        1
    );
    stopped(d.w(), current_listener.unwrap());
    click(&mut d, CHECK);
    let reviewed = handle(d.w(), Intent::Check(check.clone()), true).unwrap();
    handle(d.w(), apply(&check, reviewed["guard"].clone()), true).unwrap();
    let capture = take(d.w(), &json!("Check"));
    click(&mut d, CANCEL);
    stopped(d.w(), capture);
    no_audio(d.w());
    click(&mut d, CHECK);
    let stale = handle(d.w(), Intent::Check(check.clone()), true).unwrap();
    click(&mut d, "← New thread");
    assert!(handle(d.w(), apply(&check, stale["guard"].clone()), true).is_err());
    take(d.w(), &json!("Forget"));
}

#[test]
fn all_nine_voice_actions_need_a_separate_local_choice_and_review() {
    let mut cases = Cases::default();
    exercise(&mut cases);
    assert_eq!(cases.receipts.len(), 9);
}

#[test]
fn leaving_permissions_stops_a_granted_wake_recording_and_discards_late_audio() {
    let mut d = mounted();
    let call = address(d.w(), "Example");
    click(&mut d, "Allow one wake recording");
    let reviewed = handle(d.w(), Intent::Check(call.clone()), true).unwrap();
    handle(d.w(), apply(&call, reviewed["guard"].clone()), true).unwrap();
    let run = take(d.w(), &json!("Example"));
    click(&mut d, "← New thread");
    stopped(d.w(), run);
    take(d.w(), &json!("Forget"));
}

#[test]
fn fiote_switching_accounts_keeps_a_late_check_on_its_own_account() {
    use lince_fiote_castle::session::{PREFIX, Status};

    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut d = StageDouble::new(content, block, [1340., 1460.]);
    install(d.w());
    let scope = d.w().kept_scope(ITEM);
    let panel = d
        .w()
        .within(scope, |w| Panel::new(w, ITEM, "reference", "thread", VIEW));
    d.w().add_item(ITEM, "Fiote", panel.builder());
    d.place(ITEM, [0., 0.], [1300., 1400.], Lod::Live);
    d.attach();
    d.pump();
    let pending = |d: &mut StageDouble, operation: &str| {
        d.w()
            .store
            .out
            .drain(..)
            .filter_map(|row| match row {
                Bus::Run { id, spec, .. }
                    if spec.starts_with(PREFIX) && spec.contains(operation) =>
                {
                    Some(id)
                }
                _ => None,
            })
            .last()
            .unwrap_or_else(|| panic!("missing {operation}"))
    };
    let answer = |d: &mut StageDouble, id, visible| {
        reply(
            d.w(),
            id,
            Reply::new(Arc::new(Status {
                visible,
                tokens: BTreeMap::new(),
            })),
        );
        d.pump();
    };
    click(&mut d, "Settings");
    click(&mut d, "AI");
    let list = pending(&mut d, "\"Accounts\"");
    answer(
        &mut d,
        list,
        json!({"accounts":[
            {"id":"openai:none:first:","route":"model","provider_label":"First account","used_by":["reference"],"state":"ready"},
            {"id":"openai:none:second:","route":"model","provider_label":"Second account","used_by":["reference"],"state":"ready"}
        ]}),
    );
    click(&mut d, "First account");
    protected(&mut d, "Check");
    protected(&mut d, "Send a test message");
    click(&mut d, "Check");
    let check = pending(
        &mut d,
        r#""RefreshModels":{"account":"openai:none:first:"}"#,
    );
    click(&mut d, "Back to providers");
    click(&mut d, "Second account");
    click(&mut d, "Check");
    let note = d.find(Role::Label, "Account status").unwrap();
    assert_eq!(
        d.w().text_of(note).as_deref(),
        Some("Waiting for the provider…")
    );
    answer(&mut d, check, json!({"saved":"First account answered"}));
    assert_eq!(
        d.w().text_of(note).as_deref(),
        Some("Waiting for the provider…")
    );
}

#[test]
fn fiote_repair_offers_private_recovery_on_the_original_provider_list() {
    use lince_fiote_castle::session::{Browser, PREFIX, Status};
    let (content, block) =
        headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
    let mut d = StageDouble::new(content, block, [1340., 1460.]);
    install(d.w());
    let calls = Rc::new(std::cell::Cell::new(0));
    let launched = calls.clone();
    d.w().set_ext(Rc::new(Browser(Rc::new(move |_, url, _| {
        assert_eq!(url, "https://example.invalid/private");
        launched.set(launched.get() + 1);
    }))));
    let scope = d.w().kept_scope(ITEM);
    let panel = d
        .w()
        .within(scope, |w| Panel::new(w, ITEM, "reference", "thread", VIEW));
    d.w().add_item(ITEM, "Fiote", panel.builder());
    d.place(ITEM, [0., 0.], [1300., 1400.], Lod::Live);
    d.attach();
    d.pump();
    click(&mut d, "Settings");
    click(&mut d, "AI");
    show_account(
        &mut d,
        json!({"id":"work-slot","route":"model","provider":"chatgpt",
        "hint":"a…@example.org","nickname":"Work","used_by":["different-fiote"],"state":"sign-in-again"}),
    );
    protected(&mut d, "Sign in again");
    click(&mut d, "Sign in again");
    let start = d
        .w()
        .store
        .out
        .drain(..)
        .find_map(|r| match r {
            Bus::Run { id, spec, .. }
                if spec.starts_with(PREFIX)
                    && spec.contains(r#""Reauthenticate":{"account":"work-slot"}"#) =>
            {
                Some(id)
            }
            _ => None,
        })
        .unwrap();
    reply(
        d.w(),
        start,
        Reply::new(Arc::new(Status {
            visible: json!({
                "record":"different-fiote",
                "login_pending":true,
                "login_attempt":"work-attempt",
                "login_url":"https://example.invalid/private"
            }),
            tokens: BTreeMap::new(),
        })),
    );
    d.pump();
    assert_eq!(calls.get(), 1);
    for name in ["Open again", "Copy link", "Cancel"] {
        protected(&mut d, name);
    }
    click(&mut d, "Open again");
    assert_eq!(calls.get(), 2);
    click(&mut d, "Cancel");
    let cancels: Vec<_> = d
        .w()
        .store
        .out
        .iter()
        .filter_map(|r| {
            let Bus::Run { spec, .. } = r else {
                return None;
            };
            let request: Value = serde_json::from_str(spec.strip_prefix(PREFIX)?).unwrap();
            request.get("BrowserCancel").cloned()
        })
        .collect();
    assert_eq!(
        cancels,
        [json!({"record":"different-fiote","attempt":"work-attempt"})]
    );
}
