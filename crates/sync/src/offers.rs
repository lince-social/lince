//! Moves of Records and the pending offers: the old Sync Castle's "Move data and pending offers"
//! (`sync_castle/offers.rs`), its 13 px lines, the two captioned fields, "Preview complete move"
//! and "Offer previewed move", the status, the preview, then the pending offers and the local
//! outcomes.
use super::*;
#[derive(Clone)]
pub enum Command {
    Preview {
        record: String,
        target: String,
    },
    Send {
        record: String,
        target: String,
        hash: String,
    },
    Thread {
        id: String,
        accept: bool,
    },
    Replica {
        root: String,
        target: String,
    },
    Move {
        id: String,
        accept: bool,
    },
    CancelMove(String),
    Transfer {
        id: String,
        transfer: String,
        person: String,
        revision: u64,
        accept: bool,
    },
}
fn line(w: &mut W, p: Node, s: &str) {
    look::paragraph(w, p, look::SMALL, look::INK, s);
}
fn action(
    p: &Rc<Panel>,
    w: &mut W,
    body: Node,
    title: &str,
    command: Command,
    note: Signal<Arc<str>>,
) {
    let p = p.clone();
    button(w, body, title, move |w| {
        p.call(w, Request::Offer(command.clone()), move |w, _| {
            w.set(note, "Local outcome saved".into())
        })
    });
}
/// What a move's state means here (the old `show_move`).
fn move_state(m: &Value) -> &'static str {
    match m["state"].as_str() {
        Some("offered") => "Offer saved locally; waiting for acceptance",
        Some("accepted") => "Accepted locally; waiting for source delivery",
        Some("transferring") => {
            "Accepted delivery started; cancellation closed; source retained until durable receipt"
        }
        Some("received") => "Durably received here; source completion may still be pending",
        Some("complete") => "Durable receipt confirmed; source removed locally",
        Some("cancelled") => "Cancelled here; source retained",
        Some("declined") => "Declined here; refusal private from sender",
        Some("changed") => "Source changed; retained locally; preview again",
        _ => "Waiting",
    }
}
fn dependencies(w: &mut W, p: Node, preview: &Value) {
    for item in rows(preview, "dependencies") {
        line(
            w,
            p,
            &format!(
                "{} · {} · {}",
                string(item, "kind"),
                string(item, "title"),
                string(item, "uid")
            ),
        );
    }
}
fn show_move(w: &mut W, p: Node, m: &Value) {
    line(w, p, move_state(m));
    if let Some(error) = m["error"].as_str() {
        line(w, p, error);
    }
    let preview = &m["preview"];
    line(
        w,
        p,
        &format!(
            "{} Record(s) · {} Assertions · {} Karma rules · {} bytes",
            rows(preview, "records").len(),
            preview["assertions"],
            preview["karma_rules"],
            preview["bytes"]
        ),
    );
    for r in rows(preview, "records") {
        line(
            w,
            p,
            &format!("{} · {}", string(r, "title"), string(r, "uid")),
        );
    }
    dependencies(w, p, preview);
}
pub(super) fn mount(p: &Rc<Panel>, w: &mut W, body: Node) {
    line(w, body, "Move data and pending offers");
    line(
        w,
        body,
        "Preview every Record linked by Assertions and every Karma dependency. Record identities, definitions and origin evidence travel together. The destination must have room for these identities; existing Records are preserved and conflicting moves stop. Ontology definitions stay available at the source. Account, executable, Place, Transfer and replica data use their existing workflows.",
    );
    line(
        w,
        body,
        "Moves use a direct connection and are limited to 128 Records / 8 MiB, with at most 2,048 previewed dependencies. Definitions, their saved revisions and Record history travel together. The source stays until explicit acceptance and durable receipt. Cancellation closes when accepted delivery starts. Karma arrives paused; execution history, running work and local grants stay here.",
    );
    let record = field(w, body, "Record slug or UID to move", "", 128);
    let target = field(w, body, "Destination contact slug or UID", "", 256);
    let prepared = w.signal(None::<(String, String, String)>);
    let preview = w.signal(Value::Null);
    let note = w.signal(Arc::<str>::from("Loading pending offers…"));
    let controls = look::wrap_row(w, body);
    let panel = p.clone();
    button(w, controls, "Preview complete move", move |w| {
        let (record, target) = (
            value(w, record).trim().to_owned(),
            value(w, target).trim().to_owned(),
        );
        w.set(prepared, None);
        panel.call(
            w,
            Request::Offer(Command::Preview {
                record: record.clone(),
                target: target.clone(),
            }),
            move |w, result| {
                w.set(
                    prepared,
                    Some((
                        record.clone(),
                        target.clone(),
                        string(result, "hash").to_owned(),
                    )),
                );
                w.set(preview, result.clone());
                w.set(
                    note,
                    "Preview ready. Review the complete set, then offer it.".into(),
                );
            },
        );
    });
    let panel = p.clone();
    button(w, controls, "Offer previewed move", move |w| {
        let Some((r, t, hash)) = w.get(prepared) else {
            w.set(note, "Preview the move first".into());
            return;
        };
        if r != value(w, record).trim() || t != value(w, target).trim() {
            w.set(note, "The selection changed; preview it again".into());
            return;
        }
        panel.call(
            w,
            Request::Offer(Command::Send {
                record: r,
                target: t,
                hash,
            }),
            move |w, _| {
                w.set(prepared, None);
                w.set(
                    note,
                    "Offer saved locally; awaiting explicit acceptance".into(),
                );
            },
        );
    });
    look::status(w, body, "Offers status", move |w| w.get(note));
    let shown = look::stack(w, body);
    w.effect(move |w| {
        let v = w.get(preview);
        if v.is_null() {
            return;
        }
        w.untrack(|w| {
            line(
                w,
                shown,
                &format!(
                    "{} Record(s) · {} Assertion(s) · {} Karma rule(s) · {} bytes",
                    rows(&v, "records").len(),
                    v["assertions"],
                    v["karma_rules"],
                    v["bytes"]
                ),
            );
            for item in rows(&v, "records") {
                line(
                    w,
                    shown,
                    &format!(
                        "{} · {} · {}",
                        item["title"].as_str().unwrap_or("Record"),
                        string(item, "kind"),
                        string(item, "uid")
                    ),
                );
            }
            dependencies(w, shown, &v);
        });
    });
    let list = look::stack(w, body);
    let snap = w.signal(Value::Null);
    p.watch(w, Page::Offers, move |w, data| {
        if !data.is_null() {
            w.set(snap, data.clone());
            if w.peek(note)
                .is_some_and(|s| &*s == "Loading pending offers…")
            {
                w.set(note, "".into());
            }
        }
    });
    let panel = p.clone();
    w.effect(move |w| {
        let data = w.get(snap);
        if data.is_null() {
            return;
        }
        let panel = panel.clone();
        w.untrack(|w| {
            line(
                w,
                list,
                "Pending offers · declined invitations remain private where required",
            );
            for offer in rows(&data, "pending") {
                let id = string(offer, "subject_uid").to_owned();
                let kind = string(offer, "kind");
                let peer = string(offer, "other_party");
                let row = look::stack(w, list);
                line(
                    w,
                    row,
                    &format!(
                        "{} · {kind} · {} · {peer}",
                        string(offer, "title"),
                        string(offer, "direction")
                    ),
                );
                match kind {
                    "thread-invite" => {
                        for (label, accept) in
                            [("Accept invitation", true), ("Decline privately", false)]
                        {
                            action(
                                &panel,
                                w,
                                row,
                                label,
                                Command::Thread {
                                    id: id.clone(),
                                    accept,
                                },
                                note,
                            );
                        }
                    }
                    "replica-grant" => action(
                        &panel,
                        w,
                        row,
                        "Cancel replica offer",
                        Command::Replica {
                            root: id,
                            target: peer.to_owned(),
                        },
                        note,
                    ),
                    "record-move" => {
                        if let Some(m) = rows(&data, "moves").iter().find(|m| m["uid"] == id) {
                            show_move(w, row, m);
                            if m["direction"] == "incoming" && m["state"] == "offered" {
                                for (label, accept) in [
                                    ("Accept move and complete set", true),
                                    ("Decline move privately", false),
                                ] {
                                    action(
                                        &panel,
                                        w,
                                        row,
                                        label,
                                        Command::Move {
                                            id: id.clone(),
                                            accept,
                                        },
                                        note,
                                    );
                                }
                            } else if m["direction"] == "outgoing"
                                && matches!(string(m, "state"), "offered" | "changed")
                            {
                                action(
                                    &panel,
                                    w,
                                    row,
                                    "Cancel move",
                                    Command::CancelMove(id),
                                    note,
                                );
                            }
                        }
                    }
                    "transfer" => {
                        if let Some(t) = rows(&data, "transfers").iter().find(|t| t["uid"] == id) {
                            for (label, accept) in [
                                ("Accept Transfer invitation", true),
                                ("Reject Transfer invitation", false),
                            ] {
                                action(
                                    &panel,
                                    w,
                                    row,
                                    label,
                                    Command::Transfer {
                                        id: id.clone(),
                                        transfer: string(t, "transfer").into(),
                                        person: string(t, "person").into(),
                                        revision: t["revision"].as_u64().unwrap_or(0),
                                        accept,
                                    },
                                    note,
                                );
                            }
                        }
                    }
                    "blob-sync" => {
                        let (p, copy) = (panel.clone(), id.clone());
                        picker(
                            w,
                            row,
                            "Accept file copy",
                            panel.item,
                            FileMode::ReadWrite,
                            FileScope::Folder,
                            move |w, g, _| {
                                if !w.operation_allowed("accept a file copy") {
                                    return;
                                }
                                let item = p.item;
                                p.call(
                                    w,
                                    Request::Blob(super::blobs::Command::Accept {
                                        id: copy.clone(),
                                        directory: g.into(),
                                    }),
                                    move |w, _| w.report_operation(item, "accept a file copy"),
                                );
                            },
                        );
                        let p = panel.clone();
                        button(w, row, "Cancel file copy", move |w| {
                            p.send(w, Request::Blob(super::blobs::Command::Stop(id.clone())))
                        });
                    }
                    _ => {}
                }
            }
            line(w, list, "Local outcomes");
            for m in rows(&data, "moves").iter().filter(|m| {
                matches!(
                    m["state"].as_str(),
                    Some("received" | "complete" | "cancelled" | "declined")
                )
            }) {
                let row = look::stack(w, list);
                show_move(w, row, m);
            }
            for v in rows(&data, "outcomes") {
                line(
                    w,
                    list,
                    &format!(
                        "{} · {} · {}",
                        string(v, "kind"),
                        string(v, "subject_uid"),
                        string(v, "outcome")
                    ),
                );
            }
            for v in rows(&data, "refusals") {
                line(
                    w,
                    list,
                    &format!(
                        "Declined here · {} · {} · {}",
                        string(v, "kind"),
                        string(v, "subject_uid"),
                        string(v, "at")
                    ),
                );
            }
            for v in rows(&data, "transfers")
                .iter()
                .filter(|v| v["status"] != "pending")
            {
                line(
                    w,
                    list,
                    &format!(
                        "Transfer invitation {} · {}",
                        string(v, "uid"),
                        string(v, "status")
                    ),
                );
            }
            for v in rows(&data, "replicas")
                .iter()
                .filter(|v| v["state"] != "offered")
            {
                line(
                    w,
                    list,
                    &format!("Replica {} · {}", string(v, "root"), string(v, "state")),
                );
            }
        });
    });
}
