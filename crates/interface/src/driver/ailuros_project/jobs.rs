//! `Check` and its findings.
//!
//! **`Run`, `Start run`, `Stop`, `Run status` and `Last valid result` are not here.** They belong
//! to `crate::driver::experiment::view`, which this Castle mounts, and so does the solve behind
//! them; `Check findings` belongs to the mounted `crate::driver::named_nets::view`. A name exposed
//! twice would make the driver's lookup ambiguous, so each is exposed exactly once, by the view
//! that owns the work behind it.
//!
//! What stays is the Castle's own: `Check` runs the checks that apply to the selection over a
//! frozen read set, and each finding is a row that frames its source by selecting it, so a builder
//! navigates from a finding back to the object and its editable source.

use std::rc::Rc;

use lince_ailuros_project::check::Severity;
use lince_ailuros_project::jobs::{Budget, JobKind, JobSpec};
use lince_ailuros_project::session::Session;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, describe, group, object_row, quantity, refusal, row_button};

/// `Check` and the findings it navigates from.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Check");
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Check", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let scope = shared.selected();
            let report = shared.session.borrow().check(scope.as_ref());
            match report {
                Ok(report) => {
                    let said = format!(
                        "Checked {} source(s) · {} finding(s) · {} required, {} passed, {} failed, \
                         {} inconclusive, {} blocked, {} unrun",
                        report.read.len(),
                        report.findings.len(),
                        report.counts.required,
                        report.counts.passed,
                        report.counts.failed,
                        report.counts.inconclusive,
                        report.counts.blocked,
                        report.counts.unrun
                    );
                    *shared.work.report.borrow_mut() = Some(report);
                    shared.changed(w);
                    v.say(w, said);
                }
                Err(e) => v.say(w, refusal("Check", &e)),
            }
        });
    }
    findings(w, section, view);
}

/// The findings, each row framing its source.
fn findings(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let host = look::column(w, section, 2.);
    let keys = view.clone();
    let built = view.clone();
    look::keyed(
        w,
        host,
        move |w| {
            let Some(shared) = keys.shared(w) else {
                return Vec::new();
            };
            let _ = w.get(shared.turn);
            let report = shared.work.report.borrow();
            report
                .as_ref()
                .map(|report| {
                    report
                        .findings
                        .iter()
                        .enumerate()
                        .map(|(at, finding)| {
                            format!(
                                "{at}\u{1f}{} · {} · {} · expected {} · observed {} · {}",
                                finding.id,
                                match finding.severity {
                                    Severity::Error => "error",
                                    Severity::Warning => "warning",
                                    Severity::Note => "note",
                                },
                                finding
                                    .objects
                                    .first()
                                    .map(describe)
                                    .unwrap_or_else(|| "no object named".to_owned()),
                                quantity(finding.expected.as_ref()),
                                quantity(finding.observed.as_ref()),
                                finding.text
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        },
        move |w, parent, line| {
            let (at, shown) = match line.split_once('\u{1f}') {
                Some((at, shown)) => (at.parse::<usize>().unwrap_or(0), shown.to_owned()),
                None => (0, line.clone()),
            };
            let v = built.clone();
            let framed = move |shared: &super::Shared| {
                shared
                    .work
                    .report
                    .borrow()
                    .as_ref()
                    .and_then(|r| r.findings.get(at))
                    .and_then(|f| f.objects.first().cloned())
            };
            // The row knows the object it frames, so `Go to selection` reaches it by keys.
            let listed = built.shared(w).and_then(|shared| framed(&*shared));
            let choose = move |w: &mut World| {
                let Some(shared) = v.shared(w) else { return };
                match framed(&*shared) {
                    Some(object) => {
                        let line = describe(&object);
                        shared.select(w, Some(object));
                        v.say(w, format!("Framed {line}"));
                    }
                    None => v.say(w, "That finding names no object to frame."),
                }
            };
            match listed {
                Some(object) => object_row(w, parent, "Select finding", &shown, &object, choose),
                None => row_button(w, parent, "Select finding", &shown, choose),
            }
        },
    );
}

/// The frozen read set of a job: what the checks actually read, at the moment the job is described.
pub(crate) fn spec_for(session: &Session, kind: JobKind) -> Result<JobSpec, String> {
    spec_with(session, kind, serde_json::Value::Null)
}

/// The same, with the settings an editor stages for the job.
pub(crate) fn spec_with(
    session: &Session,
    kind: JobKind,
    settings: serde_json::Value,
) -> Result<JobSpec, String> {
    // The session's own read set: every staged source with the digest it has right now. Describing
    // a job reads nothing else and executes nothing.
    let read = session.read_set();
    if read.is_empty() {
        return Err(
            "this project has no staged source yet, so there is nothing for a job to read"
                .to_owned(),
        );
    }
    Ok(JobSpec {
        kind,
        read,
        settings,
        expect: kind.outputs().to_vec(),
        limits: Budget::for_kind(kind),
    })
}
