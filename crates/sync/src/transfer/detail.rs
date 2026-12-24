//! The chosen transfer's detail, as the old `transfer_castle/detail.rs`: "Back" and its 21 px
//! title with the actions on its terms; the audience and automation; the locations; the facts
//! (13 px "Label: value"); the sections on the canvas colour, each opened or closed with "+" / "−"
//! (Changes to my Records, Agreement, Invitations, Promises, Occurrences, Social delivery,
//! Negotiation, the transfer tree, then the evidence); the blockers. The old receipt reviews lead
//! the detail while a Person acts.
use super::*;
use model::FieldKind;

/// A section on the canvas colour, padding 10, opened by its "+ label" (the old `section`):
/// the block while it is open.
fn section(c: &Ctx, w: &mut W, parent: Node, key: &str, label: &str, open: bool) -> Option<Node> {
    let expanded = w.untrack(|w| w.get(c.expanded)).iter().any(|k| k == key) != open;
    let block = w.node(
        parent,
        NodeKind::Box,
        look::column_layout()
            .gap(look::COLUMN_GAP)
            .pad(look::PANEL_PAD),
        Visual {
            fill: lince_controls::theme::token(lince_controls::theme::Token::CanvasBackground),
            ..Visual::NONE
        },
    );
    let (keys, key) = (c.expanded, key.to_owned());
    button(
        w,
        block,
        &format!("{} {label}", if expanded { "−" } else { "+" }),
        move |w| {
            let mut all = w.peek(keys).unwrap_or_default();
            if let Some(i) = all.iter().position(|k| *k == key) {
                all.remove(i);
            } else {
                all.push(key.clone());
            }
            w.set(keys, all);
        },
    );
    expanded.then_some(block)
}
/// A closed section of evidence, its value summarised (the old `evidence`).
pub(super) fn evidence(c: &Ctx, w: &mut W, parent: Node, key: &str, label: &str, v: &Value) {
    if !v.is_null()
        && let Some(block) = section(c, w, parent, key, label, false)
    {
        review(w, block, v, 0);
    }
}
fn fact(w: &mut W, p: Node, label: &str, v: &str) {
    if !v.is_empty() {
        look::paragraph(w, p, look::SMALL, look::INK, &format!("{label}: {v}"));
    }
}
fn line(w: &mut W, p: Node, size: f32, s: &str) {
    look::paragraph(w, p, size, look::INK, s);
}
fn blockers(c: &Ctx, w: &mut W, p: Node, key: &str, subject: &Value) {
    evidence(
        c,
        w,
        p,
        &format!("blockers-{key}"),
        "Availability and blockers",
        &subject["blocking_reasons"],
    );
}
/// A value as the old summary: a key with a nested value at 14 px, then its parts; a key and its
/// value at 12 px; the first 150 entries of a list.
pub(super) fn review(w: &mut W, p: Node, v: &Value, depth: usize) {
    fn entry(w: &mut W, p: Node, key: &str, v: &Value, depth: usize) {
        if v.is_null() || v.as_array().is_some_and(Vec::is_empty) {
            return;
        }
        match v {
            Value::Object(_) | Value::Array(_) => {
                line(w, p, 14., &model::human(key));
                review(w, p, v, depth + 1);
            }
            _ => line(
                w,
                p,
                SMALL,
                &format!("{}: {}", model::human(key), model::display(v)),
            ),
        }
    }
    if depth > 6 {
        return line(w, p, SMALL, &model::display(v));
    }
    match v {
        Value::Object(o) => {
            for (k, v) in o {
                entry(w, p, k, v, depth);
            }
        }
        Value::Array(list) => {
            if list.len() > 150 {
                line(
                    w,
                    p,
                    SMALL,
                    &format!(
                        "Showing the first 150 of {} entries in this summary. The complete artifact remains unchanged.",
                        list.len()
                    ),
                );
            }
            for (i, v) in list.iter().enumerate().take(150) {
                if v.is_object() {
                    line(w, p, SMALL, &(i + 1).to_string());
                }
                review(w, p, v, depth + 1);
            }
        }
        _ => line(w, p, SMALL, &model::display(v)),
    }
}
/// The same summary of some keys of an object (the old `Summary::object`).
pub(super) fn review_object<'a>(
    w: &mut W,
    p: Node,
    entries: impl IntoIterator<Item = (&'a str, &'a Value)>,
) {
    for (k, v) in entries {
        review(w, p, &json!({k:v}), 0);
    }
}
/// Opens a Record in the Program (Insight's "open-record-uid"), as the old "Open record".
fn open_record(p: &Rc<Panel>, w: &mut W, uid: &str) {
    let scope = w
        .items
        .get(&p.item)
        .and_then(|i| i.scope)
        .unwrap_or_else(|| w.rt.root());
    let name = w.rt.event_name("open-record-uid");
    w.emit(scope, name, Rc::new(Arc::<str>::from(uid)));
}
fn base(c: &Ctx, w: &mut W, t: &Value, action: &str) -> Value {
    let who = c.person(w);
    model::actions::action_base(t, action, &who)
}
/// A button opening `form` where `subject` grants `cap` (the old `offer`).
fn offer(c: &Ctx, w: &mut W, p: Node, subject: &Value, cap: &str, form: Form) {
    if model::capability(subject, cap) {
        let (c, title) = (c.clone(), form.title.clone());
        button(w, p, &title, move |w| c.open(w, form.clone()));
    }
}
fn open_button(c: &Ctx, w: &mut W, p: Node, label: &str, form: Form) {
    let c = c.clone();
    button(w, p, label, move |w| c.open(w, form.clone()));
}
fn field(form: &mut Form, path: &str, label: &str, kind: FieldKind) {
    if form.data.pointer(path).is_none() {
        form.data[path.trim_start_matches('/')] = Value::Null;
    }
    form.field(path, label, kind);
}
fn choice(values: &[&str]) -> FieldKind {
    FieldKind::Choice(values.iter().map(|v| (*v).to_owned()).collect())
}
fn select(c: &Ctx, w: &mut W, p: Node, label: &str, uid: String) {
    let s = c.selected;
    button(w, p, label, move |w| w.set(s, uid.clone()));
}
/// A Program form for this transfer, opened as it came (an outcome, a receipt's sharing).
fn offered_button(c: &Ctx, w: &mut W, p: Node, f: &Value) {
    let (c, f, title) = (c.clone(), f.clone(), string(f, "title").to_owned());
    button(w, p, &title, move |w| {
        if w.peek(c.form).is_some_and(|v| !v.is_null()) {
            return c.say(w, "Save or cancel the open form first");
        }
        w.set(c.viewer, None);
        w.set(c.form, f.clone());
    });
}
fn party_form(title: &str, action: Value, t: &Value) -> Form {
    let mut form = Form::action(title, action);
    form.review = json!({
        "Recorded parties":t.pointer("/revision_evidence/current/terms/parties"),
        "Optional public-history terms":t.pointer("/revision_evidence/current/terms/transfer/public_history"),
        "Association":"These Person and Organ associations are fixed in this signed revision. A changed association requires new terms before advancing agreement. This alone does not prove authority to represent an Organ.",
    });
    form
}

