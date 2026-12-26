use super::*;
use forms::{form, line, text};
use lince_content::style::Align;

fn status(row: &Value, snap: &Value) -> (String, String, u32) {
    let c = &row["contact"];
    if row["slug"] == "local-organ" {
        let count = rows(snap, "roster")
            .iter()
            .find(|r| r["uid"] == row["uid"])
            .and_then(|r| r["extension"]["cells"].as_array())
            .map(Vec::len);
        let devices = match count {
            None => look::tr_text("Set up devices").to_owned(),
            Some(1) => look::tr_text("1 device").to_owned(),
            Some(n) => format!("{n} {}", look::tr_text("devices")),
        };
        return (look::tr_text("This Cell").into(), devices, look::INK);
    }
    if !c.is_object() {
        return (
            string(row, "body").into(),
            look::tr_text("Address only").into(),
            look::MUTED,
        );
    }
    let mut identity = pages::fingerprint(string(c, "node_id"));
    let (state, ink) = if c["trust"] == "blocked" {
        (look::tr_text("Blocked"), look::DANGER)
    } else if c["pending_introduction"] == true {
        (look::tr_text("Pending"), look::WARNING)
    } else if c["trust"] != "known" {
        (look::tr_text("Unverified"), look::WARNING)
    } else {
        (look::tr_text("Known"), look::INK)
    };
    if c["trust"] == "blocked" {
        return (identity, state.into(), ink);
    }
    if c["organ_access"]["granted"] == true {
        identity.push_str(" · Login available");
    }
    if let (Some(send), Some(receive)) = (c["sync_out"].as_bool(), c["sync_in"].as_bool()) {
        identity.push_str(match (send, receive) {
            (true, true) => " · Two-way sync",
            (true, false) => " · Send only",
            (false, true) => " · Receive only",
            (false, false) => " · Sync off",
        });
    }
    let queued = c["delivery_status"]["queued_operations"]
        .as_u64()
        .unwrap_or_default();
    if queued > 0 {
        identity.push_str(&format!(" · {queued} queued"));
    }
    (identity, state.into(), ink)
}

fn link(
    w: &mut W,
    parent: Node,
    name: &str,
    subtitle: &str,
    state: &str,
    ink: u32,
    open: impl Fn(&mut W) + 'static,
) {
    let row = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.))
            .min_h(look::BUTTON_MIN_H)
            .pad(look::COLUMN_GAP)
            .gap(look::COLUMN_GAP)
            .align(Align::Start, Align::Centre),
        look::control_visual(),
    );
    let main = look::column(w, row, look::INPUT_PAD);
    look::paragraph(w, main, look::LEAD, look::INK, name);
    if !subtitle.is_empty() {
        look::paragraph(w, main, look::SMALL, look::MUTED, subtitle);
    }
    if !state.is_empty() {
        look::label(w, row, look::SMALL, ink, state);
    }
    look::label(w, row, look::SECTION, look::MUTED, "›");
    look::make_button(w, row, Some(name.into()), open);
    w.set_navigates(row, true);
    look::hover_visual(
        w,
        row,
        look::control_visual(),
        Visual {
            fill: look::HOVER_TINT,
            ..look::button_visual()
        },
    );
}

pub(super) fn organs(w: &mut W, root: Node, snap: Signal<Value>, nav: Nav) {
    let bar = look::row(w, root, look::COLUMN_GAP);
    look::value_label(
        w,
        bar,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::SECTION,
        look::INK,
        "Organ count",
        move |w| {
            let v = w.get(snap);
            match rows(&v, "organs").len() {
                0 if v.is_null() => look::tr_text("Loading Organs…").into(),
                1 => "1 Organ".into(),
                n => format!("{n} Organs").into(),
            }
        },
    );
    look::primary_button(w, bar, look::tr_text("Register Organ"), move |w| {
        nav.open(w, Route::Register)
    });
    let list = look::stack(w, root);
    look::keyed(
        w,
        list,
        move |w| {
            let data = w.get(snap);
            let mut items = rows(&data, "organs")
                .iter()
                .map(|row| {
                    let (sub, state, ink) = status(row, &data);
                    let uid = string(row, "uid").to_owned();
                    let name = string(row, "head");
                    (
                        row["slug"] != "local-organ",
                        uid.clone(),
                        if name.is_empty() {
                            uid
                        } else {
                            name.to_owned()
                        },
                        sub,
                        state,
                        ink,
                    )
                })
                .collect::<Vec<_>>();
            items.sort_by_key(|row| row.0);
            items
        },
        move |w, parent, (_, uid, name, sub, state, ink)| {
            let part = look::column(w, parent, 0.);
            let uid = uid.clone();
            link(w, part, name, sub, state, *ink, move |w| {
                nav.open(w, Route::Organ(uid.clone(), Detail::Summary))
            });
            part
        },
    );
    let empty = look::column(w, root, 0.);
    w.effect(move |w| {
        let data = w.get(snap);
        if !data.is_null() && rows(&data, "organs").is_empty() {
            w.untrack(|w| {
                note(
                    w,
                    empty,
                    look::tr_text("Add a contact with a pairing code or register an address."),
                )
            });
        }
    });
    let more = look::wrap_row(w, root);
    button(w, more, look::tr_text("My devices"), move |w| nav.open(w, Route::Devices));
    button(w, more, look::tr_text("Local settings"), move |w| {
        nav.open(w, Route::Settings)
    });
}

