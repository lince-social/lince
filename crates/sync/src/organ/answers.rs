//! The old Organ Castle's social answers, each as its own view (`organ_castle/social.rs::result`
//! and `organ_castle/social/*` at `51684cbe`): a retained Message's delivery, saved searches,
//! reports, hidden targets and removed listings, the service's health, contact search, gossip,
//! remembered servers, an inspected server, private requests, a source's draft, My posts with the
//! service's roles, a publication preview, a saved announcement, search results, a prepared image,
//! a public image and a fetched public profile. Each shows the old lines and the old forms with
//! their answers under them; a form the old greyed out where the answer said this device cannot
//! act (`can_edit`, `can_manage_services`) does nothing.
use super::discovery::{compose, profile};
use super::forms::{F, Kind, Then, boolean, form_then, line};
use super::*;

pub(super) fn action(command: Value) -> Value {
    json!({"action":"social","request":command})
}

pub(super) fn choices(values: &[&'static str]) -> Kind {
    Kind::Choice(values.iter().map(|s| (*s, json!(s))).collect())
}

pub(super) fn field(path: &'static str, caption: &str, kind: Kind, value: Value) -> F {
    F(path, caption.into(), kind, value)
}

/// A social form (the old `form`): its answer shows as its own view.
pub(super) fn form(
    p: &Rc<Panel>,
    w: &mut W,
    parent: Node,
    caption: &str,
    payload: Value,
    fields: Vec<F>,
    confirm: Option<&'static str>,
) {
    gated(p, w, parent, caption, payload, fields, confirm, true);
}

/// [`form`], doing nothing unless `enabled` (the old `disable_edit_form`).
#[expect(
    clippy::too_many_arguments,
    reason = "the old form's arguments and whether it can act"
)]
pub(super) fn gated(
    p: &Rc<Panel>,
    w: &mut W,
    parent: Node,
    caption: &str,
    payload: Value,
    fields: Vec<F>,
    confirm: Option<&'static str>,
    enabled: bool,
) {
    form_then(
        p,
        w,
        parent,
        caption,
        payload,
        fields,
        confirm,
        Some(then(p)),
        enabled,
    );
}

/// What a social answer shows under its form.
fn then(p: &Rc<Panel>) -> Then {
    let p = p.clone();
    Rc::new(move |w, out, v| view(&p, w, out, v))
}

/// A time in seconds as the old answers showed it, `unknown` without one.
fn at(v: &Value, unknown: &str) -> String {
    v.as_i64()
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map_or_else(|| unknown.to_owned(), |t| t.to_rfc3339())
}

/// The endpoints of the remembered servers offered for `role` (the old `chosen_servers`): those of
/// the newest "servers" answer.
fn chosen(p: &Panel, role: &str) -> Value {
    let key = match role {
        "query" => "query",
        "mailbox" => "mailbox",
        _ => "publication",
    };
    json!(
        p.servers
            .borrow()
            .iter()
            .filter(|c| c[key] == true)
            .filter_map(|c| c["endpoint"].as_str())
            .collect::<Vec<_>>()
    )
}

/// The old `delivery_label`: a Message's delivery stage in words.
fn delivery(stage: &str, destinations: &Value) -> String {
    match stage {
        "recipient-durable" => "The recipient saved this Message".into(),
        "recipient-refused" => "The recipient declined this Message".into(),
        "mailbox-stored" => match destinations.as_array().map_or(0, |h| {
            h.iter()
                .filter(|h| h["stored"].as_i64().unwrap_or(0) > 0)
                .count()
        }) {
            1 => "One mailbox confirmed storage. The recipient has not confirmed receipt".into(),
            0 => "Mailbox storage was confirmed. The recipient has not confirmed receipt".into(),
            n => {
                format!("{n} mailboxes confirmed storage. The recipient has not confirmed receipt")
            }
        },
        "queued" | "waiting" => "Saved on this device; waiting for keys or mailbox delivery".into(),
        "held" => "Delivery paused; review current device keys and permissions".into(),
        "expired" => "Delivery time ended; the retained Message is still available".into(),
        "cancelled" => "Delivery stopped; the retained Message is still available".into(),
        _ => stage.into(),
    }
}

/// A Rust-style name of a snake_case value (the old captions printed the enums with `{:?}`).
fn debug(v: &Value) -> String {
    v.as_str()
        .unwrap_or_default()
        .split('_')
        .map(|part| {
            let mut c = part.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect::<String>())
                .unwrap_or_default()
        })
        .collect()
}

/// The old `profile_claims::caption` of a signed claim snapshot.
pub(super) fn claim_caption(doc: &Value) -> String {
    let s = &doc["statement"];
    let category = match s["category"].as_str() {
        Some("credential") => "Credential",
        Some("recommendation") => "Activity recommendation",
        _ => "Experience claim",
    };
    let amount = s["amount"]["value"]
        .as_str()
        .map_or_else(|| s["amount"].to_string(), str::to_owned);
    format!(
        "{category} · {} · {} {amount} · {} · revision {} · as of {} · expires {}{}",
        s["title"].as_str().unwrap_or_default(),
        debug(&s["comparator"]),
        debug(&s["descriptor"]["metric"]),
        s["revision"],
        at(&s["as_of"], "unavailable"),
        at(&s["expires_at"], "unavailable"),
        if s["withdrawn"] == true {
            " · withdrawn"
        } else {
            ""
        }
    )
}

/// The old `profile_claims::confirmation` line of a claim snapshot about to be signed.
pub(super) fn claim_confirmation(doc: &Value) -> String {
    let s = &doc["statement"];
    let d = &s["descriptor"];
    format!(
        "Public claim snapshot: {} · issuer {}:{} · activity {} · evidence {} · role {}",
        claim_caption(doc),
        s["issuer"]["kind"].as_str().unwrap_or_default(),
        s["issuer"]["uid"].as_str().unwrap_or_default(),
        d["measurement"]["meaning"]["definition_hash"]
            .as_str()
            .unwrap_or_default(),
        debug(&d["level"]),
        debug(&d["role"])
    )
}

/// Opens the Trust Castle focused on `opening` (the old Trust controls on a claim or an Organ).
fn trust(w: &mut W, parent: Node, caption: &str, opening: lince_trust::Opening) {
    button(w, parent, caption, move |w| {
        crate::transfer::open_trust_for(w, &opening)
    });
}

/// The old `social::result`: the answer's own view.
pub(super) fn view(p: &Rc<Panel>, w: &mut W, out: Node, v: &Value) {
    let manage = v["can_manage_services"] == true;
    if let Some(d) = v.get("private_delivery") {
        resend(p, w, out, d, v["can_edit"] == true);
        return;
    }
    if subscriptions(p, w, out, v) || reports(p, w, out, v) || moderation(p, w, out, v) {
        return;
    }
    if let Some(health) = v.get("service_health") {
        operator(w, out, health);
        return;
    }
    if let Some(asks) = v.get("asks").filter(|a| a.is_object()) {
        ask(p, w, out, asks, manage);
    }
    if let Some(g) = v.get("gossip") {
        gossip(p, w, out, g, manage);
    }
    if let Some(s) = v.get("servers") {
        *p.servers.borrow_mut() = s.as_array().cloned().unwrap_or_default();
        servers(p, w, out, s, manage);
    }
    if let Some(d) = v.get("descriptor") {
        line(w, out, v["status"].as_str().unwrap_or("Selected server"));
        let endpoint = d["endpoint"].as_str().unwrap_or_default();
        line(w, out, endpoint);
        super::pages::qr_code(w, out, endpoint);
        line(
            w,
            out,
            &format!(
                "Roles: {} · statement valid until {}",
                d["roles"], d["expires_at"]
            ),
        );
        let s = &d["settings"];
        line(
            w,
            out,
            &format!(
                "Configured storage: {} bytes · public documents: {} · incoming/outgoing: {}/{} bytes per minute",
                s["storage_bytes"],
                s["cache_entries"],
                s["incoming_bytes_per_minute"],
                s["outgoing_bytes_per_minute"]
            ),
        );
        line(
            w,
            out,
            &format!(
                "Encrypted mail retention: up to {} days. Sender expiry may be sooner.",
                d["mailbox_retention_days"]
            ),
        );
        for key in ["contact", "policy"] {
            if let Some(text) = s[key].as_str().filter(|t| !t.is_empty()) {
                line(w, out, &format!("Operator {key}: {text}"));
            }
        }
        let choice = json!({"endpoint":d["endpoint"],"label":"","operator":"","publication":false,"query":false,"mailbox":false});
        server_form(p, w, out, &choice, manage);
    } else if let Some(requests) = v["requests"].as_array() {
        private_requests(p, w, out, v, requests);
        return;
    }
    if v.get("source").is_some() && v.get("draft").is_some() {
        line(
            w,
            out,
            v["status"].as_str().unwrap_or("Review the source fields"),
        );
        let mut draft = v["draft"].clone();
        draft["source"] = v["source"].clone();
        compose(p, w, out, None, &draft);
        return;
    }
    if let Some(posts) = v["posts"].as_array() {
        my_posts(p, w, out, v, posts);
    } else if let Some(draft) = v.get("profile_draft") {
        line(
            w,
            out,
            v["status"].as_str().unwrap_or("Profile draft saved"),
        );
        profile(
            p,
            w,
            out,
            &json!({"editor":{"fields":draft["fields"],"can_edit":true},"destinations":draft["destinations"]}),
        );
    } else if v.get("preview_hash").is_some() {
        preview(p, w, out, v);
    } else if let Some(record) = v["record"].as_str() {
        line(w, out, v["status"].as_str().unwrap_or("Saved"));
        if let Some(status) = v["reply_keys"].as_str() {
            line(w, out, &format!("Private reply authority: {status}"));
            if let Some(detail) = v["detail"].as_str() {
                line(w, out, detail);
            }
            if v["retire_after"].is_i64() {
                line(
                    w,
                    out,
                    &format!(
                        "Earliest transport-key retirement: {}",
                        at(&v["retire_after"], "")
                    ),
                );
            }
            let expiry = &v["route"]["certificate"]["expires_at"];
            if expiry.is_i64() {
                line(w, out, &format!("Authorized until {}", at(expiry, "")));
            }
        }
        if v.get("draft").is_some() {
            form(
                p,
                w,
                out,
                "Preview saved announcement",
                action(json!({"command":"preview","record":record,"state":"active"})),
                vec![],
                None,
            );
        }
    } else if let Some(results) = v["results"].as_array() {
        search_results(p, w, out, v, results);
    } else if let Some(hash) = v["asset_hash"].as_str() {
        line(w, out, v["status"].as_str().unwrap_or("Image prepared"));
        line(w, out, hash);
        super::pages::qr_code(w, out, hash);
    } else if v["image_hash"].is_string() {
        line(w, out, "Public image verified. Loading the selected image…");
        image(w, out, v);
    } else if let Some(profile) = v.get("profile") {
        fetched_profile(p, w, out, v, profile);
    }
}

