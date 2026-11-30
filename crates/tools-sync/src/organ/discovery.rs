//! The old Organ Castle's Discovery and Public profile pages (`organ_castle/social.rs`: `populate`,
//! `compose`, `profile`): the old forms, each answering under its button. An answer shows, as the
//! old ones did, a saved draft or the saved posts as their own announcement forms and the public
//! profile as its form; the actions an answer offers (its retained document, cursor or message)
//! open their review form under it.
use super::forms::{F, Kind, Then, boolean, form_then, line};
use super::*;

fn action(command: Value) -> Value {
    json!({"action":"social","request":command})
}

fn choices(values: &[&'static str]) -> Kind {
    Kind::Choice(values.iter().map(|s| (*s, json!(s))).collect())
}

fn field(path: &'static str, caption: &str, kind: Kind, value: Value) -> F {
    F(path, caption.into(), kind, value)
}

/// What an answer shows under it (the old `social::result` for drafts, posts and the profile),
/// then the reviewed actions it offers.
fn then(p: &Rc<Panel>, snap: Signal<Value>) -> Then {
    let p = p.clone();
    Rc::new(move |w, out, v| {
        social::locations(&p, w, out, v);
        super::public_routes(w, out, v, 0);
        if v.get("source").is_some() && v.get("draft").is_some() {
            line(w, out, v["status"].as_str().unwrap_or("Review the source fields"));
            let mut draft = v["draft"].clone();
            draft["source"] = v["source"].clone();
            compose(&p, w, out, snap, None, &draft);
        } else if let Some(posts) = v["posts"].as_array() {
            for post in posts {
                line(w, out, post["draft"]["title"].as_str().unwrap_or("Announcement"));
                let mut draft = post["draft"].clone();
                draft["source"] = post["source"].clone();
                compose(&p, w, out, snap, post["record"].as_str(), &draft);
                if let Some(error) = post["source_error"].as_str() {
                    line(w, out, error);
                }
            }
            if !v["profile"].is_null() {
                profile(&p, w, out, snap, &v["profile"]);
            }
            if posts.is_empty() {
                line(w, out, "No saved announcements yet. Compose one above.");
            }
        } else if let Some(draft) = v.get("profile_draft") {
            line(w, out, v["status"].as_str().unwrap_or("Profile draft saved"));
            profile(&p, w, out, snap, &json!({"editor":{"fields":draft["fields"],"can_edit":true},"destinations":draft["destinations"]}));
        }
        let catalog = w.peek(snap).unwrap_or_default();
        let chosen = w.signal(Value::Null);
        social::followups(w, out, v, &catalog, chosen);
        super::reviewed(&p, w, out, snap, chosen);
    })
}

/// A form of this page: the old `form`, its answer shown as above.
#[expect(clippy::too_many_arguments, reason = "the old form's arguments")]
fn form(p: &Rc<Panel>, w: &mut W, parent: Node, snap: Signal<Value>, caption: &str, payload: Value, fields: Vec<F>, confirm: Option<&'static str>) {
    form_then(p, w, parent, caption, payload, fields, confirm, Some(then(p, snap)));
}

/// The Discovery page (the old `social::populate`).
pub(super) fn page(p: &Rc<Panel>, w: &mut W, root: Node, snap: Signal<Value>) {
    line(w, root, "Publish small Needs and Contributions, anonymously or with your Organ profile. Public copies may remain after withdrawal.");
    line(w, root, "A signature proves control of a posting key; it does not verify a person's name, skills or claims. Anonymous posts still expose their text and network activity to selected services.");
    form(p, w, root, snap, "Refresh My posts and services", action(json!({"command":"overview"})), vec![], None);
    form(p, w, root, snap, "Requests and private conversations", action(json!({"command":"requests"})), vec![], None);
    compose(p, w, root, snap, None, &json!({}));
    form(p, w, root, snap, "Inspect a social server", action(json!({"command":"inspect-service","endpoint":""})), vec![field("/request/endpoint", "Pinned server endpoint ID", Kind::Text, json!(""))], None);
    form(p, w, root, snap, "Reset this device's live private messaging keys", action(json!({"command":"reset-private-sessions"})), vec![], Some("Reset live private keys on this Cell? History and owner authority remain, but old encrypted queues are held and fresh messaging keys need owner authorization."));
    form(p, w, root, snap, "Prepare from a Need, Contribution or Transport", action(json!({"command":"prepare-from-record","source":""})), vec![field("/request/source", "Existing Record reference", Kind::Text, json!(""))], None);
    form(
        p,
        w,
        root,
        snap,
        "Search local announcements",
        action(json!({"command":"search","query":{"text":"","direction":null,"language":"","area":"","concept":"","unit":"","after":null},"services":[]})),
        vec![
            field("/request/query/text", "Words to find", Kind::Text, json!("")),
            field("/request/query/area", "Declared city/region (optional)", Kind::Text, json!("")),
            field("/request/query/language", "Language (optional)", Kind::Text, json!("")),
            field("/request/services", "Chosen directory endpoint IDs (these services see your query)", Kind::TextList, json!([])),
        ],
        None,
    );
}

/// The old `compose`: an announcement's form (a new one, or a saved one's `record`), with a
/// transport's public areas and window and its search when the draft is a transport.
fn compose(p: &Rc<Panel>, w: &mut W, parent: Node, snap: Signal<Value>, record: Option<&str>, saved: &Value) {
    // `nucleus::social::PostDraft::default()`.
    let mut draft = json!({"title":"","text":"","direction":"need","mode":"anonymous","alias":"","quantity":null,"unit":null,"concept":null,"language":"","area":"","availability":"","redistribute":false,"destinations":[],"lifetime_days":null});
    for (key, value) in saved.as_object().into_iter().flatten() {
        if key != "source" {
            draft[key] = value.clone();
        }
    }
    let mut fields = vec![
        field("/request/draft/title", "Title", Kind::Text, draft["title"].clone()),
        field("/request/draft/text", "Short announcement", Kind::Text, draft["text"].clone()),
        field("/request/draft/direction", "What are you posting?", choices(&["need", "contribution"]), draft["direction"].clone()),
        field("/request/draft/mode", "Public identity", choices(&["anonymous", "identified"]), draft["mode"].clone()),
        field("/request/draft/alias", "Anonymous alias (optional; reuse links your posts)", Kind::Text, draft["alias"].clone()),
        field("/request/draft/quantity", "Exact quantity (optional)", Kind::OptionalText, draft["quantity"].clone()),
        field("/request/draft/unit", "Public unit label (if quantity supplied)", Kind::OptionalText, draft["unit"].clone()),
        field("/request/draft/concept", "Public concept label (optional)", Kind::OptionalText, draft["concept"].clone()),
        field("/request/draft/language", "Language", Kind::Text, draft["language"].clone()),
        field("/request/draft/area", "Declared city/region (optional)", Kind::Text, draft["area"].clone()),
        field("/request/draft/availability", "Availability (optional)", Kind::Text, draft["availability"].clone()),
        field("/request/draft/redistribute", "Allow consenting contacts to spread this post", boolean(), draft["redistribute"].clone()),
        field("/request/draft/destinations", "Chosen service endpoint IDs, separated by commas", Kind::TextList, draft["destinations"].clone()),
        field("/request/draft/lifetime_days", "Announcement lifetime", Kind::Choice(vec![("Seven days", Value::Null), ("One day", json!(1)), ("Three days", json!(3))]), draft["lifetime_days"].clone()),
    ];
    let transport = draft["transport"].clone();
    if transport.is_object() {
        line(w, parent, "Only the reviewed approximate areas and pickup window are public. Precise addresses and private Record links are omitted. Publishing does not agree a Transfer or start sharing.");
        for (name, area) in [("Origin", &transport["origin"]), ("Destination", &transport["destination"])] {
            let degrees = |key: &str| area[key].as_i64().unwrap_or_default() as f64 / 100_000.0;
            line(w, parent, &format!("{name}: {:.5}, {:.5}", degrees("latitude_e5"), degrees("longitude_e5")));
        }
        fields.extend([
            field("/request/draft/transport/origin/radius_metres", "Public origin radius (metres, at least 1000)", Kind::Number, transport["origin"]["radius_metres"].clone()),
            field("/request/draft/transport/destination/radius_metres", "Public destination radius (metres, at least 1000)", Kind::Number, transport["destination"]["radius_metres"].clone()),
            field("/request/draft/transport/immediate", "Immediate request (ends after 15 minutes)", boolean(), transport["immediate"].clone()),
        ]);
        for (caption, key) in [("Pickup starts", "window_start"), ("Pickup ends", "window_end")] {
            let time = transport[key].as_i64().and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|t| t.to_rfc3339()).unwrap_or_default();
            line(w, parent, &format!("{caption}: {time}"));
        }
        let query = json!({"text":"","direction":draft["direction"],"transport":{"activity":transport["activity"],"origin":transport["origin"],"destination":transport["destination"],"window_start":transport["window_start"],"window_end":transport["window_end"]}});
        form(
            p,
            w,
            parent,
            snap,
            "Find transport for these areas",
            action(json!({"command":"search","query":query,"services":[]})),
            vec![
                field("/request/query/direction", "Need or offer", choices(&["need", "contribution"]), draft["direction"].clone()),
                field("/request/query/transport/activity", "Transport activity", choices(&["ride", "delivery"]), transport["activity"].clone()),
                field("/request/query/transport/origin/radius_metres", "Search origin radius (metres)", Kind::Number, transport["origin"]["radius_metres"].clone()),
                field("/request/query/transport/destination/radius_metres", "Search destination radius (metres)", Kind::Number, transport["destination"]["radius_metres"].clone()),
                field("/request/query/transport/window_start", "After (date, time, timezone; optional)", Kind::DateTime, transport["window_start"].clone()),
                field("/request/query/transport/window_end", "Before (date, time, timezone; optional)", Kind::DateTime, transport["window_end"].clone()),
                field("/request/services", "Optional directory endpoints", Kind::TextList, json!([])),
            ],
            None,
        );
    }
    let payload = action(json!({"command":"save-draft","record":record,"source":saved.get("source").cloned().unwrap_or(Value::Null),"draft":draft}));
    form(p, w, parent, snap, "Save announcement draft", payload, fields, None);
}

