//! The Cell's newest result, below the section: built from the reply as it came, by its kind.
//! Nothing of it is copied into state: a new reply, or another page of it, builds it again.

use crate::form::{F, T};
use crate::runs::What;
use crate::sections::{identity, measurement_caption, provenance, statement_line};
use crate::snapshot::{JsonPart, JsonText, Snapshot};
use crate::state::{Page, section};
use crate::ui::{St, ask_button, at, line, note, pager, part, record_button, show, text};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use serde_json::{Value as J, json};

pub fn build(w: &mut World, parent: NodeIdx, st: &St) {
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        parent,
        move |w| {
            let result = w.get(s.result);
            result.is_object().then(|| {
                (
                    result,
                    w.get(s.context),
                    [Page::Analysis, Page::Serving, Page::Custody].map(|p| w.get(s.page_signal(p))),
                )
            })
        },
        move |w, p, (result, context, pages)| {
            let col = look::column(w, p, 4.0);
            w.semantics(
                col,
                lince_content::rows::Semantics {
                    role: lince_content::rows::Role::Group,
                    name: Some("Trust result".into()),
                    ..Default::default()
                },
            );
            show_result(w, col, &s2, &result, &context, pages);
        },
    );
}

/// Whether the acting Person may revise what `issuer` published.
fn own(st: &St, context: &J, issuer: &J) -> bool {
    (issuer["kind"] == "person" && issuer["uid"].as_str() == Some(&*st.person()))
        || (issuer["kind"] == "organ"
            && issuer["uid"] == context["organ"]
            && context["organ_admin"] == true)
}

