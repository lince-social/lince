//! Stage 107: a design change reconciled with accepted work (13.T06, D13.6 pegging). A beam's
//! piece count, pegged to two accepted occurrences of one Transfer (the preferred one first), is
//! revised after the work was accepted: the review shows the exact signed delta, the whole
//! occurrences a reduction can release (the least preferred first) and what stays unresolved.
//! A reviewed occurrence's cancellation is proposed through the Transfer's own operation with
//! the Transfer revision it was reviewed at and a retry identity that a repeat does not change;
//! anything else is refused before it reaches the Transfer.
use engine::{
    actions::Action,
    design_reconciliation::{Occurrence, Requirement},
};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use std::{cell::RefCell, rc::Rc};

const FEATURE: &str = "Beam B2";
const TRANSFER: &str = "Transfer T-17";
/// The accepted occurrences, the preferred first: id and remaining pieces.
const SUPPLY: [(&str, u32); 2] = [("T-17/1", 2), ("T-17/2", 3)];
const TRANSFER_REVISION: u64 = 4;
const ACTOR: &str = "Site lead";

pub(super) struct Bench {
    revision: u32,
    required: u32,
    proposal: String,
    last_request: Option<String>,
}

impl Default for Bench {
    fn default() -> Self {
        Self {
            revision: 1,
            required: 5,
            proposal: "Nothing proposed.".into(),
            last_request: None,
        }
    }
}

impl Bench {
    fn requirement(&self) -> Requirement {
        Requirement {
            feature: FEATURE.into(),
            design_revision: format!("r{}", self.revision),
            required_pieces: self.required,
            supply: SUPPLY
                .iter()
                .map(|&(occurrence, pieces)| Occurrence {
                    transfer: TRANSFER.into(),
                    occurrence: occurrence.into(),
                    transfer_revision: TRANSFER_REVISION,
                    remaining_pieces: pieces,
                })
                .collect(),
        }
    }

    fn revise(&mut self, pieces: u32) {
        self.revision += 1;
        self.required = pieces;
        self.proposal = "Nothing proposed.".into();
    }

    fn propose(&mut self, occurrence: &str) {
        self.proposal = match self.requirement().proposed_action(occurrence, ACTOR) {
            Ok(Action::ProposeTransferCancellation {
                transfer,
                occurrence,
                expected_revision,
                request_id,
                ..
            }) => {
                let pieces = SUPPLY
                    .iter()
                    .find(|(id, _)| *id == occurrence)
                    .map_or(0, |(_, pieces)| *pieces);
                let again = if self.last_request.as_deref() == Some(request_id.as_str()) {
                    " · the same retry identity as before"
                } else {
                    ""
                };
                let text = format!(
                    "Proposed to {transfer}: cancel {occurrence} at Transfer revision {expected_revision} with {pieces} pieces remaining · retry identity {request_id}{again}"
                );
                self.last_request = Some(request_id);
                text
            }
            Ok(_) => "Refused: not a Transfer cancellation".into(),
            Err(e) => format!("Refused: {e}"),
        };
    }
}

pub(super) fn show(
    w: &mut World,
    parent: NodeIdx,
    bench: &Rc<RefCell<Bench>>,
    revision: Signal<u64>,
) {
    let b = bench.borrow();
    look::label(w, parent, look::TITLE, look::INK, "Design reconciliation");
    let supply: Vec<String> = SUPPLY
        .iter()
        .map(|(id, pieces)| format!("{id} {pieces} pieces"))
        .collect();
    look::paragraph(
        w,
        parent,
        look::BODY,
        look::INK,
        &format!(
            "Design r{}: {FEATURE} needs {} pieces · accepted on {TRANSFER} at revision {TRANSFER_REVISION}: {}",
            b.revision,
            b.required,
            supply.join(", ")
        ),
    );
    let review = match b.requirement().review() {
        Ok(r) => format!(
            "Review: accepted {} · delta {:+} · cancel whole occurrences: {} · unresolved {:+}{}",
            r.accepted_pieces,
            r.delta_pieces,
            if r.cancellation_targets.is_empty() {
                "none".to_owned()
            } else {
                r.cancellation_targets.join(", ")
            },
            r.unresolved_pieces,
            match r.unresolved_pieces {
                0 => "",
                n if n > 0 => " (new demand)",
                _ => " (part of an occurrence)",
            }
        ),
        Err(e) => format!("Review refused: {e}"),
    };
    look::paragraph(w, parent, look::BODY, look::INK, &review);
    look::paragraph(w, parent, look::BODY, look::INK, &b.proposal);
    drop(b);
    let row = look::wrap_row(w, parent);
    for pieces in [2u32, 4, 7] {
        let bench = bench.clone();
        look::button(
            w,
            row,
            &format!("Revise the design to {pieces} pieces"),
            move |w| {
                bench.borrow_mut().revise(pieces);
                let next = w.get(revision) + 1;
                w.set(revision, next);
            },
        );
    }
    for (occurrence, _) in SUPPLY {
        let bench = bench.clone();
        look::button(
            w,
            row,
            &format!("Propose cancelling {occurrence}"),
            move |w| {
                bench.borrow_mut().propose(occurrence);
                let next = w.get(revision) + 1;
                w.set(revision, next);
            },
        );
    }
}