/// The old `resend::view`: a retained private Message's delivery, resend or resume.
fn resend(p: &Rc<Panel>, w: &mut W, out: Node, v: &Value, can_edit: bool) {
    line(w, out, "Retained private Message delivery");
    line(
        w,
        out,
        &delivery(
            v["delivery"]["stage"].as_str().unwrap_or("Unknown"),
            &v["destinations"],
        ),
    );
    for host in rows(v, "destinations") {
        if let Some(error) = host["error"].as_str() {
            line(
                w,
                out,
                &format!("Mailbox {}: {error}", string(host, "service")),
            );
        }
    }
    line(
        w,
        out,
        v["metadata"]["content"]["kind"]["text"]
            .as_str()
            .unwrap_or_default(),
    );
    line(
        w,
        out,
        &format!(
            "Original creation: {} · current delivery deadline: {}",
            at(&v["metadata"]["content"]["issued_at"], "Unknown"),
            at(&v["delivery"]["expires_at"], "Unknown")
        ),
    );
    if let Some(error) = v["delivery"]["error"].as_str() {
        line(w, out, error);
    }
    if v["can_resend"] == true {
        line(
            w,
            out,
            &format!(
                "A confirmed resend keeps this Message and gives new encrypted copies up to thirty days from confirmation (approximately {} from this review). Sending still waits for current authorized keys.",
                at(&v["new_expires_at"], "Unknown")
            ),
        );
        gated(
            p,
            w,
            out,
            "Resend this expired Message",
            action(json!({"command":"resend-expired-private","message":v["message"]})),
            vec![],
            Some(
                "Resend this same retained text with a fresh thirty-day delivery window? Its original creation date and history remain. Earlier remote copies cannot be recalled. Only an accepted, open conversation permits this action.",
            ),
            can_edit,
        );
    } else if v["delivery"]["expires_at"]
        .as_i64()
        .is_some_and(|e| e > v["observed_at"].as_i64().unwrap_or(i64::MAX))
        && !matches!(
            v["delivery"]["stage"].as_str(),
            Some("recipient-durable" | "recipient-refused")
        )
    {
        gated(
            p,
            w,
            out,
            "Resume this saved Message on this device",
            action(json!({"command":"resume-private","message":v["message"]})),
            vec![],
            None,
            can_edit,
        );
        line(w, out, "Resume keeps the current delivery deadline.");
    } else {
        line(
            w,
            out,
            "This Message cannot be renewed here. Recipient-durable/refused messages, introductions, controls and closed conversations retain their history and original deadline.",
        );
    }
}

/// The old `subscriptions::editor`: a saved search's settings.
fn subscription_editor(p: &Rc<Panel>, w: &mut W, out: Node, f: &Value, can_edit: bool) {
    let q = &f["query"];
    gated(
        p,
        w,
        out,
        "Save this search filter",
        action(json!({"command":"save-subscription","filter":f})),
        vec![
            field(
                "/request/filter/label",
                "Private filter name",
                Kind::Text,
                f["label"].clone(),
            ),
            field(
                "/request/filter/query/text",
                "Public search words",
                Kind::Text,
                q["text"].clone(),
            ),
            field(
                "/request/filter/query/direction",
                "Need or contribution",
                Kind::Choice(vec![
                    ("Either", Value::Null),
                    ("Need", json!("need")),
                    ("Contribution", json!("contribution")),
                ]),
                q["direction"].clone(),
            ),
            field(
                "/request/filter/query/language",
                "Language filter",
                Kind::Text,
                q["language"].clone(),
            ),
            field(
                "/request/filter/query/area",
                "Declared area filter",
                Kind::Text,
                q["area"].clone(),
            ),
            field(
                "/request/filter/query/concept",
                "Public concept filter",
                Kind::Text,
                q["concept"].clone(),
            ),
            field(
                "/request/filter/query/unit",
                "Unit filter",
                Kind::Text,
                q["unit"].clone(),
            ),
            field(
                "/request/filter/services",
                "Chosen directory endpoints (one per line)",
                Kind::TextList,
                f["services"].clone(),
            ),
            field(
                "/request/filter/interval_minutes",
                "Check interval in minutes (60–10,080)",
                Kind::Number,
                f["interval_minutes"].clone(),
            ),
            field(
                "/request/filter/enabled",
                "Periodic checks for this filter",
                boolean(),
                f["enabled"].clone(),
            ),
            field(
                "/request/filter/notifications",
                "In-app notifications for new matches",
                boolean(),
                f["notifications"].clone(),
            ),
            field(
                "/request/filter/quiet_start_hour",
                "Quiet hours start (local hour, 0–23)",
                Kind::Number,
                f["quiet_start_hour"].clone(),
            ),
            field(
                "/request/filter/quiet_end_hour",
                "Quiet hours end (local hour, 0–23; equal hours disable quiet hours)",
                Kind::Number,
                f["quiet_end_hour"].clone(),
            ),
        ],
        Some(
            "Save these private filter settings across your owned devices? Periodic checks send the displayed filters only to the chosen directories after this device also opts in. Notifications remain a separate choice.",
        ),
        can_edit,
    );
}

/// The old `subscriptions::view`: the private saved searches.
fn subscriptions(p: &Rc<Panel>, w: &mut W, out: Node, v: &Value) -> bool {
    let Some(filters) = v["saved_searches"].as_array() else {
        return false;
    };
    let can_edit = v["can_manage_services"] == true;
    line(w, out, "Private saved searches");
    line(w, out, v["status"].as_str().unwrap_or_default());
    line(
        w,
        out,
        "Saving a filter starts no search. Each device needs its own periodic-check opt-in. Notifications respect local quiet hours and use the existing in-app feed.",
    );
    let enable = v["device_enabled"] != true;
    gated(
        p,
        w,
        out,
        if enable { "Enable periodic checks on this device" } else { "Stop periodic checks on this device" },
        action(json!({"command":"configure-subscriptions","enabled":enable})),
        vec![],
        enable.then_some("Let this device periodically send each enabled saved filter to its explicitly chosen directories? Other network roles and private sharing remain independently configured."),
        can_edit,
    );
    let fresh = json!({"id":"","label":"Saved search","query":{"text":"","direction":null,"language":"","area":"","concept":"","unit":"","after":null},"services":chosen(p, "query"),"interval_minutes":60,"enabled":false,"notifications":false,"quiet_start_hour":22,"quiet_end_hour":8,"actor":null});
    line(w, out, "Create a saved filter");
    subscription_editor(p, w, out, &fresh, can_edit);
    for entry in filters {
        let f = &entry["filter"];
        line(w, out, f["label"].as_str().unwrap_or_default());
        let r = &entry["runtime"];
        if !r.is_null() {
            line(w, out, r["source"].as_str().unwrap_or_default());
            line(
                w,
                out,
                &format!(
                    "Last completed {} · next check {}",
                    r["last_completed"], r["next_attempt"]
                ),
            );
            line(w, out, r["error"].as_str().unwrap_or_default());
        }
        subscription_editor(p, w, out, f, can_edit);
        for (caption, command, confirm) in [
            ("Review retained matches", "subscription-results", None),
            (
                "Clear displayed matches",
                "clear-subscription-matches",
                Some(
                    "Clear this device's displayed matches? Tracking remains until expiry to prevent repeat alerts.",
                ),
            ),
            (
                "Remove this saved filter",
                "remove-subscription",
                Some(
                    "Remove this saved filter across your owned devices and stop future checks? A query already sent cannot be recalled.",
                ),
            ),
        ] {
            gated(
                p,
                w,
                out,
                caption,
                action(json!({"command":command,"id":f["id"]})),
                vec![],
                confirm,
                can_edit,
            );
        }
        gated(
            p,
            w,
            out,
            "Search these chosen directories now",
            action(json!({"command":"search","query":f["query"],"services":f["services"]})),
            vec![],
            Some(
                "Send this saved filter to these chosen directories now? This deliberate search works independently from periodic checks.",
            ),
            can_edit,
        );
    }
    if let Some(after) = v["next_after"].as_str() {
        form(
            p,
            w,
            out,
            "Next saved filters",
            action(json!({"command":"subscriptions","after":after})),
            vec![],
            None,
        );
    }
    true
}