fn show_result(
    w: &mut World,
    p: NodeIdx,
    st: &St,
    result: &Snapshot,
    context: &J,
    pages: [usize; 3],
) {
    let [analysis_page, serving_page, custody_page] = pages;
    match result["kind"].as_str().unwrap_or("") {
        "identity" => identity_result(w, p, st, &result["value"], context),
        "contact_list" => {
            for entry in result["entries"].as_array().into_iter().flatten() {
                let statement = &entry["document"]["statement"];
                line(
                    w,
                    p,
                    &format!(
                        "{} · {} → {} · revision {} · current visible copy: {}",
                        text(&entry["state"], "proof"),
                        text(&statement["issuer"]["uid"], ""),
                        text(&statement["contact"]["uid"], ""),
                        statement["revision"],
                        entry["current_revision"].is_number()
                    ),
                );
                let record = json!(text(&entry["record"], ""));
                ask_button(
                    w,
                    p,
                    st,
                    "Inspect proof",
                    What::InspectContact,
                    record.clone(),
                );
                ask_button(w, p, st, "Prepare export", What::ExportContact, record);
                if entry["current_revision"] == statement["revision"]
                    && own(st, context, &statement["issuer"])
                {
                    ask_button(
                        w,
                        p,
                        st,
                        "Revise disclosure",
                        What::ReviseContact,
                        json!({ "document": entry["document"], "withdrawn": false }),
                    );
                    ask_button(
                        w,
                        p,
                        st,
                        "Review withdrawal",
                        What::ReviseContact,
                        json!({ "document": entry["document"], "withdrawn": true }),
                    );
                }
            }
            if let Some(next) = result["next"].as_str() {
                ask_button(
                    w,
                    p,
                    st,
                    "Older disclosures",
                    What::ListContacts,
                    json!(next),
                );
            }
        }
        "contact_document" => {
            if let Some(record) = result["record"].as_str() {
                serving_button(w, p, st, record, 1);
                record_button(w, p, st, "Open disclosure Record and visibility", record);
            }
            line(
                w,
                p,
                &format!(
                    "Record {} · authority at last check: {}",
                    text(&result["record"], ""),
                    result["authority_current"]
                ),
            );
            if let Some(document) = result.text(JsonPart::Document) {
                line(w, p, document.as_str());
            }
            if let Some(export) = result["export"].as_str() {
                let (s, export) = (st.clone(), export.to_string());
                look::button(w, p, "Copy reviewed portable disclosure", move |w| {
                    w.copy_text(&export);
                    s.say(
                        w,
                        "Disclosure copied. Its audience and term remain binding.",
                    );
                });
            }
        }
        "contact_paths" => contact_paths(w, p, st, result, context),
        "query_list" => {
            for entry in result["entries"].as_array().into_iter().flatten() {
                ask_button(
                    w,
                    p,
                    st,
                    text(&entry["name"], "Saved query"),
                    What::LoadQuery,
                    json!(text(&entry["record"], "")),
                );
            }
            if let Some(next) = result["next"].as_str() {
                ask_button(
                    w,
                    p,
                    st,
                    "More saved queries",
                    What::ListQueries,
                    json!(next),
                );
            }
        }
        "saved_query" => {
            note(
                w,
                p,
                "Private reader policy loaded. It does not publish a claim or endorse any identity.",
            );
            if let Some(record) = result["record"].as_str() {
                record_button(w, p, st, "Open saved query Record", record);
            }
        }
        "query_analysis" => analysis(
            w,
            p,
            st,
            &result["analysis"],
            &result["checked_at"],
            analysis_page,
            Some(Page::Analysis),
        ),
        "claim_list" => {
            for entry in result["entries"].as_array().into_iter().flatten() {
                let statement = &entry["document"]["statement"];
                line(
                    w,
                    p,
                    &format!(
                        "Publisher claims: {} · amount {} · authority at check {} · current retained {}",
                        text(&statement["title"], ""),
                        statement["amount"]["value"],
                        entry["authority_current"],
                        entry["current_retained"]
                    ),
                );
                if let Some(record) = entry["record"].as_str() {
                    ask_button(
                        w,
                        p,
                        st,
                        "Inspect publisher statement",
                        What::ClaimInspect,
                        json!(record),
                    );
                }
            }
            if let Some(next) = result["next"].as_str() {
                ask_button(
                    w,
                    p,
                    st,
                    "More retained claims",
                    What::ClaimList,
                    json!(next),
                );
            }
        }
        "claim_document" | "claim_check" => {
            claim_document(w, p, st, result, context);
            claim_check(w, p, st, result, analysis_page);
        }
        "credential_check" => claim_check(w, p, st, result, analysis_page),
        "recipe_list" => {
            for entry in result["entries"].as_array().into_iter().flatten() {
                if let Some(record) = entry["record"].as_str() {
                    line(
                        w,
                        p,
                        &format!(
                            "{} · {} · {}",
                            text(
                                &entry["recipe"]["definition"]["terms"]["title"],
                                "Publication recipe"
                            ),
                            text(&entry["state"]["mode"], ""),
                            text(&entry["state"]["status"], "pending")
                        ),
                    );
                    ask_button(
                        w,
                        p,
                        st,
                        "Inspect recipe and update status",
                        What::RecipeInspect,
                        json!(record),
                    );
                }
            }
            if let Some(next) = result["next"].as_str() {
                ask_button(
                    w,
                    p,
                    st,
                    "More private recipes",
                    What::RecipeList,
                    json!(next),
                );
            }
        }
        "recipe_document" => recipe_document(w, p, st, result),
        "serving_preview" | "serving_inspection" | "serving_list" | "serving_permission" => {
            serving(w, p, st, result, serving_page)
        }
        "custody_outbox" | "custody_delivery" => custody_outbox(w, p, st, result),
        "custody_inventory" => {
            for row in result["rows"].as_array().into_iter().flatten() {
                if let Some(record) = row["record"].as_str() {
                    ask_button(
                        w,
                        p,
                        st,
                        "Inspect retained signed original",
                        What::CustodyInspect,
                        json!(record),
                    );
                }
                line(
                    w,
                    p,
                    &format!(
                        "{} · {} bytes · retained until {}",
                        text(&row["hash"], ""),
                        row["bytes"],
                        row["retained_until"]
                    ),
                );
            }
            if let Some(next) = result["next"].as_i64() {
                ask_button(
                    w,
                    p,
                    st,
                    "Next retained-evidence page",
                    What::CustodyInventory,
                    json!(next),
                );
            }
        }
        "custody_original" => {
            line(
                w,
                p,
                &format!(
                    "Original {} · signature status {}",
                    result["hash"], result["signature"]
                ),
            );
            if let Some(text) = result.text(JsonPart::Artifact) {
                let page = paged(w, p, text, custody_page);
                pager(
                    w,
                    p,
                    st,
                    Page::Custody,
                    page,
                    text.page_count(),
                    "Previous original page",
                    "Next original page",
                );
            }
            ask_button(
                w,
                p,
                st,
                "Copy canonical signed original",
                What::ArtifactText,
                json!({ "artifact": result["artifact"], "notice": "Canonical signed original copied" }),
            );
        }
        "custody_policy" => {
            line(
                w,
                p,
                &format!(
                    "Custody settings loaded · version {}",
                    result["state"]["version"]
                ),
            );
        }
        _ => {}
    }
}

