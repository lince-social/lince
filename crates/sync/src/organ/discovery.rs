use super::answers::{action, choices, field, form, gated};
use super::forms::{F, Kind, boolean, line};
use super::*;

pub(super) fn page(p: &Rc<Panel>, w: &mut W, root: Node, nav: Nav) {
    nav.destinations(
        w,
        root,
        &[
            Route::Announce,
            Route::Posts,
            Route::Conversations,
            Route::Searches,
            Route::Privacy,
        ],
    );
    look::section_heading(w, root, look::tr_text("Find announcements"));
    note(
        w,
        root,
        look::tr_text(
            "Leave directory IDs blank for a local search. Selected services receive your query.",
        ),
    );
    form(
        p,
        w,
        root,
        "Search discovery",
        action(
            json!({"command":"search","query":{"text":"","direction":null,"language":"","area":"","concept":"","unit":"","after":null},"services":[]}),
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
                "Announcement type",
                Kind::Choice(vec![
                    ("All types", Value::Null),
                    ("Needs", json!("need")),
                    ("Contributions", json!("contribution")),
                ]),
                Value::Null,
            ),
            field(
                "/request/query/concept",
                "Concept (optional)",
                Kind::Text,
                json!(""),
            ),
            field(
                "/request/query/unit",
                "Unit (optional)",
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
                "/request/query/language",
                "Language (optional)",
                Kind::Text,
                json!(""),
            ),
            field(
                "/request/services",
                "Chosen directory endpoint IDs (these services see your query)",
                Kind::TextList,
                json!([]),
            ),
        ],
        None,
    );
}

pub(super) fn details(p: &Rc<Panel>, w: &mut W, root: Node, route: Route) {
    let (caption, command) = match route {
        Route::Posts => ("Refresh My posts and services", "overview"),
        Route::Searches => ("Refresh search settings", "overview"),
        Route::Conversations => ("Refresh requests", "requests"),
        Route::Profile => ("Refresh public profile", "overview"),
        Route::Privacy => ("Refresh servers and services", "overview"),
        _ => return,
    };
    let result = w.signal(Value::Null);
    let panel = p.clone();
    let refresh =
        move |w: &mut W| super::submit(&panel, w, action(json!({"command":command})), result);
    if w.peek(p.busy) == Some(false) {
        refresh(w);
    }
    look::guarded_button(w, root, look::tr_text(caption), p.busy, refresh);
    if route == Route::Privacy {
        privacy(p, w, root);
    }
    let out = look::stack(w, root);
    let panel = p.clone();
    w.effect(move |w| {
        let data = w.get(result);
        if !data.is_null() {
            w.untrack(|w| super::answers::details(&panel, w, out, &route, &data));
        }
    });
}

pub(super) fn announce(p: &Rc<Panel>, w: &mut W, root: Node) {
    line(
        w,
        root,
        "Publish small Needs and Contributions, anonymously or with your Organ profile. Public copies may remain after withdrawal.",
    );
    line(
        w,
        root,
        "A signature proves control of a posting key; it does not verify a person's name, skills or claims. Anonymous posts still expose their text and network activity to selected services.",
    );
    form(
        p,
        w,
        root,
        "Prepare from a Need, Contribution or Transport",
        action(json!({"command":"prepare-from-record","source":""})),
        vec![field(
            "/request/source",
            "Existing Record reference",
            Kind::Text,
            json!(""),
        )],
        None,
    );

    compose(p, w, root, None, &json!({}));
}

fn privacy(p: &Rc<Panel>, w: &mut W, root: Node) {
    form(
        p,
        w,
        root,
        "Inspect a social server",
        action(json!({"command":"inspect-service","endpoint":""})),
        vec![field(
            "/request/endpoint",
            "Pinned server endpoint ID",
            Kind::Text,
            json!(""),
        )],
        None,
    );
    form(
        p,
        w,
        root,
        "Reset this device's live private messaging keys",
        action(json!({"command":"reset-private-sessions"})),
        vec![],
        Some(
            "Reset live private keys on this Cell? History and owner authority remain, but old encrypted queues are held and fresh messaging keys need owner authorization.",
        ),
    );
}