/// The old `reports::view`: a report to review before sending, my report work, or this operator's
/// report inbox.
fn reports(p: &Rc<Panel>, w: &mut W, out: Node, v: &Value) -> bool {
    let manage = v["can_manage_services"] == true;
    let status = v["status"].as_str().unwrap_or_default();
    if let Some(report) = v.get("report_preview") {
        line(w, out, "Review this public report before sending");
        line(w, out, status);
        line(
            w,
            out,
            &format!("Chosen operator: {}", string(report, "service")),
        );
        line(
            w,
            out,
            report["document"]["title"].as_str().unwrap_or_default(),
        );
        line(
            w,
            out,
            report["document"]["text"].as_str().unwrap_or_default(),
        );
        line(w, out, &pretty(&report["document"]));
        line(w, out, string(report, "explanation"));
        gated(
            p,
            w,
            out,
            "Send this exact report",
            action(
                json!({"command":"send-report","document":report,"preview_hash":v["preview_hash"]}),
            ),
            vec![],
            Some(
                "Send this displayed public announcement and your explanation to the chosen operator? Its transport can observe your endpoint. No private source or Organ profile is attached.",
            ),
            manage,
        );
        return true;
    }
    if let Some(list) = v["reports"].as_array() {
        line(w, out, "My report work on this device");
        line(w, out, status);
        if list.is_empty() {
            line(w, out, "No retained report work.");
        }
        for r in list {
            line(
                w,
                out,
                &format!("{} · {}", string(r, "title"), string(r, "state")),
            );
            line(
                w,
                out,
                &format!(
                    "Operator: {} · expires at {}",
                    string(r, "service"),
                    r["expires_at"]
                ),
            );
            line(w, out, string(r, "error"));
        }
        gated(
            p,
            w,
            out,
            "Clear my report work",
            action(json!({"command":"clear-reports"})),
            vec![],
            Some(
                "Clear your report status and stop pending retries on this device? An in-flight or already accepted report cannot be recalled.",
            ),
            manage,
        );
        return true;
    }
    if let Some(list) = v["received_reports"].as_array() {
        line(w, out, "This operator's report inbox");
        line(w, out, status);
        if list.is_empty() {
            line(w, out, "No more received reports on this page.");
        }
        for entry in list {
            let r = &entry["document"];
            line(w, out, r["document"]["title"].as_str().unwrap_or_default());
            line(w, out, r["document"]["text"].as_str().unwrap_or_default());
            line(w, out, string(r, "explanation"));
            line(
                w,
                out,
                &format!(
                    "Public post: {} · report received at {}",
                    r["document"]["id"].as_str().unwrap_or_default(),
                    entry["received_at"]
                ),
            );
            gated(
                p,
                w,
                out,
                "Dismiss this report",
                action(json!({"command":"dismiss-report","id":entry["id"]})),
                vec![],
                Some(
                    "Dismiss this report's retained evidence on this host? Replay protection and daily admission limits remain.",
                ),
                manage,
            );
            gated(
                p,
                w,
                out,
                "Remove this host's current listing",
                action(json!({"command":"remove-listing","post":r["document"]["id"],"reason":""})),
                vec![field(
                    "/request/reason",
                    "Operator's removal reason (optional)",
                    Kind::Text,
                    json!(""),
                )],
                Some(
                    "Remove this public listing on this host? Check current listing evidence before deciding; a reporter's claim alone is not proof.",
                ),
                manage,
            );
        }
        if let Some(after) = v["next_after"].as_str() {
            form(
                p,
                w,
                out,
                "Next received reports",
                action(json!({"command":"received-reports","after":after})),
                vec![],
                None,
            );
        }
        return true;
    }
    false
}

/// The old `moderation::view`: hidden announcements and authors, or this host's removed listings.
fn moderation(p: &Rc<Panel>, w: &mut W, out: Node, v: &Value) -> bool {
    let manage = v["can_manage_services"] == true;
    let status = v["status"].as_str().unwrap_or_default();
    if let Some(entries) = v["mutes"].as_object() {
        line(w, out, "Hidden announcements and public authors");
        line(w, out, status);
        if entries.is_empty() {
            line(w, out, "No public announcements or authors are hidden.");
        }
        for (key, entry) in entries {
            line(
                w,
                out,
                &format!(
                    "{} · {}",
                    string(entry, "title"),
                    entry["kind"].as_str().unwrap_or("Public target")
                ),
            );
            gated(
                p,
                w,
                out,
                "Show this target again",
                action(json!({"command":"unmute","key":key})),
                vec![],
                None,
                manage,
            );
        }
        if let Some(after) = v["next_after"].as_str() {
            form(
                p,
                w,
                out,
                "Next hidden targets",
                action(json!({"command":"mutes","after":after})),
                vec![],
                None,
            );
        }
        return true;
    }
    if let Some(entries) = v["removed_listings"].as_array() {
        line(w, out, "Listings removed on this host");
        line(w, out, status);
        if entries.is_empty() {
            line(w, out, "No more removed listings on this page.");
        }
        for entry in entries {
            line(w, out, string(entry, "post"));
            line(
                w,
                out,
                entry["document"]["title"]
                    .as_str()
                    .unwrap_or("The display cache no longer retains this announcement"),
            );
            line(w, out, string(entry, "reason"));
            gated(
                p,
                w,
                out,
                "Restore this listing if still valid",
                action(json!({"command":"restore-listing","post":entry["post"]})),
                vec![],
                Some(
                    "Restore this host's listing after checking its current signature, authority and expiry?",
                ),
                manage,
            );
        }
        if let Some(after) = v["next_after"].as_str() {
            form(
                p,
                w,
                out,
                "Next removed listings",
                action(json!({"command":"removed-listings","after":after})),
                vec![],
                None,
            );
        }
        return true;
    }
    false
}

/// The old `operator::view`: the social service's health, as text only.
fn operator(w: &mut W, out: Node, h: &Value) {
    let number = |v: &Value| {
        v.as_i64()
            .map_or_else(|| "Unknown".to_owned(), |n| n.to_string())
    };
    let time = |v: &Value| {
        if v.as_i64().is_some_and(|t| t > 0) {
            at(v, "Unknown")
        } else {
            "Unknown".to_owned()
        }
    };
    line(w, out, "Social service health");
    line(
        w,
        out,
        if h["managed"] == true {
            "Hosting is managed by the deployment configuration."
        } else {
            "Hosting follows this device's native settings."
        },
    );
    let s = &h["settings"];
    line(
        w,
        out,
        &format!(
            "Observed at {}. Roles: directory {} · browsing {} · mailbox {}",
            time(&h["observed_at"]),
            s["directory"],
            s["townsquare"],
            s["mailbox"]
        ),
    );
    for worker in rows(h, "workers") {
        let st = &worker["state"];
        line(
            w,
            out,
            &format!(
                "{}: running {} · last completed {} · last pass succeeded {} · restarts {} · failed passes {}",
                worker["name"].as_str().unwrap_or("Worker"),
                st["running"],
                time(&st["last_completed_at"]),
                st["last_succeeded"],
                st["restarts"],
                st["failed_passes"]
            ),
        );
    }
    let q = &h["queues"];
    line(
        w,
        out,
        &format!(
            "Work: pending publications {} · retained message preparation {} · queued gossip {} · current contact queries {}",
            q["publication"], q["messages"], q["gossip"], q["queries"]
        ),
    );
    line(
        w,
        out,
        &format!(
            "Oldest publication/message preparation age: {}/{} seconds. An unknown age does not prove an empty queue.",
            number(&q["publication_oldest_age_seconds"]),
            number(&q["message_oldest_age_seconds"])
        ),
    );
    let d = &h["delivery"];
    let pr = &d["preparation"];
    line(
        w,
        out,
        &format!(
            "Message preparation: {} logical Messages · due {} · delayed {} · elapsed {} · retained errors {}. Oldest known age {} seconds; next retry in {} seconds. Unknown dates {}; future dates {}.",
            pr["messages"],
            pr["due"],
            pr["delayed"],
            pr["elapsed"],
            pr["errors"],
            number(&pr["oldest_age_seconds"]),
            number(&pr["next_retry_seconds"]),
            pr["unknown_age"],
            pr["future_age"]
        ),
    );
    let c = &d["copies"];
    line(
        w,
        out,
        &format!(
            "Encrypted copies: {} for {} retained Message Records · pending {} · stored {} · ready {} · held {} · expired {} · cancelled {}. Elapsed local deadlines {}; {} payload bytes. Oldest known age {} seconds; unknown dates {}; future dates {}.",
            c["copies"],
            c["message_records"],
            c["pending"],
            c["stored"],
            c["ready"],
            c["held"],
            c["expired"],
            c["cancelled"],
            c["elapsed"],
            c["payload_bytes"],
            number(&c["oldest_age_seconds"]),
            c["unknown_age"],
            c["future_age"]
        ),
    );
    let ds = &d["destinations"];
    line(
        w,
        out,
        &format!(
            "Destination attempts: {} · due {} · delayed {} · failed {} · cancelled {} · retained errors {}. Next retry in {} seconds. Retained receipt stages: recipient-durable {} · recipient-refused {} · unknown {}.",
            ds["attempts"],
            ds["due"],
            ds["delayed"],
            ds["failed"],
            ds["cancelled"],
            ds["errors"],
            number(&ds["next_retry_seconds"]),
            ds["recipient_durable"],
            ds["recipient_refused"],
            ds["unknown_receipts"]
        ),
    );
    let (pk, f) = (&d["pickup"], &d["receive_failures"]);
    line(
        w,
        out,
        &format!(
            "Pickup jobs: {} · due {} · delayed {} · errors {} · next retry in {} seconds. Unreadable copies: deferred {} · Discard pending {} · elapsed {} · Discard due {} · delayed {}.",
            pk["jobs"],
            pk["due"],
            pk["delayed"],
            pk["errors"],
            number(&pk["next_retry_seconds"]),
            f["deferred"],
            f["discard_pending"],
            f["elapsed"],
            f["due"],
            f["delayed"]
        ),
    );
    let a = &d["host_admissions"];
    line(
        w,
        out,
        &format!(
            "Host admission metadata: {} retained · current {} · accepted {} · provisional {} · elapsed {} · blocked evidence {} · closed evidence {}.",
            a["retained"],
            a["current"],
            a["accepted"],
            a["provisional"],
            a["elapsed"],
            a["blocked_evidence"],
            a["closed_evidence"]
        ),
    );
    let (k, b) = (&d["key_retention"], &d["blocks"]);
    line(
        w,
        out,
        &format!(
            "Key retention: active {} · dormant {} · retired {} · review {} · next retirement {}. Permanent signed decisions {}; deleted-context block decisions {}. Effective active blocks {}; unblocks {}; unknown block metadata {}.",
            k["active"],
            k["dormant"],
            k["retired"],
            k["review"],
            time(&k["next_retirement_at"]),
            k["signed_decisions"],
            k["deleted_block_overrides"],
            b["active_blocks"],
            b["unblocks"],
            b["unknown_metadata"]
        ),
    );
    line(
        w,
        out,
        "These are retained local metadata counts. Multiple host copies remain one logical Message. Elapsed local deadlines do not prove deletion of remote copies; receipt stages here are not an independent delivery audit.",
    );
    let st = &h["storage"];
    line(
        w,
        out,
        &format!(
            "Public cache: {} / {} entries · {} payload bytes. Mailboxes: {} envelopes / {} payload bytes. Retained authority floors: {}.",
            st["cache_entries"],
            s["cache_entries"],
            st["public_payload_bytes"],
            st["mail_entries"],
            st["mail_payload_bytes"],
            st["authority_floor_entries"]
        ),
    );
    line(
        w,
        out,
        &format!(
            "Main database allocation: {} bytes. Payload budget: {} bytes; WAL, blobs and backups require extra disk headroom.",
            st["main_database_allocated_bytes"], s["storage_bytes"]
        ),
    );
    line(
        w,
        out,
        &format!(
            "Mailbox admission reserve accounting: {} / {} entries · {} / {} budget bytes. Content admission tier: {} entries / {} budget bytes. Estimated overhead and control reserves are included here; physical disk use still requires separate measurement.",
            st["mailbox_reserved_entries"],
            st["mailbox_entry_limit"],
            st["mailbox_reserved_budget_bytes"],
            st["mailbox_byte_limit"],
            st["mailbox_data_entry_limit"],
            st["mailbox_data_byte_limit"]
        ),
    );
}

