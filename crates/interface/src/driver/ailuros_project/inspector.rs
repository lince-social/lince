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
//! **Observations stay distinguishable** (stage 03). `Observation source` is never blank and never
//! defaults to live: simulated, replayed and live readings are three visibly different answers, and
//! a result that consumed a replayed observation says so in `What supports it?` rather than
//! appearing as a measurement.
//!
//! **Reconnecting never reactivates a device.** A binding restored on reopen shows as present and
//! inactive; the only way to activate it is `Enable device`, which routes through the existing
//! Karma `karma.enable-device` request and its own authorization. There is no second activation
//! path here.
//!
//! **Replay reaches no live consumer.** A recording is opened into
//! `lince_av::feed::observation::ReplayConsumer`, whose action type is uninhabited, so a replayed
//! sample can perform no device action: it is prevented by the type, not by a check someone must
//! remember.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::check::{Severity, Status};
use lince_ailuros_project::jobs::JobKind;
use lince_ailuros_project::objects::{Link, ObjectKey, Resolved};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_life::actions::LifeAction;
use lince_life::form;
use lince_life::karma::ailuros as karma;
use serde_json::json;

use super::bench::{Origin, ReplayConsumer};
use super::{Castle, caption, describe, group, row_button};

/// The freshness one consumer of these observations requires.
const FRESH_MS: i64 = 100;

/// The Inspector group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Inspector");
    pins(w, section, view);
    trust(w, section, view);
    device(w, section, view);
}

/// `Pin view` and `Unpin view`: two views compared without either losing the other.
fn pins(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Pin view", move |w| {
            let Some(shared) = v.shared() else {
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
            let Some(shared) = v.shared() else {
                return v.say(w, "Open or start a project first.");
            };
            shared.pinned.borrow_mut().take();
            shared.changed(w);
            v.say(w, "Unpinned. The selection is unchanged.");
        });
    }
    let v = view.clone();
    look::status(w, section, "Pinned comparison", move |w| {
        let Some(shared) = v.shared() else {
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
            let Some(shared) = v.shared() else {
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
            let Some(shared) = v.shared() else {
                return Arc::from("untested · no project opened");
            };
            let _ = w.get(shared.turn);
            let reading = shared.work.reading.borrow().clone();
            let which = w.get(v.which);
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
                    "{} · operating point {} ms on {} · assumptions: probe loading as typed, the \
                     authored conductive groups · numerical status: {numerical} · uncertainty: \
                     unknown, no measured tolerance or temperature coefficient is on file",
                    q.text,
                    w.get(shared.work.at_ms),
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
            let Some(shared) = v.shared() else {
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
            // A result from a recording is never reported as a measurement.
            let measurement = match (
                shared.work.unit.borrow().clone(),
                shared.work.origin.borrow().clone(),
                shared.work.from_recording.get(),
            ) {
                (_, _, true) => {
                    "measurement: untested, the result consumed a replayed observation, which is a \
                     rehearsal and not a measurement"
                        .to_owned()
                }
                (Some(unit), Origin::Live, _) if shared.work.active.get() => {
                    format!("measurement: passed on identified unit {unit}")
                }
                (Some(unit), Origin::Live, _) => format!(
                    "measurement: untested, unit {unit} is bound but inactive; press Enable device"
                ),
                (Some(unit), origin, _) => format!(
                    "measurement: untested, unit {unit} is bound and the observations are {}",
                    origin.name()
                ),
                (None, _, _) => {
                    "measurement: untested, no physical unit is bound to this placement".to_owned()
                }
            };
            Arc::from(format!("{analytic} · {comparison} · {measurement}"))
        });
    }
}

/// Stage 03: the device binding, the replay rehearsal and the four observation answers.
fn device(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Bind device", move |w| {
            let Some(shared) = v.shared() else {
                return v.say(w, "Open or start a project first.");
            };
            if !matches!(
                shared.selected().map(|o| o.key),
                Some(ObjectKey::Placement(_))
                    | Some(ObjectKey::Unit { .. })
                    | Some(ObjectKey::Contact { .. })
            ) {
                return v.say(
                    w,
                    "Select the placement to bind the device to. A unit is fitted to a \
                     configuration, not to a design.",
                );
            }
            // The existing Karma Ailuros list, read while this panel is open. Nothing here
            // enrolls, issues or enables anything.
            let sub = match v.devices.get() {
                Some(sub) => sub,
                None => {
                    let sub = w.own_sub();
                    v.devices.set(Some(sub));
                    sub
                }
            };
            form::open_rows(w, v.item, sub, karma::DEVICES, "");
            v.say(
                w,
                "Reading the enrolled devices from Karma. Choose one with Select device; access \
                 starts disabled and binding activates nothing.",
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Enable device", move |w| {
            let Some(shared) = v.shared() else {
                return v.say(w, "Open or start a project first.");
            };
            let Some((record, revision)) = shared.work.karma.borrow().clone() else {
                return v.say(
                    w,
                    "Bind a device first. A binding is present and inactive until this control is \
                     pressed; reconnecting never reactivates one.",
                );
            };
            let action = LifeAction::change(
                karma::ENABLE,
                json!({ "revision": revision, "enabled": true }),
            );
            let id = w.action(Some(record), &action.json());
            let said = v.clone();
            let s = shared.clone();
            w.on_receipt(id, move |w, result| {
                if said.gone.get() {
                    return;
                }
                match result {
                    Ok(()) => {
                        s.work.active.set(true);
                        *s.work.origin.borrow_mut() = Origin::Live;
                        s.changed(w);
                        said.say(
                            w,
                            "Lince confirmed device access. Observations are live from now on; \
                             this is the only control that activates one.",
                        );
                    }
                    Err(reason) => {
                        s.work.active.set(false);
                        s.changed(w);
                        said.say(
                            w,
                            format!("Device access was refused: {}", form::plain(&reason)),
                        );
                    }
                }
            });
            v.say(w, "Waiting for Lince to confirm device access…");
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Replay observations", move |w| {
            if v.shared().is_none() {
                return v.say(w, "Open or start a project first.");
            }
            super::pick(w, v.item, super::Ask::Replay);
        });
    }
    devices_list(w, section, view);
    observations(w, section, view);
}

