//! The sections of the Trust Castle: the controls of each. What the Cell answers shows below the
//! section (`crate::results`); asking around keeps its own replies (`crate::remote`).

use crate::form::{F, Scope, T};
use crate::runs::What;
use crate::state::{REVIEW_CLAIM, REVIEW_CONTACT, REVIEW_RECIPE};
use crate::ui::{
    St, add_rules, admin_part, ask_button, choice, choice_then, line, note, part, rules, show, text,
};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use serde_json::Value as J;
use std::sync::Arc;

/// Builds section `section` (its place in `state::SECTIONS`).
pub fn build(w: &mut World, p: NodeIdx, st: &St, section: usize) {
    match section {
        0 => contacts(w, p, st),
        1 => paths(w, p, st),
        2 => analysis(w, p, st),
        3 => crate::remote::build(w, p, st),
        4 => roots(w, p, st),
        5 => serving(w, p, st),
        6 => custody(w, p, st),
        7 => claims(w, p, st),
        _ => recipes(w, p, st),
    }
}

/// An identity as "kind:uid".
pub fn identity(v: &J) -> String {
    format!("{}:{}", text(&v["kind"], ""), text(&v["uid"], ""))
}

fn contacts(w: &mut World, p: NodeIdx, st: &St) {
    look::label(w, p, crate::ui::CAPTION, look::INK, "Disclose a contact");
    admin_part(w, p, st, |w, p, st| {
        choice(
            w,
            p,
            st,
            F::IssuerOrgan,
            &["Issuer: my Person", "Issuer: this Organ"],
        );
    });
    choice(
        w,
        p,
        st,
        F::ContactOrgan,
        &["Contact kind: Person", "Contact kind: Organ"],
    );
    st.texts.input(w, p, T::Contact, "Contact profile Record");
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| Some(w.get(s.context)),
        move |w, p, context| {
            let person = s2.person();
            for profile in context["profiles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|profile| profile["uid"].as_str() != Some(&*person))
                .take(12)
            {
                let (s, uid, organ) = (
                    s2.clone(),
                    Arc::<str>::from(text(&profile["uid"], "")),
                    profile["kind"] == "organ",
                );
                look::button(
                    w,
                    p,
                    &format!("Choose {}", text(&profile["head"], "profile")),
                    move |w| {
                        s.texts.set(w, T::Contact as usize, &uid);
                        s.set_flag(w, F::ContactOrgan, usize::from(organ));
                        s.touch(w, true);
                    },
                );
            }
        },
    );
    choice(
        w,
        p,
        st,
        F::Public,
        &[
            "Publication audience: selected (private)",
            "Publication audience: public",
        ],
    );
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| (s.flag(w, F::Public) == 0).then_some(()),
        move |w, p, ()| {
            s2.texts.input(
                w,
                p,
                T::Readers,
                "Other viewers: person:r_… or organ:r_… (comma separated)",
            );
            note(
                w,
                p,
                "Your acting Person is included explicitly. Record visibility remains private until separately shared.",
            );
        },
    );
    st.texts.input(w, p, T::Term, "Term in days (1–366)");
    st.texts.input(
        w,
        p,
        T::Revision,
        "Current issuer revision (0 for a first disclosure)",
    );
    choice(
        w,
        p,
        st,
        F::Withdrawn,
        &[
            "Statement: I know this contact",
            "Statement: withdraw this relationship",
        ],
    );
    ask_button(
        w,
        p,
        st,
        "Preview exact disclosure",
        What::PreviewContact,
        J::Null,
    );
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| Some(w.get(s.reviews[REVIEW_CONTACT])).filter(|r| r.is_object()),
        move |w, p, review| {
            let document = &review["review"]["document"];
            let statement = &document["statement"];
            line(
                w,
                p,
                &format!(
                    "Issuer: {} · Contact: {} · revision {} · expires {}",
                    text(&statement["issuer"]["uid"], ""),
                    text(&statement["contact"]["uid"], ""),
                    statement["revision"],
                    statement["expires_at"]
                ),
            );
            line(
                w,
                p,
                &format!(
                    "Audience: {} · signing key {}",
                    statement["audience"],
                    text(&document["key_id"], "")
                ),
            );
            ask_button(
                w,
                p,
                &s2,
                "Sign and retain reviewed disclosure",
                What::PublishContact,
                (*review).clone(),
            );
        },
    );
    look::label(
        w,
        p,
        crate::ui::CAPTION,
        look::INK,
        "Import signed evidence",
    );
    note(
        w,
        p,
        "A key inside a disclosure does not establish identity. Receive the Person profile and compare the key or fingerprint independently before recognizing it. Recognize Organ roots independently through normal Organ identity controls.",
    );
    st.texts
        .input(w, p, T::Import, "Portable contact disclosure");
    ask_button(
        w,
        p,
        st,
        "Compare candidate Person signing key",
        What::PreviewIdentity,
        J::Null,
    );
    ask_button(
        w,
        p,
        st,
        "Verify and retain imported disclosure",
        What::ImportContact,
        J::Null,
    );
}

