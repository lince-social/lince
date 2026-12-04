use super::*;
use model::{FieldKind, array, text};
pub(super) fn action_form(person: &str, title: &str, request: Value) -> Form {
    let mut form = Form::action(
        title,
        json!({"action":"transfer-receipt","person":person,"request":request}),
    );
    form.review = json!({
        "Acting Person":person,
        "Privacy":"The saved Record is private to you initially. This action does not change the Transfer or its quantities.",
        "Approvals":"Origin, giver and receiver approve the same disclosed fields and retention date. Approval permits sharing; it does not confirm delivery.",
        "Attribution":"Sharing approval alone does not establish historical Organ representation. Check the original authority proofs in the reviewed scope.",
    });
    form
}

pub(super) fn prepare_form(transfer: &Value, occurrence: &Value, person: &str) -> Form {
    let records: Vec<_> = array(&occurrence["outcomes"], "entries")
        .iter()
        .take(32)
        .filter_map(|entry| entry["evidence"]["record"].as_str())
        .collect();
    let stages = if records.is_empty() {
        json!(["settled", "dispute"])
    } else {
        json!(["need", "giver", "receiver", "settled", "dispute"])
    };
    let mut form = action_form(
        person,
        "Review receipt sharing",
        json!({"kind":"prepare","scope":{
            "occurrence":occurrence["uid"],"expected_revision":transfer["revision"],"outcome_records":records,
            "stages":stages,"publish_agreed_quantity":false,"public_person_roles":[],"use_upfront_terms":true,
            "public_measurements":"[]",
            "expires_at":(nucleus::execution::now()+chrono::Duration::days(365)).to_rfc3339(),
        }}),
    );
    form.transfer = transfer["uid"].as_str().map(str::to_owned);
    form.revision = transfer["revision"].as_u64();
    form.data["request"]["scope"]["audience"] = json!({"kind":"public"});
    if let Some(terms) = transfer
        .pointer("/revision_evidence/current/terms/transfer/public_history")
        .cloned()
        .and_then(|terms| {
            serde_json::from_value::<nucleus::transfer::public_history::Terms>(terms).ok()
        })
    {
        form.data["request"]["scope"]["audience"] = json!(terms.audience);
        form.data["request"]["scope"]["stages"] = json!(terms.stages);
        form.data["request"]["scope"]["publish_agreed_quantity"] = json!(terms.agreed_quantity);
        form.data["request"]["scope"]["public_measurements"] =
            json!(serde_json::to_string(&terms.measurements).unwrap());
        form.data["request"]["scope"]["expires_at"] = json!(
            (nucleus::execution::now()
                + chrono::Duration::seconds(i64::from(terms.retention_seconds)))
            .to_rfc3339()
        );
        form.review["Original public-history terms"] = json!(terms);
    }
    form.field(
        "/request/scope/expires_at",
        "Retain until (date and time with timezone)",
        FieldKind::Text,
    );
    form.field(
        "/request/scope/publish_agreed_quantity",
        "Include agreed quantity",
        FieldKind::Choice(vec!["false".into(), "true".into()]),
    );
    form.field(
        "/request/scope/outcome_records",
        "Included outcome Records",
        FieldKind::Selections(
            array(&occurrence["outcomes"], "entries")
                .iter()
                .take(32)
                .filter_map(|entry| {
                    let uid = entry["evidence"]["record"].as_str()?;
                    let content = &entry["evidence"]["content"];
                    let label = format!(
                        "{} {} · {}",
                        model::human(&text(content, "role")),
                        model::human(&text(content, "kind")),
                        model::display(
                            content
                                .get("quantity")
                                .unwrap_or(&content["terms"]["requested"])
                        )
                    );
                    Some((uid.to_owned(), label))
                })
                .collect(),
        ),
    );
    form.field(
        "/request/scope/stages",
        "Included report types",
        FieldKind::Selections(
            [
                ("need", "Receiver's Need terms"),
                ("giver", "Giver statements"),
                ("receiver", "Receiver confirmations"),
                ("settled", "Canonical settlement"),
                (
                    "settlement_status",
                    "Partial/full settlement and remaining amount",
                ),
                (
                    "cancelled",
                    "Applied cancellation and exact cancelled amount",
                ),
                (
                    "compensated",
                    "Owner's private application compensation status",
                ),
                ("dispute", "Disputes"),
            ]
            .into_iter()
            .map(|(value, label)| (value.into(), label.into()))
            .collect(),
        ),
    );
    form.review["Visible fields"] = json!([
        "Approving Organs",
        "Occurrence commitment",
        "Selected meanings and units",
        "Selected report types",
        "Sharing term"
    ]);
    form.review["Private fields omitted"] = json!([
        "Unselected Persons",
        "Need mappings",
        "Private Record effects",
        "Addresses and location"
    ]);
    form.field(
        "/request/scope/public_measurements",
        "Additional permitted measurements (paste a measurement proposal)",
        FieldKind::Text,
    );
    form.field(
        "/request/scope/public_person_roles",
        "Identify Persons publicly (each must consent)",
        FieldKind::Selections(vec![
            ("giver".into(), "Giver Person".into()),
            ("receiver".into(), "Receiver Person".into()),
        ]),
    );
    form.field(
        "/request/scope/use_upfront_terms",
        "Use original agreed terms (clear for a separately approved renewal or expansion)",
        FieldKind::Choice(vec!["true".into(), "false".into()]),
    );
    model::fields::audience_fields(&mut form, "/request/scope/audience");
    form
}

