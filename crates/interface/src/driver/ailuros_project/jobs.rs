use std::rc::Rc;

use lince_ailuros_project::check::Severity;
use lince_ailuros_project::jobs::{Budget, JobKind, JobSpec};
use lince_ailuros_project::session::Session;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, describe, group, object_row, quantity, refusal, row_button};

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

pub(crate) fn spec_for(session: &Session, kind: JobKind) -> Result<JobSpec, String> {
    spec_with(session, kind, serde_json::Value::Null)
}

pub(crate) fn spec_with(
    session: &Session,
    kind: JobKind,
    settings: serde_json::Value,
) -> Result<JobSpec, String> {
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