pub(super) fn compose(p: &Rc<Panel>, w: &mut W, parent: Node, record: Option<&str>, saved: &Value) {
    let mut draft = json!({"title":"","text":"","direction":"need","mode":"anonymous","alias":"","quantity":null,"unit":null,"concept":null,"language":"","area":"","availability":"","redistribute":false,"destinations":[],"lifetime_days":null});
    for (key, value) in saved.as_object().into_iter().flatten() {
        if key != "source" {
            draft[key] = value.clone();
        }
    }
    let mut fields = vec![
        field(
            "/request/draft/title",
            "Title",
            Kind::Text,
            draft["title"].clone(),
        ),
        field(
            "/request/draft/text",
            "Short announcement",
            Kind::Text,
            draft["text"].clone(),
        ),
        field(
            "/request/draft/direction",
            "What are you posting?",
            choices(&["need", "contribution"]),
            draft["direction"].clone(),
        ),
        field(
            "/request/draft/mode",
            "Public identity",
            choices(&["anonymous", "identified"]),
            draft["mode"].clone(),
        ),
        field(
            "/request/draft/alias",
            "Anonymous alias (optional; reuse links your posts)",
            Kind::Text,
            draft["alias"].clone(),
        ),
        field(
            "/request/draft/quantity",
            "Exact quantity (optional)",
            Kind::OptionalText,
            draft["quantity"].clone(),
        ),
        field(
            "/request/draft/unit",
            "Public unit label (if quantity supplied)",
            Kind::OptionalText,
            draft["unit"].clone(),
        ),
        field(
            "/request/draft/concept",
            "Public concept label (optional)",
            Kind::OptionalText,
            draft["concept"].clone(),
        ),
        field(
            "/request/draft/language",
            "Language",
            Kind::Text,
            draft["language"].clone(),
        ),
        field(
            "/request/draft/area",
            "Declared city/region (optional)",
            Kind::Text,
            draft["area"].clone(),
        ),
        field(
            "/request/draft/availability",
            "Availability (optional)",
            Kind::Text,
            draft["availability"].clone(),
        ),
        field(
            "/request/draft/redistribute",
            "Allow consenting contacts to spread this post",
            boolean(),
            draft["redistribute"].clone(),
        ),
        field(
            "/request/draft/destinations",
            "Chosen service endpoint IDs, separated by commas",
            Kind::TextList,
            draft["destinations"].clone(),
        ),
        field(
            "/request/draft/lifetime_days",
            "Announcement lifetime",
            Kind::Choice(vec![
                ("Seven days", Value::Null),
                ("One day", json!(1)),
                ("Three days", json!(3)),
            ]),
            draft["lifetime_days"].clone(),
        ),
    ];
    let transport = draft["transport"].clone();
    if transport.is_object() {
        line(
            w,
            parent,
            "Only the reviewed approximate areas and pickup window are public. Precise addresses and private Record links are omitted. Publishing does not agree a Transfer or start sharing.",
        );
        for (name, area) in [
            ("Origin", &transport["origin"]),
            ("Destination", &transport["destination"]),
        ] {
            let degrees = |key: &str| area[key].as_i64().unwrap_or_default() as f64 / 100_000.0;
            line(
                w,
                parent,
                &format!(
                    "{name}: {:.5}, {:.5}",
                    degrees("latitude_e5"),
                    degrees("longitude_e5")
                ),
            );
        }
        fields.extend([
            field(
                "/request/draft/transport/origin/radius_metres",
                "Public origin radius (metres, at least 1000)",
                Kind::Number,
                transport["origin"]["radius_metres"].clone(),
            ),
            field(
                "/request/draft/transport/destination/radius_metres",
                "Public destination radius (metres, at least 1000)",
                Kind::Number,
                transport["destination"]["radius_metres"].clone(),
            ),
            field(
                "/request/draft/transport/immediate",
                "Immediate request (ends after 15 minutes)",
                boolean(),
                transport["immediate"].clone(),
            ),
        ]);
        for (caption, key) in [
            ("Pickup starts", "window_start"),
            ("Pickup ends", "window_end"),
        ] {
            let time = transport[key]
                .as_i64()
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|t| t.to_rfc3339())
                .unwrap_or_default();
            line(w, parent, &format!("{caption}: {time}"));
        }
        let query = json!({"text":"","direction":draft["direction"],"transport":{"activity":transport["activity"],"origin":transport["origin"],"destination":transport["destination"],"window_start":transport["window_start"],"window_end":transport["window_end"]}});
        form(
            p,
            w,
            parent,
            "Find transport for these areas",
            action(json!({"command":"search","query":query,"services":[]})),
            vec![
                field(
                    "/request/query/direction",
                    "Need or offer",
                    choices(&["need", "contribution"]),
                    draft["direction"].clone(),
                ),
                field(
                    "/request/query/transport/activity",
                    "Transport activity",
                    choices(&["ride", "delivery"]),
                    transport["activity"].clone(),
                ),
                field(
                    "/request/query/transport/origin/radius_metres",
                    "Search origin radius (metres)",
                    Kind::Number,
                    transport["origin"]["radius_metres"].clone(),
                ),
                field(
                    "/request/query/transport/destination/radius_metres",
                    "Search destination radius (metres)",
                    Kind::Number,
                    transport["destination"]["radius_metres"].clone(),
                ),
                field(
                    "/request/query/transport/window_start",
                    "After (date, time, timezone; optional)",
                    Kind::DateTime,
                    transport["window_start"].clone(),
                ),
                field(
                    "/request/query/transport/window_end",
                    "Before (date, time, timezone; optional)",
                    Kind::DateTime,
                    transport["window_end"].clone(),
                ),
                field(
                    "/request/services",
                    "Optional directory endpoints",
                    Kind::TextList,
                    json!([]),
                ),
            ],
            None,
        );
    }
    let payload = action(
        json!({"command":"save-draft","record":record,"source":saved.get("source").cloned().unwrap_or(Value::Null),"draft":draft}),
    );
    form(
        p,
        w,
        parent,
        "Save announcement draft",
        payload,
        fields,
        None,
    );
}

