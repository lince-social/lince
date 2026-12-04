//! Fixed, verified file copies. Incoming offers require a destination gesture. The old Sync
//! Castle's "Blob Sync" (`sync_castle/blobs.rs`): its 14 px lines, the file choices with "Licenses
//! and credits", the selection, the recipient and its choices, "Send copy", the status, then each
//! copy (heading, peer, its first twelve entries, progress, destination, error, its controls).
use super::*;
pub enum Command {
    Send {
        recipient: String,
        sources: Vec<String>,
    },
    Accept {
        id: String,
        directory: String,
    },
    Stop(String),
}
/// The old Blob Sync's credits.
const CREDITS: &[lince_components::parts::Credit] = &[
    (
        "iroh",
        "n0 team and contributors",
        include_str!("../licenses/blob-sync/iroh-BSD-3-Clause.txt"),
    ),
    (
        "iroh-blobs",
        "n0 team and contributors",
        include_str!("../licenses/blob-sync/iroh-blobs-MIT.txt"),
    ),
    (
        "bao-tree",
        "Rüdiger Klaehn and contributors",
        include_str!("../licenses/blob-sync/bao-tree-MIT.txt"),
    ),
    (
        "rfd",
        "Poly Meilex and contributors",
        include_str!("../licenses/organ/rfd-MIT.txt"),
    ),
];
/// Entries of a copy shown before "Show / hide N more entries".
const SHOWN: usize = 12;
fn line(w: &mut W, p: Node, s: &str) -> Node {
    look::paragraph(w, p, look::BODY, look::INK, s)
}
/// A byte count in binary units (the old `blob_sync::size`).
fn size(bytes: u64) -> String {
    for (unit, divisor) in [
        ("TiB", 1u64 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ] {
        if bytes >= divisor {
            return format!("{:.1} {unit}", bytes as f64 / divisor as f64);
        }
    }
    format!("{bytes} B")
}
/// A copy's state from its side (the old `blob_sync::state`).
fn state(state: &str, incoming: bool) -> &'static str {
    match (state, incoming) {
        ("offered", true) => "Waiting for your acceptance",
        ("offered", false) => "Waiting for acceptance",
        ("accepted", true) => "Receiving",
        ("accepted", false) => "Sending",
        ("completed", _) => "Completed",
        ("declined", _) => "Declined",
        ("cancelled", _) => "Cancelled",
        _ => "Unavailable",
    }
}
pub(super) fn mount(p: &Rc<Panel>, w: &mut W, body: Node) {
    line(w, body, "Blob Sync");
    line(
        w,
        body,
        "Send a fixed copy. The recipient must accept each offer.",
    );
    let sources = w.signal(Vec::<(String, String)>::new());
    let recipient = w.signal(None::<(String, String)>);
    let note = w.signal(Arc::<str>::from("Loading Blob Sync…"));
    let controls = look::wrap_row(w, body);
    for (name, scope) in [
        ("Choose files", FileScope::File),
        ("Choose folder", FileScope::Folder),
    ] {
        picker(
            w,
            controls,
            name,
            p.item,
            FileMode::Read,
            scope,
            move |w, g, n| {
                let mut files = w.get(sources);
                if files.len() < 256 && !files.iter().any(|(source, _)| source == g) {
                    files.push((g.to_owned(), n.to_owned()));
                    w.set(sources, files);
                }
                w.set(note, "Choose a recipient, then send the copy.".into());
            },
        );
    }
    button(w, controls, "Clear selection", move |w| {
        w.set(sources, Vec::new())
    });
    lince_components::parts::credits(w, controls, body, CREDITS);
    look::value_label(
        w,
        body,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::BODY,
        look::INK,
        "Selected files",
        move |w| {
            let files = w.get(sources);
            if files.is_empty() {
                "No files selected".into()
            } else {
                files
                    .iter()
                    .map(|(_, n)| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
                    .into()
            }
        },
    );
    look::value_label(
        w,
        body,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::BODY,
        look::INK,
        "Recipient",
        move |w| match w.get(recipient) {
            Some((_, name)) => format!("To: {name}").into(),
            None => "Choose a nearby Organ or contact".into(),
        },
    );
    let targets = look::stack(w, body);
    let panel = p.clone();
    button(w, body, "Send copy", move |w| {
        if !w.operation_allowed("send a file copy") {
            return;
        }
        let files = w.get(sources);
        let Some((recipient, _)) = w.get(recipient) else {
            w.set(note, "Choose a recipient".into());
            return;
        };
        if files.is_empty() {
            w.set(note, "Choose files or a folder".into());
            return;
        }
        let item = panel.item;
        w.set(note, "Preparing a fixed copy…".into());
        panel.call(
            w,
            Request::Blob(Command::Send {
                recipient,
                sources: files.iter().map(|f| f.0.clone()).collect(),
            }),
            move |w, _| {
                w.set(
                    note,
                    "Copy prepared. Waiting for the recipient to accept.".into(),
                );
                w.report_operation(item, "send a file copy");
            },
        );
    });
    look::status(w, body, "Blob Sync status", move |w| w.get(note));
    let copies = look::stack(w, body);
    let snap = w.signal(Value::Null);
    p.watch(w, Page::Files, move |w, data| {
        if !data.is_null() {
            w.set(snap, data.clone());
            if w.peek(note).is_some_and(|s| &*s == "Loading Blob Sync…") {
                w.set(note, "Ready".into());
            }
        }
    });
    w.effect(move |w| {
        let data = w.get(snap);
        w.untrack(|w| {
            let all = rows(&data, "targets");
            if all.is_empty() {
                line(
                    w,
                    targets,
                    "No recipients. Add a contact or enable LAN discovery in Organ settings.",
                );
            }
            for t in all {
                let (node, name) = (
                    string(t, "node_id").to_owned(),
                    string(t, "label").to_owned(),
                );
                button(
                    w,
                    targets,
                    &format!(
                        "{name} · {} · {}",
                        if t["nearby"] == true {
                            "Nearby"
                        } else {
                            "Contact"
                        },
                        node.chars().take(8).collect::<String>()
                    ),
                    move |w| w.set(recipient, Some((node.clone(), name.clone()))),
                );
            }
        });
    });
    let panel = p.clone();
    w.effect(move |w| {
        let data = w.get(snap);
        let panel = panel.clone();
        w.untrack(|w| {
            let all = rows(&data, "transfers");
            if all.is_empty() {
                line(w, copies, "No copies sent or received yet.");
            }
            for t in all {
                let id = string(t, "id").to_owned();
                let current = string(t, "state");
                let incoming = t["direction"] == "incoming";
                let error = string(t, "error");
                let entries = rows(&t["manifest"], "entries");
                let bytes = entries
                    .iter()
                    .filter_map(|r| r["size"].as_u64())
                    .sum::<u64>();
                let copy = look::stack(w, copies);
                line(
                    w,
                    copy,
                    &format!(
                        "{} {} · {} · {}",
                        if incoming { "From" } else { "To" },
                        string(t, "label"),
                        size(bytes),
                        state(current, incoming)
                    ),
                );
                line(
                    w,
                    copy,
                    &format!(
                        "Peer {}",
                        string(t, "peer").chars().take(8).collect::<String>()
                    ),
                );
                let files = look::stack(w, copy);
                for e in entries.iter().take(SHOWN) {
                    line(
                        w,
                        files,
                        &format!(
                            "{}{}",
                            string(e, "path"),
                            if e["hash"].is_null() { "/" } else { "" }
                        ),
                    );
                }
                if entries.len() > SHOWN {
                    let more = look::stack(w, files);
                    let open = w.signal(false);
                    let rest: Vec<String> = entries
                        .iter()
                        .skip(SHOWN)
                        .map(|e| {
                            format!(
                                "{} · {}",
                                string(e, "path"),
                                size(e["size"].as_u64().unwrap_or(0))
                            )
                        })
                        .collect();
                    w.effect(move |w| {
                        if w.get(open) {
                            for s in &rest {
                                line(w, more, s);
                            }
                        }
                    });
                    button(
                        w,
                        files,
                        &format!("Show / hide {} more entries", entries.len() - SHOWN),
                        move |w| {
                            let on = w.peek(open).unwrap_or(false);
                            w.set(open, !on);
                        },
                    );
                }
                if current == "accepted" {
                    line(
                        w,
                        copy,
                        &format!(
                            "{} / {}",
                            size(t["progress"].as_u64().unwrap_or(0)),
                            size(bytes)
                        ),
                    );
                }
                if let Some(d) = t["destination"].as_str() {
                    line(w, copy, d);
                }
                if !error.is_empty() {
                    line(
                        w,
                        copy,
                        &format!("{error} · Lince will retry automatically."),
                    );
                }
                let controls = look::wrap_row(w, copy);
                let (retry, offer) = (
                    incoming && current == "accepted" && !error.is_empty(),
                    incoming && current == "offered",
                );
                let cancel = !offer && matches!(current, "offered" | "accepted");
                if retry || offer {
                    let (p, id) = (panel.clone(), id.clone());
                    picker(
                        w,
                        controls,
                        if retry {
                            "Change save folder…"
                        } else {
                            "Accept and save…"
                        },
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
                                Request::Blob(Command::Accept {
                                    id: id.clone(),
                                    directory: g.into(),
                                }),
                                move |w, _| {
                                    w.set(
                                        note,
                                        "Accepted. The copy will arrive in its own folder.".into(),
                                    );
                                    w.report_operation(item, "accept a file copy");
                                },
                            );
                        },
                    );
                }
                if offer || cancel {
                    let p = panel.clone();
                    button(
                        w,
                        controls,
                        if offer { "Decline" } else { "Cancel copy" },
                        move |w| {
                            p.call(w, Request::Blob(Command::Stop(id.clone())), move |w, _| {
                                w.set(note, "Copy stopped.".into())
                            })
                        },
                    );
                }
            }
        });
    });
}