pub(super) fn register(p: &Rc<Panel>, w: &mut W, root: Node, nav: Nav, snap: Signal<Value>) {
    note(
        w,
        root,
        look::tr_text("Save an address without pairing or granting access."),
    );
    let name = field(w, root, look::tr_text("Name"), "", 256);
    let address = field(w, root, look::tr_text("Address"), "", 2048);
    let saved = w.signal(None::<(String, String)>);
    let panel = p.clone();
    let status = p.feedback();
    let send = look::action_button(
        w,
        root,
        look::tr_text("Save Organ"),
        p.busy,
        look::ActionStyle::Primary,
        move |w| {
            let head = value(w, name);
            let body = value(w, address);
            for (field, input, problem) in [
                (name, &head, look::tr_text("Enter an Organ name.")),
                (address, &body, look::tr_text("Enter an address.")),
            ] {
                if input.trim().is_empty() {
                    w.set_focus(Some(field));
                    w.set(status, problem.into());
                    return;
                }
            }
            let payload = json!({"action":"register-organ","head":head.trim(),"body":body.trim()});
            panel.call(w, Request::Organ(Command::Act(payload)), move |w, v| {
                if let Some(id) = v["created"].as_str() {
                    if value(w, name) == head && value(w, address) == body {
                        w.set_field_text(name, "");
                        w.set_field_text(address, "");
                    }
                    w.set(saved, Some((id.to_owned(), head.clone())));
                    w.set(status, format!("Registered {}", head.trim()).into());
                }
            });
        },
    );
    look::on_submit(w, name, move |w| w.set_focus(Some(address)));
    look::on_submit(w, address, move |w| w.set_focus(Some(send)));
    w.effect(move |w| {
        if let Some((id, label)) = w.get(saved) {
            let data = w.get(snap);
            if rows(&data, "organs")
                .iter()
                .any(|r| r["uid"] == id && r["head"] == label.trim())
            {
                w.untrack(|w| {
                    button(w, root, look::tr_text("Open registered Organ"), move |w| {
                        nav.open(w, Route::Organ(id.clone(), Detail::Summary))
                    })
                });
            }
        }
    });
}