/// The old `ask::view`: contact search participation, each contact's consent, its questions.
fn ask(p: &Rc<Panel>, w: &mut W, out: Node, asks: &Value, can_edit: bool) {
    line(
        w,
        out,
        "Ask contacts searches their public caches. They can read your question. Their separate onward consent may disclose it to more contacts within the same thirty-second deadline and shared work budget.",
    );
    gated(
        p,
        w,
        out,
        "Save this device's contact search participation",
        action(json!({"command":"configure-ask","enabled":asks["enabled"]})),
        vec![field(
            "/request/enabled",
            "Allow contact queries on this device",
            boolean(),
            asks["enabled"].clone(),
        )],
        None,
        can_edit,
    );
    form(
        p,
        w,
        out,
        "Refresh contact query progress",
        action(json!({"command":"ask-status"})),
        vec![],
        None,
    );
    for contact in rows(asks, "contacts") {
        let name = contact["name"].as_str().unwrap_or("Contact");
        let choice = &contact["choice"];
        line(w, out, &format!("Contact search with {name}"));
        if contact["retired"] == true {
            gated(
                p,
                w,
                out,
                "Clear removed or blocked contact's query consent",
                action(
                    json!({"command":"set-ask-contact","choice":{"organ":choice["organ"],"ask":false,"answer":false,"forward":false}}),
                ),
                vec![],
                Some(
                    "Clear this retained consent? Query sharing with this contact is already paused.",
                ),
                can_edit,
            );
            continue;
        }
        gated(
            p,
            w,
            out,
            "Save this contact's separate query permissions",
            action(json!({"command":"set-ask-contact","choice":choice})),
            vec![
                field(
                    "/request/choice/ask",
                    "Let me ask this contact",
                    boolean(),
                    choice["ask"].clone(),
                ),
                field(
                    "/request/choice/answer",
                    "Answer this contact from permitted public announcements",
                    boolean(),
                    choice["answer"].clone(),
                ),
                field(
                    "/request/choice/forward",
                    "Let questions received from this contact continue onward",
                    boolean(),
                    choice["forward"].clone(),
                ),
            ],
            Some(
                "Change query disclosure with this contact? These choices grant no private conversation history or general sync.",
            ),
            can_edit,
        );
        if contact["endpoint"].is_null() || contact["unreachable"] == true {
            line(
                w,
                out,
                "Queries wait for a verified contact endpoint and reachability.",
            );
        }
        if asks["enabled"] == true
            && choice["ask"] == true
            && contact["endpoint"].is_string()
            && contact["unreachable"] != true
        {
            gated(
                p,
                w,
                out,
                &format!("Ask {name}"),
                action(
                    json!({"command":"start-ask","query":{"text":"","direction":null,"language":"","area":"","concept":"","unit":"","after":null},"contacts":[choice["organ"]]}),
                ),
                vec![
                    field(
                        "/request/query/text",
                        "Words to find",
                        Kind::Text,
                        json!(""),
                    ),
                    field(
                        "/request/query/direction",
                        "Kind of announcement",
                        Kind::Choice(vec![
                            ("Both", Value::Null),
                            ("Needs", json!("need")),
                            ("Contributions", json!("contribution")),
                        ]),
                        Value::Null,
                    ),
                    field(
                        "/request/query/language",
                        "Language (optional)",
                        Kind::Text,
                        json!(""),
                    ),
                    field(
                        "/request/query/area",
                        "Declared area (optional)",
                        Kind::Text,
                        json!(""),
                    ),
                    field(
                        "/request/query/concept",
                        "Public concept label (optional)",
                        Kind::Text,
                        json!(""),
                    ),
                    field(
                        "/request/query/unit",
                        "Unit (optional)",
                        Kind::Text,
                        json!(""),
                    ),
                ],
                Some(
                    "Send these words and filters to this contact? They can read the question and may pass it onward under separate consent. Cancel stops local work but cannot undo disclosure.",
                ),
                can_edit,
            );
        }
    }
    for query in rows(asks, "queries") {
        line(
            w,
            out,
            &format!(
                "Question: {} · {} · saved results: {} · deadline: {}",
                query["query"]["text"].as_str().unwrap_or(""),
                query["state"].as_str().unwrap_or("pending"),
                query["count"],
                query["deadline"]
            ),
        );
        if let Some(error) = query["error"].as_str() {
            line(w, out, error);
        }
        if query["state"] == "pending" {
            gated(
                p,
                w,
                out,
                "Cancel this contact query",
                action(json!({"command":"cancel-ask","id":query["id"]})),
                vec![],
                None,
                can_edit,
            );
        } else {
            form(
                p,
                w,
                out,
                "View this query's saved answers",
                action(json!({"command":"ask-results","id":query["id"]})),
                vec![],
                None,
            );
        }
    }
    gated(
        p,
        w,
        out,
        "Clear finished local contact-query history",
        action(json!({"command":"clear-asks"})),
        vec![],
        Some(
            "Remove finished local questions and their saved result lists? Already disclosed questions and permitted public cache entries can remain.",
        ),
        can_edit,
    );
}

/// The old `gossip_view`: this device's gossip participation and each contact's consent.
fn gossip(p: &Rc<Panel>, w: &mut W, out: Node, g: &Value, can_edit: bool) {
    line(
        w,
        out,
        "Gossip means passing along public announcements. Your device and each contact must opt in separately. It keeps the author's signature and expiry; it does not share private threads or profile images.",
    );
    gated(
        p,
        w,
        out,
        "Save this device's gossip participation",
        action(json!({"command":"configure-gossip","enabled":g["enabled"]})),
        vec![field(
            "/request/enabled",
            "Allow contact gossip on this device",
            boolean(),
            g["enabled"].clone(),
        )],
        None,
        can_edit,
    );
    line(
        w,
        out,
        &format!("Pending public forwarding copies: {}", g["queued"]),
    );
    if let Some(error) = g["admission_error"].as_str() {
        line(w, out, error);
    }
    for error in rows(g, "errors") {
        line(
            w,
            out,
            &format!(
                "{}: {}",
                error[0].as_str().unwrap_or_default(),
                error[1].as_str().unwrap_or_default()
            ),
        );
    }
    for contact in rows(g, "contacts") {
        line(
            w,
            out,
            &format!(
                "Gossip with {} · {}",
                contact["name"].as_str().unwrap_or("Contact"),
                contact["endpoint"]
                    .as_str()
                    .unwrap_or("Set and verify this contact's endpoint in contact settings first")
            ),
        );
        if contact["unreachable"] == true {
            line(
                w,
                out,
                "This contact is marked unreachable; forwarding waits for reachability.",
            );
        }
        let choice = &contact["choice"];
        if contact["retired"] == true {
            gated(
                p,
                w,
                out,
                "Clear retained gossip consent",
                action(
                    json!({"command":"set-gossip-contact","choice":{"organ":choice["organ"],"send":false,"receive":false}}),
                ),
                vec![],
                Some(
                    "Clear this blocked or removed contact's retained consent? Sharing is already paused.",
                ),
                can_edit,
            );
            continue;
        }
        gated(
            p,
            w,
            out,
            "Save separate contact gossip consent",
            action(json!({"command":"set-gossip-contact","choice":choice})),
            vec![
                field(
                    "/request/choice/send",
                    "Send permitted public announcements to this contact",
                    boolean(),
                    choice["send"].clone(),
                ),
                field(
                    "/request/choice/receive",
                    "Receive permitted public announcements from this contact",
                    boolean(),
                    choice["receive"].clone(),
                ),
            ],
            Some(
                "Change public announcement sharing with this contact? Previously shared public text cannot be recalled. This grants no private data or general sync.",
            ),
            can_edit,
        );
    }
}

