//! The old Organ Castle's pages (`native/organ_castle.rs`, `organ_castle/ui.rs`, `qr.rs`): the
//! Organs list and the chosen Organ's detail (its identity line, "Compare or recover Organ owner
//! identity", its pairing code with "Copy code" and the QR, its contact controls or the local
//! note, File Sync), Nearby, Add contact, My devices and Mail. The rows are the old Castle's
//! subscriptions ("organs", "pairing", "roster", "nearby"), from the Organs page's data.
use super::forms::{F, Kind, boolean, form, line, request, text};
use super::*;

/// What a press on a Record opens in the Program (Insight's `OPEN_RECORD_UID`).
const OPEN_RECORD_UID: &str = "open-record-uid";

fn fingerprint(key: &str) -> String {
    key.chars().take(8).collect::<String>().to_uppercase()
}

pub(super) fn open_record(p: &Rc<Panel>, w: &mut W, uid: &str) {
    let scope = w
        .items
        .get(&p.item)
        .and_then(|i| i.scope)
        .unwrap_or_else(|| w.rt.root());
    let name = w.rt.event_name(OPEN_RECORD_UID);
    w.emit(scope, name, Rc::new(Arc::<str>::from(uid)));
}

fn choices(values: &[&'static str]) -> Kind {
    Kind::Choice(values.iter().map(|s| (*s, json!(s))).collect())
}

/// The Organs page: the list (the local Organ "— this Cell", a contact with its trust and
/// fingerprint), "Reload selected Organ", the chosen one's detail.
pub(super) fn organs(
    p: &Rc<Panel>,
    w: &mut W,
    root: Node,
    snap: Signal<Value>,
    selected: Signal<Option<String>>,
) {
    let list = look::stack(w, root);
    w.effect(move |w| {
        let v = w.get(snap);
        w.untrack(|w| {
            let organs = rows(&v, "organs");
            for row in organs {
                let c = &row["contact"];
                let caption = if row["slug"] == "local-organ" {
                    format!("{} — this Cell", string(row, "head"))
                } else {
                    let note = if c["pending_introduction"] == true {
                        " · awaiting introduction"
                    } else if c["organ_access"]["granted"] == true {
                        " · login available"
                    } else {
                        ""
                    };
                    format!(
                        "{} · {} · {}{note}",
                        string(row, "head"),
                        string(c, "trust"),
                        fingerprint(string(c, "node_id"))
                    )
                };
                let uid = string(row, "uid").to_owned();
                button(w, list, &caption, move |w| {
                    w.set(selected, Some(uid.clone()))
                });
            }
            if organs.is_empty() {
                line(w, list, "No Organs loaded.");
            }
            let current = w.peek(selected).flatten();
            if current
                .as_ref()
                .is_none_or(|uid| !organs.iter().any(|r| r["uid"] == uid.as_str()))
            {
                w.set(
                    selected,
                    organs.first().map(|r| string(r, "uid").to_owned()),
                );
            }
        });
    });
    let reload = w.signal(0u32);
    button(w, root, "Reload selected Organ", move |w| {
        let n = w.peek(reload).unwrap_or(0);
        w.set(reload, n.wrapping_add(1));
    });
    let detail = look::stack(w, root);
    let chosen = w.signal(Value::Null);
    let code = w.signal((String::new(), String::new()));
    w.effect(move |w| {
        let v = w.get(snap);
        let uid = w.get(selected).unwrap_or_default();
        let find = |topic: &str| rows(&v, topic).iter().find(|r| r["uid"] == uid.as_str());
        w.set(chosen, find("organs").cloned().unwrap_or_default());
        let invite = find("pairing")
            .map(|r| string(&r["extension"], "invite").to_owned())
            .unwrap_or_default();
        let key = find("roster")
            .map(|r| string(&r["extension"], "root_key").to_owned())
            .unwrap_or_default();
        w.set(code, (invite, key));
    });
    let p = p.clone();
    w.effect(move |w| {
        w.get(reload);
        let row = w.get(chosen);
        w.untrack(|w| {
            if row.is_null() {
                line(w, detail, "Select an Organ.");
                return;
            }
            let uid = string(&row, "uid").to_owned();
            line(w, detail, &format!("{} · {uid}", string(&row, "head")));
            let root = lince_trust::Opening::OrganRoot(uid.as_str().into());
            button(w, detail, "Compare or recover Organ owner identity", move |w| crate::transfer::open_trust_for(w, &root));
            let pairing = look::stack(w, detail);
            w.effect(move |w| {
                let (invite, key) = w.get(code);
                w.untrack(|w| {
                    line(w, pairing, "This Organ's pairing code");
                    if invite.is_empty() {
                        line(w, pairing, "Pairing code not available yet.");
                    } else {
                        qr_code(w, pairing, &invite);
                    }
                    if !key.is_empty() {
                        line(w, pairing, &format!("Identity key for comparison: {key}"));
                    }
                });
            });
            if row["contact"].is_object() {
                contact(&p, w, detail, &row);
            } else if row["slug"] == "local-organ" {
                line(w, detail, "This Cell's identity, discovery, temporary LAN presence, relay addresses and disk settings are under Local settings. Device membership is under My devices.");
            } else {
                form(&p, w, detail, "Save Organ", json!({"action":"edit-record-text","target":uid,"head":"","body":""}), vec![text("/head", "Name", string(&row, "head")), text("/body", "Address", string(&row, "body"))], None);
                form(&p, w, detail, "Delete Organ", json!({"action":"delete-record","target":uid}), vec![], Some("Delete this Organ Record?"));
            }
            file_sync(&p, w, detail, &row);
        });
    });
}

/// The old `qr::code`: the code (wrapping), the copy's answer, "Copy code", the QR black on white
/// at its own size up to 400 px.
pub(super) fn qr_code(w: &mut W, parent: Node, code: &str) {
    let mut shown = String::with_capacity(code.len() + 4);
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        shown.push(c);
        if c == '|' && chars.peek().is_some_and(|n| *n != '|') {
            shown.push('\n');
        }
    }
    line(w, parent, &shown);
    let copied = w.signal(Arc::<str>::from(""));
    w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::text(look::BODY, look::INK),
        move |w| w.get(copied),
    );
    let text = code.to_owned();
    button(w, parent, "Copy code", move |w| {
        w.copy_text(&text);
        w.set(copied, "Copied".into());
    });
    match qr_png(code) {
        Ok((side, png)) => {
            let key = w.image_from_bytes(png.into());
            let side = side.min(400) as f32;
            w.image(
                parent,
                LayoutStyle::default().fixed(side, side),
                Visual::NONE,
                key,
                lince_content::image::ImageFit::Contain,
            );
        }
        Err(e) => line(
            w,
            parent,
            &format!("QR unavailable: {e}. Copy the code instead."),
        ),
    }
}

