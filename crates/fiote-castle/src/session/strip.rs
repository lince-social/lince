//! The one place that asks (Fiote.md, Conversation): directly above the composer, what waits for
//! the person in this thread. Workspace access, an agent's permission, a private question, a
//! sign-in and changed instructions, one at a time and the most urgent first, with "1 of 2" when
//! there are more. Each keeps its own scope, expiry and authority: answering one never answers
//! the next, and one that changed while it was read is replaced, never answered as the old one.
use super::*;
use lince_content::style::Align;
use lince_controls::icon::Icon;

/// One thing that waits for the person.
#[derive(Clone, PartialEq)]
enum Ask {
    /// An agent asks permission (`Status::agent_activity`).
    Permission(String, Value),
    /// A private question (`Status::questions`): its request.
    Question(String, Value),
    /// A sign-in the Fiote started waits in the browser.
    SignIn(String),
    /// The pinned instructions changed since the thread began.
    Instructions,
    /// A spoken request was heard and not sent: its recovery (`request.text`).
    Recovery(Value),
}

/// What waits in the shown thread, most urgent first.
fn asks(p: &Panel, s: &Value) -> Vec<Ask> {
    let thread = p.thread.borrow().clone();
    let actor = |item: &Value| {
        let record = text(item, "record");
        array(&s["fiotes"])
            .iter()
            .find(|f| text(f, "record") == record)
            .map(|f| text(f, "title"))
            .filter(|title| !title.is_empty())
            .unwrap_or(record)
            .to_owned()
    };
    let mut out: Vec<Ask> = array(&s["agent_activity"])
        .iter()
        .filter(|a| text(a, "thread") == thread && !a["permission"].is_null())
        .map(|a| Ask::Permission(actor(a), a.clone()))
        .collect();
    out.extend(
        array(&s["questions"])
            .iter()
            .filter(|q| text(q, "thread") == thread && !text(&q["request"], "id").is_empty())
            .map(|q| Ask::Question(actor(q), q.clone())),
    );
    let url = text(s, "login_url");
    if s["login_pending"] == true && !url.is_empty() {
        out.push(Ask::SignIn(url.to_owned()));
    }
    let session = &s["session"];
    if session["changed"] == true && text(session, "thread") == thread {
        out.push(Ask::Instructions);
    }
    out
}

/// The strip under `parent`; `access` draws the workspace access this thread asked for.
pub(super) fn mount(
    p: &Rc<Panel>,
    w: &mut World,
    parent: NodeIdx,
    access: impl FnOnce(&mut World, NodeIdx),
) {
    let slot = look::stack(w, parent);
    access(w, slot);
    let panel = p.clone();
    let all = w.memo(move |w| {
        w.get(panel.redraw);
        w.get(panel.target_changed);
        w.get(panel.voice_changed);
        let data = panel.data.borrow().clone();
        let mut all = data.map_or_else(Vec::new, |s| asks(&panel, &s.visible));
        if let Some(v) = panel.voice.borrow().recovery.clone() {
            all.push(Ask::Recovery(v));
        }
        all
    });
    let at = w.signal(0usize);
    let current = w.memo(move |w| {
        let all = w.read(all);
        let i = w.get(at).min(all.len().saturating_sub(1));
        all.get(i).cloned()
    });
    let count = w.memo(move |w| w.read(all).len());
    listening(p, w, parent);
    let strip = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.)).max_w(720.),
        Visual::NONE,
    );
    let panel = p.clone();
    w.effect(move |w| {
        let Some(ask) = w.read(current) else { return };
        let p = panel.clone();
        w.untrack(|w| {
            let card = w.node(
                strip,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.)).pad(8.).gap(8.),
                Visual {
                    fill: SIDE,
                    radius: look::RADIUS,
                    ..Visual::NONE
                },
            );
            let top = w.node(
                card,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.))
                    .gap(4.)
                    .align(Align::Start, Align::Centre),
                Visual::NONE,
            );
            let who: &str = match &ask {
                Ask::Permission(actor, _) => &format!("{actor} asks permission"),
                Ask::Question(actor, _) => &format!("{actor} asks you privately"),
                Ask::SignIn(_) => "A sign-in waits in the browser",
                Ask::Instructions => "The instructions changed",
                Ask::Recovery(_) => "A spoken request was not sent",
            };
            // Announced as it appears; it never takes the keyboard from the message field.
            let said = w.label(
                top,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::SMALL, SECONDARY),
                who,
            );
            w.semantics(
                said,
                Semantics {
                    role: Role::Label,
                    name: Some(who.into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            let count_line = w.node(
                top,
                NodeKind::Box,
                LayoutStyle::row()
                    .gap(4.)
                    .align(Align::Start, Align::Centre),
                Visual::NONE,
            );
            w.effect(move |w| {
                let n = w.read(count);
                if n < 2 {
                    return;
                }
                let i = w.get(at).min(n - 1);
                w.untrack(|w| {
                    look::label(
                        w,
                        count_line,
                        look::SMALL,
                        SECONDARY,
                        &format!("{} of {n}", i + 1),
                    );
                    if i > 0 {
                        icon_plain(
                            w,
                            count_line,
                            Icon::Previous,
                            "Previous request",
                            move |w| w.set(at, i - 1),
                        );
                    }
                    if i + 1 < n {
                        icon_plain(w, count_line, Icon::Next, "Next request", move |w| {
                            w.set(at, i + 1)
                        });
                    }
                });
            });
            match ask {
                Ask::Recovery(v) => {
                    let body = operator_group(w, card);
                    look::paragraph(w, body, look::BODY, look::INK, text(&v["request"], "text"));
                    let row = look::wrap_row(w, body);
                    let recovery = v.clone();
                    p.button(w, row, "Recover unsent voice request", move |p, w| {
                        p.recover_voice(w, &recovery)
                    });
                    let copy = text(&v["request"], "text").to_owned();
                    plain(w, row, "Copy unsent request", move |w| w.copy_text(&copy));
                }
                Ask::Permission(_, activity) => permission(&p, w, card, &activity),
                Ask::Question(_, q) => {
                    questions::card(&p, w, card, text(&q, "record"), &q["request"])
                }
                Ask::SignIn(url) => {
                    let body = operator_group(w, card);
                    look::label(
                        w,
                        body,
                        look::BODY,
                        look::INK,
                        "Finish signing in to let this Fiote answer.",
                    );
                    p.browser(w, body, "Open sign-in page", &url);
                    let q = p.clone();
                    plain(w, body, "Open Providers", move |w| q.open_account(w));
                }
                Ask::Instructions => {
                    let body = operator_group(w, card);
                    look::paragraph(
                        w,
                        body,
                        look::BODY,
                        look::INK,
                        "This thread still answers from the instructions it began with.",
                    );
                    let thread = p.thread.borrow().clone();
                    p.send_button(
                        w,
                        body,
                        "Use the new instructions",
                        "RefreshInstructions",
                        p.fields(json!({"thread":thread})),
                    );
                }
            }
        });
    });
}

