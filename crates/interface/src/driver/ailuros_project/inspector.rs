//! The **Inspector**: one selection followed across every view, each link visited, each missing
//! link explained with the editor that would create it, and the three separate answers of
//! `Behavior.lingua`.
//!
//! **`Selected object`, `Terminal groups` and `Check findings` are not here.** They belong to
//! `crate::driver::named_nets::view`, which this Castle mounts; what the Inspector adds is the
//! links of that selection, the pinned comparison and the three answers below, and no name is
//! exposed twice.
//!
//! **Three answers, never one verdict.** `Can it run?` names the supported method, its version, its
//! inputs, the capabilities that are missing and the valid range. `What did it predict?` gives the
//! result, its unit, the operating point, the assumptions, the numerical status and the
//! uncertainty. `What supports it?` keeps an analytic check, a comparison with another evaluator
//! and a measurement on an identified unit apart. Each can pass, fail or remain untested
//! independently, and a passed DC test clears no thermal, timing or life requirement.
//!
//! **The device binding and its observations are the Devices module's** (stage 03,
//! [`super::devices`]): `Bind device`, `Replay observations` and the observation answers are
//! mounted here from there, and the measurement part of `What supports it?` is its answer for the
//! selected placement.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::check::{Severity, Status};
use lince_ailuros_project::jobs::JobKind;
use lince_ailuros_project::objects::{Link, Resolved};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, describe, group, row_button};

/// The Inspector group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Inspector");
    pins(w, section, view);
    trust(w, section, view);
    super::devices::controls(w, section, view);
}

/// `Pin view` and `Unpin view`: two views compared without either losing the other.
fn pins(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Pin view", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(object) = shared.selected() else {
                return v.say(w, "Select an object before pinning a view of it.");
            };
            let line = describe(&object);
            *shared.pinned.borrow_mut() = Some(object);
            shared.changed(w);
            v.say(
                w,
                format!(
                    "Pinned {line} beside the selection. Copying a view adds no second writer."
                ),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Unpin view", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            shared.pinned.borrow_mut().take();
            shared.changed(w);
            v.say(w, "Unpinned. The selection is unchanged.");
        });
    }
    let v = view.clone();
    look::status(w, section, "Pinned comparison", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("nothing pinned");
        };
        let _ = w.get(shared.turn);
        let pinned = shared.pinned.borrow().clone();
        let selected = shared.selected();
        match (pinned, selected) {
            (Some(pinned), Some(selected)) => Arc::from(format!(
                "comparing {} with {}",
                describe(&pinned),
                describe(&selected)
            )),
            (Some(pinned), None) => {
                Arc::from(format!("{} pinned, nothing selected", describe(&pinned)))
            }
            (None, _) => Arc::from("nothing pinned"),
        }
    });
}