/// Shows page `at` of `text` (the last one when `at` is past it); the page shown.
fn paged(w: &mut World, p: NodeIdx, text: &JsonText, at: usize) -> usize {
    let page = at.min(text.page_count() - 1);
    line(w, p, text.page(page));
    page
}

/// "Review minimal evidence sharing": the Sharing section, for this Record as one fixed document.
fn serving_button(w: &mut World, p: NodeIdx, st: &St, record: &str, kind: usize) {
    let (s, record) = (st.clone(), record.to_string());
    look::button(w, p, "Review minimal evidence sharing", move |w| {
        share(w, &s, &record, kind, false)
    });
}

fn share(w: &mut World, st: &St, record: &str, kind: usize, recipe: bool) {
    st.texts.set(w, T::ServingSource as usize, record);
    st.set_flag(w, F::ServingKind, kind);
    st.set_flag(w, F::ServingRecipe, usize::from(recipe));
    st.touch(w, true);
    w.set(st.section, section::SHARING);
    w.set(st.focus, Some(section::SHARING));
}

fn identity_result(w: &mut World, p: NodeIdx, st: &St, value: &J, context: &J) {
    let admin = context["organ_admin"] == true;
    match value["kind"].as_str().unwrap_or("") {
        kind if kind.starts_with("person_") => {
            line(w, p, &format!("Person signing identity: {}", value["key"]));
            line(
                w,
                p,
                &format!("Compare independently: {}", value["fingerprint"]),
            );
            if kind == "person_key_preview" && admin {
                note(
                    w,
                    p,
                    "Recognizing this exact key does not endorse reliability or physical delivery.",
                );
                ask_button(
                    w,
                    p,
                    st,
                    "Accept independently compared Person key",
                    What::AcceptIdentity,
                    value.clone(),
                );
            } else if kind == "person_key_accepted" {
                note(
                    w,
                    p,
                    "Signing identity recognized. Verify and import the disclosure separately.",
                );
            }
        }
        "organ_root_proof" => {
            line(
                w,
                p,
                &format!(
                    "Owner key: {} · fingerprint {} · key-control evidence issued at {}",
                    value["proof"]["public_key"],
                    value["fingerprint"],
                    at(&value["proof"]["issued_at"])
                ),
            );
            let (s, document) = (st.clone(), text(&value["document"], "").to_string());
            look::button(w, p, "Copy public key-control proof", move |w| {
                w.copy_text(&document);
                s.say(
                    w,
                    "Public key-control proof copied. Compare the full fingerprint independently.",
                );
            });
        }
        "organ_roots" | "organ_root_accepted" => {
            let state = &value["state"];
            line(
                w,
                p,
                &format!(
                    "Original root: {} · revoked {}. Current root: {} · revoked {} · decision revision {} · audit available {}",
                    state["original"]["public_key"],
                    state["original"]["revoked"],
                    state["current"]["public_key"],
                    state["current"]["revoked"],
                    state["revision"],
                    state["available"]
                ),
            );
            for old in value["history"].as_array().into_iter().flatten() {
                line(
                    w,
                    p,
                    &format!(
                        "Retained revision {} · fingerprint {} · revoked {}",
                        old["revision"], old["fingerprint"], old["revoked"]
                    ),
                );
            }
            if let Some(record) = value["record"].as_str() {
                record_button(
                    w,
                    p,
                    st,
                    "Open private root-recognition audit Record",
                    record,
                );
            }
        }
        "organ_root_preview" => {
            let review = &value["review"];
            line(
                w,
                p,
                &format!(
                    "Review Organ {} · previous fingerprint {} · revoked {} · current decision {} · profile revision {}",
                    review["proof"]["organ"],
                    value["previous_fingerprint"],
                    review["previous"]["current"]["revoked"],
                    review["previous"]["revision"],
                    review["profile_revision"]
                ),
            );
            line(
                w,
                p,
                &format!(
                    "Compare full proposed fingerprint: {} · key {} · key-control evidence issued at {}",
                    value["new_fingerprint"],
                    review["proof"]["public_key"],
                    at(&review["proof"]["issued_at"])
                ),
            );
            note(
                w,
                p,
                "Accept only after the independent comparison. This saves a private signed audit Record and retains original anchors and revocations. Deleting the current decision withholds it instead of restoring an older root.",
            );
            if admin {
                ask_button(
                    w,
                    p,
                    st,
                    "Accept independently compared Organ owner key",
                    What::RootAccept,
                    value.clone(),
                );
            }
        }
        _ => {}
    }
}