fn paths(w: &mut World, p: NodeIdx, st: &St) {
    look::label(
        w,
        p,
        crate::ui::CAPTION,
        look::INK,
        "Search my permitted contact evidence",
    );
    choice(
        w,
        p,
        st,
        F::AnchorOrgan,
        &["Anchor kind: Person", "Anchor kind: Organ"],
    );
    st.texts.input(
        w,
        p,
        T::Anchor,
        "Starting profile Record (does not change reader permissions)",
    );
    st.texts
        .input(w, p, T::Depth, "Maximum contacts away (1–6)");
    choice(
        w,
        p,
        st,
        F::Unilateral,
        &[
            "Mutual disclosures only",
            "Include labelled unilateral paths",
        ],
    );
    st.texts.input(
        w,
        p,
        T::Excluded,
        "Exclude everywhere: typed profile identities",
    );
    rules(
        w,
        p,
        st,
        &[
            Scope::Target,
            Scope::Intermediary,
            Scope::Issuer,
            Scope::Counterparty,
            Scope::Endpoint,
        ],
    );
    add_rules(
        w,
        p,
        st,
        &[
            ("Add target inclusion", Scope::Target, false),
            ("Add target exclusion", Scope::Target, true),
            ("Add intermediary inclusion", Scope::Intermediary, false),
            ("Add intermediary exclusion", Scope::Intermediary, true),
            ("Add issuer inclusion", Scope::Issuer, false),
            ("Add issuer exclusion", Scope::Issuer, true),
            ("Add counterparty inclusion", Scope::Counterparty, false),
            ("Add counterparty exclusion", Scope::Counterparty, true),
            ("Add query endpoint inclusion", Scope::Endpoint, false),
            ("Add query endpoint exclusion", Scope::Endpoint, true),
        ],
    );
    note(
        w,
        p,
        "Conditions combine with OR; criteria within one condition use AND. Exclusions win. Proximity is a local contact setting, separate from hops and reliability.",
    );
    ask_button(
        w,
        p,
        st,
        "Find permitted observed paths",
        What::ContactPaths,
        J::Null,
    );
}

/// An exact activity definition, as the Cell wrote it.
pub fn measurement_caption(m: &J) -> String {
    let unit = &m["unit"];
    let unit = if unit.is_object() {
        format!(
            "{} v{} / {}",
            text(&unit["concept_uid"], ""),
            unit["revision"],
            show(&unit["definition_hash"])
        )
    } else {
        "none".into()
    };
    let meaning = &m["meaning"];
    format!(
        "Activity {} · Vocabulary {} · definition v{} / {} · unit {unit} · object {}",
        text(&meaning["concept_uid"], ""),
        text(&meaning["vocabulary_uid"], ""),
        meaning["revision"],
        show(&meaning["definition_hash"]),
        text(&m["object_commitment"], "none")
    )
}

