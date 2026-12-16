//! A synthetic Assistant with a local outbox. No adapter, device, file,
//! network connection or provider runs. Inspect the exact native command.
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
const CHOOSE: &str = "One-time voice permissions";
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

fn protected(d: &mut StageDouble, label: &str) {
    let node = d
        .find(Role::Button, label)
        .unwrap_or_else(|| panic!("No protected voice button {label}"));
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
                }),
            );
        } else {
            d.w().add_item(ITEM, "Fiote", panel.builder());
        }
        d.place(ITEM, [0., 0.], [1300., 2480.], Lod::Live);
        d.attach();
        d.pump();
        if !thread_tools {
            let open = d.find(Role::Button, "Manage Fiote").unwrap();
            assert!(
                control::catalog(d.w(), ITEM)
                    .unwrap()
                    .iter()
                    .any(|p| p.node == open)
            );
            click(&mut d, "Manage Fiote");
            click(&mut d, "Agent");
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
                "questions":[{"thread":"thread","request":{"id":"q","url":"https://fixture.invalid/",
                    "prompt":"Synthetic private choice"}}],
                "agent_activity":[{"thread":"thread","permission":{"id":"g",
                    "options":[{"id":"yes","label":"Allow synthetic choice"}]}}],
                "agent_info":{"loginUrl":"https://fixture.invalid/login"}
            }),
            tokens: BTreeMap::from([("thread".into(), Arc::from("synthetic-credential"))]),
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
        if thread_tools {
            for label in [
                "Open conversation tools",
                "Close conversation tools",
                "Copy MCP connection",
                "Copy private tool token",
                "Copy requested URL",
                "Continue after browser interaction",
                "Decline",
                "Cancel",
            ] {
                protected(&mut d, label);
            }
        } else {
            for label in [
                "Allow synthetic choice",
                "Dismiss permission request",
                "Save agent",
                "Copy agent sign-in link",
                "Browse and add directory",
                "Log out of agent",
            ] {
                protected(&mut d, label);
            }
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
    d.w().add_item(ITEM, "Fiote", panel.builder());
    d.place(ITEM, [0., 0.], [1390., 2730.], Lod::Live);
    d.attach();
    d.pump();
    click(&mut d, "Manage Fiote");
    click(&mut d, "Assistant");
    // Fulfil the page's initial inspection with a completed local reply.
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
    for label in [
        CHOOSE,
        "Check microphone (3 seconds)",
        "Listen for Hey Fiote",
        "Import wake reference",
        "Enable automatic spoken replies",
        "Read last reply aloud",
        "End voice conversation",
    ] {
        protected(&mut d, label);
    }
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
    // A pending file answer must not outlive its private choice.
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
            json!({"Read":{"text":PRIVATE}}),
        ),
        (
            "Listen",
            "Allow wake listening",
            json!({"Listen":{"mode":"Wake","target":null,"routing":false}}),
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
    assert!(d.w().run_state(current_listener.unwrap()).is_none());
    click(&mut d, CHECK);
    let stale = handle(d.w(), Intent::Check(check.clone()), true).unwrap();
    click(&mut d, "Back to conversations");
    assert!(handle(d.w(), apply(&check, stale["guard"].clone()), true).is_err());
    // The manual teardown releases this view's in-memory examples.
    take(d.w(), &json!("Forget"));
}

#[test]
fn all_nine_voice_actions_need_a_separate_local_choice_and_review() {
    let mut cases = Cases::default();
    exercise(&mut cases);
    assert_eq!(cases.receipts.len(), 9);
}
