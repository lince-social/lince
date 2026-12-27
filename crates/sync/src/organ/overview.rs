use super::*;
use forms::line;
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
        identity.push_str(" · ");
        identity.push_str(look::tr_text("Login available"));
    }
    if let (Some(send), Some(receive)) = (c["sync_out"].as_bool(), c["sync_in"].as_bool()) {
        identity.push_str(" · ");
        identity.push_str(look::tr_text(match (send, receive) {
            (true, true) => "Two-way sync",
            (true, false) => "Send only",
            (false, true) => "Receive only",
            (false, false) => "Sync off",
        }));
    }
    let queued = c["delivery_status"]["queued_operations"]
        .as_u64()
        .unwrap_or_default();
    if queued > 0 {
        identity.push_str(&format!(" · {queued} {}", look::tr_text("queued")));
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
        look::paragraph(w, main, look::SMALL, ink, state);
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
    let filter = field(
        w,
        root,
        look::tr_text("Find by name, address or UID"),
        "",
        2048,
    );
    let matches = w.memo(move |w| {
        let query = w.field_value(filter).map(|(s, _)| s).unwrap_or_default();
        let query = query.trim().to_lowercase();
        let data = w.get(snap);
        let organs = rows(&data, "organs");
        let mut names = std::collections::HashMap::new();
        for row in organs {
            *names
                .entry(string(row, "head").trim().to_lowercase())
                .or_insert(0usize) += 1;
        }
        let mut items = Vec::new();
        for row in organs {
            let uid = string(row, "uid");
            let name = string(row, "head").trim();
            if !query.is_empty()
                && ![
                    name,
                    uid,
                    string(row, "body"),
                    string(&row["contact"], "node_id"),
                ]
                .iter()
                .any(|s| s.to_lowercase().contains(&query))
            {
                continue;
            }
            let label = if name.is_empty() {
                uid.to_owned()
            } else if names[&name.to_lowercase()] > 1 {
                format!("{name} · {uid}")
            } else {
                name.to_owned()
            };
            let (sub, state, ink) = status(row, &data);
            items.push((
                row["slug"] != "local-organ",
                uid.to_owned(),
                label,
                sub,
                state,
                ink,
            ));
        }
        items.sort_by_key(|row| row.0);
        (data.is_null(), organs.len(), items)
    });
    look::value_label(
        w,
        bar,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::SECTION,
        look::INK,
        "Organ count",
        move |w| {
            let (loading, total, items) = w.read(matches);
            if loading {
                look::tr_text("Loading Organs…").into()
            } else if items.len() != total {
                format!("{} / {total} Organs", items.len()).into()
            } else if total == 1 {
                "1 Organ".into()
            } else {
                format!("{total} Organs").into()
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
        move |w| w.read(matches).2,
        move |w, parent, (_, uid, name, sub, state, ink)| {
            let part = look::column(w, parent, 0.);
            let uid = uid.clone();
            link(w, part, name, sub, state, *ink, move |w| {
                nav.open(w, Route::Organ(uid.clone(), Detail::Summary))
            });
            part
        },
    );
    let empty = look::stack(w, root);
    w.effect(move |w| {
        let (loading, total, items) = w.read(matches);
        if !loading && items.is_empty() {
            w.untrack(|w| {
                if total == 0 {
                    note(
                        w,
                        empty,
                        look::tr_text("Add a contact with a pairing code or register an address."),
                    );
                } else {
                    note(w, empty, look::tr_text("No matching Organs"));
                    button(w, empty, look::tr_text("Clear search"), move |w| {
                        w.set_field_text(filter, "");
                        w.set_focus(Some(filter));
                    });
                }
            });
        }
    });
    let more = look::wrap_row(w, root);
    button(w, more, look::tr_text("My devices"), move |w| {
        nav.open(w, Route::Devices)
    });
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
    let fields = address::Fields::new(w, root, None);
    let address::Fields { name, address } = fields;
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
            let Some((head, body)) = fields.read(w, status) else {
                return;
            };
            let payload = json!({"action":"register-organ","head":head.trim(),"body":body.trim()});
            panel.call(w, Request::Organ(Command::Act(payload)), move |w, v| {
                if let Some(id) = v["created"].as_str() {
                    if value(w, name) == head && value(w, address) == body {
                        w.set_field_text(name, "");
                        w.set_field_text(address, "");
                    }
                    w.set(saved, Some((id.to_owned(), head.clone())));
                    w.set(
                        status,
                        format!("{} · {}", look::tr_text("Address saved"), head.trim()).into(),
                    );
                }
            });
        },
    );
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
    drafts: address::Drafts,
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
                line(
                    w,
                    body,
                    look::tr_text("This Organ is no longer in the list."),
                );
                button(w, body, look::tr_text("Back to overview"), move |w| {
                    nav.open(w, Route::Home)
                });
                return;
            };
            let subject = look::row(w, body, look::COLUMN_GAP);
            let id = look::paragraph(w, subject, look::SMALL, look::MUTED, &uid);
            look::copyable_output(w, id);
            let ask = w.signal(false);
            let reset = look::button(w, subject, look::tr_text("Reload"), move |w| {
                w.set(ask, true)
            });
            let confirmation = look::column(w, body, 0.);
            let discard = drafts.clone();
            let target = uid.clone();
            w.effect(move |w| {
                if w.get(ask) {
                    w.untrack(|w| {
                        look::paragraph(
                            w,
                            confirmation,
                            look::SMALL,
                            look::WARNING,
                            look::tr_text("Replace the draft on this page with saved settings?"),
                        );
                        let actions = look::wrap_row(w, confirmation);
                        let discard = discard.clone();
                        let target = target.clone();
                        button(
                            w,
                            actions,
                            look::tr_text("Reload saved settings"),
                            move |w| {
                                if detail == Detail::Summary {
                                    discard.forget(&target);
                                }
                                let n = w.peek(reload).unwrap_or_default();
                                w.set(reload, n.wrapping_add(1));
                            },
                        );
                        button(w, actions, look::tr_text("Cancel"), move |w| {
                            w.set(ask, false);
                            w.set_focus(Some(reset));
                        });
                    });
                }
            });
            let Some((local, contact)) = kind else { return };
            let editing_address = matches!(detail, Detail::Summary) && !local && !contact;
            let key = uid.clone();
            let original = row.clone();
            let changes = look::column(w, body, 0.);
            w.effect(move |w| {
                let data = w.get(snap);
                if !editing_address
                    && let Some(now) = rows(&data, "organs").iter().find(|r| r["uid"] == key)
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
                            look::tr_text("Saved data changed. Reload replaces this draft."),
                        );
                    });
                }
            });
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
                        link(
                            w,
                            body,
                            look::tr_text(next.title()),
                            "",
                            "",
                            look::INK,
                            move |w| nav.open(w, Route::Organ(id.clone(), next)),
                        );
                    }
                    if contact {
                        pages::contact_settings(p, w, body, row);
                    } else if !local {
                        address::editor(p, w, body, row, snap, &drafts);
                    }
                }
                _ => note(w, body, look::tr_text("This Organ is no longer a contact.")),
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
        look::tr_text("Compare or recover Organ owner identity"),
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
                note(w, body, look::tr_text("Pairing code unavailable"));
            }
        });
    });
}