/// The old receipt reviews (`receipts::render`) while a Person acts: "Receipt publication
/// reviews", "Open receipt Message…", then the identity, inbox, participation, Records, device and
/// import controls; the Program prepares their forms.
pub(super) fn receipts(c: &Ctx, w: &mut W, parent: Node) {
    let who = c.person(w);
    if who.is_empty() {
        return;
    }
    line(w, parent, DETAIL, "Receipt publication reviews");
    let ask = |c: &Ctx, w: &mut W, p: Node, label: &str, index: usize| {
        let c = c.clone();
        button(w, p, label, move |w| {
            let person = c.person(w);
            let c2 = c.clone();
            c.panel.call(
                w,
                Request::Transfer(Command::ResultForms {
                    person,
                    result: Value::Null,
                }),
                move |w, v| {
                    if let Some(f) = v.get(index) {
                        w.set(c2.viewer, None);
                        w.set(c2.form, f.clone());
                    }
                },
            );
        });
    };
    ask(c, w, parent, "Open receipt Message…", 2);
    let controls = look::wrap_row(w, parent);
    for (label, index) in [
        ("Person signing keys…", 0),
        ("Compare Person key…", 1),
        ("Receipt inbox", 3),
        ("Approve original participation…", 4),
        ("My receipt Records", 5),
        ("Authorize this device", 6),
    ] {
        ask(c, w, controls, label, index);
    }
    let panel = c.panel.clone();
    let form = c.form;
    let p = c.clone();
    picker(
        w,
        controls,
        "Import receipt file…",
        panel.item,
        FileMode::Read,
        FileScope::File,
        move |w, g, _| {
            let who = p.person(w);
            panel.call(
                w,
                Request::Transfer(Command::ReceiptRead {
                    source: g.into(),
                    person: who,
                }),
                move |w, v| w.set(form, v.clone()),
            );
        },
    );
    let c2 = c.clone();
    w.effect(move |w| {
        let v = w.get(c2.outcome);
        if v.is_null() {
            return;
        }
        let c = c2.clone();
        w.untrack(|w| {
            let receipt = &v["receipt"];
            if let (Some(record), Some(document)) =
                (receipt["record"].as_str(), receipt.get("document"))
            {
                let uid = record.to_owned();
                let review = document.clone();
                let version = receipt["historical"]
                    .as_bool()
                    .filter(|on| *on)
                    .and_then(|_| receipt["version"].as_u64());
                let p = c.clone();
                picker(
                    w,
                    parent,
                    "Export receipt file…",
                    c.panel.item,
                    FileMode::Create,
                    FileScope::File,
                    move |w, g, _| {
                        let who = p.person(w);
                        p.panel.send(
                            w,
                            Request::Transfer(Command::ReceiptSave {
                                source: g.into(),
                                person: who,
                                record: uid.clone(),
                                version,
                                review: review.clone(),
                            }),
                        );
                    },
                );
            }
        });
    });
}