/// The old `server_form`: a remembered server's roles.
fn server_form(p: &Rc<Panel>, w: &mut W, out: Node, choice: &Value, can_edit: bool) {
    let mut choice = choice.clone();
    if choice.get("organ").is_none() {
        choice["organ"] = Value::Null;
    }
    gated(
        p,
        w,
        out,
        "Remember server roles",
        action(json!({"command":"save-server","choice":choice})),
        vec![
            field(
                "/request/choice/endpoint",
                "Pinned server endpoint ID",
                Kind::Text,
                choice["endpoint"].clone(),
            ),
            field(
                "/request/choice/label",
                "Personal label",
                Kind::Text,
                choice["label"].clone(),
            ),
            field(
                "/request/choice/operator",
                "Operator/group label (not verified independence)",
                Kind::Text,
                choice["operator"].clone(),
            ),
            field(
                "/request/choice/organ",
                "Recognized Organ identity (required to enable the helper)",
                Kind::OptionalText,
                choice["organ"].clone(),
            ),
            field(
                "/request/choice/publication",
                "Offer for future publication",
                boolean(),
                choice["publication"].clone(),
            ),
            field(
                "/request/choice/query",
                "Offer for deliberate search and browsing",
                boolean(),
                choice["query"].clone(),
            ),
            field(
                "/request/choice/mailbox",
                "Offer for future encrypted return mailboxes",
                boolean(),
                choice["mailbox"].clone(),
            ),
        ],
        None,
        can_edit,
    );
}

/// The old `servers_view`: a new remembered server, the optional Institute helper, each
/// remembered server, browsing and searching the chosen ones, and a new announcement.
fn servers(p: &Rc<Panel>, w: &mut W, out: Node, list: &Value, can_edit: bool) {
    line(
        w,
        out,
        "Remembered servers belong to this device. Search, publication and mailbox use are separate choices. Two endpoint IDs do not prove two independent operators or disks.",
    );
    server_form(
        p,
        w,
        out,
        &json!({"endpoint":"","label":"","operator":"","publication":false,"query":false,"mailbox":false}),
        can_edit,
    );
    line(
        w,
        out,
        "The Institute helper is optional and starts disabled. Supply a recognized Organ and its pinned representative endpoint. It uses an ordinary Lince discovery service; enabling it grants no reliability weight, private data, custody or forwarding permission.",
    );
    server_form(
        p,
        w,
        out,
        &json!({"endpoint":"","label":"Optional Institute discovery helper","operator":"","publication":false,"query":false,"mailbox":false,"preset":"institute_discovery"}),
        can_edit,
    );
    for choice in list.as_array().into_iter().flatten() {
        line(
            w,
            out,
            &format!(
                "{} · {} · operator/group: {}",
                string(choice, "label"),
                string(choice, "endpoint"),
                string(choice, "operator")
            ),
        );
        if let Some(endpoint) = choice["endpoint"].as_str() {
            super::pages::qr_code(w, out, endpoint);
        }
        server_form(p, w, out, choice, can_edit);
        form(
            p,
            w,
            out,
            "Inspect remembered server",
            action(json!({"command":"inspect-service","endpoint":choice["endpoint"]})),
            vec![],
            None,
        );
        gated(
            p,
            w,
            out,
            "Remove remembered server",
            action(json!({"command":"remove-server","endpoint":choice["endpoint"]})),
            vec![],
            Some(
                "Remove this device's remembered choice? Existing posts and encrypted queues keep their reviewed destinations. Withdraw announcements or replace reply routes separately.",
            ),
            can_edit,
        );
    }
    let query = chosen(p, "query");
    form(
        p,
        w,
        out,
        "Browse chosen servers",
        action(
            json!({"command":"search","query":{"text":"","direction":null,"language":"","area":"","concept":"","unit":"","after":null},"services":query}),
        ),
        vec![],
        None,
    );
    form(
        p,
        w,
        out,
        "Search chosen servers",
        action(
            json!({"command":"search","query":{"text":"","direction":"need","language":"","area":"","concept":"","unit":"","after":null},"services":query}),
        ),
        vec![
            field(
                "/request/services",
                "Chosen directory endpoint IDs",
                Kind::TextList,
                query.clone(),
            ),
            field(
                "/request/query/text",
                "Words to find",
                Kind::Text,
                json!(""),
            ),
            field(
                "/request/query/direction",
                "Need or Contribution",
                choices(&["need", "contribution"]),
                json!("need"),
            ),
            field(
                "/request/query/language",
                "Language (optional)",
                Kind::Text,
                json!(""),
            ),
            field(
                "/request/query/area",
                "Declared city/region (optional)",
                Kind::Text,
                json!(""),
            ),
            field(
                "/request/query/concept",
                "Public concept label (optional)",
                Kind::Text,
                json!(""),
            ),
            field(
                "/request/query/unit",
                "Unit label (optional)",
                Kind::Text,
                json!(""),
            ),
        ],
        Some(
            "Send these words and filters to the displayed chosen directory endpoints? Those operators can read this query.",
        ),
    );
    if can_edit {
        compose(p, w, out, None, &json!({}));
    }
}

