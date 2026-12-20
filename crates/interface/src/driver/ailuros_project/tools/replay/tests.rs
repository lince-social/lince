use super::*;
use crate::driver::ailuros_project::{STUDY_EXAMPLE, validated};
use lince_ailuros_package::Role;
use lince_ailuros_project::{
    Error,
    jobs::{NoJobs, Tool},
    session::Capability,
};
use std::cell::Cell;

/// No process or device is used. Post the two quantities worked by hand
/// from the 5 V source, two equal 1 kΩ arms and the source current convention.
#[derive(Default)]
struct ToolHere(Cell<u64>);
impl Jobs for ToolHere {
    fn capabilities(&self) -> Vec<Capability> {
        vec![Capability::available(KIND.id())]
    }
    fn provider_key(&self, k: JobKind) -> Option<String> {
        (k == KIND).then(|| "ngspice@45.2#local".into())
    }
    fn dispatch(&self, q: &JobSpec) -> Result<Running, Error> {
        assert_eq!(q.kind, KIND);
        assert_eq!(q.expect, ["print.txt"]);
        let d = q.settings["deck_text"].as_str().unwrap();
        assert!(d.starts_with("Lince generated deck\n"));
        assert!(d.contains("R1 VIN SENSE 1000") && d.contains("R2 SENSE 0 1000"));
        assert!(!d.contains("Rmeter"));
        assert_eq!(
            q.read[GENERATED],
            lince_ailuros_project::session::sha256_hex(d.as_bytes())
        );
        self.0.set(self.0.get() + 1);
        Ok(Running {
            id: self.0.get(),
            kind: KIND,
            read_digest: q.read_digest(),
        })
    }
    fn cancel(&self, _: &Running) -> Result<(), Error> {
        Ok(())
    }
}
fn study() -> Session {
    validated(STUDY_EXAMPLE.to_vec(), "Divider-study.ailuros")
        .unwrap()
        .session
}
fn response(running: Running, print: &str) -> Reply {
    Reply {
        running,
        outcome: Outcome::Completed {
            outputs: [("print.txt".into(), print.as_bytes().to_owned())].into(),
            diagnostics: vec![],
            tool: Some(Tool {
                id: "ngspice",
                version: Some("45.2".into()),
                self_tested: true,
                provider: Some(format!("sha256:{}", "a2".repeat(32))),
            }),
        },
    }
}
const CORRECT: &str = "v(sense) = 2.5\ni(vtest) = -2.5e-3\n";

#[test]
fn inspect_offline_restore_the_simulator_and_repeat_without_a_compiler() {
    let mut s = study();
    let original = s.sources().clone();
    let jobs = ToolHere::default();
    let offline = access(&NoJobs);
    assert!(offline.contains("Compiler") && offline.contains("job.ngspice unavailable"));
    assert!(archive(&s).contains("2.5,-0.0025"));
    assert!(begin(&mut s, &NoJobs).is_err());
    assert_eq!(original, *s.sources());
    let run = begin(&mut s, &jobs).unwrap();
    assert!(!s.has(JobKind::CargoBuild.id()));
    let here = finish(&mut s, &jobs, response(run, CORRECT)).unwrap();
    let said = verdict(&here, &s, &jobs).unwrap();
    assert!(
        said.starts_with("Repeated here · Agrees") && said.contains("different launcher digest"),
        "{said}"
    );
    assert!(verdict(&here, &s, &NoJobs).is_err());
    assert!(
        verdict(&Here::None, &s, &jobs)
            .unwrap()
            .starts_with("No repeat")
    );
    assert!(s.reproduction().iter().any(|r| r.path == ARCHIVE
        && matches!(
            &r.outcome,
            lince_ailuros_project::session::Repeat::Repeated { .. }
        )));
    for path in [ARCHIVE, REFERENCE, RECIPE, divider::SHEET] {
        assert_eq!(original[path], s.sources()[path]);
    }
    let again = begin(&mut s, &jobs).unwrap();
    let outcome = finish(
        &mut s,
        &jobs,
        response(again, "v(sense) = 2.5\ni(vtest) = 0.0025\n"),
    )
    .unwrap();
    assert!(verdict(&outcome, &s, &jobs).unwrap().contains("Disagrees"));
    assert_eq!(jobs.0.get(), 2);
    assert!(verdict(&here, &s, &jobs).is_err());
}

#[test]
fn no_false_repeat_on_missing_channel_duplicate_failure_or_provider_withdrawal() {
    let mut s = study();
    let jobs = ToolHere::default();
    for incomplete in [
        "v(sense) = 2.5\n",
        "v(sense) = 2.5\nV(SENSE) = 2.5\ni(vtest) = -0.0025",
        "v(sense) = NaN\ni(vtest) = 0.0025",
    ] {
        let run = begin(&mut s, &jobs).unwrap();
        assert!(finish(&mut s, &jobs, response(run, incomplete)).is_err());
    }
    let run = begin(&mut s, &jobs).unwrap();
    assert!(finish(&mut s, &NoJobs, response(run, CORRECT)).is_err());
    let run = begin(&mut s, &jobs).unwrap();
    assert!(
        finish(
            &mut s,
            &jobs,
            Reply {
                running: run,
                outcome: Outcome::Failed("deadline".into())
            }
        )
        .is_err()
    );
    assert!(s.bytes_of(COMPARISON).is_none());
    let run = begin(&mut s, &jobs).unwrap();
    let mut changed = s.bytes_of(divider::SHEET).unwrap().to_owned();
    changed.push(b'\n');
    s.stage_source(divider::SHEET, changed, Role::Source)
        .unwrap();
    assert!(finish(&mut s, &jobs, response(run, CORRECT)).is_err());
    assert!(s.bytes_of(COMPARISON).is_none());
}

#[test]
fn changed_reference_commands_are_never_delegated() {
    let mut s = study();
    let mut other = s.bytes_of(REFERENCE).unwrap().to_owned();
    other.extend_from_slice(b".print i(vtest)\n");
    s.stage_source(REFERENCE, other, Role::Reference).unwrap();
    let jobs = ToolHere::default();
    assert!(begin(&mut s, &jobs).is_err());
    assert_eq!(jobs.0.get(), 0);
    assert!(archive(&s).contains("2.5,-0.0025"));
}