pub(super) fn render(c: &Ctx, w: &mut W, parent: Node, t: &Value, data: &Value) {
    let who = c.person(w);
    let uid = model::text(t, "uid");
    let heading = look::wrap_row(w, parent);
    select(c, w, heading, "Back", String::new());
    look::label(w, heading, 21., look::INK, &model::title(t));
    super::super::transfer_policy::mount(&c.panel, w, parent, t, c.person);
    for f in model::transport::journey_forms(t, &who) {
        open_button(c, w, parent, &f.title.clone(), f);
    }
    let expand = toggle(w, parent, "Journey location controls", false);
    let record = model::transport::sharing_record(t, &who);
    let (p, transfer_uid, person) = (c.panel.clone(), uid.clone(), who.clone());
    w.effect(move |w| {
        if w.get(expand) {
            super::super::location::record_panel(&p, w, parent, &record, &person, &transfer_uid);
        }
    });
    let mut records: Vec<String> = std::iter::once(uid.clone()).collect();
    for promise in rows(t, "promises") {
        for key in ["origin", "destination"] {
            if let Some(r) = promise["transport"][key].as_str() {
                records.push(r.to_owned());
            }
        }
        if let Some(r) = promise["record"].as_str() {
            records.push(r.to_owned());
        }
    }
    for party in rows(t, "parties") {
        if let Some(a) = party["actor"].as_str() {
            records.push(a.to_owned());
        }
    }
    let actor = who.clone();
    button(w, parent, "Map transfer locations", move |w| {
        if let Some(h) = w.ext::<lince_component_hosts::OpenMap>() {
            (h.0)(
                w,
                lince_component_hosts::MapTarget {
                    records: records.clone(),
                    person: actor.clone(),
                    authority: None,
                    invitation: None,
                },
            );
        }
    });
    if let Some(cell) = t["writing_cell_name"]
        .as_str()
        .or(t["writing_cell"].as_str())
    {
        line(
            w,
            parent,
            look::SMALL,
            &format!("Open Cell {cell} to change this Transfer. You can simulate it here."),
        );
    }
    if model::capability(&data["context"], "create") {
        open_button(c, w, heading, "Use this outcome", model::observer(&who, t));
        open_button(
            c,
            w,
            heading,
            "Propose another solution",
            model::workflows::alternative(&who, t),
        );
        if model::capability(t, "edit_terms") {
            open_button(
                c,
                w,
                heading,
                "Create a smaller linked Need",
                model::workflows::smaller_need(&who, t),
            );
        }
    }
    if model::capability(t, "edit_terms") || model::capability(t, "adopt_terms") {
        open_button(c, w, heading, "Edit terms", model::edit(t, false, &who));
    }
    if model::capability(t, "edit_terms") && t["visibility"] == "hidden" {
        let mut form = Form::action(
            "Discard unused draft",
            base(c, w, t, "discard-transfer-draft"),
        );
        form.review = json!({"operation":"Discard this unpublished, unaddressed draft. Signed history is retained; eligibility and revision are checked again when applying."});
        open_button(c, w, heading, "Discard unused draft", form);
    }
    if model::capability(t, "counteroffer") {
        open_button(c, w, heading, "Counteroffer", model::edit(t, true, &who));
    }
    if model::capability(t, "edit_terms") {
        disclosure(c, w, parent, t, false);
    }
    fact(w, parent, "Status", &model::human(&model::status(t)));
    for (key, label) in [
        ("revision", "Revision"),
        ("visibility", "Visibility"),
        ("agreement_type", "Agreement"),
        ("settlement", "Settlement"),
        ("reserve_default", "Default reserve"),
    ] {
        fact(w, parent, label, &model::human(&model::text(t, key)));
    }
    fact(
        w,
        parent,
        "Confirmation",
        if t["require_confirmation"] == true {
            "Delivery and receipt"
        } else {
            "Not required"
        },
    );
    applications(c, w, parent, t);
    agreement(c, w, parent, t, data);
    invitations(c, w, parent, t);
    promises(c, w, parent, t);
    occurrences(c, w, parent, t);
    if t["agreement_type"] == "dependency" {
        line(
            w,
            parent,
            look::SMALL,
            "Agreement follows the required outcomes. Your agreement level does not decide their result.",
        );
        if t["observed_fulfilment"].is_object() {
            line(
                w,
                parent,
                look::BODY,
                if t["observed_fulfilment"]["fulfilled"] == true {
                    "Commitment fulfilled by the observed outcome"
                } else {
                    "Waiting for the observed outcome"
                },
            );
        }
        for d in rows(t, "dependencies") {
            let state = model::text(d, "actual_state");
            line(
                w,
                parent,
                look::SMALL,
                &format!(
                    "Requires {} · {}",
                    model::text(d, "required_state"),
                    if state.is_empty() {
                        "Unavailable"
                    } else {
                        &state
                    }
                ),
            );
            let reason = model::text(d, "blocking_reason");
            if !reason.is_empty() {
                line(w, parent, look::SMALL, &model::human(&reason));
            }
            if d["blocking_reason"] == "upstream_evidence_stale" {
                line(
                    w,
                    parent,
                    look::SMALL,
                    "Refresh the source Transfer to check its current outcome",
                );
            }
            if d["upstream_kind"] == "transfer" {
                let up = model::text(d, "upstream");
                if rows(data, "transfers")
                    .iter()
                    .any(|r| r["uid"] == up.as_str())
                {
                    select(c, w, parent, "Open required Transfer", up);
                }
            }
        }
    }
    delivery(c, w, parent, t);
    negotiation(c, w, parent, t);
    hierarchy(c, w, parent, t, data);
    for (key, label) in [
        ("dependencies", "Required outcomes and evidence"),
        ("observed_fulfilment", "Observed fulfilment"),
        ("balance_detail", "Balance by concept"),
        ("balance", "Balance"),
        ("settlement_progress", "Settlement progress"),
        ("timeline", "Timeline and proof"),
        ("revision_evidence", "Signed revisions and changed terms"),
        ("proof", "Current proof"),
        ("confirmations", "Confirmation evidence"),
        ("visibility_projection", "Recipients and disclosure"),
        ("correction_lineage", "Corrections and lineage"),
        ("first_completes_evidence", "Source group completion"),
    ] {
        evidence(c, w, parent, key, label, &t[key]);
    }
    blockers(c, w, parent, "transfer", t);
}

/// "Field preview for people allowed to open this Transfer": "View as public", "View as …" and
/// the chosen view's fields (the old `Disclosure`).
pub(super) fn disclosure(c: &Ctx, w: &mut W, parent: Node, data: &Value, draft: bool) {
    let mut people: std::collections::BTreeSet<String> = if draft {
        std::iter::once(model::text(data, "creator"))
            .chain(rows(data, "invitees").iter().map(model::display))
            .collect()
    } else {
        rows(data, "parties")
            .iter()
            .map(|p| model::text(p, "actor"))
            .collect()
    };
    people.retain(|p| !p.is_empty());
    line(
        w,
        parent,
        look::SMALL,
        "Field preview for people allowed to open this Transfer",
    );
    let controls = look::wrap_row(w, parent);
    let viewer = c.viewer;
    button(w, controls, "View as public", move |w| {
        w.set(viewer, Some(None))
    });
    for person in people {
        let p = person.clone();
        button(w, controls, &format!("View as {person}"), move |w| {
            w.set(viewer, Some(Some(p.clone())))
        });
    }
    if let Some(v) = w.untrack(|w| w.get(viewer)) {
        review(
            w,
            parent,
            &model::disclosure_preview(data, v.as_deref(), draft),
            0,
        );
    }
}