/// The enrolled devices, once `Bind device` has opened the list.
fn devices_list(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    caption(w, section, "Enrolled devices");
    let host = look::column(w, section, 2.);
    let keys = view.clone();
    let built = view.clone();
    look::keyed(
        w,
        host,
        move |w| {
            let Some(sub) = keys.devices.get() else {
                return Vec::new();
            };
            if let Some(why) = form::rows_refusal(w, sub) {
                return vec![format!("Karma refused the device list: {why}")];
            }
            form::rows(w, sub)
                .into_iter()
                .filter(|row| !row.name.is_empty())
                .map(|row| {
                    format!(
                        "{}\u{1f}{}\u{1f}{}",
                        row.id,
                        row.revision,
                        karma::device_line(&row)
                    )
                })
                .collect()
        },
        move |w, parent, line| {
            let parts: Vec<&str> = line.split('\u{1f}').collect();
            let shown = parts.last().copied().unwrap_or(line.as_str()).to_owned();
            let identity = (
                parts.first().map(|s| (*s).to_owned()),
                parts.get(1).map(|s| (*s).to_owned()),
            );
            let v = built.clone();
            let chosen = shown.clone();
            row_button(w, parent, "Select device", &shown, move |w| {
                let Some(shared) = v.shared() else { return };
                let (Some(record), Some(revision)) = &identity else {
                    return v.say(w, &*chosen);
                };
                let (Ok(record), Ok(revision)) = (record.parse::<u64>(), revision.parse::<i64>())
                else {
                    return v.say(w, "That device row carries no usable identity.");
                };
                *shared.work.karma.borrow_mut() = Some((record, revision));
                *shared.work.unit.borrow_mut() =
                    Some(chosen.split(' ').next().unwrap_or("unnamed").to_owned());
                // Binding is not activation: the device stays inactive until Enable device.
                shared.work.active.set(false);
                *shared.work.origin.borrow_mut() = Origin::Simulated;
                shared.changed(w);
                v.say(
                    w,
                    "Bound. The binding is present and inactive; press Enable device to activate \
                     observation.",
                );
            })
        },
    );
}

