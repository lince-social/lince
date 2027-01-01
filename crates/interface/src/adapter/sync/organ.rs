use super::*;
use std::sync::LazyLock;
use ui::organ::Command;
const GROUPS: &[(&str, &[&str])] = &[
    (
        "Contacts",
        &[
            "rename-organ-contact",
            "set-contact-trust",
            "set-contact-proximity",
            "forget-organ-contact",
            "audit-contact",
            "grant-organ-login",
            "revoke-organ-login",
            "set-contact-scope",
            "set-contact-delivery",
            "set-sync-policy",
            "sync-now",
            "file-sync-status",
            "start-conversation",
            "reconnect-contact",
            "hide-record-from-contact",
        ],
    ),
    (
        "Device roster",
        &[
            "roster-status",
            "roster-create-organ",
            "roster-enrol-token",
            "roster-join-organ",
            "roster-rename-cell",
            "roster-revoke-cell",
            "roster-set-karma-execution",
            "root-key-export",
            "root-key-detach",
        ],
    ),
    ("Mail", &["mailbox-outbound"]),
    (
        "Pairing",
        &[
            "add-known-organ",
            "mailbox-requests",
            "mailbox-answer-request",
            "mailbox-retry-saved",
            "mailbox-set-copies",
            "mailbox-use-invite",
            "mailbox-issue-invite",
        ],
    ),
    (
        "Organ pages",
        &[
            "set-contact-accept-scope",
            "edit-record-text",
            "delete-record",
            "set-extension",
            "set-cell-config",
            "mailbox-status",
            "mailbox-saved-status",
            "mailbox-pickup-points",
            "mailbox-collect-now",
            "mailbox-carry-for",
            "mailbox-ask-carry",
            "mailbox-add-pickup",
            "mailbox-mail-now",
            "mailbox-stop-carrying",
            "mailbox-remove-pickup",
        ],
    ),
];
async fn allowed(cell: &CellRuntime, payload: &Value) -> Result<(), String> {
    let organ = |uid: &str| {
        let uid = uid.to_owned();
        async move {
            let rows = query(
                cell,
                json!({"source":"record","where":[{"all":[{"uid_eq":uid},{"kind_eq":"organ"}]}],"fields":["uid","head","body"],"limit":1}),
            ).await?;
            rows.into_iter().next().ok_or_else(|| "Choose an Organ".to_string())
        }
    };
    match payload["action"].as_str().unwrap_or("") {
        "edit-record-text" | "delete-record" => {
            let target = payload["target"].as_str().unwrap_or("");
            let row = organ(target).await?;
            let expected = &payload["expected_address"];
            if ["head", "body"].iter().any(|key| {
                !expected[*key].is_string() || expected[*key] != row[*key]
            }) {
                return Err("The address changed. Review it again.".into());
            }
            if store::organs::local(&cell.store.pool)
                .await
                .map_err(strerr)?
                .is_some_and(|row| row.uid == target)
                || store::organs::contact(&cell.store.pool, target)
                    .await
                    .map_err(strerr)?
                    .is_some()
            {
                return Err("Use local settings or Connection for this Organ".into());
            }
            if payload["action"] == "edit-record-text"
                && ["head", "body"]
                    .iter()
                    .any(|key| payload[*key].as_str().is_none_or(|s| s.trim().is_empty()))
            {
                return Err("Enter a name and address for this Organ".into());
            }
            Ok(())
        }
        "forget-organ-contact" => {
            let uid = payload["target"].as_str().ok_or("Choose an Organ")?;
            let current = store::organs::contact(&cell.store.pool, uid)
                .await
                .map_err(strerr)?
                .ok_or("Organ is no longer paired")?;
            let expected = &payload["expected_contact"];
            if expected["head"] != current.head
                || expected["node_id"].as_str() != current.node_id.as_deref()
                || expected["trust"] != current.trust
            {
                return Err("This Organ changed. Review the connection again.".into());
            }
            Ok(())
        }
        "set-extension" if payload["namespace"] == "lince.file_sync" => {
            organ(payload["target"].as_str().unwrap_or("")).await.map(|_| ())
        }
        "set-extension" => Err("Unknown Organ operation".into()),
        "set-cell-config" if payload["namespace"] == "lince.karma-runtime" => Ok(()),
        "set-cell-config" => Err("Unknown Organ operation".into()),
        _ => Ok(()),
    }
}
fn variants(schema: &Value) -> &[Value] {
    schema["oneOf"]
        .as_array()
        .or(schema["anyOf"].as_array())
        .map(Vec::as_slice)
        .unwrap_or_default()
}
fn resolve<'a>(schema: &'a Value, v: &'a Value) -> &'a Value {
    v["$ref"]
        .as_str()
        .and_then(|r| r.strip_prefix('#'))
        .and_then(|r| schema.pointer(r))
        .unwrap_or(v)
}
fn fields(schema: &Value, v: &Value, social: bool) -> Value {
    let k = if social { "command" } else { "action" };
    let mut properties = v["properties"].clone();
    if let Some(fields) = properties.as_object_mut() {
        for f in fields.values_mut() {
            let resolved = resolve(schema, f);
            if let Some(alt) = resolved["anyOf"]
                .as_array()
                .and_then(|a| a.iter().find(|p| p["type"] != "null"))
            {
                *f = resolve(schema, alt).clone();
            } else {
                *f = resolved.clone();
            }
        }
    }
    json!({"name":v["properties"][k]["const"],"social":social,"required":v["required"],"properties":properties})
}
fn section(name: &str) -> &'static str {
    match name {
        "requests"
        | "send-private"
        | "decide-request"
        | "open-request"
        | "resume-private"
        | "private-delivery-status"
        | "resend-expired-private"
        | "resume-request"
        | "archive-request"
        | "unblock-participant"
        | "discard-private"
        | "reveal-profile"
        | "connect-participant"
        | "reset-private-sessions" => "Mail",
        "fetch-profile"
        | "save-profile"
        | "withdraw-profile"
        | "rotate-profile-authority"
        | "import-profile-image"
        | "fetch-profile-image" => "Public profile",
        "configure-ask" | "set-ask-contact" | "start-ask" | "ask-results" | "ask-status"
        | "cancel-ask" | "clear-asks" => "Ask contacts",
        "save-subscription"
        | "remove-subscription"
        | "configure-subscriptions"
        | "subscriptions"
        | "subscription-results"
        | "clear-subscription-matches" => "Saved searches",
        "service-health"
        | "received-reports"
        | "dismiss-report"
        | "remove-listing"
        | "removed-listings"
        | "restore-listing"
        | "rebuild-public-index" => "Operator",
        "configure-services" | "inspect-service" | "save-server" | "remove-server"
        | "configure-gossip" | "set-gossip-contact" => "Local settings",
        _ => "Discovery",
    }
}
static FORMS: LazyLock<Value> = LazyLock::new(|| {
    let schema = json!(schemars::schema_for!(Action));
    let social = json!(schemars::schema_for!(nucleus::social::Command));
    let mut forms = json!({});
    for (g, names) in GROUPS {
        forms[*g] = Value::Array(
            variants(&schema)
                .iter()
                .filter(|v| {
                    v["properties"]["action"]["const"]
                        .as_str()
                        .is_some_and(|n| names.contains(&n))
                })
                .map(|v| fields(&schema, v, false))
                .collect(),
        );
    }
    for v in variants(&social) {
        let spec = fields(&social, v, true);
        let Some(n) = spec["name"].as_str() else {
            continue;
        };
        if n == "import-profile-image-data" {
            continue;
        }
        let list = &mut forms[section(n)];
        if !list.is_array() {
            *list = json!([]);
        }
        if let Some(list) = list.as_array_mut() {
            list.push(spec);
        }
    }
    forms
});
pub(super) async fn snapshot(cell: &CellRuntime) -> Result<Value, String> {
    let mut v = json!({"commands":&*FORMS});
    for topic in ["organs", "roster", "pairing", "nearby"] {
        let q = match topic {
            "nearby" => json!({"source":"nearby"}),
            "organs" => {
                json!({"source":"record","where":[{"kind_eq":"organ"}],"include":{"contact":true,"conversations":true,"extension":{"namespace":"lince.file_sync"}},"order":[{"asc":"head"}]})
            }
            _ => {
                json!({"source":"record","where":[{"kind_eq":"organ"}],"include":{"extension":{"namespace":format!("lince.{topic}")}}})
            }
        };
        v[topic] = json!(query(cell, q).await?);
    }
    Ok(v)
}
async fn identity(cell: &CellRuntime, sessions: &Sessions, host: &str) -> Result<Value, String> {
    let q = json!({"source":"record","where":[{"slug_eq":"local-organ"}],"fields":["uid","head","slug"],"limit":1});
    let row = if host.is_empty() {
        query(cell, q).await?.into_iter().next()
    } else {
        let mut rows = sessions
            .subscribe(host, serde_json::from_value(q).map_err(strerr)?)
            .await?;
        let snapshot = tokio::time::timeout(Duration::from_secs(31), rows.next())
            .await
            .map_err(|_| "Organ identity timed out")??;
        snapshot.first().cloned()
    }
    .filter(|r| r["uid"].is_string() && r["slug"] == "local-organ")
    .ok_or("The selected Organ identity is unavailable")?;
    if !host.is_empty()
        && store::organs::local(&cell.store.pool)
            .await
            .map_err(strerr)?
            .is_some_and(|local| row["uid"] == local.uid)
    {
        return Err("Choose a different Organ".into());
    }
    Ok(row)
}