fn projected_actions(c: &Ctx, w: &mut W, p: Node, subject: &Value) {
    let Some(payloads) = subject["action_payloads"].as_object() else {
        return;
    };
    for (cap, action) in payloads {
        if !action.is_object() {
            continue;
        }
        let label = match cap.as_str() {
            "apply_cancellation" => "Complete agreed cancellation".to_owned(),
            "set_stock_limit" => "Prevent spending reserved stock".to_owned(),
            "remove_stock_limit" => "Remove stock limit".to_owned(),
            "set_private_policy" => "Choose the Needs this outcome meets".to_owned(),
            "compensate" => "Correct my Record changes".to_owned(),
            "apply" => "Review my Record changes".to_owned(),
            _ => model::human(cap),
        };
        let mut form = Form::action(&label, action.clone());
        if cap == "apply" {
            form.review = subject["private_preview"]["effects"].clone();
        }
        let fields: Vec<(&str, &str, FieldKind)> = match cap.as_str() {
            "configure_recipient" => vec![
                (
                    "/recipient_person",
                    "Recipient Person",
                    FieldKind::Reference("person".into()),
                ),
                (
                    "/recipient_organ",
                    "Recipient Organ",
                    FieldKind::Reference("organ".into()),
                ),
                ("/mode", "Delivery mode", choice(&["hosted", "replicated"])),
            ],
            "set_mode" => vec![("/mode", "Delivery mode", choice(&["hosted", "replicated"]))],
            "designate_executor" => vec![(
                "/cell_uid",
                "Executor Cell",
                FieldKind::Reference("cell".into()),
            )],
            "apply" if !form.review.is_array() => vec![(
                "/local_record",
                "My Record to update",
                FieldKind::Reference("record".into()),
            )],
            _ => Vec::new(),
        };
        for (path, label, kind) in fields {
            field(&mut form, path, label, kind);
        }
        offer(c, w, p, subject, cap, form);
    }
}

fn applications(c: &Ctx, w: &mut W, parent: Node, t: &Value) {
    if rows(t, "private_applications").is_empty() {
        return;
    }
    let Some(block) = section(
        c,
        w,
        parent,
        "private_applications",
        "Changes to my Records",
        true,
    ) else {
        return;
    };
    for app in rows(t, "private_applications") {
        fact(
            w,
            block,
            "Agreed amount",
            &model::text(app, "agreed_amount"),
        );
        for e in rows(&app["action_payloads"]["set_private_policy"], "effects") {
            fact(w, block, "My Record or Need", &model::text(e, "record"));
            fact(w, block, "How it changes", &model::text(e, "mode"));
            fact(w, block, "Formula", &model::text(e, "formula"));
        }
        if rows(app, "balances").len() > 1 {
            review(w, block, &app["balances"], 0);
        }
        if app["stock_limit"]["current"].is_object() {
            fact(
                w,
                block,
                "Hard stock limit",
                "Reserved stock is protected on the writing Cell",
            );
            fact(
                w,
                block,
                "Minimum surplus",
                &model::text(&app["stock_limit"]["current"]["minimum"], "value"),
            );
        }
        let balance = &app["balance"];
        if balance.is_object() {
            for (key, label) in [
                ("actual", "Actual"),
                ("available", "Available now"),
                ("reserved", "Reserved"),
                ("surplus", "Surplus"),
                ("can_offer", "Can offer now"),
            ] {
                fact(w, block, label, &model::text(&balance[key], "value"));
            }
            for reason in rows(balance, "incomplete") {
                fact(
                    w,
                    block,
                    "Balance incomplete",
                    reason.as_str().unwrap_or_default(),
                );
            }
            for commitment in rows(balance, "commitments") {
                select(
                    c,
                    w,
                    block,
                    &format!(
                        "{} remaining · {}",
                        model::text(&commitment["canonical_remaining"], "value"),
                        model::text(commitment, "title")
                    ),
                    model::text(commitment, "transfer"),
                );
            }
            let mut scenario = balance.clone();
            scenario["selected_transfer"] = t["uid"].clone();
            button(
                w,
                block,
                "Simulate remaining changes and future dates",
                move |w| {
                    if let Some(h) = w.ext::<lince_component_hosts::TransferSimulation>() {
                        (h.0)(
                            w,
                            lince_component_hosts::TransferSimulationRequest::Balance(
                                scenario.clone(),
                            ),
                        );
                    }
                },
            );
        }
        projected_actions(c, w, block, app);
    }
}

fn agreement(c: &Ctx, w: &mut W, parent: Node, t: &Value, data: &Value) {
    let Some(block) = section(c, w, parent, "agreement", "Agreement", true) else {
        return;
    };
    review(w, block, &t["agreement"], 0);
    let who = c.person(w);
    let uid = model::text(t, "uid");
    for f in w.untrack(|w| w.get(c.offered)).iter().filter(|f| {
        f["data"]["request"]["kind"] == "prepare_participation"
            && f["data"]["request"]["party"].is_null()
    }) {
        offered_button(c, w, block, f);
    }
    for party in rows(t, "parties") {
        if let Some(actor) = party["actor"].as_str() {
            let opening = lince_trust::Opening::Subject {
                organ: false,
                uid: actor.into(),
            };
            button(
                w,
                block,
                "Inspect permitted Transfer experience",
                move |w| open_trust_for(w, &opening),
            );
        }
        fact(
            w,
            block,
            &model::text(party, "actor_head"),
            &model::text(party, "level_label"),
        );
        let controls = look::wrap_row(w, block);
        let party_uid = party["uid"].clone();
        for f in w.untrack(|w| w.get(c.offered)).iter().filter(|f| {
            f["data"]["request"]["kind"] == "prepare_participation"
                && f["data"]["request"]["party"] == party_uid
        }) {
            offered_button(c, w, controls, f);
        }
        let level = party["level"].as_u64().unwrap_or(0);
        for (cap, label, target) in [
            ("review", "Checked · ready to agree", 1),
            ("commit", "Agree", 2),
            ("agreement_back", "Step back", level.saturating_sub(1)),
        ] {
            let mut action = model::actions::action_base(t, "set-transfer-agreement-level", &who);
            action["person"] = party["actor"].clone();
            action["level"] = json!(target);
            let mut form = party_form(label, action, t);
            form.transfer = Some(uid.clone());
            form.revision = t["revision"].as_u64();
            offer(c, w, controls, party, cap, form);
        }
        blockers(c, w, block, &model::text(party, "uid"), party);
    }
    review(w, block, &t["readiness"], 0);
    let matching = model::matching::form(t, &who, rows(data, "transfers"), &data["context"]);
    open_button(c, w, block, "Find suppliers for this Need", matching);
}

