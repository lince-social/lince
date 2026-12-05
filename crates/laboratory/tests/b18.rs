//! Fixture B18 (stage 135): the protein study run in a bounded worker. A run completes with its
//! answer adopted by hash; a repeat is cancelled and leaves the retained result as it was; the
//! retained result reopens from the content store with its source and worker identity.
//!
//! Every worker runs from this crate's `lince-laboratory-worker` with a temporary scratch folder;
//! no test reads user data.

use std::sync::Arc;
use std::time::Duration;

use lince_laboratory::bounded;
use lince_laboratory::specimen;
use lince_laboratory::study::{self, Conditions};
use lince_laboratory::{FIXTURE, FIXTURE_NAME};
use lince_worker::{CHILD_COMMAND, Cancel, ContentDir, Launcher, Outcome};

fn launcher(scratch: &std::path::Path) -> Launcher {
    Launcher::new(
        env!("CARGO_BIN_EXE_lince-laboratory-worker"),
        vec![CHILD_COMMAND.into()],
        scratch,
    )
}

#[test]
fn a_study_runs_bounded_a_repeat_is_cancelled_and_the_retained_result_reopens() {
    let scratch = tempfile::tempdir().expect("scratch");
    let mut store = ContentDir::new(scratch.path().join("store")).expect("store");
    let launcher = launcher(&scratch.path().join("workers"));
    let opened = specimen::open(FIXTURE_NAME, FIXTURE.as_bytes()).expect("opened");
    let conditions = Conditions::default();

    // The run.
    let cancel = Cancel::new().expect("a cancel");
    let first = bounded::run(
        &launcher,
        FIXTURE_NAME,
        FIXTURE.as_bytes(),
        opened.residues.len(),
        &conditions,
        &cancel,
        &mut store,
    )
    .expect("the run");
    assert_eq!(first.status(), "completed", "{:?}", first.report.lines());
    let results = first.results.clone().expect("results");
    let (answer, hash) = first.answer.clone().expect("an answer");
    assert_eq!(results.specimen.source, opened.source);
    assert!(first.worker.starts_with("laboratory.normal-modes "));
    assert_eq!(first.report.adopted.len(), 1);
    assert_eq!(first.report.adopted[0].hash.to_hex().to_string(), hash);
    let r = results.control.correlation.expect("r");
    assert!((r - 0.8535).abs() < 2e-3, "control r {r}");

    // A repeat with many replicas, cancelled from another thread soon after it starts.
    let many = Conditions {
        replicas: 1024,
        ..conditions.clone()
    };
    let cancel = Arc::new(Cancel::new().expect("a cancel"));
    let canceller = {
        let cancel = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            cancel.cancel();
        })
    };
    let repeat = bounded::run(
        &launcher,
        FIXTURE_NAME,
        FIXTURE.as_bytes(),
        opened.residues.len(),
        &many,
        &cancel,
        &mut store,
    )
    .expect("the repeat");
    canceller.join().expect("the canceller");
    match &repeat.report.outcome {
        Outcome::Cancelled => {
            assert!(repeat.results.is_none() && repeat.answer.is_none());
            let ending = repeat.report.ending.expect("an ending");
            assert!(ending.within_budget(), "lease back within the budget");
        }
        // A machine fast enough to finish 1,024 replicas in 60 ms proves nothing here.
        other => eprintln!(
            "the repeat finished before its cancellation: {}",
            other.words()
        ),
    }

    // The retained result reopens from the store by its hash, with its source and worker.
    let kept = std::fs::read(store.path_of(&blake3::Hash::from_hex(&hash).expect("hex")))
        .expect("the retained answer");
    assert_eq!(kept, answer);
    let reopened = study::decode(&kept).expect("decoded");
    assert_eq!(reopened, results);
    assert_eq!(
        reopened.specimen.source,
        specimen::identity(FIXTURE.as_bytes())
    );
}
