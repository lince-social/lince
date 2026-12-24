use engine::{
    actions::Action,
    design_reconciliation::{Occurrence, Requirement},
};
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    runs::RunState,
    world::World,
};
use lince_controls::look;
use std::{cell::RefCell, rc::Rc};

const FEATURE: &str = "Beam B2";
const TRANSFER: &str = "Transfer T-17";
const SUPPLY: [(&str, u32); 2] = [("T-17/1", 2), ("T-17/2", 3)];
const TRANSFER_REVISION: u64 = 4;
const ACTOR: &str = "Site lead";
pub const PREPARE: &str = "laboratory reconcile prepare";
pub const SUBMIT: &str = "laboratory reconcile submit ";
pub const CLOSE: &str = "laboratory reconcile close";
pub const SWEEP: &str = "laboratory reconcile sweep";

#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    pub transfer: String,
    pub revision: u64,
    pub occurrences: Vec<(String, u32)>,
    pub supplier: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Submitted(pub Vec<String>);

pub(super) struct Bench {
    revision: u32,
    required: u32,
    proposal: String,
    proposed: Option<String>,
    last_request: Option<String>,
    prepared: Option<Prepared>,
    cell: Vec<String>,
    waiting: bool,
}

impl Default for Bench {
    fn default() -> Self {
        Self {
            revision: 1,
            required: 5,
            proposal: "Nothing proposed.".into(),
            proposed: None,
            last_request: None,
            prepared: None,
            cell: vec!["The pegs are an illustration; no Transfer is touched.".into()],
            waiting: false,
        }
    }
}

impl Bench {
    fn transfer(&self) -> String {
        self.prepared
            .as_ref()
            .map_or_else(|| TRANSFER.to_owned(), |p| p.transfer.clone())
    }

    fn supply(&self) -> Vec<(String, u32)> {
        match &self.prepared {
            Some(p) => p.occurrences.clone(),
            None => SUPPLY
                .iter()
                .map(|&(id, pieces)| (id.to_owned(), pieces))
                .collect(),
        }
    }

    fn transfer_revision(&self) -> u64 {
        self.prepared
            .as_ref()
            .map_or(TRANSFER_REVISION, |p| p.revision)
    }

    fn requirement(&self) -> Requirement {
        let transfer = self.transfer();
        let transfer_revision = self.transfer_revision();
        Requirement {
            feature: FEATURE.into(),
            design_revision: format!("r{}", self.revision),
            required_pieces: self.required,
            supply: self
                .supply()
                .into_iter()
                .map(|(occurrence, pieces)| Occurrence {
                    transfer: transfer.clone(),
                    occurrence,
                    transfer_revision,
                    remaining_pieces: pieces,
                })
                .collect(),
        }
    }

    fn revise(&mut self, pieces: u32) {
        self.revision += 1;
        self.required = pieces;
        self.proposal = "Nothing proposed.".into();
        self.proposed = None;
    }

    fn propose(&mut self, index: usize) {
        let Some((occurrence, pieces)) = self.supply().get(index).cloned() else {
            return;
        };
        let actor = self
            .prepared
            .as_ref()
            .map_or_else(|| ACTOR.to_owned(), |p| p.supplier.clone());
        self.proposed = None;
        self.proposal = match self.requirement().proposed_action(&occurrence, &actor) {
            Ok(Action::ProposeTransferCancellation {
                transfer,
                occurrence,
                expected_revision,
                request_id,
                ..
            }) => {
                let again = if self.last_request.as_deref() == Some(request_id.as_str()) {
                    " · the same retry identity as before"
                } else {
                    ""
                };
                let text = format!(
                    "Proposed to {transfer}: cancel {occurrence} at Transfer revision {expected_revision} with {pieces} pieces remaining · retry identity {request_id}{again}"
                );
                self.proposed = Some(occurrence);
                self.last_request = Some(request_id);
                text
            }
            Ok(_) => "Refused: not a Transfer cancellation".into(),
            Err(e) => format!("Refused: {e}"),
        };
    }
}

fn bump(w: &mut World, revision: Signal<u64>) {
    let next = w.get(revision) + 1;
    w.set(revision, next);
}