use serde::Deserialize;

fn person_approval_form(
    person: &str,
    receipt: &Value,
    scope: &Value,
    role: &str,
) -> Result<Form, String> {
    let scope: nucleus::transfer::receipt::Scope =
        nucleus::transfer::receipt::Scope::deserialize(scope).map_err(|error| error.to_string())?;
    let role: nucleus::transfer::receipt::ApprovalRole =
        serde_json::from_value(json!(role)).map_err(|error| error.to_string())?;
    let approval = nucleus::transfer::receipt::PersonApproval {
        scope: scope.id()?,
        role,
        person: person.into(),
        issued_at: nucleus::execution::now().timestamp(),
        key_id: String::new(),
        signature: String::new(),
    };
    let mut form = action_form(
        person,
        "Consent to public Person attribution",
        json!({"kind":"approve_person","record":receipt["record"],"expected_version":receipt["version"],"approval":approval}),
    );
    form.review["Public identity"] = json!({"Person":person,"Role":role,"Scope":scope});
    form.review["Consent"] = json!(
        "Your Person key signs consent to identify you in this exact receipt scope. This does not confirm delivery, give Organ authority or attribute other Organ activity to you. Changing scope requires fresh consent."
    );
    if scope.party_attribution
        == nucleus::transfer::receipt::PartyAttribution::OriginalOrganAuthority
    {
        form.data["request"]["private_transfer"] = Value::Null;
        form.field(
            "/request/private_transfer",
            "Private Transfer reference for your original role",
            FieldKind::Optional,
        );
        form.review["Private reference"] = json!(
            "This reference opens your original role locally and is omitted from public consent and exported receipts."
        );
    }
    Ok(form)
}

fn approval_form(person: &str, receipt: &Value, scope: &Value, role: &str) -> Form {
    let mut form = action_form(
        person,
        &format!("Approve {role} sharing"),
        json!({"kind":"approve","record":receipt["record"],"expected_version":receipt["version"],"role":role,"authority_record":""}),
    );
    form.review["Disclosed scope"] = scope.clone();
    if role != "origin" && scope["party_attribution"] == "original_organ_authority" {
        form.data["request"]["private_transfer"] = Value::Null;
        form.field(
            "/request/private_transfer",
            "Private Transfer reference for your original role (optional for administrators)",
            FieldKind::Optional,
        );
        form.review["Private reference"] = json!(
            "Use the original Transfer's Record UID to prove your own role without importing its canonical state. This reference is omitted from the exported receipt."
        );
    }
    form.field(
        "/request/authority_record",
        "Receipt signing authority Record",
        FieldKind::Reference("record".into()),
    );
    form
}