async fn confirm_contact(cell: &CellRuntime, uid: &str) -> Result<Value, String> {
    let paired = store::organs::contact(&cell.store.pool, uid)
        .await
        .map_err(strerr)?
        .filter(|c| c.trust == "known")
        .ok_or("Pairing was not confirmed")?;
    Ok(json!({"paired":paired.record_uid}))
}

async fn share(
    cell: &CellRuntime,
    sessions: &Sessions,
    host: &str,
    record: &str,
) -> Result<Value, String> {
    let contact = store::organs::contact(&cell.store.pool, host)
        .await
        .map_err(strerr)?
        .ok_or("Choose the recipient Organ")?;
    if !contact.sync_out || contact.trust == "blocked" {
        return Err("Review and enable this contact's outgoing feed first".into());
    }
    let uid = store::records::resolve_uid(&cell.store.pool, record)
        .await
        .map_err(strerr)?
        .ok_or("Choose the Record to inspect at the recipient")?;
    let local = store::records::get(&cell.store.pool, &uid)
        .await
        .map_err(strerr)?
        .ok_or("The Record was removed")?;
    let q=serde_json::from_value(json!({"source":"record","where":[{"uid_eq":uid}],"fields":["uid","head","body"],"limit":1})).map_err(strerr)?;
    let mut rows = sessions.subscribe(host, q).await?;
    act(cell, Action::SyncNow).await?;
    tokio::time::timeout(Duration::from_secs(31), async move {
        loop {
            let snapshot = rows.next().await?;
            if let Some(matched) = snapshot
                .iter()
                .find(|r| r["uid"] == uid && r["head"] == local.head && r["body"] == local.body)
            {
                return Ok(json!({"shared_record":matched,"recipient":host}));
            }
        }
    })
    .await
    .map_err(|_| "The recipient has not confirmed the selected Record yet")?
}