/// The old private requests answer: unreadable copies, each conversation with its messages and
/// decisions, blocked identities, the next page.
fn private_requests(p: &Rc<Panel>, w: &mut W, out: Node, v: &Value, requests: &[Value]) {
    let can_edit = v["can_edit"] != false;
    line(w, out, v["status"].as_str().unwrap_or("Private requests"));
    if requests.is_empty() {
        line(
            w,
            out,
            "No private requests yet. Find an announcement with private replies enabled and write an introduction.",
        );
    }
    for failure in rows(v, "receive_failures") {
        line(
            w,
            out,
            &format!(
                "Unreadable mailbox message at {}: {}",
                string(failure, "service"),
                string(failure, "error")
            ),
        );
        if failure["discard"] == true {
            line(
                w,
                out,
                "Discard saved; waiting for original mailbox authority and host confirmation.",
            );
        } else {
            gated(
                p,
                w,
                out,
                "Discard unreadable ciphertext",
                action(
                    json!({"command":"discard-private","context":failure["context"],"service":failure["service"],"envelope":failure["envelope"]}),
                ),
                vec![],
                Some(
                    "Refuse this encrypted copy at the selected mailbox? It may still become readable after history or keys arrive. The sender receives a signed refusal; already retained history and other copies remain.",
                ),
                can_edit,
            );
        }
    }
    for request in requests {
        let root = string(request, "record");
        let state = &request["state"];
        line(
            w,
            out,
            request["title"].as_str().unwrap_or("Private conversation"),
        );
        if request["draft"] == true {
            line(w, out, state["draft"]["text"].as_str().unwrap_or_default());
            line(w, out, state["error"].as_str().unwrap_or("Saved introduction waiting for owner authorization and selected mailbox registration"));
            gated(
                p,
                w,
                out,
                "Resume this introduction on this device",
                action(json!({"command":"resume-request","record":root})),
                vec![],
                None,
                can_edit && state["expired"] != true,
            );
            gated(
                p,
                w,
                out,
                "Discard saved introduction",
                action(json!({"command":"archive-request","record":root})),
                vec![],
                Some(
                    "Discard this introduction on your devices? Previously retained copies on another person's devices cannot be erased by this action.",
                ),
                can_edit,
            );
            continue;
        }
        line(w, out, state["state"].as_str().unwrap_or("pending"));
        for message in rows(request, "messages").iter().rev() {
            let body = string(message, "body");
            line(w, out, body);
            if let Some(reference) = body
                .lines()
                .map(str::trim)
                .find(|l| l.starts_with("lince-location:1:") && l.len() <= 1024)
            {
                let (show, reference, panel) = (w.signal(false), reference.to_owned(), p.clone());
                let place = look::stack(w, out);
                button(w, place, "Open location invitation", move |w| {
                    w.set(show, true)
                });
                w.effect(move |w| {
                    if w.get(show) {
                        w.untrack(|w| crate::location::received(&panel, w, place, &reference));
                    }
                });
            }
            if let Some(stage) = message["delivery"]["stage"].as_str() {
                line(w, out, &delivery(stage, &message["destinations"]));
            }
            if let Some(error) = message["delivery"]["error"].as_str() {
                line(w, out, error);
            }
            for destination in rows(message, "destinations") {
                if let Some(error) = destination["error"].as_str() {
                    line(
                        w,
                        out,
                        &format!("Mailbox {}: {error}", string(destination, "service")),
                    );
                }
            }
            if message["delivery"].is_object()
                && !matches!(
                    message["delivery"]["stage"].as_str(),
                    Some("recipient-durable" | "recipient-refused")
                )
            {
                form(
                    p,
                    w,
                    out,
                    "Review delivery or resume this saved message",
                    action(json!({"command":"private-delivery-status","message":message["uid"]})),
                    vec![],
                    None,
                );
            }
        }
        if matches!(state["state"].as_str(), Some("pending" | "accepted")) {
            let uid = root.to_owned();
            let panel = p.clone();
            button(w, out, "Open conversation Thread", move |w| {
                super::pages::open_record(&panel, w, &uid)
            });
            gated(
                p,
                w,
                out,
                "Send private reply",
                action(json!({"command":"send-private","conversation":root,"text":""})),
                vec![field(
                    "/request/text",
                    "Private message",
                    Kind::Text,
                    json!(""),
                )],
                None,
                can_edit,
            );
            if state["state"] == "accepted" {
                let (reveal, verification) = (&request["reveal"], &request["verification"]);
                gated(
                    p,
                    w,
                    out,
                    "Reveal my Organ profile in this conversation",
                    action(json!({"command":"reveal-profile","conversation":root})),
                    vec![],
                    Some(
                        "Share your current reviewed Organ profile with this person? This deliberately links your private identity here to that profile. The message cannot be taken back from their saved history.",
                    ),
                    can_edit,
                );
                if let Some(profile) = reveal["peer"].get("profile") {
                    line(
                        w,
                        out,
                        &format!(
                            "Revealed Organ: {} · profile valid until {}",
                            profile["fields"]["name"].as_str().unwrap_or_default(),
                            profile["expires_at"]
                        ),
                    );
                }
                if reveal["connected"] == true {
                    line(
                        w,
                        out,
                        if verification["contact_present"] == true {
                            "Mutual consent and known contact are retained. Private replication remains separately controlled in contact settings."
                        } else {
                            "Mutual consent is retained; this device is waiting for a verified known contact."
                        },
                    );
                } else if reveal["local_connect"] == true {
                    line(
                        w,
                        out,
                        "You chose Connect; waiting for the other person's consent.",
                    );
                } else if reveal["local"].get("profile").is_some()
                    && reveal["peer"].get("profile").is_some()
                {
                    gated(
                        p,
                        w,
                        out,
                        "Connect as known contacts",
                        action(json!({"command":"connect-participant","conversation":root})),
                        vec![],
                        Some(
                            "Connect to this verified Organ? Both people must consent. This creates a contact with private-data replication disabled and keeps this conversation's history.",
                        ),
                        can_edit && verification["can_connect"] == true,
                    );
                }
                if let Some(recovery) = verification["recovery"].as_str() {
                    line(w, out, recovery);
                }
            }
            for (caption, decision) in [
                ("Accept conversation", "accept"),
                ("Decline request", "decline"),
                ("Block participant", "block"),
                ("Close conversation", "close"),
            ] {
                if decision == "accept" && state["local_accepted"] == true
                    || decision == "decline" && state["state"] != "pending"
                {
                    continue;
                }
                gated(
                    p,
                    w,
                    out,
                    caption,
                    action(
                        json!({"command":"decide-request","conversation":root,"decision":decision}),
                    ),
                    vec![],
                    Some(
                        "This updates private sender admission at your selected mailboxes. Previously saved history remains on your devices and cannot erase the other person's copy.",
                    ),
                    can_edit,
                );
            }
        } else {
            gated(
                p,
                w,
                out,
                "Archive this private conversation",
                action(json!({"command":"archive-request","record":root})),
                vec![],
                Some(
                    "Archive retained history on your devices after final delivery completes or expires? This cannot erase the other person's copy.",
                ),
                can_edit,
            );
        }
    }
    for block in rows(v, "blocks") {
        line(
            w,
            out,
            &format!("Blocked private identity: {}", string(block, "peer")),
        );
        gated(
            p,
            w,
            out,
            "Unblock this private identity",
            action(
                json!({"command":"unblock-participant","context":block["context"],"peer":block["peer"]}),
            ),
            vec![],
            Some(
                "Allow one fresh introduction from this private identity? Old conversations stay closed. Someone who replaces all their keys cannot be recognized by this block list.",
            ),
            can_edit,
        );
    }
    if let Some(after) = v["next_after"].as_str() {
        form(
            p,
            w,
            out,
            "Next Requests page",
            action(json!({"command":"requests","after":after})),
            vec![],
            None,
        );
    }
}

/// The old `service_settings`: the moderation, report and saved-search pages, health and index,
/// and this device's hosting roles.
fn service_settings(
    p: &Rc<Panel>,
    w: &mut W,
    out: Node,
    settings: &Value,
    can_edit: bool,
    managed: bool,
) {
    if managed {
        line(
            w,
            out,
            "Hosting roles and limits come from this server's deployment configuration. Change that configuration and restart the service to update them.",
        );
    }
    for (caption, command) in [
        ("Hidden announcements and authors", "mutes"),
        ("Review this host's removed listings", "removed-listings"),
    ] {
        gated(
            p,
            w,
            out,
            caption,
            action(json!({"command":command})),
            vec![],
            None,
            can_edit,
        );
    }
    gated(
        p,
        w,
        out,
        "Remove a listing on this host",
        action(json!({"command":"remove-listing","post":"","reason":""})),
        vec![
            field(
                "/request/post",
                "Public announcement ID",
                Kind::Text,
                json!(""),
            ),
            field(
                "/request/reason",
                "Operator's removal reason (optional)",
                Kind::Text,
                json!(""),
            ),
        ],
        Some(
            "Remove this listing from this host? Other operators make independent decisions. Signed evidence will remain.",
        ),
        can_edit,
    );
    for (caption, command) in [
        ("My submitted reports", "reports"),
        ("Review this operator's report inbox", "received-reports"),
    ] {
        gated(
            p,
            w,
            out,
            caption,
            action(json!({"command":command})),
            vec![],
            None,
            can_edit,
        );
    }
    gated(
        p,
        w,
        out,
        "Saved searches and notification settings",
        action(json!({"command":"subscriptions"})),
        vec![],
        None,
        can_edit,
    );
    gated(
        p,
        w,
        out,
        "Refresh social service health",
        action(json!({"command":"service-health"})),
        vec![],
        None,
        can_edit,
    );
    gated(
        p,
        w,
        out,
        "Rebuild public search index",
        action(json!({"command":"rebuild-public-index"})),
        vec![],
        Some(
            "Rebuild search from currently valid public announcements? Retained withdrawal and revocation evidence will remain.",
        ),
        can_edit,
    );
    line(
        w,
        out,
        "This device can host public listings or retain encrypted messages for people who are offline. Keep it online to serve them. Each role is enabled separately; operator contact and policy become public.",
    );
    let s = settings;
    gated(
        p,
        w,
        out,
        "Save social service roles",
        action(json!({"command":"configure-services","settings":s})),
        vec![
            field(
                "/request/settings/directory",
                "Host chosen public posts and profiles",
                boolean(),
                s["directory"].clone(),
            ),
            field(
                "/request/settings/townsquare",
                "Allow public browsing and search",
                boolean(),
                s["townsquare"].clone(),
            ),
            field(
                "/request/settings/cache_entries",
                "Maximum cached public documents",
                Kind::Number,
                s["cache_entries"].clone(),
            ),
            field(
                "/request/settings/mailbox",
                "Retain admitted encrypted messages",
                boolean(),
                s["mailbox"].clone(),
            ),
            field(
                "/request/settings/storage_bytes",
                "Configured storage budget in bytes",
                Kind::Number,
                s["storage_bytes"].clone(),
            ),
            field(
                "/request/settings/contact",
                "Public operator contact (optional)",
                Kind::Text,
                s["contact"].clone(),
            ),
            field(
                "/request/settings/policy",
                "Public operator policy (optional)",
                Kind::Text,
                s["policy"].clone(),
            ),
            field(
                "/request/settings/incoming_bytes_per_minute",
                "Incoming bytes per minute",
                Kind::Number,
                s["incoming_bytes_per_minute"].clone(),
            ),
            field(
                "/request/settings/outgoing_bytes_per_minute",
                "Outgoing bytes per minute",
                Kind::Number,
                s["outgoing_bytes_per_minute"].clone(),
            ),
        ],
        Some("Apply these public service roles on this device?"),
        can_edit && !managed,
    );
}