fn publish_event_form(person: &str, preview: &Value) -> Form {
    let mut form = action_form(
        person,
        "Sign reviewed receipt event",
        json!({
            "kind":"publish_event","request":preview["request"],"reviewed_at":preview["reviewed_at"],"expected_projection":preview["expected_projection"],
        }),
    );
    form.review["Public event"] = preview["event"].clone();
    if preview["artifact_kind"] == "proof_fragment" {
        form.review["Proof packaging"] = json!(
            "This signed fragment keeps the original scope approvals. Its predecessor and Need proofs remain separate artifacts; readers need those permitted proofs before accepting the outcome."
        );
    }
    form.review["Confirmation"] = json!(
        "Sign this exact projection within five minutes. Changed source history or authority requires another preview. The resulting receipt Record is private initially; export and sharing are separate actions."
    );
    form
}

fn participation_form(person: &str, request: &Value) -> Form {
    let mut form = action_form(
        person,
        "Approve original Organ participation",
        json!({
            "kind":"authorize_participation", "cell":"", "request":if request.is_null() { String::new() } else { request.to_string() },
        }),
    );
    form.field(
        "/request/request",
        "Private participation request",
        FieldKind::Text,
    );
    form.review = json!({
        "Acting Person":person,
        "Private request":request,
        "Authority":"Approve original representation for this exact signed agreement. When an optional public-history manifest is present, this also grants the giver/receiver publication rights inside that manifest; the origin must still attest each occurrence. Record this approval during activation.",
        "Privacy":"The request contains private Transfer and Person references. Exchange it only with the named approving Organ. The resulting approval omits those references.",
        "Meaning":"Publication rights cover only the displayed optional manifest. Delivery confirmation, public Person attribution and Transfer quantities require their separate controls.",
    });
    form
}

pub(super) fn review_participation_form(form: &mut Form) -> Result<(), String> {
    form.commit_fields()?;
    let raw = form.data["request"]["request"]
        .as_str()
        .ok_or("Paste a private participation request")?
        .to_owned();
    if raw.len() > 8192 {
        return Err("Participation request exceeds its byte budget".into());
    }
    let request: nucleus::transfer::receipt::ParticipationRequest =
        serde_json::from_str(&raw).map_err(|error| error.to_string())?;
    request.validate()?;
    form.review["Private request"] =
        serde_json::to_value(request).map_err(|error| error.to_string())?;
    form.review["Reviewed request"] = json!(raw);
    form.mode = "participation-reviewed".into();
    Ok(())
}

fn keys(subject: &str) -> Form {
    let mut form = Form::action(
        "Person signing keys",
        json!({"action":"identity","request":{"kind":"person_keys","subject":subject}}),
    );
    form.data.as_object_mut().unwrap().remove("request_id");
    form.field(
        "/request/subject",
        "Person profile Record",
        FieldKind::Reference("record".into()),
    );
    form.review = json!({"Identity":"Show already recognized signing keys for an existing readable Person profile. No key or profile is accepted automatically."});
    form
}

fn compare_key(subject: &str) -> Form {
    let mut form = Form::action(
        "Compare a Person signing key",
        json!({"action":"identity","request":{"kind":"preview_person_key","key":{"subject":subject,"key_id":"","public_key":""}}}),
    );
    form.data.as_object_mut().unwrap().remove("request_id");
    for (path, label, kind) in [
        (
            "/request/key/subject",
            "Existing Person profile",
            FieldKind::Reference("record".into()),
        ),
        (
            "/request/key/key_id",
            "Signing key identifier",
            FieldKind::Text,
        ),
        (
            "/request/key/public_key",
            "Public key (standard base64)",
            FieldKind::Text,
        ),
    ] {
        form.field(path, label, kind);
    }
    form.review = json!({"Comparison":"Obtain this public key independently from the Person. Compare the fingerprint in the next review before accepting. Receive their ordinary Person profile Record first; this does not create profiles or change membership.","Authority":"Accepting a new local identity binding requires Organ administration. Recognized identity and reliability remain separate choices."});
    form
}

