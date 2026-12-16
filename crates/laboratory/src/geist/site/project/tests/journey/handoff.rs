//! The mounted editor finishes before the lab process starts. Read the actual
//! saved products back through normal archive validation, never an operator's
//! session or a summary reconstructed from the console.
use super::*;
use crate::geist::site::Report;

pub(super) fn identity(study: &Study, report: &Report, index: usize) -> Value {
    let plan = &report.alternatives[index];
    json!({
        "study": digest(study).unwrap(),
        "source": report.source,
        "capture": study.capture.digest,
        "grant": study.grant,
        "calibration": study.calibration,
        "index": index,
        "choice": digest(&(report.source, plan)).unwrap(),
        "ledger": digest(&plan.ledger).unwrap()
    })
}

pub(super) fn consume(path: &Path) -> (Study, Value) {
    let mut input = None;
    let mut receipts = vec![];
    let mut shared = None;
    for route in ["fiote", "direct", "expert"] {
        let directory = path.join(route).join("geist");
        assert!(directory.is_dir());
        let branch = Branch::open(&directory).unwrap();
        let head = branch.head().unwrap().expect("No mounted publication");
        let manifest = branch.manifest(head).unwrap();
        assert_eq!(manifest.actor, crate::geist::digest(b"geist/1/local-operator"));
        let saved = archive::reopen(&branch, head).unwrap();
        let selected: usize = serde_json::from_slice(
            &branch.product(head, Product::Selection).unwrap()
        ).unwrap();
        let (Subject::Site(study), Evidence::Site(report)) =
            (&saved.input.subject, &saved.report.evidence) else {
                panic!("Not a kept hillside study")
            };
        assert_eq!(study.brief.min_hours, 2.75);
        assert!(saved.report.feasible && report.frontier.first() == Some(&selected));
        let choice = &report.alternatives[selected];
        assert!(choice.scenario.pinned_to(&study.capture));
        assert_eq!(choice.reservations, manifest.reservations);
        let proof = identity(study, report, selected);
        if let Some(prior) = &shared {
            assert_eq!(prior, &proof, "Operators kept different plans");
        } else {
            shared = Some(proof);
            input = Some(study.as_ref().clone());
        }
        receipts.push(json!({
            "route": route, "head": head, "actor": manifest.actor,
            "task": saved.report.ticket.task, "source": manifest.source
        }));
    }
    (input.unwrap(), json!({"receipts": receipts, "continuation": shared.unwrap()}))
}