fn invitations(c: &Ctx, w: &mut W, parent: Node, t: &Value) {
    let Some(block) = section(
        c,
        w,
        parent,
        "invitations",
        &format!("Invitations ({})", rows(t, "invitations").len()),
        true,
    ) else {
        return;
    };
    for inv in rows(t, "invitations") {
        fact(
            w,
            block,
            &model::text(inv, "addressed_person_head"),
            &model::text(inv, "status"),
        );
        fact(w, block, "Expires", &model::text(inv, "expires_at"));
        let controls = look::wrap_row(w, block);
        for (cap, label, verb) in [
            ("accept", "Accept", "accept-transfer-invitation"),
            ("reject", "Reject", "reject-transfer-invitation"),
            ("withdraw", "Withdraw", "withdraw-transfer-invitation"),
            ("reopen", "Reopen", "reopen-transfer-invitation"),
        ] {
            let mut action = base(c, w, t, verb);
            action["invitation"] = inv["uid"].clone();
            if matches!(cap, "accept" | "reject") {
                action["person"] = inv["addressed_person"].clone();
            }
            let mut form = Form::action(label, action);
            if cap == "reopen" {
                field(
                    &mut form,
                    "/expires_at",
                    "New expiry (date, time, timezone)",
                    FieldKind::Optional,
                );
            }
            offer(c, w, controls, inv, cap, form);
        }
        evidence(
            c,
            w,
            block,
            &format!("invitation-{}", model::text(inv, "uid")),
            "Invitation history",
            &inv["attempts"],
        );
        blockers(c, w, block, &model::text(inv, "uid"), inv);
    }
    let mut form = Form::action(
        "Invite a Person",
        base(c, w, t, "address-transfer-invitation"),
    );
    form.data["person"] = Value::Null;
    field(
        &mut form,
        "/person",
        "Invited Person",
        FieldKind::Reference("person".into()),
    );
    field(
        &mut form,
        "/expires_at",
        "Expiry (optional date, time, timezone)",
        FieldKind::Optional,
    );
    offer(c, w, block, t, "address_invitation", form);
}

fn promises(c: &Ctx, w: &mut W, parent: Node, t: &Value) {
    let Some(block) = section(
        c,
        w,
        parent,
        "promises",
        &format!("Promises ({})", rows(t, "promises").len()),
        true,
    ) else {
        return;
    };
    let acting = c.person(w);
    let uid = model::text(t, "uid");
    for promise in rows(t, "promises") {
        let puid = model::text(promise, "uid");
        if promise["giver"] == acting.as_str() || promise["receiver"] == acting.as_str() {
            let (row, p, who) = (t.clone(), puid.clone(), acting.clone());
            button(w, block, "Simulate this item", move |w| {
                if let Some(h) = w.ext::<lince_component_hosts::TransferSimulation>() {
                    (h.0)(
                        w,
                        lince_component_hosts::TransferSimulationRequest::Promise {
                            transfer: row.clone(),
                            promise_uid: p.clone(),
                            person: who.clone(),
                            shared: None,
                            assumption: 0,
                            loan: false,
                        },
                    );
                }
            });
        }
        let item = look::stack(w, block);
        if promise["loan"].is_object() {
            fact(
                w,
                item,
                "Loan",
                &model::text(&promise["loan_status"], "state"),
            );
            fact(
                w,
                item,
                "Proposed loan starts",
                &model::text(&promise["loan"], "from"),
            );
            fact(
                w,
                item,
                "Proposed loan ends",
                &model::text(&promise["loan"], "until"),
            );
            if let Some(until) = promise["accepted_loan"]["until_ms"].as_i64() {
                fact(
                    w,
                    item,
                    "Accepted deadline",
                    &chrono::DateTime::from_timestamp_millis(until)
                        .map(|d| d.to_rfc3339())
                        .unwrap_or_default(),
                );
                line(
                    w,
                    item,
                    SMALL,
                    "The Need is projected to reopen at the deadline. A return requires delivery, receipt and settlement.",
                );
                if promise["giver"] == acting.as_str() || promise["receiver"] == acting.as_str() {
                    open_button(
                        c,
                        w,
                        item,
                        "Propose return",
                        model::loan_proposal(t, promise, &acting, false),
                    );
                    if promise["receiver"] == acting.as_str() {
                        let (row, p, who) = (t.clone(), puid.clone(), acting.clone());
                        button(w, item, "Simulate loan dates or early return", move |w| {
                            if let Some(h) = w.ext::<lince_component_hosts::TransferSimulation>() {
                                (h.0)(
                                    w,
                                    lince_component_hosts::TransferSimulationRequest::Promise {
                                        transfer: row.clone(),
                                        promise_uid: p.clone(),
                                        person: who.clone(),
                                        shared: None,
                                        assumption: 0,
                                        loan: true,
                                    },
                                );
                            }
                        });
                        open_button(
                            c,
                            w,
                            item,
                            "Publish future Need",
                            model::loan_proposal(t, promise, &acting, true),
                        );
                    }
                    let mut extension = Form::action(
                        "Propose extension",
                        json!({"action":"propose-transfer-loan-extension","transfer":t["uid"],"exchange":promise["exchange"],"until":promise["loan"]["until"],"expected_revision":t["revision"],"person":acting,"request_id":null}),
                    );
                    extension.field(
                        "/until",
                        "New deadline (date, time, timezone)",
                        FieldKind::Text,
                    );
                    open_button(c, w, item, "Propose extension", extension);
                }
            }
        }
        let amount = promise["delta"]
            .as_f64()
            .map(|d| {
                format!(
                    "{} {} {}",
                    if d < 0. { "Gives" } else { "Receives" },
                    d.abs(),
                    model::text(promise, "unit_name")
                )
            })
            .unwrap_or_else(|| "Quantity unavailable".into());
        line(
            w,
            item,
            DETAIL,
            &format!("{} · {amount}", model::title(promise)),
        );
        if let Some(d) = promise["description"].as_str() {
            line(w, item, look::SMALL, d);
        } else if promise.pointer("/disclosed/description") == Some(&Value::Bool(false)) {
            line(w, item, look::SMALL, "Description unavailable");
        }
        fact(w, item, "State", &model::text(promise, "state"));
        if !promise["exchange"].is_null() {
            fact(w, item, "Exchange", &model::text(promise, "exchange"));
            fact(
                w,
                item,
                "From",
                promise["giver"].as_str().unwrap_or("Unavailable"),
            );
            fact(
                w,
                item,
                "To",
                promise["receiver"].as_str().unwrap_or("Unavailable"),
            );
        }
        fact(
            w,
            item,
            "Person",
            &if promise["open"] == true {
                "OPEN".to_owned()
            } else {
                model::text(promise, "party")
            },
        );
        fact(w, item, "Deadline", &model::text(promise, "window_end"));
        fact(w, item, "Condition", &model::text(promise, "condition"));
        let controls = look::wrap_row(w, item);
        if let Some(record) = promise["record"].as_str() {
            let r = record.to_owned();
            let p = c.panel.clone();
            button(w, controls, "Open record", move |w| open_record(&p, w, &r));
        }
        let activation = w.untrack(|w| w.get(c.offered)).into_iter().find(|f| {
            f["data"]["action"] == "activate-transfer-occurrence"
                && f["data"]["promise"] == promise["uid"]
        });
        if model::capability(promise, "activate") {
            match activation {
                Some(f) => offered_button(c, w, controls, &f),
                None => {
                    let mut action = base(c, w, t, "activate-transfer-occurrence");
                    action["promise"] = promise["uid"].clone();
                    let mut form = Form::action("Activate occurrence", action);
                    form.transfer = Some(uid.clone());
                    form.revision = t["revision"].as_u64();
                    open_button(c, w, controls, "Activate occurrence", form);
                }
            }
        }
        let mut action = base(c, w, t, "claim-open-transfer-promise");
        action["promise"] = promise["uid"].clone();
        let mut terms = model::promise(&acting);
        terms["party"] = Value::Null;
        terms["delta"] = promise["delta"]
            .as_f64()
            .map(|d| json!(-d))
            .unwrap_or(Value::Null);
        for key in [
            "unit",
            "window_start",
            "window_end",
            "place",
            "reuse_policy",
        ] {
            terms[key] = promise[key].clone();
        }
        terms["open"] = json!(false);
        action["terms"] = terms;
        let mut form = Form::action("Claim OPEN promise", action);
        form.field(
            "/person",
            "Claiming Person",
            FieldKind::Reference("person".into()),
        );
        form.field(
            "/terms/delta",
            "Your quantity (opposite direction)",
            FieldKind::Number,
        );
        form.field(
            "/terms/unit",
            "Your unit",
            FieldKind::Reference("unit".into()),
        );
        offer(c, w, controls, promise, "claim", form);
        let mut action = base(c, w, t, "reopen-transfer-promise");
        action["promise"] = promise["uid"].clone();
        action["open"] = json!(false);
        let mut form = Form::action("Reopen promise", action);
        field(
            &mut form,
            "/window_end",
            "New deadline (date, time, timezone)",
            FieldKind::Optional,
        );
        field(
            &mut form,
            "/open",
            "Reopen as OPEN",
            choice(&["false", "true"]),
        );
        offer(c, w, controls, promise, "reopen", form);
        for (key, label) in [
            ("availability", "Availability"),
            ("place", "Place"),
            ("claim_pairs", "OPEN claim pairs"),
            ("predecessor", "Predecessor"),
            ("successor", "Successor"),
        ] {
            evidence(c, w, item, &format!("{puid}-{key}"), label, &promise[key]);
        }
        blockers(c, w, item, &puid, promise);
    }
}