fn accept_key(preview: &Value) -> Form {
    let mut form = Form::action(
        "Accept the compared Person key",
        json!({"action":"identity","request":{"kind":"accept_person_key","key":preview["key"],"expected_profile_revision":preview["profile_revision"],"expected_review":preview["review_hash"]}}),
    );
    form.data.as_object_mut().unwrap().remove("request_id");
    form.review = json!({"Public identity":preview["key"],"Compare independently":preview["fingerprint"],"Acceptance":"Recognize this exact signing key on this Lince. This does not establish reliability, membership authority or physical delivery. An existing identifier cannot be replaced with a different key."});
    form
}

fn inbox(person: &str, before: Option<&str>) -> Form {
    action_form(
        person,
        "Receipt inbox",
        json!({"kind":"delivery","request":{"kind":"inbox","before":before}}),
    )
}

fn inspect_message(person: &str) -> Form {
    let mut form = action_form(
        person,
        "Inspect a receipt Message",
        json!({"kind":"delivery","request":{"kind":"inspect","message":""}}),
    );
    form.field(
        "/request/request/message",
        "Message Record",
        FieldKind::Reference("record".into()),
    );
    form
}

fn delivery_preview(person: &str, source: &Value, thread: &Value, artifact: &Value) -> Form {
    let expires = artifact
        .pointer("/value/value/publication/scope/expires_at")
        .or_else(|| artifact.pointer("/value/value/scope/expires_at"))
        .or_else(|| artifact.pointer("/value/value/expires_at"))
        .and_then(Value::as_i64)
        .unwrap_or(i64::MAX)
        .min(nucleus::execution::now().timestamp() + 86400);
    let mut form = action_form(
        person,
        "Preview artifact delivery",
        json!({"kind":"delivery","request":{"kind":"preview","request":{"source":source,"thread":thread["thread"],"recipients":thread["recipients"],"expires_at":chrono::DateTime::from_timestamp(expires,0).unwrap().to_rfc3339()}}}),
    );
    form.field(
        "/request/request/request/expires_at",
        "Delivery expiry (date and time with timezone)",
        FieldKind::Text,
    );
    form.review["Recipients"] = thread["recipients"].clone();
    form.review["Privacy"] = json!(
        "Review all accepted Organs in this conversation. Use a different conversation to change recipients. Private requests and reviews cannot go to unrelated Organs."
    );
    form
}

fn send(person: &str, preview: &Value) -> Form {
    let mut form = action_form(
        person,
        "Send reviewed artifact",
        json!({"kind":"delivery","request":{"kind":"send","request":preview["request"],"reviewed_at":preview["reviewed_at"],"expected_projection":preview["expected_projection"]}}),
    );
    form.review = json!({"Exact outgoing artifact":preview["artifact"],"Privacy":"Send this attachment through normal Organ conversation exchange. It contains no local receipt Record or private Need mapping. A participation request deliberately includes its private role-opening references for its named approver.","Delivery":"Queued or delivered bytes do not confirm a physical contribution, settle a Transfer or approve sharing terms."});
    form
}

fn versions(person: &str, record: &Value, before: Value) -> Form {
    let mut form = action_form(
        person,
        "Saved receipt versions",
        json!({"kind":"versions","record":record,"before":before}),
    );
    form.review = json!({"History":"List immutable saved versions. Each version is checked against its original document and current signing authority when opened."});
    form
}

fn proof(person: &str, record: &Value, version: &Value, before: Value) -> Form {
    let mut form = action_form(
        person,
        "Original signed proof",
        json!({"kind":"proof","record":record,"version":version,"before":before}),
    );
    form.review = json!({"Evidence":"Read a bounded page from the selected original version. This view is not a portable receipt. Importing or exporting remains a separate reviewed action."});
    form
}