fn analysis(w: &mut World, p: NodeIdx, st: &St) {
    look::label(
        w,
        p,
        crate::ui::CAPTION,
        look::INK,
        "Analyze permitted Transfer evidence",
    );
    note(
        w,
        p,
        "This profile is separate from your reader identity and the contact-path anchor. Person history requires explicit attribution; Organ membership does not inherit it.",
    );
    st.texts
        .input(w, p, T::Subject, "Profile Record being analyzed");
    choice(
        w,
        p,
        st,
        F::SubjectOrgan,
        &["Subject: Person", "Subject: Organ"],
    );
    choice(w, p, st, F::Receiving, &["Role: giving", "Role: receiving"]);
    choice(
        w,
        p,
        st,
        F::People,
        &[
            "Counterparty: Organ",
            "Counterparty: explicitly attributed Person",
        ],
    );
    choice(
        w,
        p,
        st,
        F::Paths,
        &[
            "Use visible local evidence without a path requirement",
            "Require the configured contact paths",
        ],
    );
    choice(
        w,
        p,
        st,
        F::AllVisible,
        &[
            "Count only selected issuers or path-qualified counterparties",
            "My policy counts all permitted issuers",
        ],
    );
    note(
        w,
        p,
        "Select included issuers or require contact paths before counting contributions. Recognizing a signing key alone does not make its reports a source you rely on. Counting all visible issuers is an explicit local choice.",
    );
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| (s.flag(w, F::Paths) == 1).then(|| w.get(s.lists).path_exclusions.clone()),
        move |w, p, exclusions| {
            s2.texts.input(
                w,
                p,
                T::IdentityBudget,
                "Maximum identities in contact paths (1–1024)",
            );
            if !exclusions.is_empty() {
                line(
                    w,
                    p,
                    &format!(
                        "Additional saved path-only exclusions: {}",
                        exclusions
                            .iter()
                            .map(identity)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
                let s = s2.clone();
                look::button(w, p, "Clear additional path-only exclusions", move |w| {
                    s.edit_lists(w, |l| l.path_exclusions.clear());
                    s.touch(w, true);
                });
            }
        },
    );
    choice(
        w,
        p,
        st,
        F::Level0,
        &[
            "Excluded: Need-linked receiver confirmation with settlement",
            "Included: Need-linked receiver confirmation with settlement",
        ],
    );
    choice(
        w,
        p,
        st,
        F::Level1,
        &[
            "Excluded: Receiver confirmation",
            "Included: Receiver confirmation",
        ],
    );
    choice(
        w,
        p,
        st,
        F::Level2,
        &["Excluded: Giver claim", "Included: Giver claim"],
    );
    st.texts
        .input(w, p, T::Weight0, "Need-linked receiver weight (0–100)");
    st.texts.input(w, p, T::Weight1, "Receiver weight (0–100)");
    st.texts.input(w, p, T::Weight2, "Giver weight (0–100)");
    st.texts.input(
        w,
        p,
        T::Weight3,
        "Weight retained for each additional contact hop (0–1)",
    );
    st.texts.input(
        w,
        p,
        T::Cap0,
        "Index cap per issuer and measurement (optional)",
    );
    st.texts.input(
        w,
        p,
        T::Cap1,
        "Index cap per first contact and measurement (optional; requires paths)",
    );
    st.texts
        .input(w, p, T::From, "Reported from (e.g. 2026-10-01T00:00:00Z)");
    st.texts.input(
        w,
        p,
        T::Until,
        "Reported before (optional, same date format)",
    );
    let s = st.clone();
    look::status(w, p, "Activity definitions", move |w| {
        let n = w.get(s.lists).measurements.len();
        format!(
            "Activity definitions selected: {}",
            if n == 0 {
                "all permitted meanings, kept in separate groups".to_string()
            } else {
                n.to_string()
            }
        )
        .into()
    });
    st.texts
        .input(w, p, T::Concept, "Activity Concept identity");
    st.texts
        .input(w, p, T::Unit, "Unit Concept identity (optional)");
    ask_button(
        w,
        p,
        st,
        "Select exact activity and unit versions",
        What::ResolveMeasurement,
        J::Null,
    );
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| Some(w.get(s.lists).measurements.clone()).filter(|m| !m.is_empty()),
        move |w, p, measurements| {
            for m in &measurements {
                line(w, p, &measurement_caption(m));
            }
            let s = s2.clone();
            look::button(w, p, "Use all permitted activity definitions", move |w| {
                s.edit_lists(w, |l| l.measurements.clear());
                s.touch(w, true);
            });
        },
    );
    note(
        w,
        p,
        "Issuer and counterparty conditions (in Paths) apply to this analysis. Endpoint conditions are saved for deliberate remote searches; this local search contacts no remote node.",
    );
    ask_button(w, p, st, "Analyze local evidence", What::Analyze, J::Null);
    st.texts.input(w, p, T::Name, "Private saved query name");
    ask_button(
        w,
        p,
        st,
        "Save this query privately",
        What::SaveQuery,
        J::Null,
    );
    ask_button(w, p, st, "My saved queries", What::ListQueries, J::Null);
}