fn occurrences(c: &Ctx, w: &mut W, parent: Node, t: &Value) {
    let Some(block) = section(
        c,
        w,
        parent,
        "occurrences",
        &format!("Occurrences ({})", rows(t, "occurrences").len()),
        true,
    ) else {
        return;
    };
    let local = w.untrack(|w| w.with(c.snap, |d| d["context"]["viewer"]["local"] == true));
    let offered = w.untrack(|w| w.get(c.offered));
    for o in rows(t, "occurrences") {
        let uid = model::text(o, "uid");
        let item = look::stack(w, block);
        line(
            w,
            item,
            DETAIL,
            &format!("{} · {uid}", model::text(o, "path")),
        );
        for (key, label) in [
            ("exchange", "Exchange"),
            ("quantity", "Quantity"),
            ("giver", "Giver"),
            ("receiver", "Receiver"),
            ("window_start", "Start"),
            ("window_end", "Deadline"),
        ] {
            fact(w, item, label, &model::text(o, key));
        }
        let progress = &o["settlement_progress"];
        fact(
            w,
            item,
            "Settlement",
            &format!(
                "{} settled · {} remaining",
                model::text(progress, "settled_quantity"),
                model::text(progress, "remaining_quantity")
            ),
        );
        if o["system_disputed"] == true || o["system_dispute"]["disputed"] == true {
            line(w, item, look::BODY, "System safety hold");
        }
        if o["participant_disputed"] == true {
            line(w, item, look::BODY, "Participant dispute");
        }
        let controls = look::wrap_row(w, item);
        for role in ["delivery", "receipt"] {
            let claimed = o[role]["claimed"] == true;
            let cap = format!("{}_{role}", if claimed { "correct" } else { "confirm" });
            let mut action = base(c, w, t, "set-transfer-occurrence-claim");
            action["occurrence"] = json!(uid);
            action["role"] = json!(role);
            action["claimed"] = json!(!claimed);
            if local {
                action["person"] = o[if role == "delivery" {
                    "giver"
                } else {
                    "receiver"
                }]
                .clone();
            }
            offer(
                c,
                w,
                controls,
                o,
                &cap,
                Form::action(
                    &format!("{} {role}", if claimed { "Retract" } else { "Confirm" }),
                    action,
                ),
            );
        }
        if model::capability(o, "confirm_delivery") || model::capability(o, "confirm_receipt") {
            let selected = w.untrack(|w| w.get(c.bulk)).contains(&uid);
            choose(
                c,
                w,
                controls,
                if selected {
                    "☑ Bulk selection"
                } else {
                    "☐ Bulk selection"
                },
                uid.clone(),
            );
        }
        for (cap, label, disputed) in [
            ("dispute", "Raise dispute", true),
            ("retract_dispute", "Retract dispute", false),
        ] {
            let mut action = base(c, w, t, "set-transfer-occurrence-dispute");
            action["occurrence"] = json!(uid);
            action["disputed"] = json!(disputed);
            offer(c, w, controls, o, cap, Form::action(label, action));
        }
        if model::capability(o, "settle") && o["settlement_preview"].is_object() {
            let mut action = base(c, w, t, "settle-transfer-occurrence");
            action["occurrence"] = json!(uid);
            action["canonical_quantity"] = progress["remaining_quantity"].clone();
            let mut form = Form::action("Review settlement", action);
            field(
                &mut form,
                "/canonical_quantity",
                "Agreed amount to settle",
                FieldKind::Number,
            );
            open_button(c, w, controls, "Review settlement", form);
        }
        let remote = &o["application_preparation"];
        if model::capability(remote, "begin") && remote["action_payload"].is_object() {
            let mut form = Form::action(
                "Prepare my Record changes",
                remote["action_payload"].clone(),
            );
            field(
                &mut form,
                "/canonical_quantity",
                "Agreed amount",
                FieldKind::Number,
            );
            open_button(c, w, controls, "Prepare my Record changes", form);
        }
        for (cap, label) in [
            ("propose_cancellation", "Propose cancelling the remainder"),
            ("create_remainder_draft", "Create remainder draft"),
            ("create_reversing_transfer", "Create reversing transfer"),
        ] {
            let action = o["action_payloads"][cap].clone();
            if action.is_object() {
                let mut form = Form::action(label, action);
                if cap == "create_reversing_transfer" {
                    field(
                        &mut form,
                        "/canonical_quantity",
                        "Quantity to reverse",
                        FieldKind::Number,
                    );
                }
                offer(c, w, controls, o, cap, form);
            }
        }
        for slice in rows(progress, "slices") {
            evidence(
                c,
                w,
                item,
                &format!("slice-{}", model::text(slice, "uid")),
                &format!(
                    "Settlement {} · {}",
                    model::text(slice, "canonical_quantity"),
                    model::text(slice, "at")
                ),
                slice,
            );
            let mut action = base(c, w, t, "compensate-transfer-occurrence-settlement");
            action["settlement"] = slice["uid"].clone();
            offer(
                c,
                w,
                item,
                slice,
                "compensate",
                Form::action("Compensate local application", action),
            );
        }
        fact(
            w,
            item,
            "Cancelled amount",
            &model::text(progress, "cancelled_quantity_exact"),
        );
        for cancellation in rows(o, "cancellations") {
            fact(
                w,
                item,
                "Cancellation",
                &format!(
                    "{} · {}",
                    model::text(&cancellation["quantity"], "value"),
                    model::text(cancellation, "status")
                ),
            );
            projected_actions(c, w, item, cancellation);
        }
        for (key, label) in [
            ("availability", "Availability"),
            ("activation", "Activation evidence"),
            ("delivery", "Delivery history"),
            ("receipt", "Receipt history"),
            ("dispute", "Dispute history"),
            ("application", "Local application"),
            ("system_dispute", "System hold evidence"),
        ] {
            evidence(c, w, item, &format!("{uid}-{key}"), label, &o[key]);
        }
        blockers(c, w, item, &uid, o);
        for f in offered.iter().filter(|f| {
            f["data"]["occurrence"] == uid.as_str()
                && f["data"]["action"] == "record-transfer-outcome"
                || f["data"]["request"]["scope"]["occurrence"] == uid.as_str()
        }) {
            offered_button(c, w, item, f);
        }
    }
    let c2 = c.clone();
    button(w, block, "Review selected completion claims", move |w| {
        c2.bulk_review(w)
    });
}