/// The Public profile page (the old `social::profile`), from a saved profile (`{}` before one
/// is read: "Reload public profile" or "Refresh My posts and services" shows the saved one in
/// its answer).
pub(super) fn profile(p: &Rc<Panel>, w: &mut W, parent: Node, snap: Signal<Value>, saved: &Value) {
    if saved["editor"]["rotation_pending"] == true {
        line(w, parent, "Device membership changed. The owner device must replace the public editing authority; its publication worker will queue that change when available.");
    }
    let can_edit = saved["editor"]["can_edit"] != false;
    line(w, parent, "One public profile for this Organ. Authorized saves sync to your devices and queue updates to the hosts you choose.");
    // `nucleus::social::ProfileFields::default()`.
    let fields = saved["editor"].get("fields").or_else(|| saved["published"].get("fields")).filter(|f| !f.is_null()).cloned().unwrap_or_else(|| json!({"name":"","description":"","area":"","contact":"","avatar":null,"banner":null,"claims":[]}));
    // "Prepare public profile image" with its "Choose image…": the image a file chosen with the
    // picker (a grant the Program reads), prepared, not published.
    let image = w.signal(String::new());
    let container = look::stack(w, parent);
    form(p, w, container, snap, "Prepare public profile image", action(json!({"command":"import-profile-image","path":""})), vec![F("/request/path", String::new(), Kind::Hidden(image), Value::Null)], None);
    picker(w, container, "Choose image…", p.item, FileMode::Read, FileScope::File, move |w, grant, _| w.set(image, grant.to_owned()));
    for draft in rows(&saved["editor"], "pending_drafts") {
        line(w, parent, "Profile changes and selected prepared images sync between your devices, waiting for owner authorization. The owner rechecks this editor's current permission before publishing.");
        if let Some(error) = draft["error"].as_str() {
            line(w, parent, error);
        }
    }
    if !can_edit {
        line(w, parent, "Profile viewing only: this device or your login lacks editing authority. Refresh device membership or ask an authorized editor.");
    }
    line(w, parent, "Images are resized to at most 128 KiB each and stripped of source metadata. Preparing an image does not publish it: add its resulting hash below, or clear a hash to remove that image. Selected prepared images travel with an offline draft through Own sync so the owner can publish them.");
    // The branches' heads: revisions no other revision names as a parent.
    let mut heads = Vec::new();
    if let Some(map) = saved.as_object() {
        let children: std::collections::HashSet<&str> = map.iter().filter(|(k, _)| k.starts_with("revision_")).flat_map(|(_, doc)| rows(doc, "parents").iter().filter_map(Value::as_str)).collect();
        heads = map.keys().filter_map(|k| k.strip_prefix("revision_")).filter(|k| !children.contains(k)).map(str::to_owned).collect();
    }
    heads.sort();
    if heads.len() > 8 {
        line(w, parent, "More than eight profile branches remain. Each save resolves one group; refresh and save again until all branches converge.");
        heads.truncate(8);
    }
    if heads.len() > 1 {
        line(w, parent, "Concurrent profile edits need resolution. Saving the selected fields resolves the listed branches.");
        for conflict in rows(&saved["editor"], "conflicts") {
            line(w, parent, &format!("Choose {}: {}", conflict["field"].as_str().unwrap_or("field"), conflict["values"]));
        }
    }
    let destinations = saved["destinations"].as_array().cloned().unwrap_or_default();
    form(
        p,
        w,
        parent,
        snap,
        "Save shared public profile",
        action(json!({"command":"save-profile","fields":fields,"parents":heads,"destinations":destinations})),
        vec![
            field("/request/fields/name", "Public display name", Kind::Text, fields["name"].clone()),
            field("/request/fields/description", "Public description", Kind::Text, fields["description"].clone()),
            field("/request/fields/area", "Declared city/region (optional)", Kind::Text, fields["area"].clone()),
            field("/request/fields/contact", "Public contact route (optional)", Kind::Text, fields["contact"].clone()),
            field("/request/fields/avatar", "Prepared avatar hash (optional)", Kind::OptionalText, fields["avatar"].clone()),
            field("/request/fields/banner", "Prepared banner hash (optional)", Kind::OptionalText, fields["banner"].clone()),
            field("/request/destinations", "Chosen profile host endpoint IDs, separated by commas", Kind::TextList, json!(destinations)),
        ],
        Some("Review these public profile fields and selected hosts before saving the signed update."),
    );
    form(p, w, parent, snap, "Reload public profile", action(json!({"command":"overview"})), vec![], None);
    if !saved["published"].is_null() {
        form(p, w, parent, snap, "Change public editing authority", action(json!({"command":"rotate-profile-authority"})), vec![], Some("Change the public editing key on the owner device? Save your profile afterwards. Existing identified posts can be withdrawn and replaced. Hosts receive the revocation when online; earlier authority expires within seven days. Your anonymous posts keep their separate identities."));
        line(w, parent, &format!("Current profile state: {}", saved["published"]["state"].as_str().unwrap_or("saved")));
        form(p, w, parent, snap, "Withdraw public profile from its hosts", action(json!({"command":"withdraw-profile","parents":heads})), vec![], Some("End hosting for this public profile? Previously copied profiles may remain elsewhere."));
    }
}