/// The QR of `code` as a PNG, with its side in pixels.
fn qr_png(code: &str) -> Result<(u32, Vec<u8>), String> {
    let (side, pixels) = lince_presentation_models::qr::pixels(code)?;
    let image =
        image::RgbaImage::from_raw(side, side, pixels).ok_or("the QR's pixels do not fit")?;
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok((side, out.into_inner()))
}

/// The old `contact`: a contact Organ's login, fingerprint, local name, trust, proximity, feed
/// direction, delivery route, sharing limits, hidden and refused Records, conversations and login.
fn contact(p: &Rc<Panel>, w: &mut W, parent: Node, row: &Value) {
    let uid = string(row, "uid").to_owned();
    let c = &row["contact"];
    line(
        w,
        parent,
        match c["organ_access"]["granted"].as_bool() {
            Some(true) => "This Organ has granted you login access. Open live Organ to connect.",
            Some(false) => {
                "This Organ has no current login grant for you. A password login may still be available."
            }
            None => "Login access has not been checked. Reconnect to refresh it.",
        },
    );
    let (panel, host) = (p.clone(), uid.clone());
    button(w, parent, "Shared workspaces", move |w| match w
        .ext::<crate::workspace::OpenSharedWorkspaces>()
    {
        Some(open) => (open.0)(w, &host),
        None => panel.send(
            w,
            Request::Workspace(crate::workspace::Command::Connect {
                host: host.clone(),
                catalogue: true,
            }),
        ),
    });
    let (panel, host) = (p.clone(), uid.clone());
    button(w, parent, "Sign out of live Organ", move |w| {
        panel.send(
            w,
            Request::Workspace(crate::workspace::Command::Logout { host: host.clone() }),
        )
    });
    line(
        w,
        parent,
        &format!(
            "Verify by fingerprint: {}\nNodeId: {}",
            fingerprint(string(c, "node_id")),
            string(c, "node_id")
        ),
    );
    form(
        p,
        w,
        parent,
        "Rename locally",
        json!({"action":"rename-organ-contact","target":uid,"name":""}),
        vec![text("/name", "Local name", string(row, "head"))],
        None,
    );
    form(
        p,
        w,
        parent,
        "Save trust",
        json!({"action":"set-contact-trust","target":uid,"trust":""}),
        vec![F(
            "/trust",
            "Trust".into(),
            choices(&["unknown", "known", "blocked"]),
            c["trust"].clone(),
        )],
        None,
    );
    form(
        p,
        w,
        parent,
        "Save proximity",
        json!({"action":"set-contact-proximity","target":uid,"proximity":0}),
        vec![F(
            "/proximity",
            "Proximity".into(),
            Kind::Number,
            c["proximity"].clone(),
        )],
        None,
    );
    form(
        p,
        w,
        parent,
        "Save feed settings",
        json!({"action":"set-sync-policy","target":uid,"sync_out":false,"sync_in":false,"interval_secs":5}),
        vec![
            F(
                "/sync_out",
                "Send changes".into(),
                boolean(),
                c["sync_out"].clone(),
            ),
            F(
                "/sync_in",
                "Receive changes".into(),
                boolean(),
                c["sync_in"].clone(),
            ),
            F(
                "/interval_secs",
                "Check interval (5–300 seconds)".into(),
                Kind::Number,
                c["catchup_interval_secs"].clone(),
            ),
        ],
        None,
    );
    line(
        w,
        parent,
        "Direct sends Record changes and conversations while a device is reachable. File copies, calls, moves and interactive invitations need a direct connection.",
    );
    line(
        w,
        parent,
        "Mailbox carries sealed Record changes and conversation messages. It needs a current device list and pickup points; envelopes are limited to 1 MiB; carrier quota and expiry limits also apply. Files and calls cannot use it. Auto tries direct first, then mailbox after 10 minutes offline (conversations fall back immediately).",
    );
    form(
        p,
        w,
        parent,
        "Save delivery choice",
        json!({"action":"set-contact-delivery","target":uid,"mode":"auto"}),
        vec![F(
            "/mode",
            "Delivery route".into(),
            Kind::Choice(vec![
                ("Direct", json!("direct")),
                ("Mailbox", json!("mailbox")),
                ("Automatic", json!("auto")),
            ]),
            c["delivery"].clone(),
        )],
        None,
    );
    let d = &c["delivery_status"];
    line(
        w,
        parent,
        &format!(
            "Saved locally: {} queued operations / {} mail envelopes · Mailbox storage confirmed: {} envelopes (last {}) · Recipient receipt: last acknowledged operation {}",
            d["queued_operations"].as_i64().unwrap_or(0),
            d["saved_mail"].as_i64().unwrap_or(0),
            d["mailbox_stored"].as_i64().unwrap_or(0),
            d["last_mailbox_storage"].as_str().unwrap_or("none"),
            c["peer_acked_seq"].as_i64().unwrap_or(0)
        ),
    );
    line(
        w,
        parent,
        "Mailbox acceptance confirms carrier storage. Recipient receipt is shown separately; mailbox copies can expire or be collected. Reconnect to refresh a missing or expired device list; queued work checks current sharing and device permissions again.",
    );
    form(
        p,
        w,
        parent,
        "Reconnect and refresh device list",
        json!({"action":"reconnect-contact","target":uid}),
        vec![],
        None,
    );
    request(
        p,
        w,
        parent,
        "Synchronize now",
        json!({"action":"sync-now"}),
    );
    for (key, broken, action, caption, explanation) in [
        (
            "scope_fields",
            "scope_unreadable",
            "set-contact-scope",
            "Save outgoing fields",
            "Minimum only sends identifying fields. Widening sends past changes too.",
        ),
        (
            "accept_fields",
            "accept_unreadable",
            "set-contact-accept-scope",
            "Save incoming fields",
            "Minimum only accepts deletions. Incoming and outgoing limits are independent.",
        ),
    ] {
        line(w, parent, explanation);
        if c[broken] == true {
            line(
                w,
                parent,
                "This saved limit could not be read and is being ignored: nothing is narrowed right now. Fix it before relying on it.",
            );
        }
        form(
            p,
            w,
            parent,
            caption,
            json!({"action":action,"target":uid,"fields":null}),
            vec![F("/fields", caption.into(), Kind::Scope, c[key].clone())],
            Some(
                "Apply this sharing limit? Widening outgoing sharing sends earlier changes, including changes made before now.",
            ),
        );
    }
    line(
        w,
        parent,
        "Hidden Records · hiding does not remove anything they already received. Unhiding sends the whole Record, including what changed while hidden.",
    );
    form(
        p,
        w,
        parent,
        "Hide Record",
        json!({"action":"hide-record-from-contact","target":uid,"record":"","hidden":true}),
        vec![text("/record", "Record slug or UID", "")],
        None,
    );
    match c["hidden_records"].as_array() {
        None => line(w, parent, "Not loaded."),
        Some(rows) if rows.is_empty() => line(w, parent, "Nothing hidden."),
        Some(rows) => {
            for hidden in rows {
                let name = hidden["head"]
                    .as_str()
                    .or(hidden["slug"].as_str())
                    .unwrap_or("deleted Record");
                form(
                    p,
                    w,
                    parent,
                    &format!("Unhide {name}"),
                    json!({"action":"hide-record-from-contact","target":uid,"record":hidden["uid"],"hidden":false}),
                    vec![],
                    Some("Send this Record and its earlier changes to this contact?"),
                );
            }
        }
    }
    line(
        w,
        parent,
        "Refused changes · changes skipped by your incoming policy are not listed here.",
    );
    match c["quarantined"].as_array() {
        None => line(w, parent, "Not loaded."),
        Some(rows) if rows.is_empty() => line(w, parent, "Nothing refused."),
        Some(rows) => {
            for refused in rows {
                line(
                    w,
                    parent,
                    &format!("{} · {}", string(refused, "at"), string(refused, "reason")),
                );
            }
        }
    }
    let conversations = rows(row, "conversations");
    for conversation in conversations {
        let (panel, record) = (p.clone(), string(conversation, "uid").to_owned());
        button(w, parent, "Open conversation", move |w| {
            open_record(&panel, w, &record)
        });
    }
    if conversations.is_empty() {
        form(
            p,
            w,
            parent,
            "Start conversation",
            json!({"action":"start-conversation","contact":uid,"title":""}),
            vec![text("/title", "Conversation title", "Hello")],
            None,
        );
    }
    request(
        p,
        w,
        parent,
        "Audit contact's roster",
        json!({"action":"audit-contact","contact":uid}),
    );
    form(
        p,
        w,
        parent,
        "Grant login",
        json!({"action":"grant-organ-login","organ":uid,"person_name":""}),
        vec![text("/person_name", "Person name", "")],
        None,
    );
    form(
        p,
        w,
        parent,
        "Revoke login",
        json!({"action":"revoke-organ-login","organ":uid}),
        vec![],
        Some("Remove this Organ's login access?"),
    );
    let (panel, host) = (p.clone(), uid.clone());
    button(w, parent, "Open live Organ", move |w| {
        panel.send(
            w,
            Request::Workspace(crate::workspace::Command::Connect {
                host: host.clone(),
                catalogue: false,
            }),
        )
    });
    let record = crate::field(w, parent, "Record to inspect at recipient", "", 256);
    let (panel, host) = (p.clone(), uid.clone());
    let answer = w.signal(Value::Null);
    button(w, parent, "Sync and inspect shared Record", move |w| {
        if !w.operation_allowed("share Records") {
            return;
        }
        let item = panel.item;
        let record = value(w, record);
        panel.call(
            w,
            Request::Organ(Command::Share {
                host: host.clone(),
                record,
            }),
            move |w, v| {
                w.set(answer, v.clone());
                if v["shared_record"]["uid"].is_string() {
                    w.report_operation(item, "share Records");
                }
            },
        );
    });
    let shown = look::stack(w, parent);
    w.effect(move |w| {
        let v = w.get(answer);
        w.untrack(|w| info(w, shown, &v));
    });
    form(
        p,
        w,
        parent,
        "Forget contact",
        json!({"action":"forget-organ-contact","target":uid}),
        vec![],
        Some(
            "Forget this contact locally? Their original Record will not be deleted on their Organ.",
        ),
    );
}

