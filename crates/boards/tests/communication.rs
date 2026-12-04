//! Communication without media (M1–M59): the call bar on a thread page and the call window,
//! through the stage double and the test protocol.

mod common;

use common::{row, snapshot};
use lince_boards::Kind;
use lince_boards::communication::{CallDef, NO_MEDIA};
use lince_boards::outbox::Action;
use lince_boards::threads::ThreadsDef;
use lince_content::bus::{Request, Value};
use lince_content::harness::{StageDouble, Wait};
use lince_content::rows::Role;
use lince_content::vocab::Lod;

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

fn sub_of(d: &StageDouble, query: &str) -> Option<u32> {
    d.c.w.store.out.iter().rev().find_map(|r| match r {
        Request::Subscribe { sub, query: q, .. } if &**q == query => Some(*sub),
        _ => None,
    })
}

#[test]
fn the_call_bar_shows_presence_and_history_and_the_window_manages_the_group() {
    let (mut d, b) = common::setup();
    d.w().add_item(
        1,
        "Threads",
        b.builder(Kind::Threads(ThreadsDef {
            record: 7,
            threads: 90,
            messages: 91,
        })),
    );
    d.w()
        .add_item(2, "Call", b.builder(Kind::CallWindow(CallDef)));
    d.place(1, [0.0, 0.0], [520.0, 900.0], Lod::Live);
    d.place(2, [1300.0, 0.0], [500.0, 900.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(&mut d, 90, 1, vec![row(201, &[("head", t("Thread 1"))])]);
    d.pump();
    let calls = sub_of(&d, "calls of thread 201").expect("the thread's calls");
    snapshot(
        &mut d,
        calls,
        1,
        vec![
            row(
                400,
                &[
                    ("kind", t("live")),
                    ("name", t("Ana")),
                    ("source", t("Home")),
                ],
            ),
            row(
                401,
                &[
                    ("kind", t("finished")),
                    ("name", t("Bo")),
                    ("created_at", t("2026-11-20T10:00:00Z")),
                    ("amount", Value::Int(125)),
                ],
            ),
        ],
    );
    d.pump();
    d.wait(
        Wait::Value(
            Role::Label,
            "status".into(),
            "Call available · Ana (Home)".into(),
        ),
        3,
    )
    .unwrap();
    d.wait(
        Wait::Visible(
            Role::Label,
            "Call · Bo · 2026-11-20T10:00:00Z · 2m 5s".into(),
        ),
        3,
    )
    .unwrap();
    assert!(d.find(Role::Dialog, "Thread call").is_none());
    d.click(Role::Button, "Audio call").unwrap();
    d.wait(Wait::Visible(Role::Label, "Thread call".into()), 3)
        .unwrap();
    let members = sub_of(&d, "call membership of thread 201").expect("the membership");
    snapshot(
        &mut d,
        members,
        1,
        vec![
            row(
                500,
                &[
                    ("kind", t("person")),
                    ("name", t("Ana")),
                    ("personal", Value::Bool(false)),
                ],
            ),
            row(
                501,
                &[
                    ("kind", t("member")),
                    ("name", t("Home")),
                    ("visibility", t("accepted")),
                ],
            ),
            row(
                502,
                &[
                    ("kind", t("organ")),
                    ("name", t("Work")),
                    ("preferred", Value::Bool(true)),
                ],
            ),
            row(
                503,
                &[
                    ("kind", t("organ")),
                    ("name", t("School")),
                    ("preferred", Value::Bool(false)),
                ],
            ),
        ],
    );
    d.pump();
    d.click(Role::Button, "Ana").unwrap();
    d.wait(Wait::Visible(Role::Button, "Ana".into()), 3)
        .unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Ana").unwrap())
            .as_deref(),
        Some("✓ Ana")
    );
    d.wait(
        Wait::Value(Role::Label, "status".into(), NO_MEDIA.into()),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Admit Ana").unwrap();
    d.wait(
        Wait::Visible(Role::Button, "Revoke admission for Ana".into()),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Remove Home from group").unwrap();
    d.wait(Wait::Visible(Role::Label, "Home · removed".into()), 3)
        .unwrap();
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Mutate { record: 501, .. }))
    );
    d.wait(Wait::Visible(Role::Button, "Work".into()), 3)
        .unwrap();
    assert_eq!(
        d.c.w
            .text_of(d.find(Role::Button, "Work").unwrap())
            .as_deref(),
        Some("✓ Work")
    );
    d.click(Role::Button, "School").unwrap();
    d.click(Role::Button, "Create group invitation").unwrap();
    let sent = b.outbox().pending();
    assert!(
        matches!(&sent.last().unwrap().1, Action::InviteGroup { thread: 201, name, organs } if &**name == "Group conversation" && organs == &vec![502, 503])
    );
    common::receipt(&mut d, 900, sent.last().unwrap().0, None);
    d.pump();
    d.wait(
        Wait::Value(
            Role::Label,
            "status".into(),
            "New group created. Open it after the other Organs accept; join it separately.".into(),
        ),
        3,
    )
    .unwrap();
    d.click(Role::Button, "Close").unwrap();
    d.wait(Wait::Absent(Role::Label, "Thread call".into()), 3)
        .unwrap();
}