fn history_form(person: &str, scope: &Value) -> Form {
    let mut form = action_form(
        person,
        "Source outcome history",
        json!({"kind":"history","origin":scope["source"]["origin"],"occurrence":scope["source"]["occurrence"]}),
    );
    form.review = json!({"Coverage":"Read the signed receipts you can currently access on this Lince. Copies describe the same outcome; conflicting statements remain visible. This view does not add quantities or establish physical delivery."});
    form
}

fn more_history(person: &str, value: &Value) -> Form {
    let mut form = history_form(
        person,
        &json!({"source":{"origin":value["origin"],"occurrence":value["occurrence"]}}),
    );
    form.data["request"]["before"] = value["next_before"].clone();
    form.review["Page"] = json!(
        "Open another page with fresh permission and authority checks. Earlier pages are not combined into a total or a complete correction history."
    );
    form
}

pub(super) fn event_form(person: &str, receipt: &Value, source: Value) -> Form {
    use nucleus::transfer::receipt::Stage;
    let kind = text(&source, "kind");
    let stage = match kind.as_str() {
        "settlement" => Some(Stage::Settled),
        "settlement_status" => Some(Stage::SettlementStatus),
        "cancellation" => Some(Stage::Cancelled),
        "compensation" => Some(Stage::Compensated),
        "dispute" => Some(Stage::Dispute),
        _ => None,
    };
    let mut form = action_form(
        person,
        match kind.as_str() {
            "dispute" => "Review dispute event",
            "settlement" => "Review canonical settlement event",
            "settlement_status" => "Review partial or full settlement status",
            "cancellation" => "Review applied cancellation",
            "compensation" => "Review your private application compensation",
            _ => "Review outcome event",
        },
        json!({"kind":"preview_event","request":{
            "record":receipt["record"],"expected_version":receipt["version"],"authority_record":"","source":source,
        }}),
    );
    form.field(
        "/request/request/authority_record",
        "Receipt signing authority Record",
        FieldKind::Reference("record".into()),
    );
    if stage.is_some() {
        form.field(
            "/request/request/source/fact",
            match kind.as_str() {
                "dispute" => "Your original dispute evidence Fact",
                "cancellation" => "Applied cancellation Fact (not a proposal)",
                "compensation" => "Your original compensation Fact",
                _ => "Original settlement evidence Fact",
            },
            FieldKind::Text,
        );
        form.field(
            "/request/request/source/supersedes",
            "Previous public event (for an update)",
            FieldKind::OptionalChoice(
                array(&receipt["document"]["value"]["publication"], "events")
                    .iter()
                    .filter_map(|value| {
                        let signed: nucleus::transfer::receipt::SignedEvent =
                            nucleus::transfer::receipt::SignedEvent::deserialize(value).ok()?;
                        if Some(signed.event.content.stage()) != stage {
                            return None;
                        }
                        let description = value["event"]["content"]["kind"]
                            .as_str()
                            .unwrap_or("Signed event");
                        let id = signed.event.id().ok()?;
                        let time = chrono::DateTime::from_timestamp(signed.event.recorded_at, 0)?
                            .format("%Y-%m-%d %H:%M:%S UTC")
                            .to_string();
                        Some((id.as_str().to_owned(), format!("{description} · {time}")))
                    })
                    .collect(),
            ),
        );
    } else {
        form.field(
            "/request/request/source/record",
            "Your Need binding or outcome Record",
            FieldKind::Reference("record".into()),
        );
    }
    form.review["Next step"] = json!(
        "Preview the exact public event before signing. Need links and correction predecessors must already be present in this receipt. Private Record references are omitted from the public event."
    );
    if matches!(
        kind.as_str(),
        "settlement_status" | "cancellation" | "compensation"
    ) {
        form.review["Lifecycle disclosure"] = json!(
            "Requires its own approved report type. Full settlement is completion of the canonical obligation at that event, not proof the original Need was fulfilled. Cancellation is not delivery. Compensation reverses only the named owner's private application, without erasing settlement or another party's receipt. Private quantities and Record mappings remain omitted."
        );
    }
    form
}