pub(super) fn details(
    p: &Rc<Panel>,
    w: &mut W,
    body: Node,
    snap: Signal<Value>,
    nav: Nav,
    uid: &str,
    detail: Detail,
) {
    let uid = uid.to_owned();
    let reload = w.signal(0u32);
    let panel = p.clone();
    let key = uid.clone();
    let available = w.memo(move |w| {
        let v = w.get(snap);
        rows(&v, "organs")
            .iter()
            .find(|r| r["uid"] == key)
            .map(|r| (r["slug"] == "local-organ", r["contact"].is_object()))
    });
    w.effect(move |w| {
        let kind = w.read(available);
        w.get(reload);
        w.untrack(|w| {
            let data = w.peek(snap).unwrap_or_default();
            let Some(row) = rows(&data, "organs").iter().find(|r| r["uid"] == uid) else {
                line(w, body, "This Organ is no longer in the list.");
                button(w, body, look::tr_text("Back to overview"), move |w| {
                    nav.open(w, Route::Home)
                });
                return;
            };
            let name = string(row, "head");
            let subject = look::row(w, body, look::COLUMN_GAP);
            let id = look::paragraph(w, subject, look::SMALL, look::MUTED, &uid);
            look::copyable_output(w, id);
            let ask = w.signal(false);
            let reset = look::button(w, subject, "Reload", move |w| w.set(ask, true));
            let confirmation = look::column(w, body, 0.);
            w.effect(move |w| {
                if w.get(ask) {
                    w.untrack(|w| {
                        look::paragraph(
                            w,
                            confirmation,
                            look::SMALL,
                            look::WARNING,
                            "Replace the draft on this page with saved settings?",
                        );
                        let actions = look::wrap_row(w, confirmation);
                        button(w, actions, "Reload saved settings", move |w| {
                            let n = w.peek(reload).unwrap_or_default();
                            w.set(reload, n.wrapping_add(1));
                        });
                        button(w, actions, look::tr_text("Cancel"), move |w| {
                            w.set(ask, false);
                            w.set_focus(Some(reset));
                        });
                    });
                }
            });
            let key = uid.clone();
            let original = row.clone();
            let changes = look::column(w, body, 0.);
            w.effect(move |w| {
                let data = w.get(snap);
                if let Some(now) = rows(&data, "organs").iter().find(|r| r["uid"] == key)
                    && (now["head"] != original["head"]
                        || now["body"] != original["body"]
                        || now["extension"] != original["extension"]
                        || now["contact"] != original["contact"])
                {
                    w.untrack(|w| {
                        look::paragraph(
                            w,
                            changes,
                            look::SMALL,
                            look::WARNING,
                            "Saved data changed. Reload replaces this draft.",
                        );
                    });
                }
            });
            let Some((local, contact)) = kind else { return };
            let p = &panel;
            match detail {
                Detail::Identity => identity_page(w, body, snap, &uid),
                Detail::Files => pages::file_sync(p, w, body, row),
                Detail::Access if contact => pages::access(p, w, body, row),
                Detail::Sharing if contact => pages::sharing(p, w, body, row),
                Detail::Delivery if contact => pages::delivery(p, w, body, row),
                Detail::Summary => {
                    let (sub, state, ink) = status(row, &data);
                    let summary = look::wrap_row(w, body);
                    look::label(w, summary, look::BODY, ink, &state);
                    if !sub.is_empty() {
                        note(w, summary, &sub);
                    }
                    if local {
                        let actions = look::wrap_row(w, body);
                        button(w, actions, look::tr_text("Local settings"), move |w| {
                            nav.open(w, Route::Settings)
                        });
                        button(w, actions, look::tr_text("My devices"), move |w| {
                            nav.open(w, Route::Devices)
                        });
                    }
                    for next in [
                        Detail::Identity,
                        Detail::Access,
                        Detail::Delivery,
                        Detail::Sharing,
                        Detail::Files,
                    ] {
                        if !contact && !matches!(next, Detail::Identity | Detail::Files) {
                            continue;
                        }
                        let id = uid.clone();
                        link(w, body, next.title(), "", "", look::INK, move |w| {
                            nav.open(w, Route::Organ(id.clone(), next))
                        });
                    }
                    if contact {
                        pages::contact_settings(p, w, body, row);
                    } else if !local {
                        section(w, body, look::tr_text("Registered address"));
                        form(
                            p,
                            w,
                            body,
                            look::tr_text("Save Organ"),
                            json!({"action":"edit-record-text","target":uid,"head":"","body":""}),
                            vec![
                                text("/head", look::tr_text("Name"), name),
                                text("/body", look::tr_text("Address"), string(row, "body")),
                            ],
                            None,
                        );
                        form(
                            p,
                            w,
                            body,
                            look::tr_text("Delete Organ"),
                            json!({"action":"delete-record","target":uid}),
                            vec![],
                            Some("Delete this Organ Record?"),
                        );
                    }
                }
                _ => note(w, body, "This Organ is no longer a contact."),
            }
        });
    });
}

fn identity_page(w: &mut W, body: Node, snap: Signal<Value>, uid: &str) {
    line(w, body, &format!("Organ UID · {uid}"));
    let root = lince_trust::Opening::OrganRoot(uid.into());
    button(
        w,
        body,
        "Compare or recover Organ owner identity",
        move |w| crate::transfer::open_trust_for(w, &root),
    );
    let uid = uid.to_owned();
    w.effect(move |w| {
        let data = w.get(snap);
        let find = |topic: &str| rows(&data, topic).iter().find(|r| r["uid"] == uid);
        w.untrack(|w| {
            if let Some(node) = find("organs").and_then(|r| r["contact"]["node_id"].as_str()) {
                line(w, body, &format!("Node ID · {node}"));
            }
            if let Some(key) = find("roster").and_then(|r| r["extension"]["root_key"].as_str()) {
                line(w, body, &format!("Identity key · {key}"));
            }
            if let Some(invite) = find("pairing")
                .and_then(|r| r["extension"]["invite"].as_str())
                .filter(|s| !s.is_empty())
            {
                section(w, body, look::tr_text("Pairing code"));
                pages::qr_code(w, body, invite);
            } else {
                note(w, body, "Pairing code unavailable");
            }
        });
    });
}