pub(super) fn profile(p: &Rc<Panel>, w: &mut W, parent: Node, saved: &Value) {
    if saved["editor"]["rotation_pending"] == true {
        line(
            w,
            parent,
            "Device membership changed. The owner device must replace the public editing authority; its publication worker will queue that change when available.",
        );
    }
    let can_edit = saved["editor"]["can_edit"] != false;
    line(
        w,
        parent,
        "One public profile for this Organ. Authorized saves sync to your devices and queue updates to the hosts you choose.",
    );
    let fields = [&saved["editor"]["fields"], &saved["published"]["fields"]]
        .into_iter()
        .find(|fields| fields.is_object())
        .cloned()
        .unwrap_or_else(|| json!({"name":"","description":"","area":"","contact":"","avatar":null,"banner":null,"claims":[]}));
    let image = w.signal(String::new());
    let container = look::stack(w, parent);
    gated(
        p,
        w,
        container,
        "Prepare public profile image",
        action(json!({"command":"import-profile-image","path":""})),
        vec![F(
            "/request/path",
            String::new(),
            Kind::Hidden(image),
            Value::Null,
        )],
        None,
        can_edit,
    );
    if can_edit {
        picker(
            w,
            container,
            "Choose image…",
            p.item,
            FileMode::Read,
            FileScope::File,
            move |w, grant, _| w.set(image, grant.to_owned()),
        );
    } else {
        let n = look::button(w, container, "Choose image…", |_| {});
        w.semantics(
            n,
            Semantics {
                role: Role::Button,
                name: Some("Choose image…".into()),
                disabled: true,
                ..Default::default()
            },
        );
    }
    for draft in rows(&saved["editor"], "pending_drafts") {
        line(
            w,
            parent,
            "Profile changes and selected prepared images sync between your devices, waiting for owner authorization. The owner rechecks this editor's current permission before publishing.",
        );
        if let Some(error) = draft["error"].as_str() {
            line(w, parent, error);
        }
    }
    if !can_edit {
        line(
            w,
            parent,
            "Profile viewing only: this device or your login lacks editing authority. Refresh device membership or ask an authorized editor.",
        );
    }
    line(
        w,
        parent,
        "Images are resized to at most 128 KiB each and stripped of source metadata. Preparing an image does not publish it: add its resulting hash below, or clear a hash to remove that image. Selected prepared images travel with an offline draft through Own sync so the owner can publish them.",
    );
    let mut heads = Vec::new();
    if let Some(map) = saved.as_object() {
        let children: std::collections::HashSet<&str> = map
            .iter()
            .filter(|(k, _)| k.starts_with("revision_"))
            .flat_map(|(_, doc)| rows(doc, "parents").iter().filter_map(Value::as_str))
            .collect();
        heads = map
            .keys()
            .filter_map(|k| k.strip_prefix("revision_"))
            .filter(|k| !children.contains(k))
            .map(str::to_owned)
            .collect();
    }
    heads.sort();
    if heads.len() > 8 {
        line(
            w,
            parent,
            "More than eight profile branches remain. Each save resolves one group; refresh and save again until all branches converge.",
        );
        heads.truncate(8);
    }
    if heads.len() > 1 {
        line(
            w,
            parent,
            "Concurrent profile edits need resolution. Saving the selected fields resolves the listed branches.",
        );
        for conflict in rows(&saved["editor"], "conflicts") {
            line(
                w,
                parent,
                &format!(
                    "Choose {}: {}",
                    conflict["field"].as_str().unwrap_or("field"),
                    conflict["values"]
                ),
            );
        }
    }
    let destinations = saved["destinations"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let claims = w.signal(json!(rows(&fields, "claims")));
    gated(
        p,
        w,
        parent,
        "Save shared public profile",
        action(
            json!({"command":"save-profile","fields":fields,"parents":heads,"destinations":destinations}),
        ),
        vec![
            F(
                "/request/fields/claims",
                String::new(),
                Kind::Value(claims),
                Value::Null,
            ),
            field(
                "/request/fields/name",
                "Public display name",
                Kind::Text,
                fields["name"].clone(),
            ),
            field(
                "/request/fields/description",
                "Public description",
                Kind::Text,
                fields["description"].clone(),
            ),
            field(
                "/request/fields/area",
                "Declared city/region (optional)",
                Kind::Text,
                fields["area"].clone(),
            ),
            field(
                "/request/fields/contact",
                "Public contact route (optional)",
                Kind::Text,
                fields["contact"].clone(),
            ),
            field(
                "/request/fields/avatar",
                "Prepared avatar hash (optional)",
                Kind::OptionalText,
                fields["avatar"].clone(),
            ),
            field(
                "/request/fields/banner",
                "Prepared banner hash (optional)",
                Kind::OptionalText,
                fields["banner"].clone(),
            ),
            field(
                "/request/destinations",
                "Chosen profile host endpoint IDs, separated by commas",
                Kind::TextList,
                json!(destinations),
            ),
        ],
        Some(
            "Review these public profile fields and selected hosts before saving the signed update.",
        ),
        can_edit,
    );
    if can_edit
        && let Some(organ) = saved["editor"]["organ"]
            .as_str()
            .or_else(|| saved["published"]["authority"]["organ"].as_str())
    {
        claims_editor(p, w, parent, claims, organ);
    }
    form(
        p,
        w,
        parent,
        "Reload public profile",
        action(json!({"command":"overview"})),
        vec![],
        None,
    );
    if !saved["published"].is_null() {
        gated(
            p,
            w,
            parent,
            "Change public editing authority",
            action(json!({"command":"rotate-profile-authority"})),
            vec![],
            Some(
                "Change the public editing key on the owner device? Save your profile afterwards. Existing identified posts can be withdrawn and replaced. Hosts receive the revocation when online; earlier authority expires within seven days. Your anonymous posts keep their separate identities.",
            ),
            can_edit && saved["editor"]["can_rotate"] != false,
        );
        line(
            w,
            parent,
            &format!(
                "Current profile state: {}",
                saved["published"]["state"].as_str().unwrap_or("saved")
            ),
        );
        gated(
            p,
            w,
            parent,
            "Withdraw public profile from its hosts",
            action(json!({"command":"withdraw-profile","parents":heads})),
            vec![],
            Some(
                "End hosting for this public profile? Previously copied profiles may remain elsewhere.",
            ),
            can_edit,
        );
    }
}

fn claims_editor(p: &Rc<Panel>, w: &mut W, parent: Node, claims: Signal<Value>, organ: &str) {
    let body = look::stack(w, parent);
    w.effect(move |w| {
        let chosen = w.get(claims);
        w.untrack(|w| {
            line(w, body, "Up to four public snapshots. Remove one before selecting another when the profile is full; total profile size is checked before publication.");
            for (index, claim) in chosen.as_array().into_iter().flatten().enumerate() {
                if claim["statement"].is_object() {
                    line(w, body, &super::answers::claim_caption(claim));
                    button(w, body, "Remove claim from profile draft", move |w| {
                        let mut now = w.peek(claims).unwrap_or_default();
                        if let Some(list) = now.as_array_mut().filter(|l| index < l.len()) {
                            list.remove(index);
                            w.set(claims, now);
                        }
                    });
                }
            }
        });
    });
    let listing = w.signal(Value::Null);
    let subject = organ.to_owned();
    let panel = p.clone();
    button(
        w,
        parent,
        "Choose retained public claim snapshots",
        move |w| {
            panel.call(
                w,
                Request::Organ(Command::Claims {
                    subject: subject.clone(),
                    before: None,
                }),
                move |w, v| w.set(listing, v.clone()),
            );
        },
    );
    let choices = look::stack(w, parent);
    let (panel, subject) = (p.clone(), organ.to_owned());
    w.effect(move |w| {
        let list = w.get(listing);
        w.untrack(|w| {
            for entry in rows(&list, "claims") {
                let doc = entry["document"].clone();
                line(w, choices, &super::answers::claim_caption(&doc));
                button(
                    w,
                    choices,
                    "Select this public snapshot for profile review",
                    move |w| {
                        let mut now = w.peek(claims).unwrap_or_default();
                        if !now.is_array() {
                            now = json!([]);
                        }
                        if let Some(list) = now.as_array_mut() {
                            let series = |c: &Value| {
                                (
                                    c["statement"]["issuer"].clone(),
                                    c["statement"]["claim"].clone(),
                                )
                            };
                            list.retain(|c| series(c) != series(&doc));
                            if list.len() < 4 {
                                list.push(doc.clone());
                            }
                        }
                        w.set(claims, now);
                    },
                );
            }
            if let Some(before) = list["next"].as_str() {
                let (panel, subject, before) = (panel.clone(), subject.clone(), before.to_owned());
                button(w, choices, "More retained claim snapshots", move |w| {
                    panel.call(
                        w,
                        Request::Organ(Command::Claims {
                            subject: subject.clone(),
                            before: Some(before.clone()),
                        }),
                        move |w, v| w.set(listing, v.clone()),
                    );
                });
            }
        });
    });
    line(
        w,
        parent,
        "Choose signed public claims about this Organ. Selection only changes this draft; review and save the profile to publish. Snapshots retain their original revision and expiry and do not update automatically with a recipe.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organ::testing::double;

    fn choose_image(can_edit: bool) -> (lince_content::harness::StageDouble, bool) {
        let d = double(move |w, item, root| {
            let p = Panel::new(w, item, Page::Organs);
            profile(&p, w, root, &json!({"editor":{"can_edit":can_edit}}));
        });
        let b = d
            .find(Role::Button, "Choose image…")
            .expect("Choose image…");
        let disabled = d.c.w.rows.semantics.get(&b).is_some_and(|s| s.disabled);
        (d, disabled)
    }

    #[test]
    fn choose_image_is_greyed_with_its_form_where_the_profile_cannot_be_edited() {
        let (mut d, disabled) = choose_image(false);
        assert!(disabled, "announced as unavailable");
        d.click(Role::Button, "Choose image…").unwrap();
        d.pump();
        assert!(
            d.c.w
                .ext::<crate::Pickers>()
                .is_none_or(|p| p.0.borrow().is_empty()),
            "no file is asked for"
        );
        let (_d, disabled) = choose_image(true);
        assert!(!disabled, "an editable profile's picker is offered");
    }
}