/// "Open full trust analysis", under a section's title while the castle shows it alone.
fn full_analysis(w: &mut World, p: NodeIdx, st: &St) {
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| w.get(s.focus).map(|_| ()),
        move |w, p, ()| {
            let s = s2.clone();
            look::button(w, p, "Open full trust analysis", move |w| {
                w.set(s.focus, None)
            });
        },
    );
}

fn roots(w: &mut World, p: NodeIdx, st: &St) {
    look::label(
        w,
        p,
        crate::ui::CAPTION,
        look::INK,
        "Independently recognize an Organ owner key",
    );
    full_analysis(w, p, st);
    note(
        w,
        p,
        "Use retained public key-control evidence and compare the full fingerprint through an independent channel. The owner's key can remain offline. Accepting an owner identity permits verification of its future signed statements and roster updates; it does not establish reliability or delivery. The local review lasts five minutes.",
    );
    st.texts
        .input(w, p, T::RootSubject, "Existing Organ Record UID");
    st.texts
        .input(w, p, T::RootDocument, "Public key-control proof");
    ask_button(
        w,
        p,
        st,
        "Inspect retained Organ root history",
        What::RootInspect,
        J::Null,
    );
    ask_button(
        w,
        p,
        st,
        "Preview exact owner-key recognition",
        What::RootPreview,
        J::Null,
    );
    admin_part(w, p, st, |w, p, st| {
        ask_button(
            w,
            p,
            st,
            "Issue public key-control proof on this owner device",
            What::RootExport,
            J::Null,
        );
    });
}

const SERVING_KINDS: [&str; 3] = [
    "Evidence type: receipt",
    "Evidence type: contact",
    "Evidence type: claim",
];