/// An occurrence's place in the bulk selection, chosen or left by its button (the old
/// `SelectOccurrence`).
fn choose(c: &Ctx, w: &mut W, p: Node, label: &str, uid: String) {
    let bulk = c.bulk;
    button(w, p, label, move |w| {
        let mut all = w.peek(bulk).unwrap_or_default();
        if let Some(i) = all.iter().position(|u| *u == uid) {
            all.remove(i);
        } else {
            all.push(uid.clone());
        }
        w.set(bulk, all);
    });
}

fn delivery(c: &Ctx, w: &mut W, parent: Node, t: &Value) {
    let d = &t["social_delivery"];
    let Some(block) = section(c, w, parent, "delivery", "Social delivery", false) else {
        return;
    };
    if d.is_null() {
        return line(
            w,
            block,
            look::SMALL,
            "Delivery is not available for this transfer yet.",
        );
    }
    for key in ["authority", "executor", "freshness"] {
        review(w, block, &d[key], 0);
    }
    projected_actions(c, w, block, d);
    for r in rows(d, "recipients") {
        fact(
            w,
            block,
            &model::text(r, "person_head"),
            &format!(
                "{} · {} · {}",
                model::text(r, "organ_head"),
                model::text(r, "mode"),
                model::text(&r["delivery"], "status")
            ),
        );
        fact(
            w,
            block,
            "Last error",
            &model::text(&r["delivery"], "last_error"),
        );
        projected_actions(c, w, block, r);
    }
    for h in rows(d, "application_handoffs") {
        fact(
            w,
            block,
            "Agreed amount",
            &model::text(h, "canonical_quantity"),
        );
        fact(
            w,
            block,
            "Changes to my Record",
            &model::text(&h["private_preview"], "local_delta_exact"),
        );
        review(w, block, h, 0);
        projected_actions(c, w, block, h);
    }
    for (key, label) in [
        ("package_receipts", "Package receipts"),
        ("command_results", "Remote command receipts"),
        ("conflicts", "Conflicts"),
        ("replica_history", "Replica history"),
        ("eligible_recipients", "Eligible recipients"),
    ] {
        evidence(c, w, block, key, label, &d[key]);
    }
    blockers(c, w, block, "delivery", d);
}