/// The three separate answers. Each reads its own evidence and reports its own state.
fn trust(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    {
        let v = view.clone();
        look::status(w, section, "Can it run?", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("untested · no project opened");
            };
            let _ = w.get(shared.turn);
            let kind = JobKind::NativeDc;
            let planned = {
                let session = shared.session.borrow();
                let spec = super::jobs::spec_for(&session, kind);
                spec.and_then(|spec| session.plan(&spec).map_err(|e| e.to_string()))
            };
            match planned {
                Ok(plan) => Arc::from(format!(
                    "method {} · tool {} · {} input(s) · limits {} core(s), {} ms, {} MiB, {} \
                     input handle(s) · {}",
                    plan.model,
                    plan.tool
                        .as_ref()
                        .map(|t| format!(
                            "{} {}{}",
                            t.id,
                            t.version
                                .clone()
                                .unwrap_or_else(|| "unversioned".to_owned()),
                            if t.self_tested {
                                ", self-tested"
                            } else {
                                ", not self-tested"
                            }
                        ))
                        .unwrap_or_else(|| "native, bundled with Lince".to_owned()),
                    plan.inputs.len(),
                    plan.limits.cores,
                    plan.limits.wall_ms,
                    plan.limits.memory_bytes / (1024 * 1024),
                    plan.limits.max_inputs,
                    if plan.unavailable.is_empty() {
                        "no missing capability".to_owned()
                    } else {
                        format!("missing: {}", plan.unavailable.join("; "))
                    }
                )),
                Err(why) => Arc::from(format!("untested · {why}")),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "What did it predict?", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("untested · no project opened");
            };
            let _ = w.get(shared.turn);
            let reading = shared.work.reading.borrow().clone();
            let which = w.get(shared.work.experiment.which());
            let numerical = shared
                .work
                .report
                .borrow()
                .as_ref()
                .map(|r| {
                    format!(
                        "{} required, {} passed, {} failed, {} inconclusive, {} blocked, {} unrun",
                        r.counts.required,
                        r.counts.passed,
                        r.counts.failed,
                        r.counts.inconclusive,
                        r.counts.blocked,
                        r.counts.unrun
                    )
                })
                .unwrap_or_else(|| "no check has run".to_owned());
            match reading {
                Some(q) => Arc::from(format!(
                    "{} · operating point on {} · assumptions: probe loading as typed, the \
                     authored conductive groups · numerical status: {numerical} · uncertainty: \
                     unknown, no measured tolerance or temperature coefficient is on file",
                    q.text,
                    which.name()
                )),
                None => Arc::from(format!(
                    "untested · nothing has been predicted for {} yet · numerical status: \
                     {numerical}",
                    which.name()
                )),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "What supports it?", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from(
                    "analytic: untested · comparison: untested · measurement: untested",
                );
            };
            let _ = w.get(shared.turn);
            let analytic = shared
                .work
                .report
                .borrow()
                .as_ref()
                .map(|report| {
                    let compared: Vec<&lince_ailuros_project::check::Finding> = report
                        .findings
                        .iter()
                        .filter(|f| f.expected.is_some() && f.observed.is_some())
                        .collect();
                    if compared.is_empty() {
                        return "analytic: untested, no expected-against-observed comparison ran"
                            .to_owned();
                    }
                    let failed = compared
                        .iter()
                        .any(|f| f.severity == Severity::Error || f.status() == Status::Failed);
                    format!(
                        "analytic: {} over {} comparison(s)",
                        if failed { "failed" } else { "passed" },
                        compared.len()
                    )
                })
                .unwrap_or_else(|| "analytic: untested, no check has run".to_owned());
            let comparison = match shared
                .work
                .plan
                .borrow()
                .as_ref()
                .and_then(|(_, p)| p.tool.clone())
            {
                Some(tool) if tool.self_tested => format!(
                    "comparison: passed against {} {}",
                    tool.id,
                    tool.version.unwrap_or_else(|| "unversioned".to_owned())
                ),
                Some(tool) => format!(
                    "comparison: untested, {} has not passed its self-test here",
                    tool.id
                ),
                None => "comparison: untested, no second evaluator is configured".to_owned(),
            };
            // A result from a recording is never reported as a measurement: the placement's own
            // binding and what it observed decide, in the Devices module (03).
            let measurement = super::devices::measurement(w, &v, &shared);
            Arc::from(format!("{analytic} · {comparison} · {measurement}"))
        });
    }
}

/// The Inspector detail panel: every link of the selection, and every link that is missing.
pub(crate) fn panel(w: &mut World, parent: NodeIdx, view: &Rc<Castle>) -> NodeIdx {
    let section = group(w, parent, "Inspector links");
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
            let Some(object) = shared.selected() else {
                return Vec::new();
            };
            let resolved: Option<Resolved> = shared.session.borrow().resolve(&object).ok();
            resolved
                .map(|r| {
                    r.links
                        .iter()
                        .map(|link| match link {
                            Link::To { relation, object } => {
                                format!("to\u{1f}{relation}\u{1f}{}", describe(object))
                            }
                            Link::Missing {
                                relation,
                                reason,
                                editor,
                            } => format!("missing\u{1f}{relation}\u{1f}{reason}\u{1f}{editor}"),
                        })
                        .collect()
                })
                .unwrap_or_default()
        },
        move |w, parent, line| {
            let parts: Vec<String> = line.split('\u{1f}').map(str::to_owned).collect();
            let v = built.clone();
            if parts.first().map(String::as_str) == Some("missing") {
                let relation = parts.get(1).cloned().unwrap_or_default();
                let reason = parts.get(2).cloned().unwrap_or_default();
                let editor = parts.get(3).cloned().unwrap_or_default();
                let row = look::column(w, parent, 2.);
                look::paragraph(
                    w,
                    row,
                    look::SMALL,
                    look::WARNING,
                    &format!("{relation} is missing: {reason}"),
                );
                let opened = format!(
                    "The {editor} editor would create the {relation} relation. No identity is \
                     invented for it here."
                );
                row_button(w, row, "Open editor", &format!("Open {editor}"), move |w| {
                    v.say(w, &*opened);
                });
                return row;
            }
            let relation = parts.get(1).cloned().unwrap_or_default();
            let target = parts.get(2).cloned().unwrap_or_default();
            let shown = format!("{relation} → {target}");
            let said = shown.clone();
            row_button(w, parent, "Visit link", &shown, move |w| {
                let Some(shared) = v.shared(w) else { return };
                let Some(object) = shared.selected() else {
                    return;
                };
                let reached = shared.session.borrow().resolve(&object).ok().and_then(|r| {
                    r.links.into_iter().find_map(|link| match link {
                        Link::To {
                            relation: name,
                            object,
                        } if name == relation => Some(object),
                        _ => None,
                    })
                });
                match reached {
                    Some(object) => {
                        let line = describe(&object);
                        shared.select(w, Some(object));
                        v.say(w, format!("Visited {line}"));
                    }
                    None => v.say(w, format!("{said} no longer resolves at this revision.")),
                }
            })
        },
    );
    section
}