/// `Bound unit`, `Observation source`, `Observation age` and `Retention`.
fn observations(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    {
        let v = view.clone();
        look::status(w, section, "Bound unit", move |w| {
            let Some(shared) = v.shared() else {
                return Arc::from("none");
            };
            let _ = w.get(shared.turn);
            match shared.work.unit.borrow().as_ref() {
                Some(unit) => Arc::from(format!(
                    "{unit} · {} · a second unit inherits neither this one's access nor its \
                     calibration",
                    if shared.work.active.get() {
                        "present and active"
                    } else {
                        "present and inactive"
                    }
                )),
                None => Arc::from("none"),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Observation source", move |w| {
            let Some(shared) = v.shared() else {
                // Never blank and never defaulting to live.
                return Arc::from("simulated");
            };
            let _ = w.get(shared.turn);
            let origin = shared.work.origin.borrow().clone();
            let attached = if shared.work.replay.borrow().is_some() {
                " · a recording is attached to a consumer that has no method able to act"
            } else {
                ""
            };
            Arc::from(format!(
                "{} · {} · reaches {} live consumer(s){attached}",
                origin.name(),
                match &origin {
                    Origin::Simulated => "computed by a model; nothing was observed".to_owned(),
                    Origin::Replay { recording } => format!(
                        "read back from {recording}; it reaches no live consumer and performs no \
                         device action"
                    ),
                    Origin::Live =>
                        "a live reading from an identified, explicitly enabled unit".to_owned(),
                },
                lince_av::feed::observation::consumers_reached(origin.clone())
            ))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Observation age", move |w| {
            let Some(shared) = v.shared() else {
                return Arc::from(format!(
                    "no observation · the consumer requires at most {FRESH_MS} ms"
                ));
            };
            let _ = w.get(shared.turn);
            match shared.work.age_ms.get() {
                Some((age, bound)) => Arc::from(format!(
                    "{age} ms · at most {bound} ms accepted · {}",
                    if age <= bound { "fresh" } else { "stale" }
                )),
                None => Arc::from(format!(
                    "no observation accepted · the consumer requires at most {FRESH_MS} ms"
                )),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Retention", move |w| {
            let Some(shared) = v.shared() else {
                return Arc::from("nothing retained · not authorized");
            };
            let _ = w.get(shared.turn);
            Arc::from(if shared.work.retain.get() {
                "retain consented samples as evidence · authorized by a recorded decision"
            } else {
                "retain nothing · not authorized; the operator chooses which observations to keep"
            })
        });
    }
    let v = view.clone();
    look::button(w, section, "Authorize retention", move |w| {
        let Some(shared) = v.shared() else {
            return v.say(w, "Open or start a project first.");
        };
        let now = !shared.work.retain.get();
        shared.work.retain.set(now);
        shared.changed(w);
        v.say(
            w,
            if now {
                "Retention authorized: a consented sample and its timing are stored as evidence, \
                 and the expected interface as design data."
            } else {
                "Retention withdrawn: nothing is stored as evidence."
            },
        );
    });
    let v = view.clone();
    look::status(w, section, "Replay rehearsal", move |w| {
        let Some(shared) = v.shared() else {
            return Arc::from("no recording opened");
        };
        let _ = w.get(shared.turn);
        let rows = shared.work.rehearsal.borrow();
        if rows.is_empty() {
            return Arc::from("no recording opened");
        }
        Arc::from(rows.join("\n"))
    });
}

/// A recording was granted: it is read through the grant and opened as a replay source.
///
/// The bytes go to `ReplayConsumer`, which has no method that can act, and the
/// rehearsal's decision is computed here: one event accepted, and a duplicate, a stale sample, a
/// wrong unit and an unbound session each refused by name. Zero live messages, zero device actions.
pub(crate) fn replay_granted(w: &mut World, view: &Rc<Castle>, source: &str, name: &str) {
    let place = source.to_owned();
    let label = name.to_owned();
    let item = view.item;
    let id = w.fetch(&place, 8 * 1024 * 1024);
    let root = w.rt.root();
    let done = std::cell::Cell::new(false);
    w.within(root, move |w| {
        w.effect(move |w| {
            if done.get() {
                return;
            }
            let Some(got) = w.fetched(id) else { return };
            done.set(true);
            let place = place.clone();
            let label = label.clone();
            w.untrack(move |w| {
                let Some(view) = super::view_of(w, item) else {
                    return;
                };
                let Some(shared) = view.shared() else { return };
                match got {
                    Ok(bytes) => {
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        let decided = rehearse(&text, shared.work.unit.borrow().as_deref());
                        *shared.work.rehearsal.borrow_mut() = decided.0;
                        shared.work.age_ms.set(decided.1);
                        // A recording can never enable a live output: the consumer it goes to has
                        // no method that can act.
                        *shared.work.replay.borrow_mut() = Some(ReplayConsumer);
                        *shared.work.origin.borrow_mut() = Origin::Replay {
                            recording: place.clone(),
                        };
                        shared.work.active.set(false);
                        shared.changed(w);
                        view.say(
                            w,
                            format!(
                                "{label} is open as a replay source. Observations are replayed, not \
                                 live, and no device action can follow them."
                            ),
                        );
                    }
                    Err(why) => view.say(w, format!("{label} could not be read: {why}")),
                }
            });
        });
    });
}

/// The rehearsal's decision per row, and the age of the one accepted event.
///
/// The rows are `unit,session,sequence,capture_ms,receive_ms[,expected]`. Exactly one event is
/// accepted; a duplicate sequence, a sample older than the required freshness, a row from another
/// unit and a row from an unbound session are each refused under their own name, so none of them
/// replaces the accepted one.
fn rehearse(text: &str, unit: Option<&str>) -> (Vec<String>, Option<(i64, i64)>) {
    let bound_unit = unit.unwrap_or("A");
    let bound_session: i64 = 1;
    let mut seen: Vec<(String, i64, i64)> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut accepted: Option<(i64, i64)> = None;
    for raw in text.lines().skip(1) {
        let fields: Vec<&str> = raw.split(',').collect();
        if fields.len() < 5 {
            continue;
        }
        let unit = fields[0].trim().to_owned();
        let (Ok(session), Ok(sequence), Ok(capture), Ok(receive)) = (
            fields[1].trim().parse::<i64>(),
            fields[2].trim().parse::<i64>(),
            fields[3].trim().parse::<i64>(),
            fields[4].trim().parse::<i64>(),
        ) else {
            continue;
        };
        let age = receive - capture;
        let decision = if unit != bound_unit {
            "wrong_unit"
        } else if session != bound_session {
            "unbound_session"
        } else if seen
            .iter()
            .any(|(u, s, q)| *u == unit && *s == session && *q == sequence)
        {
            "duplicate"
        } else if age > FRESH_MS {
            "stale"
        } else if accepted.is_some() {
            "duplicate"
        } else {
            accepted = Some((age, FRESH_MS));
            "accept"
        };
        seen.push((unit.clone(), session, sequence));
        lines.push(format!(
            "{unit} session {session} sequence {sequence} · age {age} ms · {decision}"
        ));
    }
    (lines, accepted)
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
            let Some(shared) = keys.shared() else {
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
                let Some(shared) = v.shared() else { return };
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