pub(super) fn source_form(
    person: &str,
    receipt: &Value,
    outcome: Value,
    private_transfer: Value,
    public_need: Value,
) -> Form {
    let statement = outcome["kind"] == "state";
    let mut form = action_form(
        person,
        if statement {
            "Record receipt outcome source"
        } else {
            "Freeze your Need for this receipt"
        },
        json!({"kind":"record_source","request":{"receipt":receipt["record"],"expected_version":receipt["version"],"private_transfer":private_transfer,"outcome":outcome,"public_need":public_need}}),
    );
    form.field(
        "/request/request/private_transfer",
        "Original Transfer reference for your own role",
        FieldKind::Optional,
    );
    if statement {
        form.field(
            "/request/request/outcome/amount",
            "Reported amount (exact decimal)",
            FieldKind::Text,
        );
        form.field(
            "/request/request/outcome/withdrawn",
            "Withdraw this statement",
            FieldKind::Choice(vec!["false".into(), "true".into()]),
        );
        form.field(
            "/request/request/outcome/role",
            "Your reporting role",
            FieldKind::Choice(vec!["giver".into(), "receiver".into()]),
        );
    }
    form.review["Privacy"] = json!(
        "Save a signed private snapshot of your own Need or report. This does not share it, complete or settle a Transfer, or change any Record quantities."
    );
    form.review["Source"] = outcome;
    form
}