/// The old My posts answer: the service's roles, each saved announcement with its state and its
/// publication forms, the next page, the profile, the publication jobs.
fn my_posts(p: &Rc<Panel>, w: &mut W, out: Node, v: &Value, posts: &[Value]) {
    service_settings(
        p,
        w,
        out,
        &v["settings"],
        v["can_manage_services"] == true,
        v["services_managed"] == true,
    );
    let now = chrono::Utc::now().timestamp();
    for post in posts {
        let record = string(post, "record");
        line(
            w,
            out,
            post["draft"]["title"].as_str().unwrap_or("Announcement"),
        );
        let mut draft = post["draft"].clone();
        draft["source"] = post["source"].clone();
        compose(p, w, out, Some(record), &draft);
        if let Some(error) = post["source_error"].as_str() {
            line(w, out, error);
        }
        if post["posting_authority_changed"] == true {
            line(
                w,
                out,
                "The owner replaced this post's editing key. Review and publish its current draft or withdrawal to update the selected hosts.",
            );
        }
        if post["draft"]["mode"] == "anonymous"
            && post["posting_authority"]["expires_at"]
                .as_i64()
                .is_none_or(|at| at <= now)
        {
            line(
                w,
                out,
                "Anonymous editing waits for owner authorization. Your draft and retained history remain saved.",
            );
        }
        if let Some(candidate) = post.get("source_draft").filter(|c| !c.is_null()) {
            line(
                w,
                out,
                "The private source changed. Review this candidate before replacing your draft; publication requires a separate preview.",
            );
            let mut candidate = candidate.clone();
            candidate["source"] = post["source"].clone();
            compose(p, w, out, Some(record), &candidate);
        }
        if let Some(published) = post.get("published").filter(|v| !v.is_null()) {
            let state = if published["expires_at"].as_i64().is_some_and(|at| at <= now) {
                "expired"
            } else {
                published["state"].as_str().unwrap_or("draft")
            };
            line(
                w,
                out,
                &format!(
                    "State: {state} · public revision {}",
                    string(published, "revision")
                ),
            );
        } else {
            line(w, out, "State: draft saved on your devices");
        }
        form(
            p,
            w,
            out,
            "Private reply key status",
            action(json!({"command":"reply-key-status","record":record})),
            vec![],
            None,
        );
        let mailbox = chosen(p, "mailbox");
        form(
            p,
            w,
            out,
            "Prepare this device's private reply keys",
            action(json!({"command":"prepare-reply-keys","record":record,"services":mailbox})),
            vec![field(
                "/request/services",
                "Chosen mailbox host identities",
                Kind::TextList,
                mailbox.clone(),
            )],
            Some(
                "Prepare separate keys for this device? The owner authorizes them through your own sync. Review and publish the next announcement preview to advertise private replies at your selected mailboxes.",
            ),
        );
        for (index, d) in rows(post, "drafts").iter().enumerate() {
            form(
                p,
                w,
                out,
                &format!(
                    "Use preserved draft {}: {}",
                    index + 1,
                    d["title"].as_str().unwrap_or("announcement")
                ),
                action(
                    json!({"command":"save-draft","record":record,"source":post["source"],"draft":d}),
                ),
                vec![],
                None,
            );
        }
        for (caption, state) in [
            ("Preview publication/update", "active"),
            ("Preview pause", "paused"),
            ("Preview fulfilled", "fulfilled"),
            ("Preview withdrawal", "withdrawn"),
        ] {
            form(
                p,
                w,
                out,
                caption,
                action(json!({"command":"preview","record":record,"state":state})),
                vec![],
                None,
            );
        }
        form(
            p,
            w,
            out,
            "Archive ended announcement",
            action(json!({"command":"archive-post","record":record})),
            vec![],
            Some(
                "Archive this ended announcement locally? Its public ending must have reached the selected hosts or expired. Other people's copies remain.",
            ),
        );
    }
    if let Some(after) = v["next_posts_after"].as_str() {
        form(
            p,
            w,
            out,
            "Next My posts page",
            action(json!({"command":"post-page","after":after})),
            vec![],
            None,
        );
    }
    if !v["profile"].is_null() {
        profile(p, w, out, &v["profile"]);
    }
    for job in rows(v, "jobs") {
        line(
            w,
            out,
            &format!(
                "{}: {} · {}",
                job["kind"].as_str().unwrap_or("Publication"),
                job["state"].as_str().unwrap_or("pending"),
                string(job, "destination")
            ),
        );
        if let Some(error) = job["error"].as_str() {
            line(w, out, error);
        }
        if matches!(
            job["state"].as_str(),
            Some("cancelled" | "failed" | "expired")
        ) && job["receipt"]["accepted"] == true
        {
            line(
                w,
                out,
                "The host acknowledged this earlier version; it is no longer the current publication.",
            );
        }
    }
    if posts.is_empty() {
        line(w, out, "No saved announcements yet. Compose one above.");
    }
}

/// The old publication preview: the fields about to be published, "Publish this exact preview".
fn preview(p: &Rc<Panel>, w: &mut W, out: Node, v: &Value) {
    let doc = &v["document"];
    line(
        w,
        out,
        "Public preview · review these fields before publishing",
    );
    if doc["mode"] == "identified" {
        line(
            w,
            out,
            &format!(
                "Public Organ identity: {}",
                doc["profile"]["organ"].as_str().unwrap_or_default()
            ),
        );
    }
    if doc["resolves"]
        .as_array()
        .is_some_and(|heads| heads.len() > 1)
    {
        line(
            w,
            out,
            "This update resolves concurrent publication branches using the fields displayed below. Check each field before publishing.",
        );
    }
    if doc["destinations"].as_array().is_some_and(Vec::is_empty) {
        line(
            w,
            out,
            "No hosts selected. This publication stays in your local discovery cache.",
        );
    }
    line(
        w,
        out,
        &format!(
            "{} · {} · {}",
            string(doc, "mode"),
            string(doc, "direction"),
            string(doc, "state")
        ),
    );
    line(w, out, string(doc, "title"));
    line(w, out, string(doc, "text"));
    for (key, caption) in [
        ("alias", "Alias"),
        ("quantity", "Quantity"),
        ("unit", "Unit"),
        ("concept", "Concept"),
        ("language", "Language"),
        ("area", "Area"),
        ("availability", "Availability"),
    ] {
        if let Some(text) = doc[key].as_str().filter(|t| !t.is_empty()) {
            line(w, out, &format!("{caption}: {text}"));
        }
    }
    line(
        w,
        out,
        &format!(
            "Redistribution: {} · expires: {}",
            doc["redistribute"],
            at(&json!(doc["expires_at"].as_i64().unwrap_or(0)), "")
        ),
    );
    for destination in rows(doc, "destinations").iter().filter_map(Value::as_str) {
        line(w, out, &format!("Selected service: {destination}"));
    }
    form(
        p,
        w,
        out,
        "Publish this exact preview",
        action(
            json!({"command":"publish","record":v["record"],"preview_hash":v["preview_hash"],"document":doc}),
        ),
        vec![],
        Some("Publish the displayed fields to the selected destinations?"),
    );
}

/// The old search results: the ranking and the hidden conflicts, each announcement with its
/// moderation, report, introduction and profile forms and where it was cached, the failures, the
/// next page.
fn search_results(p: &Rc<Panel>, w: &mut W, out: Node, v: &Value, results: &[Value]) {
    let manage = v["can_manage_services"] == true;
    if let Some(ranking) = v["ranking"].as_str() {
        line(w, out, ranking);
    }
    for c in rows(v, "conflicts") {
        if c["withdrawn"] == true {
            line(
                w,
                out,
                "The known signed withdrawal remains in force and can still propagate. Conflicting evidence cannot reopen this post.",
            );
        }
        line(
            w,
            out,
            &format!(
                "Hidden announcement {} · revision {}: two valid signatures disagree. It stays hidden until its author publishes a newer signed revision or withdrawal.",
                string(c, "post"),
                string(c, "revision")
            ),
        );
        if c["evidence_limited"] == true {
            line(
                w,
                out,
                "The evidence quota is full. The hidden state is retained even though the complete signed pair could not be saved.",
            );
        } else {
            line(
                w,
                out,
                &format!(
                    "Signed evidence retained: {} / {} · observed {}",
                    string(c, "hash"),
                    string(c, "conflicting_hash"),
                    at(&c["observed_at"], "No retained check time")
                ),
            );
        }
    }
    if let Some(after) = v["next_conflict_after"].as_str() {
        let mut query = v["query"].clone();
        query["after"] = json!(after);
        form(
            p,
            w,
            out,
            "Review the next local conflict page",
            action(json!({"command":"search","query":query,"services":[]})),
            vec![],
            None,
        );
    }
    for key in ["status", "source", "freshness"] {
        if let Some(text) = v[key].as_str() {
            line(w, out, text);
        }
    }
    if v["checked_at"].is_i64() {
        line(
            w,
            out,
            &format!("Last completed refresh: {}", at(&v["checked_at"], "")),
        );
    }
    if results.is_empty() {
        line(w, out, "No matching visible cached announcements.");
    }
    let mailbox = chosen(p, "mailbox");
    for row in results {
        let doc = &row["document"];
        for (caption, whole, confirm) in [
            (
                "Hide this announcement",
                false,
                "Hide this public announcement on your owned devices?",
            ),
            (
                "Hide this public author",
                true,
                "Hide announcements from this public posting identity on your owned devices? An anonymous identity is not linked to an Organ profile.",
            ),
        ] {
            gated(
                p,
                w,
                out,
                caption,
                action(json!({"command":"mute-post","post":doc["id"],"whole_author":whole})),
                vec![],
                Some(confirm),
                manage,
            );
        }
        let selected = chosen(p, "query")
            .as_array()
            .and_then(|a| a.first().cloned())
            .unwrap_or(json!(""));
        gated(
            p,
            w,
            out,
            "Preview a report to one operator",
            action(
                json!({"command":"preview-report","post":doc["id"],"service":selected,"explanation":""}),
            ),
            vec![
                field(
                    "/request/service",
                    "Chosen operator endpoint",
                    Kind::Text,
                    selected.clone(),
                ),
                field(
                    "/request/explanation",
                    "Your explanation (optional, up to 2,000 characters)",
                    Kind::Text,
                    json!(""),
                ),
            ],
            None,
            manage,
        );
        line(
            w,
            out,
            &format!("{} · {}", string(doc, "title"), string(doc, "mode")),
        );
        line(w, out, string(doc, "text"));
        if !doc["reply"].is_null() && doc["state"] == "active" {
            form(
                p,
                w,
                out,
                "Write a private introduction",
                action(
                    json!({"command":"open-request","post":doc,"text":"","alias":"","services":mailbox}),
                ),
                vec![
                    field(
                        "/request/text",
                        "Short private introduction (up to 2 KiB)",
                        Kind::Text,
                        json!(""),
                    ),
                    field(
                        "/request/alias",
                        "Private alias (optional)",
                        Kind::Text,
                        json!(""),
                    ),
                    field(
                        "/request/services",
                        "Your selected return mailbox endpoint IDs",
                        Kind::TextList,
                        mailbox.clone(),
                    ),
                ],
                None,
            );
        }
        if let Some(organ) = doc["profile"]["organ"].as_str() {
            form(
                p,
                w,
                out,
                "View public Organ profile",
                action(
                    json!({"command":"fetch-profile","organ":organ,"services":doc["destinations"]}),
                ),
                vec![],
                None,
            );
        }
        route(w, out, doc);
        line(
            w,
            out,
            &format!(
                "Cached via: {} · newest retained source check {} · announcement expires {}. Availability remains unconfirmed.",
                string(row, "source"),
                at(&row["checked_at"], "No retained check time"),
                at(&doc["expires_at"], "No retained check time")
            ),
        );
        let sources = rows(row, "sources");
        if !sources.is_empty() {
            line(
                w,
                out,
                &format!(
                    "{} retained source observations. These are copies, not independent votes or proof of physical nearness.",
                    sources.len()
                ),
            );
            for source in sources.iter().take(8) {
                line(
                    w,
                    out,
                    &format!(
                        "{} · checked {}",
                        string(source, "source"),
                        at(&source["checked_at"], "No retained check time")
                    ),
                );
            }
        }
    }
    for failure in rows(v, "failures") {
        line(
            w,
            out,
            &format!(
                "{}: {}",
                string(failure, "service"),
                failure["error"].as_str().unwrap_or("Service unavailable")
            ),
        );
    }
    if let Some(after) = v["next_after"].as_str() {
        let mut query = v["query"].clone();
        query["after"] = json!(after);
        form(
            p,
            w,
            out,
            "Continue browsing announcements",
            action(json!({"command":"search","query":query,"services":v["services"]})),
            vec![],
            None,
        );
    }
}