/// An agent's permission: what it asks for, its options and Dismiss.
fn permission(p: &Rc<Panel>, w: &mut World, card: NodeIdx, activity: &Value) {
    let body = operator_group(w, card);
    // A multi-line command or patch can exceed the height of the Castle.
    // Keep the decision buttons in view while the person reads the request.
    let details = w.node(
        body,
        NodeKind::Scroll,
        LayoutStyle {
            max: [f32::INFINITY, 120.],
            ..LayoutStyle::column().w(Sizing::Fill(1.)).gap(8.).scroll_y()
        },
        Visual::NONE,
    );
    caption(w, details, text(activity, "title"));
    let permission = &activity["permission"];
    look::paragraph(
        w,
        details,
        look::BODY,
        look::INK,
        text(permission, "details"),
    );
    let row = look::wrap_row(w, body);
    let choice = |w: &mut World, label: &str, option: &Value| {
        let fields = json!({"record":activity["record"], "thread":activity["thread"],
            "request":permission["id"],"option":option});
        p.operator_button(w, row, label, move |p, w| {
            answer(p, w, "AgentPermission", fields.clone())
        });
    };
    for opt in array(&permission["options"]) {
        choice(w, text(opt, "label"), &opt["id"]);
    }
    choice(w, "Dismiss permission request", &Value::Null);
}

/// A decision returns the asking Fiote's settings. Keep the conversation on its
/// own target and refresh the whole thread, including the other requests.
pub(super) fn answer(p: &Rc<Panel>, w: &mut World, name: &str, fields: Value) {
    p.quiet(w, name, fields, |p, w, reply| {
        if reply.is_some() {
            p.inspect(w);
        }
    });
}

/// While a voice conversation listens in this view: one line that says so, and Stop.
fn listening(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .max_w(720.)
            .gap(8.)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let panel = p.clone();
    let on = w.memo(move |w| {
        w.get(panel.voice_changed);
        w.get(panel.voice_status);
        panel.listening()
    });
    let panel = p.clone();
    w.effect(move |w| {
        if !w.read(on) {
            return;
        }
        w.untrack(|w| {
            let n = w.label(
                line,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::text(look::SMALL, look::INK),
                "Voice conversation · listening",
            );
            w.semantics(
                n,
                Semantics {
                    role: Role::Label,
                    name: Some("Voice conversation".into()),
                    value: Some("Listening".into()),
                    live: Some(lince_content::rows::Live::Polite),
                    ..Default::default()
                },
            );
            panel.operator_button(w, line, "Stop listening", |p, w| {
                if let Err(message) = p.end_conversation(w) {
                    w.set(p.voice_status, message.into());
                }
                w.notify(p.voice_changed.id);
            });
        });
    });
}