fn prepare(w: &mut World, bench: &Rc<RefCell<Bench>>, revision: Signal<u64>) {
    if bench.borrow().waiting {
        return;
    }
    {
        let mut b = bench.borrow_mut();
        b.waiting = true;
        b.cell = vec!["Preparing the accepted work in a throwaway Cell…".into()];
    }
    bump(w, revision);
    let id = w.run(None, None, PREPARE);
    let bench = bench.clone();
    w.on_run_end(id, move |w, state| {
        {
            let mut b = bench.borrow_mut();
            b.waiting = false;
            match state {
                RunState::Done(Some(reply)) => match reply.get::<Prepared>() {
                    Some(p) => {
                        let pegs: Vec<String> = p
                            .occurrences
                            .iter()
                            .map(|(id, pieces)| format!("{id} {pieces} pieces"))
                            .collect();
                        b.cell = vec![format!(
                            "Accepted work in a throwaway Cell: {} at revision {} · {} · agreed by Beam supplier and Site lead",
                            p.transfer,
                            p.revision,
                            pegs.join(", ")
                        )];
                        b.prepared = Some(p.clone());
                        b.revision = 1;
                        b.required = 5;
                        b.proposal = "Nothing proposed.".into();
                        b.proposed = None;
                        b.last_request = None;
                    }
                    None => b.cell = vec!["Preparing answered something else.".into()],
                },
                RunState::Failed(why) => b.cell = vec![format!("Preparing failed: {why}")],
                _ => b.cell = vec!["Preparing stopped.".into()],
            }
        }
        bump(w, revision);
        w.forget_run(id);
    });
}

fn submit(w: &mut World, bench: &Rc<RefCell<Bench>>, revision: Signal<u64>) {
    let spec = {
        let b = bench.borrow();
        if b.waiting {
            return;
        }
        b.prepared
            .as_ref()
            .and(b.proposed.as_ref())
            .map(|occurrence| {
                let body = serde_json::json!({
                    "requirement": b.requirement(),
                    "occurrence": occurrence,
                });
                format!("{SUBMIT}{body}")
            })
    };
    let Some(spec) = spec else {
        bench
            .borrow_mut()
            .cell
            .push("Prepare the accepted work and propose a reviewed cancellation first.".into());
        bump(w, revision);
        return;
    };
    {
        let mut b = bench.borrow_mut();
        b.waiting = true;
        b.cell.truncate(1);
        b.cell.push("Submitting the cancellation…".into());
    }
    bump(w, revision);
    let id = w.run(None, None, &spec);
    let bench = bench.clone();
    w.on_run_end(id, move |w, state| {
        {
            let mut b = bench.borrow_mut();
            b.waiting = false;
            b.cell.truncate(1);
            match state {
                RunState::Done(Some(reply)) => match reply.get::<Submitted>() {
                    Some(Submitted(lines)) => b.cell.extend(lines.iter().cloned()),
                    None => b.cell.push("Submitting answered something else.".into()),
                },
                RunState::Failed(why) => b.cell.push(format!("Submitting failed: {why}")),
                _ => b.cell.push("Submitting stopped.".into()),
            }
        }
        bump(w, revision);
        w.forget_run(id);
    });
}

pub(super) fn show(
    w: &mut World,
    parent: NodeIdx,
    bench: &Rc<RefCell<Bench>>,
    revision: Signal<u64>,
) {
    let b = bench.borrow();
    look::label(w, parent, look::TITLE, look::INK, "Design reconciliation");
    let supply: Vec<String> = b
        .supply()
        .iter()
        .map(|(id, pieces)| format!("{id} {pieces} pieces"))
        .collect();
    look::paragraph(
        w,
        parent,
        look::BODY,
        look::INK,
        &format!(
            "Design r{}: {FEATURE} needs {} pieces · accepted on {} at revision {}: {}",
            b.revision,
            b.required,
            b.transfer(),
            b.transfer_revision(),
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
    for line in &b.cell {
        look::paragraph(w, parent, look::BODY, look::INK, line);
    }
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
                bump(w, revision);
            },
        );
    }
    for (index, label) in [
        (0, "Propose cancelling the first occurrence"),
        (1, "Propose cancelling the second occurrence"),
    ] {
        let bench = bench.clone();
        look::button(w, row, label, move |w| {
            bench.borrow_mut().propose(index);
            bump(w, revision);
        });
    }
    let row = look::wrap_row(w, parent);
    let b = bench.clone();
    look::button(
        w,
        row,
        "Prepare accepted work in a throwaway Cell",
        move |w| prepare(w, &b, revision),
    );
    let b = bench.clone();
    look::button(w, row, "Submit the proposed cancellation", move |w| {
        submit(w, &b, revision)
    });
}

pub(super) fn close(w: &mut World) {
    let id = w.run(None, None, CLOSE);
    w.on_run_end(id, move |w, _| w.forget_run(id));
}

pub(super) fn sweep(w: &mut World) {
    let id = w.run(None, None, SWEEP);
    w.on_run_end(id, move |w, _| w.forget_run(id));
}