/// "View public approximate route" of a transport announcement (the old Map's public route).
fn route(w: &mut W, out: Node, doc: &Value) {
    let (t, Some(expiry)) = (&doc["transport"], doc["expires_at"].as_i64()) else {
        return;
    };
    let area = |s: &str| -> Option<(f64, f64, u32)> {
        let a = &t[s];
        Some((
            a["latitude_e5"].as_i64()? as f64 / 100_000.,
            a["longitude_e5"].as_i64()? as f64 / 100_000.,
            u32::try_from(a["radius_metres"].as_u64()?).ok()?,
        ))
    };
    if let (Some(origin), Some(destination)) = (area("origin"), area("destination")) {
        button(w, out, "View public approximate route", move |w| {
            if let Some(h) = w.ext::<lince_component_hosts::PublicMap>() {
                (h.0)(w, [origin, destination], expiry);
            }
        });
    }
}

/// The old public image: its bytes checked against their hash, then shown at most 512 px wide at
/// its own proportions (decoded on Content's image workers).
fn image(w: &mut W, out: Node, v: &Value) {
    use base64::Engine as _;
    use sha2::Digest as _;
    let loaded = (|| -> Result<(Vec<u8>, u32, u32), &'static str> {
        let encoded = v["encoded"].as_str().unwrap_or_default();
        if encoded.len() > 175_000 {
            return Err("Public image is too large");
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| "Malformed public image")?;
        let hash: String = sha2::Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if Some(hash.as_str()) != v["image_hash"].as_str() {
            return Err("Public image hash differs");
        }
        let (width, height) = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|_| "Invalid public image")?
            .into_dimensions()
            .map_err(|_| "Invalid public image")?;
        if width == 0 || height == 0 || width > 2048 || height > 2048 {
            return Err("Public image exceeds decoder limits");
        }
        Ok((bytes, width, height))
    })();
    match loaded {
        Ok((bytes, width, height)) => {
            let key = w.image_from_bytes(bytes.into());
            let shown = (width as f32).min(512.);
            w.image(
                out,
                LayoutStyle::default().fixed(shown, shown * height as f32 / width as f32),
                Visual::NONE,
                key,
                lince_content::image::ImageFit::Contain,
            );
        }
        Err(e) => line(w, out, &format!("{e}. The text profile remains available.")),
    }
}

/// The old fetched public profile: its state, fields, images, claim snapshots and the Trust
/// Castle on its Organ.
fn fetched_profile(p: &Rc<Panel>, w: &mut W, out: Node, v: &Value, profile: &Value) {
    if v["state"] == "revoked" {
        line(
            w,
            out,
            "This copy uses revoked editing authority. Refresh the public profile before relying on its presentation.",
        );
        return;
    }
    if v["state"] == "conflict" {
        line(
            w,
            out,
            "This host has conflicting profile edits. The displayed copy is one branch; the owner must resolve them.",
        );
    }
    if v["state"] == "withdrawn" || profile["state"] == "withdrawn" {
        line(w, out, "This public profile has been withdrawn.");
        return;
    }
    let fields = &profile["fields"];
    line(w, out, fields["name"].as_str().unwrap_or("Profile saved"));
    line(w, out, v["status"].as_str().unwrap_or("Saved"));
    line(w, out, string(fields, "description"));
    for key in ["area", "contact"] {
        if let Some(text) = fields[key].as_str().filter(|t| !t.is_empty()) {
            line(w, out, &format!("{key}: {text}"));
        }
    }
    for key in ["avatar", "banner"] {
        if let Some(hash) = fields[key].as_str() {
            form(
                p,
                w,
                out,
                &format!("Load public {key}"),
                action(
                    json!({"command":"fetch-profile-image","organ":profile["authority"]["organ"],"hash":hash,"services":profile["destinations"]}),
                ),
                vec![],
                None,
            );
        }
    }
    let now = chrono::Utc::now().timestamp();
    for claim in rows(fields, "claims")
        .iter()
        .filter(|c| c["statement"].is_object())
    {
        line(w, out, &claim_caption(claim));
        if claim["statement"]["withdrawn"] == true {
            line(
                w,
                out,
                "Withdrawn statement: no current numerical contribution claim.",
            );
        }
        if claim["statement"]["expires_at"]
            .as_i64()
            .is_some_and(|e| e <= now)
        {
            line(
                w,
                out,
                "Expired snapshot; request a newer signed revision before checking current support.",
            );
        }
        line(
            w,
            out,
            "Publisher statement. Its amount and signing identity have not been independently checked here. A snapshot may be expired or superseded; opening it makes no remote request.",
        );
        trust(
            w,
            out,
            "Inspect and independently check this claim",
            lince_trust::Opening::Claim(claim.to_string().into()),
        );
    }
    if let Some(organ) = profile["authority"]["organ"].as_str() {
        trust(
            w,
            out,
            "Inspect permitted Transfer experience",
            lince_trust::Opening::Subject {
                organ: true,
                uid: organ.into(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claims_caption_is_the_old_one() {
        let doc = json!({"statement":{"title":"Public food deliveries","comparator":"at_least","amount":{"scale":0,"value":"100"},"descriptor":{"metric":"reporting_occurrences","level":"need_linked_receiver","role":"giver","measurement":{"meaning":{"definition_hash":"aa"}}},"revision":1,"as_of":1,"expires_at":2,"withdrawn":true,"issuer":{"kind":"person","uid":"r_1"}}});
        assert_eq!(
            claim_caption(&doc),
            "Experience claim · Public food deliveries · AtLeast 100 · ReportingOccurrences · revision 1 · as of 1970-01-01T00:00:01+00:00 · expires 1970-01-01T00:00:02+00:00 · withdrawn"
        );
        assert!(claim_confirmation(&doc).ends_with(
            "· issuer person:r_1 · activity aa · evidence NeedLinkedReceiver · role Giver"
        ));
    }

    #[test]
    fn delivery_stages_read_as_the_old_ones() {
        assert_eq!(
            delivery("mailbox-stored", &json!([{"stored":1},{"stored":2}])),
            "2 mailboxes confirmed storage. The recipient has not confirmed receipt"
        );
        assert_eq!(
            delivery("held", &Value::Null),
            "Delivery paused; review current device keys and permissions"
        );
    }
}

#[cfg(test)]
mod trust_tests {
    use super::*;
    use crate::organ::testing::{double, trust_openings};

    #[test]
    fn a_fetched_profiles_trust_buttons_open_the_trust_castle_on_the_claim_and_the_organ() {
        let claim = json!({"statement":{"title":"Deliveries","revision":1,"as_of":1,"expires_at":4_000_000_000_i64,"issuer":{"kind":"person","uid":"r_1"},"descriptor":{}}});
        let profile = json!({"authority":{"organ":"r_organ"},"fields":{"name":"Shop","claims":[claim.clone()]}});
        let mut d = double(move |w, item, root| {
            let p = Panel::new(w, item, Page::Organs);
            fetched_profile(&p, w, root, &json!({}), &profile);
        });
        let heard = trust_openings(&mut d);
        d.click(Role::Button, "Inspect and independently check this claim")
            .unwrap();
        d.pump();
        d.click(Role::Button, "Inspect permitted Transfer experience")
            .unwrap();
        d.pump();
        let heard = heard.borrow();
        assert_eq!(heard.len(), 2, "{heard:?}");
        assert_eq!(
            lince_trust::Opening::parse(&heard[0]),
            Some(lince_trust::Opening::Claim(claim.to_string().into()))
        );
        assert_eq!(heard[1], "subject:organ:r_organ");
    }
}