fn source_actions(person: &str, receipt: &Value, forms: &mut Vec<Form>) {
    forms.push(action_form(
        person,
        "Local Needs and source snapshots",
        json!({"kind":"source_options","receipt":receipt["record"]}),
    ));
    let options = &receipt["source_options"];
    for row in array(&options["needs"], "options") {
        let terms = &row["terms"];
        let request = json!({"kind":"bind_need","selection":terms["selection"],"expected_measure":terms["measure"],"supersedes":null});
        let mut f = source_form(person, receipt, request, Value::Null, Value::Null);
        f.review["Requested Need"] = terms.clone();
        forms.push(f);
    }
    for source in array(options, "sources") {
        let snapshot = &source["snapshot"];
        let content = &snapshot["content"];
        let id = &snapshot["record"];
        forms.push(action_form(
            person,
            "Inspect source snapshot",
            json!({"kind":"inspect_source","record":id}),
        ));
        let mut request = content.clone();
        if content["kind"] == "need_binding" {
            request = json!({"kind":"state","role":"receiver","measure":content["terms"]["measure"],"amount":"0","withdrawn":false,"need_binding":id,"supersedes":null});
        } else {
            request["kind"] = json!("state");
            request["amount"] = content["quantity"]["value"].clone();
            request["supersedes"] = id.clone();
            if let Some(v) = request.as_object_mut() {
                v.remove("quantity");
            }
        }
        forms.push(source_form(
            person,
            receipt,
            request,
            snapshot["private_transfer"].clone(),
            snapshot["public_need"].clone(),
        ));
        forms.push(event_form(
            person,
            receipt,
            json!({"kind":"snapshot","record":id}),
        ));
    }
    for k in [
        "settlement",
        "settlement_status",
        "dispute",
        "compensation",
        "cancellation",
    ] {
        forms.push(event_form(
            person,
            receipt,
            json!({"kind":k,"fact":"","supersedes":null}),
        ));
    }
    forms.push(event_form(
        person,
        receipt,
        json!({"kind":"outcome","record":""}),
    ));
}
pub(super) fn choices(person: &str, result: &Value) -> Vec<Form> {
    let mut forms = vec![
        keys(person),
        compare_key(person),
        inspect_message(person),
        inbox(person, None),
        participation_form(person, &Value::Null),
        action_form(person, "My receipt Records", json!({"kind":"list"})),
        {
            let mut f = action_form(
                person,
                "Authorize this device",
                json!({"kind":"issue_authority","cell":""}),
            );
            f.field(
                "/request/cell",
                "Device Cell",
                FieldKind::Reference("cell".into()),
            );
            f
        },
    ];
    for entry in array(&result["receipt_list"], "entries") {
        forms.push(action_form(
            person,
            &format!("Inspect {}", text(entry, "head")),
            json!({"kind":"inspect","record":entry["record"]}),
        ));
    }
    let r = &result["receipt"];
    let doc = &r["document"];
    let v = &doc["value"];
    if r["record"].is_string() {
        forms.extend([
            versions(person, &r["record"], Value::Null),
            proof(person, &r["record"], &r["version"], Value::Null),
        ]);
        forms.push(action_form(person,"Choose recipients for delivery",json!({"kind":"delivery","request":{"kind":"options","source":{"kind":"document","record":r["record"],"expected_version":r["version"]}}})));
    }
    let identity = &result["identity"];
    if identity["fingerprint"].is_string() && identity["review_hash"].is_string() {
        forms.push(accept_key(identity));
    }
    match doc["kind"].as_str() {
        Some("receipt_versions") => {
            for version in array(v, "versions") {
                forms.push(action_form(person,&format!("Inspect version {}",version["version"]),json!({"kind":"inspect_version","record":v["record"],"version":version["version"]})));
            }
            if v["next_before"].is_string() {
                forms.push(versions(person, &v["record"], v["next_before"].clone()));
            }
        }
        Some("receipt_proof") if v["next_before"].is_string() => forms.push(proof(
            person,
            &v["record"],
            &v["version"],
            v["next_before"].clone(),
        )),
        Some("source_history") if v["next_before"].is_string() => {
            forms.push(more_history(person, v))
        }
        Some("delivery_inbox") => {
            for m in array(v, "messages") {
                forms.push(action_form(
                    person,
                    &format!("Open {}", text(m, "label")),
                    json!({"kind":"delivery","request":{"kind":"inspect","message":m["message"]}}),
                ));
            }
            if let Some(before) = v["next_before"].as_str() {
                forms.push(inbox(person, Some(before)));
            }
        }
        Some("delivery_options") => {
            for t in array(v, "threads") {
                forms.push(delivery_preview(person, &v["source"], t, &v["artifact"]));
            }
        }
        Some("delivery_preview") => forms.push(send(person, v)),
        Some("event_preview") => forms.push(publish_event_form(person, v)),
        Some("participation_request") => forms.push(participation_form(person, v)),
        Some("delivery") => {
            let status = &v["status"];
            let source = &v["artifact"]["artifact"];
            if status["expired"] != true
                && status["cancelled"] != true
                && status["verification"]["state"] == "verified"
            {
                if source["kind"] == "participation" {
                    forms.push(participation_form(person, &source["value"]));
                } else {
                    forms.push(action_form(person,"Import reviewed delivery",json!({"kind":"delivery","request":{"kind":"import","message":v["message"],"expected_projection":v["hash"]}})));
                }
            }
            if status["outgoing"] == true || status["queued"] == true {
                for op in ["inspect", "retry", "cancel"] {
                    forms.push(action_form(
                        person,
                        &format!("{op} delivery"),
                        json!({"kind":"delivery","request":{"kind":op,"message":v["message"]}}),
                    ));
                }
            }
        }
        Some("publication" | "proof_fragment" | "review") => {
            let scope = if v["scope"].is_object() {
                &v["scope"]
            } else {
                &v["publication"]["scope"]
            };
            if scope.is_object() {
                source_actions(person, r, &mut forms);
                forms.push(history_form(person, scope));
                if doc["kind"] == "review" {
                    for role in ["origin", "giver", "receiver"] {
                        forms.push(approval_form(person, r, scope, role));
                        if role != "origin"
                            && let Ok(f) = person_approval_form(person, r, scope, role)
                        {
                            forms.push(f);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    let candidates = result.get("trust").unwrap_or(result);
    if candidates["kind"] == "supplier_candidates" {
        forms.extend(
            model::matching::candidates(candidates, person)
                .into_iter()
                .map(|(_, f)| f),
        );
    }
    forms
}