fn serving(w: &mut World, p: NodeIdx, st: &St) {
    look::label(
        w,
        p,
        crate::ui::CAPTION,
        look::INK,
        "Share minimal signed evidence with queries",
    );
    full_analysis(w, p, st);
    note(
        w,
        p,
        "The approval stays private. Share one fixed signed document, or explicitly allow a recipe's changing outputs within its reviewed meaning, audience and permit term. No included Organ conditions means private. Device and contact Answer consent and a current accepted representative roster are required. This is sharing permission, not a retention promise or physical-delivery confirmation.",
    );
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| Some(s.flag(w, F::ServingRecipe) == 1),
        move |w, p, recipe| {
            s2.texts.input(
                w,
                p,
                T::ServingSource,
                if recipe {
                    "Owned claim recipe Record UID"
                } else {
                    "Owned evidence Record UID"
                },
            );
            s2.texts.input(
                w,
                p,
                T::ServingTerm,
                if recipe {
                    "Serving term in seconds (limited by recipe permit)"
                } else {
                    "Serving term in seconds (shortened to original expiry)"
                },
            );
        },
    );
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| (s.flag(w, F::ServingKind) == 2).then_some(()),
        move |w, p, ()| {
            choice_then(
                w,
                p,
                &s2,
                F::ServingRecipe,
                &[
                    "Sharing: fixed claim document only",
                    "Sharing: current and future outputs of this exact recipe",
                ],
                |w, st, _| st.set_page(w, crate::state::Page::Serving, 0),
            );
        },
    );
    choice_then(w, p, st, F::ServingKind, &SERVING_KINDS, |w, st, _| {
        st.set_flag(w, F::ServingRecipe, 0);
        st.set_page(w, crate::state::Page::Serving, 0);
    });
    rules(w, p, st, &[Scope::Serving]);
    add_rules(
        w,
        p,
        st,
        &[
            ("Include query readers", Scope::Serving, false),
            ("Exclude query readers", Scope::Serving, true),
        ],
    );
    note(
        w,
        p,
        "Choose organ:r_… identities and optional contact Proximity ranges. Inclusions use OR; criteria within each condition use AND; exclusions win. Person-only signed audiences never become Organ grants.",
    );
    ask_button(
        w,
        p,
        st,
        "Preview exact evidence sharing",
        What::ServingPreview,
        J::Null,
    );
    ask_button(
        w,
        p,
        st,
        "List my serving approvals",
        What::ServingList,
        J::Null,
    );
    note(
        w,
        p,
        "Stopping deletes the approval Record and prevents new fetches. Earlier permissions do not reactivate; already received bytes cannot be recalled. Fixed sharing never includes future outputs. Recipe sharing stays bound to the exact reviewed permit and private recipe revision.",
    );
}

fn custody(w: &mut World, p: NodeIdx, st: &St) {
    look::label(
        w,
        p,
        crate::ui::CAPTION,
        look::INK,
        "Retain public signed evidence for others",
    );
    note(
        w,
        p,
        "Custody is optional and off by default. A signed acknowledgment promises retained bytes until expiry; it is not a contribution or confirmation of physical delivery. Full storage refuses new promises. Disabling serving does not erase an existing retention commitment.",
    );
    ask_button(
        w,
        p,
        st,
        "Load current custody settings",
        What::CustodyLoad,
        J::Null,
    );
    admin_part(w, p, st, |w, p, st| {
        choice(
            w,
            p,
            st,
            F::CustodyEnabled,
            &["Proposed custody: disabled", "Proposed custody: enabled"],
        );
        choice(
            w,
            p,
            st,
            F::CustodyForwarding,
            &[
                "Proposed evidence forwarding: disabled",
                "Proposed evidence forwarding: enabled",
            ],
        );
        note(
            w,
            p,
            "Forwarding covers only my existing Public evidence-serving approvals and accepted Public custody copies. Public gossip and Send consent for the chosen contacts must also be enabled. Each displayed policy authorizes at most three attempts per original and peer; reapplying it explicitly authorizes a new attempt set for failed deliveries.",
        );
        st.texts.input(
            w,
            p,
            T::CustodyStorage,
            "Retained payload quota (bytes, maximum 1 GiB)",
        );
        st.texts
            .input(w, p, T::CustodyItems, "Retained originals (maximum 4096)");
        st.texts.input(
            w,
            p,
            T::CustodyTerm,
            "Maximum retention (seconds, maximum one year)",
        );
        rules(
            w,
            p,
            st,
            &[
                Scope::CustodySender,
                Scope::CustodyReader,
                Scope::CustodyForwardPeer,
            ],
        );
        add_rules(
            w,
            p,
            st,
            &[
                ("Include custody sender", Scope::CustodySender, false),
                ("Exclude custody sender", Scope::CustodySender, true),
                ("Include custody reader", Scope::CustodyReader, false),
                ("Exclude custody reader", Scope::CustodyReader, true),
                ("Include forwarding peer", Scope::CustodyForwardPeer, false),
                ("Exclude forwarding peer", Scope::CustodyForwardPeer, true),
            ],
        );
        ask_button(
            w,
            p,
            st,
            "Apply the displayed custody policy",
            What::CustodySave,
            J::Null,
        );
        ask_button(
            w,
            p,
            st,
            "Clean expired custody payloads",
            What::CustodyCleanup,
            J::Null,
        );
    });
    ask_button(
        w,
        p,
        st,
        "List my retained evidence",
        What::CustodyInventory,
        J::Null,
    );
    ask_button(
        w,
        p,
        st,
        "List evidence forwarding jobs",
        What::CustodyOutbox,
        J::Null,
    );
}