fn negotiation(c: &Ctx, w: &mut W, parent: Node, t: &Value) {
    let Some(block) = section(c, w, parent, "negotiation", "Negotiation", false) else {
        return;
    };
    let shared = w.untrack(|w| w.get(c.panel.discussion));
    let uid = model::text(t, "uid");
    let acting = c.person(w);
    for thread in rows(t, "threads") {
        look::label(w, block, look::LEAD, look::INK, &model::title(thread));
        for message in rows(thread, "messages") {
            let body = model::text(message, "body");
            if body.len() < 131072
                && let Ok(v) = serde_json::from_str::<Value>(&body)
                && v["transfer"] == uid.as_str()
            {
                for (index, a) in rows(&v, "assumptions").iter().enumerate() {
                    let (row, body, promise, who) = (
                        t.clone(),
                        body.clone(),
                        a["source"]["promise"].as_str().unwrap_or("").to_owned(),
                        acting.clone(),
                    );
                    button(
                        w,
                        block,
                        &format!(
                            "Simulate assumed {} on my database",
                            model::display(&a["quantity"])
                        ),
                        move |w| {
                            if let Some(h) = w.ext::<lince_component_hosts::TransferSimulation>() {
                                (h.0)(
                                    w,
                                    lince_component_hosts::TransferSimulationRequest::Promise {
                                        transfer: row.clone(),
                                        promise_uid: promise.clone(),
                                        person: who.clone(),
                                        shared: Some(body.clone()),
                                        assumption: index,
                                        loan: false,
                                    },
                                );
                            }
                        },
                    );
                }
            }
            fact(w, block, &model::text(message, "sender"), &body);
            fact(w, block, "Sent", &model::text(message, "created_at"));
            for r in rows(message, "references") {
                let (p, id) = (c.panel.clone(), model::text(r, "uid"));
                button(w, block, &model::title(r), move |w| open_record(&p, w, &id));
            }
        }
        let mut action = base(c, w, t, "create-transfer-message");
        action["thread"] = thread["uid"].clone();
        action["body"] = json!("");
        action["references"] = json!([]);
        if let Some(body) = shared.clone() {
            let mut s = action.clone();
            s["body"] = json!(body);
            offer(
                c,
                w,
                block,
                t,
                "create_message",
                Form::action("Share prepared simulation here", s),
            );
        }
        let mut form = Form::action("Reply", action);
        form.field("/body", "Message", FieldKind::Text);
        form.field(
            "/references",
            "Referenced records (comma-separated)",
            FieldKind::People,
        );
        field(
            &mut form,
            "/parent",
            "Reply to message (optional)",
            FieldKind::Optional,
        );
        offer(c, w, block, t, "create_message", form);
    }
    let mut action = base(c, w, t, "create-transfer-thread");
    action["head"] = json!("");
    let mut form = Form::action("New discussion", action);
    form.field("/head", "Discussion title", FieldKind::Text);
    offer(c, w, block, t, "create_thread", form);
}

fn hierarchy(c: &Ctx, w: &mut W, parent: Node, t: &Value, data: &Value) {
    let Some(block) = section(c, w, parent, "hierarchy", "Transfer tree and branch", false) else {
        return;
    };
    let all = rows(data, "transfers");
    let tree = model::Hierarchy::new(all);
    let acting = c.person(w);
    if !rows(t, "children").is_empty() {
        let (group, root, who) = (all.to_vec(), model::text(t, "uid"), acting.clone());
        button(
            w,
            block,
            "Simulate my remaining work in required children",
            move |w| {
                if let Some(h) = w.ext::<lince_component_hosts::TransferSimulation>() {
                    (h.0)(
                        w,
                        lince_component_hosts::TransferSimulationRequest::Group {
                            rows: group.clone(),
                            root: root.clone(),
                            person: who.clone(),
                        },
                    );
                }
            },
        );
    }
    if t["agreement"]["derived_from_children"] == true {
        line(
            w,
            block,
            look::SMALL,
            "Agreement follows the required children",
        );
    }
    let target = |c: &Ctx, w: &mut W, label: &str, uid: String, exists: bool| {
        if exists {
            select(c, w, block, label, uid);
        } else {
            let p = c.panel.clone();
            button(w, block, label, move |w| open_record(&p, w, &uid));
        }
    };
    for (key, label) in [("parent", "Parent"), ("source", "Source")] {
        let uid = model::text(t, key);
        if !uid.is_empty() {
            let exists = tree.find(&uid).is_some();
            target(c, w, &format!("{label}: {uid}"), uid, exists);
        }
    }
    if t["children_details_hidden"] == true {
        line(
            w,
            block,
            look::SMALL,
            "Some required parts have private details",
        );
    }
    for child in rows(t, "children") {
        let uid = model::text(child, "uid");
        let required = if child["required"] == true {
            "Required"
        } else {
            "Optional"
        };
        let state = if child["settled"] == true {
            "Settled"
        } else if child["ready"] == true {
            "Agreed"
        } else {
            "Waiting on agreement"
        };
        let exists = tree.find(&uid).is_some();
        target(
            c,
            w,
            &format!("{} · {required} · {state}", model::title(child)),
            uid.clone(),
            exists,
        );
        if model::capability(child, "set_requirement") && child["action"].is_object() {
            let title = if child["required"] == true {
                "Make optional and reset parent agreement"
            } else {
                "Require this child and reset parent agreement"
            };
            open_button(
                c,
                w,
                block,
                title,
                Form::action(title, child["action"].clone()),
            );
        }
        let chosen = w.untrack(|w| w.get(c.bulk));
        for o in tree
            .find(&uid)
            .into_iter()
            .flat_map(|row| rows(row, "occurrences"))
            .filter(|o| {
                model::capability(o, "confirm_delivery") || model::capability(o, "confirm_receipt")
            })
        {
            let occurrence = model::text(o, "uid");
            choose(
                c,
                w,
                block,
                &format!(
                    "{} {occurrence}",
                    if chosen.contains(&occurrence) {
                        "☑"
                    } else {
                        "☐"
                    }
                ),
                occurrence,
            );
        }
    }
    let c2 = c.clone();
    button(w, block, "Review selected branch claims", move |w| {
        c2.bulk_review(w)
    });
}
