//! Asking around for original evidence: the questions are reviewed first, then started as a run
//! that follows the Cell's transient job (`runs::What::RemoteStart`), and what it collected is
//! verified and analysed together with the local evidence. Nothing is sent before Start, and
//! nothing is imported by itself.

use crate::form::F;
use crate::runs::What;
use crate::snapshot::{JsonPart, PAGE_CHARACTERS, Snapshot};
use crate::state::Page;
use crate::ui::{St, ask_button, choice, line, note, pager, part, record_button, show, text};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use serde_json::{Value as J, json};
use std::sync::Arc;

pub fn build(w: &mut World, p: NodeIdx, st: &St) {
    look::label(
        w,
        p,
        crate::ui::CAPTION,
        look::INK,
        "Ask around for original evidence",
    );
    note(
        w,
        p,
        "Review the actual public questions and pinned contacts before sending. Your weights, source policy and reader identity stay local unless named in the reviewed question. Work lasts at most 15 seconds; closing or changing this view cancels it. No automatic import or Transfer effects.",
    );
    choice(
        w,
        p,
        st,
        F::IncludeContacts,
        &[
            "Include disclosed contacts about subject: no",
            "Include disclosed contacts about subject: yes",
        ],
    );
    ask_button(
        w,
        p,
        st,
        "Review questions and replace prior transient query",
        What::RemotePreview,
        J::Null,
    );
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| Some(w.get(s.remote.local)).filter(|l| l["local"].is_object()),
        move |w, p, local| {
            crate::results::analysis(w, p, &s2, &local["local"], &J::Null, 0, None);
        },
    );
    review(w, p, st);
    job(w, p, st);
    verified(w, p, st);
    progress(w, p, st);
    document(w, p, st);
    let s = st.clone();
    part(
        w,
        p,
        move |w| {
            w.with(s.remote.progress, |r| {
                r["notice"]
                    .as_str()
                    .or_else(|| r["message"].as_str())
                    .map(Arc::<str>::from)
            })
        },
        |w, p, notice| {
            line(w, p, &notice);
        },
    );
}

/// The questions and recipients as they would be sent, in pages, with Start.
fn review(w: &mut World, p: NodeIdx, st: &St) {
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| {
            Some((w.get(s.remote.review), w.get(s.page_signal(Page::Remote))))
                .filter(|(r, _)| r.is_object())
        },
        move |w, p, (review, page)| {
            let public = Snapshot::from(json!({
                "questions": review["review"]["questions"],
                "recipients": review["review"]["endpoints"],
                "deadline_seconds": 15,
                "concurrent_requests": 4,
                "aggregate_bytes": review["aggregate_bytes"],
            }));
            let Some(text) = public.text(JsonPart::Whole) else {
                return;
            };
            line(w, p, text.page(page));
            let s = s2.clone();
            look::button(w, p, "Start exactly reviewed questions", move |w| {
                s.start_remote(w)
            });
            pager(
                w,
                p,
                &s2,
                Page::Remote,
                page,
                text.page_count(),
                "Previous document page",
                "Next document page",
            );
        },
    );
}

/// The controls of a job: its progress follows by itself while its run is under way.
fn job(w: &mut World, p: NodeIdx, st: &St) {
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| {
            let job = w.get(s.remote.job)?;
            let running = w.get(s.remote.run).is_some();
            let rests = w.with(s.remote.progress, |r| {
                matches!(r["state"].as_str(), Some("completed" | "expired"))
            });
            Some((job, running, rests))
        },
        move |w, p, (job, running, rests)| {
            let st = &s2;
            let job = json!(&*job);
            if running {
                note(w, p, "Asking… progress follows by itself.");
                let s = st.clone();
                look::button(w, p, "Cancel query and discard evidence", move |w| {
                    s.drop_remote(w)
                });
            } else {
                ask_button(
                    w,
                    p,
                    st,
                    "Cancel query and discard evidence",
                    What::RemoteCancel,
                    job.clone(),
                );
                ask_button(
                    w,
                    p,
                    st,
                    "Forget transient query",
                    What::RemoteForget,
                    job.clone(),
                );
            }
            if rests {
                ask_button(
                    w,
                    p,
                    st,
                    "Verify and analyze permitted local and collected originals",
                    What::RemoteVerify,
                    job,
                );
            }
        },
    );
}

fn inspect(w: &mut World, p: NodeIdx, st: &St, caption: &str, hash: &J) {
    let Some(job) = w.peek(st.remote.job).flatten() else {
        return;
    };
    if hash.is_string() {
        ask_button(
            w,
            p,
            st,
            caption,
            What::RemoteInspect,
            json!({ "job": &*job, "artifact": hash }),
        );
    }
}

/// A collected original named by one of an analysis row's sources, while a job holds it.
pub fn artifact_controls(w: &mut World, p: NodeIdx, st: &St, row: &J) {
    for original in row["originals"].as_array().into_iter().flatten().take(32) {
        if original["provenance"] == "artifact" {
            inspect(
                w,
                p,
                st,
                "Inspect collected original proof",
                &original["hash"],
            );
        }
    }
}