pub const CATEGORIES: [&str; 3] = ["Experience claim", "Credential", "Activity recommendation"];

/// What a claim's publisher declares about how it was made.
pub fn provenance(authorship: &J) -> String {
    let generated = authorship;
    if generated["kind"] != "generated" {
        return "Publisher declares a manual claim".into();
    }
    format!(
        "Publisher declares a generated claim from recipe {} revision {} · state {} · partial inputs {}. This signature does not verify recipe execution.",
        show(&generated["recipe"]),
        generated["revision"],
        show(&generated["state"]),
        generated["partial"]
    )
}

/// A claim statement in one line: who publishes what about whom.
pub fn statement_line(statement: &J) -> String {
    let d = &statement["descriptor"];
    format!(
        "{} {} · {} · {}",
        show(&statement["comparator"]),
        show(&statement["amount"]["value"]),
        show(&d["metric"]),
        show(&d["level"])
    )
}

/// The profile claim being inspected, with the two questions about it and the check kept of it.
fn profile(w: &mut World, p: NodeIdx, st: &St) {
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| {
            w.get(s.lists)
                .snapshot
                .clone()
                .map(|d| (d, w.get(s.result)))
        },
        move |w, p, (document, result)| {
            let st = &s2;
            let statement = &document["statement"];
            let d = &statement["descriptor"];
            look::label(
                w,
                p,
                crate::ui::CAPTION,
                look::INK,
                "Profile claim snapshot",
            );
            line(w, p, &measurement_caption(&d["measurement"]));
            line(
                w,
                p,
                &format!(
                    "{} · {} · reporting period {} to {}",
                    show(&d["role"]),
                    show(&d["level"]),
                    crate::ui::at(&d["from"]),
                    crate::ui::at(&d["until"])
                ),
            );
            if statement["withdrawn"] == true {
                line(
                    w,
                    p,
                    "This snapshot withdraws the claim; it asserts no current contribution total.",
                );
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            if statement["expires_at"].as_i64().is_some_and(|at| at <= now) {
                line(
                    w,
                    p,
                    "This profile snapshot has expired. Obtain a newer signed revision before checking current support.",
                );
            }
            line(
                w,
                p,
                &format!(
                    "Profile claim snapshot: {} · issuer {} · {} · revision {}",
                    text(&statement["title"], ""),
                    identity(&statement["issuer"]),
                    statement_line(statement),
                    statement["revision"]
                ),
            );
            line(
                w,
                p,
                &format!(
                    "As of {}; expires {}. {}. The profile does not establish its amount or identity. Retained newer withdrawals and conflicts take precedence when checked.",
                    statement["as_of"],
                    statement["expires_at"],
                    provenance(&statement["authorship"])
                ),
            );
            ask_button(
                w,
                p,
                st,
                "Inspect snapshot signing authority without importing",
                What::ClaimInspectSnapshot,
                J::Null,
            );
            ask_button(
                w,
                p,
                st,
                "Check snapshot locally using my source policy",
                What::ClaimCheckSnapshot,
                J::Null,
            );
            if let Some(check) = st.cached_check(w, &document) {
                note(
                    w,
                    p,
                    &format!(
                        "Cached independent local check at {} for this exact document and source policy. It may be stale; explicitly check again to refresh. No remote search runs in the background.",
                        check["checked_at"]
                    ),
                );
                if !matches!(
                    result["kind"].as_str(),
                    Some("claim_check" | "credential_check")
                ) {
                    crate::results::claim_check(w, p, st, &check, 0);
                }
            }
        },
    );
}