pub(super) async fn execute(
    cell: &CellRuntime,
    sessions: &Sessions,
    cmd: Command,
    physical: bool,
) -> Result<Value, String> {
    match cmd {
        Command::Identity { host } => identity(cell, sessions, &host).await,
        Command::Share { host, record } => share(cell, sessions, &host, &record).await,
        Command::Claims { subject, before } => {
            use nucleus::trust_analysis::{Identity, claims::Document, contacts::Audience};
            let q = json!({"action":"trust-analysis","request_id":nucleus::new_uid("request"),"request":{"kind":"claims","request":{"kind":"list","subject":{"kind":"organ","uid":subject},"before":before,"as_organ":false}}});
            let v = act(cell, serde_json::from_value(q).map_err(strerr)?).await?;
            let mut claims = vec![];
            for row in v["trust"]["entries"].as_array().into_iter().flatten() {
                if row["authority_current"] != true || row["current_retained"] != true {
                    continue;
                }
                let Ok(d) = serde_json::from_value::<Document>(row["document"].clone()) else {
                    continue;
                };
                if d.statement.descriptor.subject == Identity::Organ(subject.clone())
                    && matches!(&d.statement.audience, Audience::Public)
                {
                    claims.push(json!({"document":d,"series":d.statement.series()?}));
                }
            }
            Ok(json!({"claims":claims,"next":v["trust"]["next"]}))
        }
        Command::Act(mut payload) => {
            let action = payload["action"]
                .as_str()
                .ok_or("Missing Organ operation")?;
            if action == "register-organ" {
                let head = payload["head"].as_str().unwrap_or_default().trim();
                let body = payload["body"].as_str().unwrap_or_default().trim();
                if head.is_empty() || body.is_empty() {
                    return Err("Enter a name and address for this Organ".into());
                }
                return act(
                    cell,
                    Action::CreateRecord {
                        kind: nucleus::RecordKind::Organ,
                        slug: None,
                        head: head.to_owned(),
                        body: body.to_owned(),
                        quantity: 1.0,
                    },
                )
                .await;
            }
            if action != "social" && !GROUPS.iter().any(|(_, names)| names.contains(&action)) {
                return Err("Unknown Organ operation".into());
            }
            let pairing = action == "add-known-organ";
            let set_extension = action == "set-extension";
            let file = match action {
                "root-key-export" => Some(("/destination", Mode::Create)),
                "root-key-detach" => Some(("/copy_at", Mode::Read)),
                "social" if payload["request"]["command"] == "import-profile-image" => {
                    Some(("/request/path", Mode::Read))
                }
                _ => None,
            };
            if let Some((ptr, mode)) = file {
                if !physical {
                    return Err("File access requires the primary Cell".into());
                }
                let key = payload
                    .pointer(ptr)
                    .and_then(Value::as_str)
                    .ok_or("Choose a file")?;
                let path = granted(cell, key, mode, Some(Scope::File))?;
                *payload
                    .pointer_mut(ptr)
                    .ok_or("File selection unavailable")? = json!(path);
            }
            allowed(cell, &payload).await?;
            if let Some(fields) = payload.as_object_mut() {
                fields.remove("expected_address");
                fields.remove("expected_contact");
            }
            if set_extension {
                let chosen = payload["fds"]["path"].as_str().unwrap_or("").to_owned();
                let path = if chosen.is_empty() {
                    let target = payload["target"].as_str().unwrap_or("");
                    store::records::get_extension(&cell.store.pool, target, "lince.file_sync")
                        .await
                        .map_err(strerr)?
                        .and_then(|e| e["path"].as_str().map(str::to_owned))
                        .unwrap_or_default()
                } else {
                    if !physical {
                        return Err("File access requires the primary Cell".into());
                    }
                    granted(cell, &chosen, Mode::ReadWrite, Some(Scope::Folder))?
                        .into_os_string()
                        .into_string()
                        .map_err(|_| "Choose a UTF-8 directory".to_string())?
                };
                payload["fds"]["path"] = json!(path);
            }
            let result = act(cell, serde_json::from_value(payload).map_err(strerr)?).await?;
            if pairing {
                let uid = result["created"]
                    .as_str()
                    .ok_or("The Organ did not confirm pairing")?;
                let mut result = result.clone();
                result["paired"] = confirm_contact(cell, uid).await?["paired"].clone();
                return Ok(result);
            }
            Ok(result)
        }
        Command::Nearby { node, name, pair } => {
            if pair {
                let uid = cell.pair_nearby(&node, &name).await.map_err(strerr)?;
                confirm_contact(cell, &uid).await
            } else {
                let (organ, conversation) = cell.chat_nearby(&node, &name).await.map_err(strerr)?;
                Ok(json!({"organ":organ,"conversation":conversation}))
            }
        }
        Command::ScanFile(key) => {
            granted(cell, &key, Mode::Read, Some(Scope::File))?;
            let bytes = cell
                .engine
                .fetch_bytes(None, &key, 16 * 1024 * 1024)
                .await
                .map_err(strerr)?;
            let reader = image::ImageReader::new(std::io::Cursor::new(bytes.as_ref()))
                .with_guessed_format()
                .map_err(strerr)?;
            let (w, h) = reader.into_dimensions().map_err(strerr)?;
            if u64::from(w) * u64::from(h) > 16_000_000 {
                return Err("QR image exceeds 16 million pixels".into());
            }
            Ok(
                json!({"scanned":engine::pairing::decode_qr(&bytes).map_err(strerr)?.ok_or("No QR code found")?}),
            )
        }
        Command::Qr(raw) => {
            let (w, pixels) = lince_presentation_models::qr::pixels(&raw)?;
            let mut cursor = std::io::Cursor::new(Vec::new());
            let image =
                image::RgbaImage::from_raw(w, w, pixels).ok_or("Could not display QR code")?;
            image
                .write_to(&mut cursor, image::ImageFormat::Png)
                .map_err(strerr)?;
            Ok(json!(cursor.into_inner()))
        }
        Command::Cameras if physical => Ok(json!(
            crate::media::devices::cameras()
                .list()?
                .into_iter()
                .map(|c| json!({"index":c.index,"name":c.name}))
                .collect::<Vec<_>>()
        )),
        Command::ScanCamera(index) if physical => {
            let camera = crate::media::devices::cameras()
                .camera(index)
                .map_err(strerr)?;
            let frames = camera.frames([640, 480], None).map_err(strerr)?;
            tokio::time::timeout(Duration::from_secs(20), async move {
                loop {
                    if let Some(frame) = frames.take() {
                        let pixels = frame
                            .rgb
                            .chunks_exact(3)
                            .map(|rgb| {
                                ((u16::from(rgb[0]) * 77
                                    + u16::from(rgb[1]) * 150
                                    + u16::from(rgb[2]) * 29)
                                    >> 8) as u8
                            })
                            .collect();
                        let code =
                            engine::pairing::decode_qr_luma(frame.size[0], frame.size[1], pixels)
                                .map_err(strerr)?;
                        frames.give_back(frame);
                        if let Some(s) = code {
                            return Ok(json!({"scanned":s}));
                        }
                    }
                    if let lince_av::camera::CameraState::Failed(e) = camera.state() {
                        return Err(e);
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .map_err(|_| "No QR code found before the camera timed out")?
        }
        Command::Cameras | Command::ScanCamera(_) => {
            Err("The practice Cell has no physical camera".into())
        }
    }
}