/// Local and collected originals checked together.
fn verified(w: &mut World, p: NodeIdx, st: &St) {
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| {
            Some((
                w.get(s.remote.verified),
                w.get(s.page_signal(Page::Verified)),
                w.get(s.page_signal(Page::Analysis)),
            ))
            .filter(|(v, _, _)| v["kind"] == "remote_verified")
        },
        move |w, p, (verified, at, analysis_page)| {
            let st = &s2;
            line(
                w,
                p,
                &format!(
                    "Merged originals · checked {} · partial {}",
                    verified["checked_at"], verified["partial"]
                ),
            );
            note(
                w,
                p,
                "Local and collected originals are evaluated together under your reviewed source policy. Quantities and weighted indices remain separate. Refresh after permissions or evidence change.",
            );
            if verified["analysis"].is_object() {
                crate::results::analysis(
                    w,
                    p,
                    st,
                    &verified["analysis"],
                    &verified["checked_at"],
                    analysis_page,
                    Some(Page::Analysis),
                );
            }
            for check in verified["claim_checks"].as_array().into_iter().flatten() {
                line(
                    w,
                    p,
                    &format!(
                        "Claim {} · {} · claimed {} · observed {}",
                        text(&check["claim"], ""),
                        text(&check["state"], "unknown"),
                        text(
                            &check["document"]["statement"]["amount"]["value"],
                            "unavailable"
                        ),
                        text(&check["support"]["observed"]["value"], "unavailable")
                    ),
                );
                if check["review_required"] == true {
                    let (s, document) = (st.clone(), check["document"].clone());
                    look::button(
                        w,
                        p,
                        "Review changed claim scope in a separate check",
                        move |w| {
                            s.touch(w, true);
                            s.ask(w, What::OpenSnapshot, json!({ "document": document, "notice": "Review the newly selected claim scope and reader policy, then explicitly review and start any remote questions." }));
                        },
                    );
                }
            }
            let Some(text) = verified.text(JsonPart::Whole) else {
                return;
            };
            let signatures = verified["signatures"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let pages = text
                .characters()
                .div_ceil(PAGE_CHARACTERS)
                .max(signatures.len().div_ceil(8))
                .max(1);
            let page = at.min(pages - 1);
            line(w, p, text.page(page));
            for entry in signatures.iter().skip(page * 8).take(8) {
                line(w, p, &format!("Original signature: {}", entry["signature"]));
                let original = &entry["original"];
                match original["record"].as_str() {
                    Some(record) => {
                        record_button(w, p, st, "Open permitted local proof Record", record);
                    }
                    None => inspect(w, p, st, "Open collected original proof", &original["hash"]),
                }
            }
            pager(
                w,
                p,
                st,
                Page::Verified,
                page,
                pages,
                "Previous merged-proof page",
                "Next merged-proof page",
            );
            let more = |key: &str| {
                verified[key]
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty())
            };
            if more("receipt_sources") || more("contact_subjects") {
                ask_button(
                    w,
                    p,
                    st,
                    "Review additional public proof-source and contact questions",
                    What::RemoteContext,
                    (*verified).clone(),
                );
                note(
                    w,
                    p,
                    "This prepares a new question review and discards the old transient job. Inspect the exact public sources, identities and recipients before Start. Nothing is sent automatically.",
                );
            }
        },
    );
}

/// The job's progress: its state, each endpoint, and the originals collected so far.
fn progress(w: &mut World, p: NodeIdx, st: &St) {
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| {
            Some((w.get(s.remote.progress), w.get(s.page_signal(Page::Remote))))
                .filter(|(r, _)| r["kind"] == "remote_progress")
        },
        move |w, p, (result, page)| {
            let st = &s2;
            line(
                w,
                p,
                &format!(
                    "{} · {} received bytes · {} sent bytes · {} documents/events · {} ms · partial {}",
                    result["state"],
                    result["bytes"],
                    result["sent_bytes"],
                    result["events"],
                    result["elapsed_ms"],
                    result["partial"]
                ),
            );
            for peer in result["endpoints"].as_array().into_iter().flatten() {
                line(
                    w,
                    p,
                    &format!("{} · {} · {}", peer["organ"], peer["state"], peer["error"]),
                );
            }
            let Some(headers) = result["artifacts"].as_array() else {
                return;
            };
            for header in headers.iter().skip(page * 16).take(16) {
                line(
                    w,
                    p,
                    &format!(
                        "{} · signature snapshot {} · {}",
                        header["kind"], header["signature_snapshot"], header["checked_at"]
                    ),
                );
                inspect(
                    w,
                    p,
                    st,
                    "Open original and recheck signature",
                    &header["hash"],
                );
            }
            pager(
                w,
                p,
                st,
                Page::Remote,
                page,
                headers.len().div_ceil(16),
                "Previous evidence page",
                "Next evidence page",
            );
        },
    );
}

/// One collected original, in pages, to copy or to retain as an owned copy.
fn document(w: &mut World, p: NodeIdx, st: &St) {
    let (s, s2) = (st.clone(), st.clone());
    part(
        w,
        p,
        move |w| {
            Some((w.get(s.remote.document), w.get(s.page_signal(Page::Remote))))
                .filter(|(d, _)| d["kind"] == "remote_artifact")
        },
        move |w, p, (result, page)| {
            let st = &s2;
            line(
                w,
                p,
                &format!(
                    "Original signature check: {} · {}",
                    result["signature_state"],
                    show(&result["checked_at"])
                ),
            );
            let Some(text) = result.text(JsonPart::Artifact) else {
                return;
            };
            line(w, p, text.page(page));
            pager(
                w,
                p,
                st,
                Page::Remote,
                page,
                text.page_count(),
                "Previous document page",
                "Next document page",
            );
            ask_button(
                w,
                p,
                st,
                "Copy minimal original artifact",
                What::ArtifactText,
                json!({ "artifact": result["artifact"], "notice": "Minimal original artifact copied" }),
            );
            ask_button(
                w,
                p,
                st,
                "Explicitly retain an owned evidence copy",
                What::RemoteRetain,
                result["artifact"].clone(),
            );
        },
    );
}