fn claims(w: &mut World, p: NodeIdx, st: &St) {
    profile(w, p, st);
    look::label(
        w,
        p,
        crate::ui::CAPTION,
        look::INK,
        "Profile claims and independent checking",
    );
    note(
        w,
        p,
        "A signature identifies the publisher. It does not verify the amount. Claims use one exact activity definition, role, evidence class and period from the Analysis section. The reader keeps their own source choices.",
    );
    note(
        w,
        p,
        "Issuer, private/public audience, extra viewers and term use the disclosure controls in Contacts. A public signed payload does not widen its private holder Record.",
    );
    choice(w, p, st, F::ClaimCategory, &CATEGORIES);
    st.texts.input(w, p, T::ClaimTitle, "Claim title");
    st.texts
        .input(w, p, T::ClaimAmount, "Declared amount or count");
    choice(
        w,
        p,
        st,
        F::ClaimExact,
        &["Comparator: at least", "Comparator: exact"],
    );
    choice(
        w,
        p,
        st,
        F::ClaimMetric,
        &[
            "Metric: raw activity quantity",
            "Metric: reporting occurrences (including zero reports)",
            "Metric: occurrences with positive reported quantity",
        ],
    );
    st.texts.input(
        w,
        p,
        T::ClaimAsOf,
        "As of (optional RFC3339; empty means now)",
    );
    st.texts.input(
        w,
        p,
        T::ClaimId,
        "Public claim identifier (empty starts a new claim)",
    );
    st.texts
        .input(w, p, T::ClaimRevision, "Expected current claim revision");
    choice_then(
        w,
        p,
        st,
        F::ClaimWithdrawn,
        &[
            "This revision states a claim",
            "This revision withdraws the claim",
        ],
        |w, st, on| {
            if on == 1 {
                st.texts.set(w, T::ClaimAmount as usize, "0");
            }
        },
    );
    ask_button(
        w,
        p,
        st,
        "Preview exact manual claim",
        What::ClaimPreview,
        J::Null,
    );
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| Some(w.get(s.reviews[REVIEW_CLAIM])).filter(|r| r.is_object()),
        move |w, p, review| {
            let statement = &review["review"]["document"]["statement"];
            line(w, p, &provenance(&statement["authorship"]));
            line(
                w,
                p,
                &measurement_caption(&statement["descriptor"]["measurement"]),
            );
            line(
                w,
                p,
                &format!(
                    "Publisher {} · subject {} · {} · audience {} · expires {}",
                    identity(&statement["issuer"]),
                    identity(&statement["descriptor"]["subject"]),
                    statement_line(statement),
                    statement["audience"],
                    statement["expires_at"]
                ),
            );
            ask_button(
                w,
                p,
                &s2,
                "Sign and retain the reviewed claim",
                What::ClaimPublish,
                (*review).clone(),
            );
        },
    );
    st.texts
        .input(w, p, T::ClaimImport, "Original signed claim to retain");
    ask_button(
        w,
        p,
        st,
        "Verify and retain claim",
        What::ClaimImport,
        J::Null,
    );
    ask_button(
        w,
        p,
        st,
        "My retained claims about the selected profile",
        What::ClaimList,
        J::Null,
    );
}