/// The old File Sync form of an Organ. Its directory is a folder chosen with the picker (grants
/// only: no element names a path); the Program keeps the saved one when none is chosen.
fn file_sync(p: &Rc<Panel>, w: &mut W, parent: Node, row: &Value) {
    let uid = string(row, "uid").to_owned();
    let ext = &row["extension"];
    let formats = if ext["formats"].is_null() && ext["format"].is_string() {
        json!([ext["format"]])
    } else if ext["formats"].is_null() {
        json!(["lingua"])
    } else {
        ext["formats"].clone()
    };
    let filter = ext["filter"].as_str().unwrap_or("").to_owned();
    line(
        w,
        parent,
        "File Sync · mirror Records from this Organ to a local directory. An empty filter selects all. A custom filter uses Protein conditions such as {\"kind_eq\":\"plain\"}.",
    );
    if !filter.is_empty()
        && serde_json::from_str::<Value>(&filter)
            .ok()
            .filter(Value::is_object)
            .is_none()
    {
        line(
            w,
            parent,
            "The saved filter could not be read and is being ignored, so everything from this Organ is syncing. Fix or clear it.",
        );
    }
    if ext.get("protein").is_some() {
        line(
            w,
            parent,
            "A saved Protein currently selects these Records. Saving this filter replaces that selection.",
        );
    }
    let mut config = ext.as_object().cloned().unwrap_or_default();
    config.remove("protein");
    config.remove("format");
    config.insert("path".into(), json!(""));
    let folder = w.signal(String::new());
    line(
        w,
        parent,
        &format!(
            "Directory: {}",
            ext["path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("none")
        ),
    );
    picker(
        w,
        parent,
        "Choose directory…",
        p.item,
        FileMode::ReadWrite,
        FileScope::Folder,
        move |w, grant, _| w.set(folder, grant.to_owned()),
    );
    form(
        p,
        w,
        parent,
        "Save File Sync",
        json!({"action":"set-extension","target":uid,"namespace":"lince.file_sync","fds":config}),
        vec![
            F(
                "/fds/enabled",
                "File Sync".into(),
                boolean(),
                json!(ext["enabled"] == true),
            ),
            F("/fds/path", String::new(), Kind::Hidden(folder), json!("")),
            F(
                "/fds/formats",
                "File formats".into(),
                Kind::Choice(vec![
                    (".lingua", json!(["lingua"])),
                    ("Markdown", json!(["markdown"])),
                    ("Both", json!(["lingua", "markdown"])),
                ]),
                formats,
            ),
            F(
                "/fds/interval_secs",
                "Check interval (seconds)".into(),
                Kind::Number,
                json!(ext["interval_secs"].as_u64().unwrap_or(5)),
            ),
            F(
                "/fds/filter",
                "Protein filter (blank means all)".into(),
                Kind::Text,
                json!(filter),
            ),
        ],
        None,
    );
    request(
        p,
        w,
        parent,
        "Check File Sync conflicts",
        json!({"action":"file-sync-status","organ":uid}),
    );
}

/// The Nearby page: "N nearby Cells…", then each Cell's name, fingerprint and standing, its saved
/// contact and conversation or "Chat", and "Add known" for a Cell not known yet.
pub(super) fn nearby(
    p: &Rc<Panel>,
    w: &mut W,
    root: Node,
    snap: Signal<Value>,
    selected: Signal<Option<String>>,
    page: Signal<usize>,
) {
    let p = p.clone();
    w.effect(move |w| {
        let v = w.get(snap);
        w.untrack(|w| {
            let cells = rows(&v, "nearby");
            line(w, root, &format!("{} nearby Cells. Enable LAN discovery under Local settings to find others. Accept unknown conversations allows strangers to request a chat; adding a known contact is separate.", cells.len()));
            for row in cells {
                let part = look::stack(w, root);
                let name = row["name"].as_str().or(row["claimed_name"].as_str()).unwrap_or("Unnamed claim");
                line(w, part, &format!("{name} · {} · {}", string(row, "fingerprint"), if row["known"] == true { "known" } else { "unverified name" }));
                let contact = rows(&v, "organs").iter().find(|o| o["contact"]["node_id"] == row["node_id"]);
                if let Some(contact) = contact {
                    let uid = string(contact, "uid").to_owned();
                    button(w, part, "Open saved contact", move |w| {
                        w.set(selected, Some(uid.clone()));
                        w.set(page, ORGANS);
                    });
                }
                let node = string(row, "node_id").to_owned();
                match contact.and_then(|c| rows(c, "conversations").first()) {
                    Some(conversation) => {
                        let (panel, record) = (p.clone(), string(conversation, "uid").to_owned());
                        button(w, part, "Open conversation", move |w| open_record(&panel, w, &record));
                    }
                    None => nearby_form(&p, w, part, "Chat", &node, "Conversation title", "Hello", false),
                }
                if row["known"] != true {
                    nearby_form(&p, w, part, "Add known", &node, "Local contact name", name, true);
                }
            }
        });
    });
}

/// "Chat" or "Add known" with a nearby Cell (the Program's nearby pairing or conversation); "Add
/// known" asks its question first.
#[allow(clippy::too_many_arguments)]
fn nearby_form(
    p: &Rc<Panel>,
    w: &mut W,
    parent: Node,
    caption: &'static str,
    node: &str,
    field: &str,
    initial: &str,
    pair: bool,
) {
    let name = crate::field(w, parent, field, initial, 256);
    let asking = w.signal(false);
    let answer = w.signal(Value::Null);
    let out = look::stack(w, parent);
    let (panel, node) = (p.clone(), node.to_owned());
    let send = Rc::new(move |w: &mut W| {
        if pair && !w.operation_allowed("pair a contact") {
            return;
        }
        let item = panel.item;
        let name = value(w, name);
        panel.call(
            w,
            Request::Organ(Command::Nearby {
                node: node.clone(),
                name,
                pair,
            }),
            move |w, v| {
                w.set(answer, v.clone());
                if pair && v["paired"].is_string() {
                    w.report_operation(item, "pair a contact");
                }
            },
        );
    });
    let first = send.clone();
    button(w, parent, caption, move |w| {
        if pair { w.set(asking, true) } else { first(w) }
    });
    w.effect(move |w| {
        let ask = w.get(asking);
        let v = w.get(answer);
        w.untrack(|w| {
            if ask {
                line(
                    w,
                    out,
                    "Trust this Cell after comparing its fingerprint with the person you know?",
                );
                let send = send.clone();
                button(w, out, "Confirm", move |w| {
                    w.set(asking, false);
                    send(w);
                });
                button(w, out, "Cancel", move |w| w.set(asking, false));
            } else {
                info(w, out, &v);
            }
        });
    });
}

/// The Add contact page: the old note, "Add known contact" (Pairing code, Local contact name), and
/// the QR readers filling the code.
pub(super) fn add_contact(p: &Rc<Panel>, w: &mut W, root: Node) {
    line(
        w,
        root,
        "Add an Organ using its whole lince1| pairing code. Only add codes received from someone you trust. Scanning fills the field; it does not add a contact.",
    );
    let editors = form(
        p,
        w,
        root,
        "Add known contact",
        json!({"action":"add-known-organ","invite":"","name":""}),
        vec![
            text("/invite", "Pairing code", ""),
            text("/name", "Local contact name", ""),
        ],
        None,
    );
    if let Some(&invite) = editors.first() {
        // The field can stay legible to the operator without sharing its code.
        w.part_key(invite, "organ-pairing-code");
        scanner(p, w, root, invite);
    }
}

/// The old `qr::scanner`: a QR image (a file chosen with the picker) or a camera fills `target`.
fn scanner(p: &Rc<Panel>, w: &mut W, root: Node, target: Node) {
    let panel = p.clone();
    picker(
        w,
        root,
        "Read QR image",
        p.item,
        FileMode::Read,
        FileScope::File,
        move |w, grant, _| {
            panel.call(
                w,
                Request::Organ(Command::ScanFile(grant.into())),
                move |w, v| w.set_field_text(target, string(v, "scanned")),
            );
        },
    );
    let camera = look::sized_field(
        w,
        root,
        "Camera number",
        "0",
        4,
        look::FieldWidth::Columns(4),
    );
    let panel = p.clone();
    button(w, root, "Scan with camera", move |w| {
        let Ok(index) = value(w, camera).trim().parse::<u32>() else {
            w.set(panel.status, "Enter a camera number".into());
            return;
        };
        panel.call(
            w,
            Request::Organ(Command::ScanCamera(index)),
            move |w, v| w.set_field_text(target, string(v, "scanned")),
        );
    });
}

/// The My devices page: the personal roster and each device (its name, permissions, Karma, mail
/// key, removal), then the device controls (Karma on this Cell, enrolment, joining, the root key).
pub(super) fn devices(p: &Rc<Panel>, w: &mut W, root: Node, snap: Signal<Value>) {
    let roster = w.signal(Value::Null);
    w.effect(move |w| {
        let v = w.get(snap);
        let local = rows(&v, "roster")
            .iter()
            .find(|r| r["slug"] == "local-organ")
            .map(|r| r["extension"].clone())
            .unwrap_or_default();
        w.set(roster, local);
    });
    let part = look::stack(w, root);
    let panel = p.clone();
    w.effect(move |w| {
        let roster = w.get(roster);
        w.untrack(|w| roster_part(&panel, w, part, &roster));
    });
    let p = p.clone();
    line(
        w,
        root,
        "Local Karma running state is separate from the signed execution permission.",
    );
    for (caption, running) in [
        ("Stop Karma on this Cell", false),
        ("Run permitted Karma on this Cell", true),
    ] {
        request(
            &p,
            w,
            root,
            caption,
            json!({"action":"set-cell-config","namespace":"lince.karma-runtime","fds":{"running":running}}),
        );
    }
    request(
        &p,
        w,
        root,
        "Refresh device status and waiting visitors",
        json!({"action":"roster-status"}),
    );
    line(
        w,
        root,
        "Add a device · the one-use code expires after ten minutes. Keep it private.",
    );
    request(
        &p,
        w,
        root,
        "Issue device enrolment code",
        json!({"action":"roster-enrol-token"}),
    );
    let editors = form(
        &p,
        w,
        root,
        "Join my existing Organ",
        json!({"action":"roster-join-organ","code":""}),
        vec![text("/code", "Enrolment code (lincecell1|)", "")],
        Some(
            "Enrol this fresh Cell in that Organ? A Cell with its own published identity or Records cannot be replaced here. Compare the Organ identity with the device showing the code.",
        ),
    );
    if let Some(&code) = editors.first() {
        scanner(&p, w, root, code);
    }
    for (caption, action, key, mode, question) in [
        (
            "Export root key",
            "root-key-export",
            "destination",
            FileMode::Create,
            None,
        ),
        (
            "Detach root key",
            "root-key-detach",
            "copy_at",
            FileMode::Read,
            Some(
                "Remove the root key from this device? Adding or revoking devices will require bringing it back. The saved copy is checked before removal.",
            ),
        ),
    ] {
        let chosen = w.signal(String::new());
        line(
            w,
            root,
            if action == "root-key-export" {
                "Offline backup destination"
            } else {
                "Verified backup path"
            },
        );
        w.bound_label(
            root,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            look::text(look::BODY, look::INK),
            move |w| {
                let name = w.get(chosen);
                if name.is_empty() {
                    "No file chosen".into()
                } else {
                    name.into()
                }
            },
        );
        let grant = w.signal(String::new());
        picker(
            w,
            root,
            "Choose file",
            p.item,
            mode,
            FileScope::File,
            move |w, g, name| {
                w.set(grant, g.to_owned());
                w.set(chosen, name.to_owned());
            },
        );
        let asking = w.signal(false);
        let answer = w.signal(Value::Null);
        let out = look::stack(w, root);
        let panel = p.clone();
        let send = Rc::new(move |w: &mut W| {
            let g = w.peek(grant).unwrap_or_default();
            if g.is_empty() {
                w.set(panel.status, "Choose a file".into());
                return;
            }
            let mut v = json!({ "action": action });
            v[key] = json!(g);
            super::submit(&panel, w, v, answer);
        });
        let first = send.clone();
        button(w, root, caption, move |w| {
            if question.is_some() {
                w.set(asking, true)
            } else {
                first(w)
            }
        });
        w.effect(move |w| {
            let ask = w.get(asking);
            let v = w.get(answer);
            w.untrack(|w| match (ask, question) {
                (true, Some(q)) => {
                    line(w, out, q);
                    let send = send.clone();
                    button(w, out, "Confirm", move |w| {
                        w.set(asking, false);
                        send(w);
                    });
                    button(w, out, "Cancel", move |w| w.set(asking, false));
                }
                _ => info(w, out, &v),
            });
        });
    }
}

fn roster_part(p: &Rc<Panel>, w: &mut W, parent: Node, roster: &Value) {
    if roster.is_null() {
        line(
            w,
            parent,
            "First create your Organ on this device to generate its root key, then issue an enrolment QR for your other device. To join an existing Organ instead, use its enrolment code below.",
        );
        form(
            p,
            w,
            parent,
            "Create my Organ",
            json!({"action":"roster-create-organ"}),
            vec![],
            Some(
                "Create this Organ's identity? Joining another Organ afterward requires a fresh device profile.",
            ),
        );
        return;
    }
    line(
        w,
        parent,
        &format!(
            "Personal roster · version {} · expires {}",
            roster["version"],
            string(roster, "not_after")
        ),
    );
    let Some(cells) = roster["cells"].as_array() else {
        line(w, parent, "No device roster loaded yet.");
        return;
    };
    if cells.len() > 1 {
        line(
            w,
            parent,
            "Choose which device runs Karma. A newly joined device can edit synced Rules; if another device already runs Karma, use the controls below to transfer execution or explicitly allow both.",
        );
    }
    let version = roster["version"].clone();
    for cell in cells {
        let id = cell["cell_uid"].clone();
        form(
            p,
            w,
            parent,
            "Save device name",
            json!({"action":"roster-rename-cell","cell_uid":id,"label":cell["label"]}),
            vec![text("/label", "Device name", string(cell, "label"))],
            None,
        );
        line(
            w,
            parent,
            &format!(
                "{} · {}{}",
                string(cell, "label"),
                string(cell, "cell_uid"),
                if cell["front_door"] == true {
                    " · front door"
                } else {
                    ""
                }
            ),
        );
        line(
            w,
            parent,
            &format!(
                "Fingerprint: {} · permissions: {}",
                fingerprint(string(cell, "node_id")),
                cell["capabilities"]
            ),
        );
        let karma = rows(cell, "capabilities").iter().any(|c| c == "karma");
        line(
            w,
            parent,
            if karma {
                "Karma permission: enabled"
            } else {
                "Karma permission: disabled; definitions still sync for editing"
            },
        );
        let set = |enabled: bool, additional: bool| json!({"action":"roster-set-karma-execution","cell_uid":id,"enabled":enabled,"additional":additional,"expected_roster_version":version});
        if karma {
            request(
                p,
                w,
                parent,
                "Disable Karma on this device",
                set(false, false),
            );
        }
        request(
            p,
            w,
            parent,
            "Use this device as the only Karma executor",
            set(true, false),
        );
        if cells.len() > 1 && !karma {
            form(
                p,
                w,
                parent,
                "Allow this device to run Karma alongside the others",
                set(true, true),
                vec![],
                Some(
                    "Allow more than one Cell to run the synced Karma definitions? The same Rule can then fire on each enabled Cell.",
                ),
            );
        }
        if cell["sealing_key"].is_null() {
            line(w, parent, "No mail key yet.");
        } else {
            line(
                w,
                parent,
                &format!(
                    "Mail key {} · expires {}",
                    string(&cell["sealing_key"], "key_id"),
                    string(&cell["sealing_key"], "not_after")
                ),
            );
        }
        if cells.len() > 1 {
            form(
                p,
                w,
                parent,
                "Remove device",
                json!({"action":"roster-revoke-cell","cell_uid":id}),
                vec![],
                Some(
                    "Remove this device from your identity? Other devices stop accepting it as each syncs. An offline device keeps accepting it until it comes back.",
                ),
            );
        }
    }
}

/// The Mail page: the copy policy, then carrying, pickup points and requests.
pub(super) fn mail(p: &Rc<Panel>, w: &mut W, root: Node) {
    line(
        w,
        root,
        "Choose one or two servers for new outgoing envelopes. Two copies improve availability. Server acceptance does not mean the recipient read the message.",
    );
    form(
        p,
        w,
        root,
        "Save mailbox copy policy",
        json!({"action":"mailbox-set-copies","copies":2}),
        vec![F(
            "/copies",
            "Requested server copies (1 or 2)".into(),
            Kind::Number,
            json!(2),
        )],
        None,
    );
    line(
        w,
        root,
        "Mail · carry sealed mail for others, choose pickup points, and deliver changes while a contact is offline.",
    );
    for (caption, action) in [
        ("Refresh carried mail", "mailbox-status"),
        ("Check saved message recovery", "mailbox-saved-status"),
        ("Refresh requests", "mailbox-requests"),
        ("Refresh pickup points", "mailbox-pickup-points"),
        ("Refresh outgoing mail", "mailbox-outbound"),
        ("Collect mail now", "mailbox-collect-now"),
        ("Issue carrying invite", "mailbox-issue-invite"),
    ] {
        request(p, w, root, caption, json!({ "action": action }));
    }
    for (caption, action) in [
        ("Offer to carry mail", "mailbox-carry-for"),
        ("Ask them to carry mail", "mailbox-ask-carry"),
        ("Add pickup point", "mailbox-add-pickup"),
        ("Send mail now", "mailbox-mail-now"),
        ("Stop carrying", "mailbox-stop-carrying"),
        ("Remove pickup point", "mailbox-remove-pickup"),
    ] {
        let question = (action == "mailbox-stop-carrying")
            .then_some("Stop carrying mail for this Organ? Stored envelopes will be removed.");
        form(
            p,
            w,
            root,
            caption,
            json!({"action":action,"organ_uid":""}),
            vec![text("/organ_uid", "Organ UID", "")],
            question,
        );
    }
    form(
        p,
        w,
        root,
        "Answer carrying request",
        json!({"action":"mailbox-answer-request","organ_uid":"","accept":false}),
        vec![
            text("/organ_uid", "Requesting Organ UID", ""),
            F("/accept", "Accept request".into(), boolean(), json!(false)),
        ],
        None,
    );
    form(
        p,
        w,
        root,
        "Use carrying invite",
        json!({"action":"mailbox-use-invite","code":""}),
        vec![text("/code", "Mailbox invitation (lincemail1|)", "")],
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::testing::double;

    #[test]
    fn contact_fields_have_one_caption_and_a_matching_name() {
        let d = double(|w, item, root| {
            let p = Panel::new(w, item, Page::Organs);
            add_contact(&p, w, root);
        });
        for caption in ["Pairing code", "Local contact name", "Camera number"] {
            for role in [Role::Label, Role::TextInput] {
                let count =
                    d.c.w
                        .rows
                        .semantics
                        .values()
                        .filter(|s| s.role == role && s.name.as_deref() == Some(caption))
                        .count();
                assert_eq!(count, 1, "{caption} {role:?}");
            }
        }
    }

    #[test]
    fn shared_workspaces_opens_a_sync_castle_on_the_contact_organ() {
        let opened: Rc<RefCell<Vec<String>>> = Rc::default();
        let o = opened.clone();
        let mut d = double(move |w, item, root| {
            let o = o.clone();
            w.set_ext(Rc::new(crate::workspace::OpenSharedWorkspaces(Rc::new(
                move |_, host| o.borrow_mut().push(host.to_owned()),
            ))));
            let p = Panel::new(w, item, Page::Organs);
            contact(
                &p,
                w,
                root,
                &json!({"uid":"r_contact","head":"Shop","contact":{}}),
            );
        });
        d.click(Role::Button, "Shared workspaces").unwrap();
        d.pump();
        assert_eq!(*opened.borrow(), vec!["r_contact".to_owned()]);
    }
}