fn contact_paths(w: &mut World, p: NodeIdx, st: &St, result: &J, context: &J) {
    note(
        w,
        p,
        "Observed permitted paths; absence does not establish that no relationship exists.",
    );
    if result["partial"] == true {
        note(
            w,
            p,
            "Partial results: a depth, identity, proof, byte or time bound was reached, or evidence is unavailable.",
        );
    }
    let name = |uid: &str| -> String {
        let head = context["profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|profile| profile["uid"].as_str() == Some(uid))
            .and_then(|profile| profile["head"].as_str())
            .filter(|head| !head.is_empty());
        head.unwrap_or(uid).to_string()
    };
    for path in result["result"]["paths"].as_array().into_iter().flatten() {
        let identities = path["identities"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let names = identities
            .iter()
            .map(|identity| name(text(&identity["uid"], "")))
            .collect::<Vec<_>>()
            .join(" → ");
        line(
            w,
            p,
            &format!(
                "{} contacts away · {names}{}",
                identities.len().saturating_sub(1),
                if path["unilateral"] == true {
                    " · includes unilateral evidence"
                } else {
                    " · mutual disclosures"
                }
            ),
        );
        for proof in path["proofs"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|hop| hop.as_array().into_iter().flatten())
        {
            if let Some(record) = proof
                .as_str()
                .and_then(|proof| result["proof_records"][proof].as_str())
            {
                ask_button(
                    w,
                    p,
                    st,
                    "Inspect signed hop proof",
                    What::InspectContact,
                    json!(record),
                );
            }
        }
    }
}

/// An analysis of evidence: groups, reports, protocol context and what is withheld, 64 of each
/// per page. `pages` names the pager when the analysis has one.
pub fn analysis(
    w: &mut World,
    p: NodeIdx,
    st: &St,
    analysis: &J,
    checked: &J,
    page: usize,
    pages: Option<Page>,
) {
    line(
        w,
        p,
        &format!(
            "Checked {}. Analyze again to refresh this local snapshot.",
            at(checked)
        ),
    );
    note(
        w,
        p,
        "Raw quantities remain separate from policy-derived indices. Groups use identical meaning/unit versions, object and evidence class; there is no universal total.",
    );
    line(
        w,
        p,
        &format!(
            "Coverage: {} · policy {}",
            if analysis["partial"] == true {
                "partial; some evidence or paths are unavailable"
            } else {
                "permitted local evidence only"
            },
            text(&analysis["policy"], "")
        ),
    );
    let start = page.saturating_mul(64);
    let list = |key: &str| {
        analysis[key]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    };
    let (groups, rows, protocol, withheld) = (
        list("groups"),
        list("rows"),
        list("protocol"),
        list("withheld"),
    );
    if groups.is_empty() {
        note(
            w,
            p,
            "No counted outcomes match this view. Inspect the visible reports and source choices below; missing or withheld evidence does not prove zero contribution.",
        );
    }
    let quantity = |value: &J| text(&value["value"], "unavailable").to_string();
    let recorded = |value: &J| {
        value["decimal"]
            .as_str()
            .map(|d| format!("{d} (binary64 {})", show(&value["ieee754_binary64"])))
    };
    for group in groups.iter().skip(start).take(64) {
        line(
            w,
            p,
            &format!(
                "{} · raw {} · weighted index {} · reporting occurrences {} · rounded {} · capped {} · arithmetic unavailable {}",
                text(&group["level"], ""),
                quantity(&group["raw_quantity"]),
                quantity(&group["weighted_index"]),
                group["occurrences"],
                group["index_rounded"],
                group["capped"],
                group["arithmetic_error"]
            ),
        );
        let m = &group["measurement"];
        line(
            w,
            p,
            &format!(
                "Meaning {} revision {} · unit {}",
                text(&m["meaning"]["concept_uid"], ""),
                m["meaning"]["revision"],
                text(&m["unit"]["concept_uid"], "unspecified")
            ),
        );
        if m.is_object() {
            let (s, m) = (st.clone(), m.clone());
            look::button(
                w,
                p,
                "Analyze only this exact activity definition",
                move |w| {
                    s.edit_lists(w, |l| l.measurements = vec![m.clone()]);
                    s.touch(w, true);
                },
            );
        }
    }
    for row in rows.iter().skip(start).take(64) {
        line(
            w,
            p,
            &format!(
                "{} · reported {} · selected {} · disputed {} · withdrawn {} · contacts away {}",
                text(&row["level"], ""),
                quantity(&row["quantity"]),
                row["selected"],
                row["disputed"],
                row["withdrawn"],
                row["distance"]
            ),
        );
        line(
            w,
            p,
            &format!(
                "Original issuer {} · counterparty {} · occurrence evidence {}",
                text(&row["issuer"]["uid"], ""),
                text(&row["counterparty"]["uid"], ""),
                text(&row["source"], "")
            ),
        );
        if let Some(agreed) = recorded(&row["agreed_quantity"]) {
            line(
                w,
                p,
                &format!(
                    "Separately disclosed agreed canonical quantity: {agreed} · canonical unit {}",
                    text(&row["canonical_unit"]["concept_uid"], "not disclosed")
                ),
            );
        }
        if let Some(record) = row["records"]
            .as_array()
            .and_then(|r| r.first())
            .and_then(J::as_str)
        {
            record_button(w, p, st, "Open original evidence Record", record);
        }
        crate::remote::artifact_controls(w, p, st, row);
    }
    if !protocol.is_empty() {
        note(
            w,
            p,
            "Original Need and protocol context. Canonical quantities keep their recorded binary64 precision and are not added to activity amounts. Private accounting effects do not establish physical delivery or non-delivery.",
        );
    }
    for row in protocol.iter().skip(start).take(64) {
        let content = &row["content"];
        let number = |value: &J| recorded(value).unwrap_or_else(|| "unavailable".into());
        let description = match content["kind"].as_str() {
            Some("need") => format!("Receiver-authored Need: {}", quantity(&content["requested"])),
            Some("settled") => format!("Canonical settled quantity: {}", number(&content["quantity"])),
            Some("settlement_status") => format!("At that canonical settlement: settled {}; remaining then {}", number(&content["quantity"]), number(&content["remaining_after"])),
            Some("cancelled") => format!("Cancelled canonical quantity: {}", quantity(&content["quantity"])),
            Some("compensated") => "Private accounting compensation was reported; this does not establish physical non-delivery".into(),
            Some("dispute") => format!("Dispute active: {}", content["active"]),
            _ => "Protocol context unavailable".into(),
        };
        line(
            w,
            p,
            &format!(
                "{description} · {} · occurrence evidence {}",
                if row["current"] == true {
                    "current observed statement"
                } else {
                    "historical Need referenced by a report"
                },
                text(&row["source"], "")
            ),
        );
        if row["canonical_unit"].is_null()
            && matches!(
                content["kind"].as_str(),
                Some("settled" | "settlement_status" | "cancelled")
            )
        {
            note(
                w,
                p,
                "No immutable canonical unit definition was disclosed for this protocol quantity.",
            );
        }
        if let Some(record) = row["records"]
            .as_array()
            .and_then(|r| r.first())
            .and_then(J::as_str)
        {
            record_button(w, p, st, "Open original protocol evidence", record);
        }
        crate::remote::artifact_controls(w, p, st, row);
    }
    if !withheld.is_empty() {
        note(
            w,
            p,
            "Some source histories contain conflicts and are withheld. Inspect the original evidence; copies do not resolve conflicts by voting.",
        );
    }
    for row in withheld.iter().skip(start).take(64) {
        line(
            w,
            p,
            &format!("Withheld: {}", text(&row["reason"], "incomplete evidence")),
        );
        if let Some(record) = row["records"]
            .as_array()
            .and_then(|r| r.first())
            .and_then(J::as_str)
        {
            record_button(w, p, st, "Inspect withheld source evidence", record);
        }
        crate::remote::artifact_controls(w, p, st, row);
    }
    if let Some(pages) = pages {
        let longest = [groups, rows, protocol, withheld]
            .map(<[J]>::len)
            .into_iter()
            .max()
            .unwrap_or(0);
        pager(
            w,
            p,
            st,
            pages,
            page,
            longest.div_ceil(64).max(page + 1),
            "Previous evidence page",
            "Next evidence page",
        );
    }
}

fn claim_document(w: &mut World, p: NodeIdx, st: &St, result: &J, context: &J) {
    let record = result["record"].as_str();
    if let Some(record) = record {
        serving_button(w, p, st, record, 2);
    }
    let document = &result["document"];
    let statement = &document["statement"];
    if !statement.is_object() {
        return;
    }
    line(w, p, &provenance(&statement["authorship"]));
    line(
        w,
        p,
        &measurement_caption(&statement["descriptor"]["measurement"]),
    );
    if statement["withdrawn"] == true {
        line(
            w,
            p,
            "No current numerical claim: this signed revision withdraws the statement. An unavailable generated summary does not assert zero contribution.",
        );
    } else {
        line(
            w,
            p,
            &format!(
                "Publisher {} claims {}. As of {}; expires {}. Authority at last check: {}",
                identity(&statement["issuer"]),
                statement_line(statement),
                statement["as_of"],
                statement["expires_at"],
                result["authority_current"]
            ),
        );
    }
    if let Some(record) = record {
        ask_button(
            w,
            p,
            st,
            "Check locally using my source policy",
            What::ClaimCheck,
            json!(record),
        );
        ask_button(
            w,
            p,
            st,
            "Export original signed claim",
            What::ClaimExport,
            json!(record),
        );
        record_button(w, p, st, "Open claim Record and visibility", record);
    }
    if own(st, context, &statement["issuer"]) {
        ask_button(
            w,
            p,
            st,
            "Prepare a reviewed claim revision",
            What::ClaimRevise,
            json!({ "document": document, "withdrawn": false }),
        );
        ask_button(
            w,
            p,
            st,
            "Prepare a reviewed withdrawal",
            What::ClaimRevise,
            json!({ "document": document, "withdrawn": true }),
        );
    }
    if let Some(export) = result["export"].as_str() {
        let (s, export) = (st.clone(), export.to_string());
        look::button(w, p, "Copy original claim document", move |w| {
            w.copy_text(&export);
            s.say(w, "Original claim document copied");
        });
    }
}

/// What a check of a claim against the reader's evidence found.
pub fn claim_check(w: &mut World, p: NodeIdx, st: &St, result: &J, page: usize) {
    if result["kind"] == "credential_check" {
        line(
            w,
            p,
            &format!(
                "Issuer trusted for this exact activity: {}. Delivery quantity added: zero.",
                result["trusted_issuer_for_activity"]
            ),
        );
        note(
            w,
            p,
            "This checks current issuer authority, signed scope, expiry, withdrawal and your source filters. It does not verify physical delivery.",
        );
    }
    if result["kind"] == "claim_check" {
        let support = &result["support"];
        let state = match support["state"].as_str() {
            Some("partial_support") => "Partial support in visible evidence",
            Some("matches_visible_scope") => "Matches visible evidence",
            Some("at_least_supported_in_visible_scope") => {
                "At least this much is supported by visible evidence"
            }
            Some("visible_evidence_exceeds_claim") => "Visible evidence exceeds the stated amount",
            Some("arithmetic_unavailable") => "The total could not be calculated safely",
            _ => "Unknown: no counted evidence in this view",
        };
        line(
            w,
            p,
            &format!(
                "Publisher claims {}; this reader sees support {} · {state} · partial {}",
                text(&support["claimed"]["value"], "unavailable"),
                text(&support["observed"]["value"], "unknown"),
                support["partial"]
            ),
        );
        note(
            w,
            p,
            "Missing evidence is not proof of missing activity. This check uses the permitted evidence already on this Lince, under your source choices.",
        );
        analysis(
            w,
            p,
            st,
            &result["analysis"],
            &result["checked_at"],
            page,
            Some(Page::Analysis),
        );
    }
}

fn recipe_document(w: &mut World, p: NodeIdx, st: &St, result: &J) {
    let Some(record) = result["record"].as_str() else {
        return;
    };
    if result["authority_current"] == false {
        note(
            w,
            p,
            "Current publication authority is withheld. The previous signed output remains historical evidence; a fresh authorized review is needed for publication.",
        );
    }
    if result["current"] == false {
        note(
            w,
            p,
            "This recipe has been superseded and cannot publish new outputs.",
        );
    }
    let state = &result["state"];
    ask_button(
        w,
        p,
        st,
        "Refresh local publication status",
        What::RecipeInspect,
        json!(record),
    );
    line(
        w,
        p,
        &format!(
            "Automatic summary: {} · {} · checked {} · next {}",
            text(&state["mode"], ""),
            text(&state["status"], "pending"),
            state["checked_at"],
            state["next_at"]
        ),
    );
    ask_button(
        w,
        p,
        st,
        "Recompute from local permitted public evidence",
        What::RecipeRecompute,
        json!(record),
    );
    if let Some(revision) = state["revision"]
        .as_u64()
        .filter(|_| state["mode"] != "revoked")
    {
        for (caption, mode) in [
            ("Pause automatic publication", "paused"),
            ("Enable the reviewed automatic publication", "enabled"),
            ("Revoke this recipe and withdraw its output", "revoked"),
        ] {
            ask_button(
                w,
                p,
                st,
                caption,
                What::RecipeControl,
                json!({ "record": record, "revision": revision, "mode": mode }),
            );
        }
    }
    if let Some(output) = state["output"].as_str() {
        let (s, source) = (st.clone(), record.to_string());
        look::button(
            w,
            p,
            "Review sharing this recipe's changing outputs",
            move |w| share(w, &s, &source, 2, true),
        );
        ask_button(
            w,
            p,
            st,
            "Inspect the last signed output",
            What::ClaimInspect,
            json!(output),
        );
    }
    ask_button(
        w,
        p,
        st,
        "Prepare a fresh reviewed recipe revision",
        What::RecipeRevise,
        result["recipe"].clone(),
    );
    record_button(
        w,
        p,
        st,
        "Open private recipe Record and visibility",
        record,
    );
}

fn serving(w: &mut World, p: NodeIdx, st: &St, result: &Snapshot, at: usize) {
    let kind = result["kind"].as_str().unwrap_or("");
    if matches!(kind, "serving_preview" | "serving_inspection") {
        if result["review"]["request"]["scope"] == "recipe" {
            note(
                w,
                p,
                "This approves changing totals, counts, dates and availability within the exact displayed recipe permit. The displayed output is an example. Each future document keeps its own expiry. Pause stops recipe sharing; revocation can serve a signed withdrawal. A new recipe, meaning, audience or signing permit requires another review.",
            );
        }
        line(
            w,
            p,
            &format!(
                "Original document hash {} · serving ends {}",
                result["artifact_hash"], result["review"]["expires_at"]
            ),
        );
        if let Some(document) = result.text(JsonPart::ReviewedArtifact) {
            let total = document.page_count();
            line(
                w,
                p,
                &format!("Exact document · page {} of {total}", at.min(total - 1) + 1),
            );
            let page = paged(w, p, document, at);
            pager(
                w,
                p,
                st,
                Page::Serving,
                page,
                total,
                "Previous document page",
                "Next document page",
            );
        }
        ask_button(
            w,
            p,
            st,
            "Copy original minimal document",
            What::ArtifactText,
            json!({ "artifact": result["review"]["artifact"], "notice": "Original minimal document copied; the private approval and source reference are excluded." }),
        );
        if kind == "serving_preview" {
            ask_button(
                w,
                p,
                st,
                "Enable exactly reviewed evidence sharing",
                What::ServingPublish,
                (**result).clone(),
            );
        }
    }
    let entries: &[J] = match kind {
        "serving_list" => result["entries"].as_array().map_or(&[], Vec::as_slice),
        "serving_permission" | "serving_inspection" => std::slice::from_ref(&**result),
        _ => &[],
    };
    for entry in entries {
        let Some(record) = entry["record"].as_str() else {
            continue;
        };
        line(
            w,
            p,
            &format!(
                "Approval {record} · {} · current {} · reviewed document {} · expires {}",
                if entry["scope"] == "recipe" {
                    "changing recipe outputs"
                } else {
                    "fixed document"
                },
                entry["current"],
                entry["artifact_hash"],
                entry["expires_at"]
            ),
        );
        ask_button(
            w,
            p,
            st,
            "Inspect private serving approval",
            What::ServingInspect,
            json!(record),
        );
        record_button(w, p, st, "Open private approval Record", record);
        ask_button(
            w,
            p,
            st,
            "Stop this serving approval",
            What::ServingStop,
            json!(record),
        );
    }
    if let Some(next) = result["next"].as_str() {
        ask_button(
            w,
            p,
            st,
            "Older serving approvals",
            What::ServingList,
            json!(next),
        );
    }
}

fn custody_outbox(w: &mut World, p: NodeIdx, st: &St, result: &J) {
    let rows: Vec<&J> = if result["kind"] == "custody_delivery" {
        vec![&result["job"]]
    } else {
        result["rows"].as_array().into_iter().flatten().collect()
    };
    for row in rows {
        let state = match row["state"].as_str() {
            Some("pending") => "Queued",
            Some("sending") => "Sending",
            Some("stored") => "Custodian acknowledged retention",
            Some("held") => "Waiting for permission",
            Some("failed") => "Failed after bounded attempts",
            Some("cancelled") => "Further sending cancelled",
            _ => "Expired",
        };
        line(
            w,
            p,
            &format!(
                "{} · {state} · {} bytes sent · {} attempts · {}",
                text(&row["offer"]["artifact"], ""),
                row["sent_bytes"],
                row["attempts"],
                text(&row["error"], "")
            ),
        );
        if matches!(
            row["state"].as_str(),
            Some("pending" | "sending" | "held" | "failed")
        ) && let (Some(record), Some(hash)) =
            (row["record"].as_str(), row["offer_hash"].as_str())
        {
            ask_button(
                w,
                p,
                st,
                "Cancel this reviewed delivery",
                What::CustodyCancel,
                json!({ "record": record, "offer_hash": hash }),
            );
        }
    }
    if let Some(next) = result["next"].as_i64() {
        ask_button(
            w,
            p,
            st,
            "Next forwarding jobs page",
            What::CustodyOutbox,
            json!(next),
        );
    }
}