fn conditions(list: &J) -> String {
    let Some(list) = list.as_array().filter(|l| !l.is_empty()) else {
        return "none configured".into();
    };
    list.iter()
        .map(
            |c| match c["identities"].as_array().filter(|i| !i.is_empty()) {
                Some(ids) => ids.iter().map(identity).collect::<Vec<_>>().join(" or "),
                None => "any permitted identity".into(),
            },
        )
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn recipes(w: &mut World, p: NodeIdx, st: &St) {
    look::label(
        w,
        p,
        crate::ui::CAPTION,
        look::INK,
        "Reviewed automatic local summaries",
    );
    note(
        w,
        p,
        "Reuse the claim's activity, issuer, audience and output term (Claims, Analysis and Contacts). Only publication-approved receipt evidence enters this summary. Private Transfers, accounting, contact paths and known/proximity criteria are excluded. No remote Ask around runs automatically.",
    );
    st.texts
        .input(w, p, T::Recipe, "Recipe identity (empty for a new recipe)");
    st.texts
        .input(w, p, T::RecipeRevision, "Current recipe revision");
    st.texts
        .input(w, p, T::PermitDays, "Signing permit lifetime in days");
    st.texts
        .input(w, p, T::Refresh, "Local refresh interval in seconds");
    choice(
        w,
        p,
        st,
        F::RecipeEnabled,
        &[
            "Save paused after approval",
            "Start automatic updates after approval",
        ],
    );
    ask_button(
        w,
        p,
        st,
        "Review exact automatic-publication scope",
        What::RecipePreview,
        J::Null,
    );
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| Some(w.get(s.reviews[REVIEW_RECIPE])).filter(|r| r.is_object()),
        move |w, p, review| {
            let definition = &review["review"]["recipe"]["definition"];
            let (terms, inputs) = (&definition["terms"], &definition["inputs"]);
            let d = &terms["descriptor"];
            line(
                w,
                p,
                &format!(
                    "Actual reviewed source policy: all-visible counting {} · included issuers {} · excluded issuers {} · included counterparties {} · excluded counterparties {} · exclude everywhere {}",
                    inputs["rely_on_all_visible"],
                    conditions(&inputs["issuers"]["include"]),
                    conditions(&inputs["issuers"]["exclude"]),
                    conditions(&inputs["counterparties"]["include"]),
                    conditions(&inputs["counterparties"]["exclude"]),
                    inputs["exclude_everywhere"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(identity)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
            line(
                w,
                p,
                &format!(
                    "Output {} · role {} · evidence {} · {} comparator · counterparty basis {} · period {} to {}. Raw evidence is published; policy-weighted indices are not.",
                    show(&d["metric"]),
                    show(&d["role"]),
                    show(&d["level"]),
                    show(&terms["comparator"]),
                    show(&d["counterparty_basis"]),
                    crate::ui::at(&d["from"]),
                    crate::ui::at(&d["until"])
                ),
            );
            line(
                w,
                p,
                &format!(
                    "Permit for {} to update claim {} about {} until {}. Each output lasts at most {} seconds. Starting claim revision {}.",
                    identity(&terms["issuer"]),
                    show(&terms["claim"]),
                    identity(&d["subject"]),
                    terms["expires_at"],
                    terms["lifetime_seconds"],
                    definition["starting_claim_revision"]
                ),
            );
            line(w, p, &measurement_caption(&d["measurement"]));
            line(
                w,
                p,
                &format!(
                    "Approved audience: {}. Public signing permit identifies Cell {} of Organ {}, key {}. Private controller and input policy remain outside the generated document.",
                    terms["audience"],
                    show(&terms["delegate"]["cell"]),
                    show(&terms["delegate"]["organ"]),
                    show(&terms["delegate"]["public_key"])
                ),
            );
            note(
                w,
                p,
                "The publisher signs a bounded calculation statement. Readers still choose their own sources and check original evidence. Unavailable inputs produce an explicit withdrawal/status rather than an invented zero.",
            );
            ask_button(
                w,
                p,
                &s2,
                "Sign and save this exact publication permit",
                What::RecipeSave,
                (*review).clone(),
            );
        },
    );
    ask_button(
        w,
        p,
        st,
        "My private publication recipes",
        What::RecipeList,
        J::Null,
    );
}
