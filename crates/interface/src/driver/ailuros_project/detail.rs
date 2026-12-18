//! **Simulation detail**: the five independent controls, and what it costs to simplify a behavior
//! (Fidelity).
//!
//! The five controls are five separate rows because they change five separate things: a glowing
//! sphere can be drawn while a full circuit is probed, a PCB mesh can be released while its
//! editable source stays in the project, and a timed light can sit beside a detailed hinge on one
//! device. There is no single global quality number here, and there never may be.
//!
//! **The effective setting is shown before anything is entered or changed.** Each row says what is
//! running, who consumes it, whether the setting is inherited or explicit, which model was
//! requested, which is active and why — with the errors and the measured cost beside the
//! assumptions.
//!
//! **A substitute is accepted with its basis.** `Use simpler behavior` previews the inputs, the
//! retained outputs, the lost observations and the cost. `Accept for this use` records the choice
//! as **assumed** when a builder takes it as given, and as **validated** only when it points at a
//! comparison, a tolerance, a range and a source revision. A behavior that looks perfect is still
//! assumed until that evidence exists, and neither is evidence about real hardware.
//!
//! **A pin is never silently lowered.** Asking for an internal probe on a pinned timer shows the
//! conflict and offers `Run in detail` as a temporary explicit override; `Return` restores the pin
//! when its conditions still hold.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;

use super::{Castle, describe, group};

/// The five controls, in the order the Inspector shows them.
pub(crate) const CONTROLS: [&str; 5] = [
    "Appearance",
    "Loaded structure",
    "Behavior by domain",
    "Numerical settings",
    "Active scope and budget",
];

/// What each control changes, for the row a builder reads.
const CHANGES: [&str; 5] = [
    "shape, shading, labels and camera detail",
    "which source, internal geometry and inspection data are in memory",
    "the active model for electrical, thermal, mechanical or control behavior",
    "method, tolerances, step limits and sampling of an active solver",
    "which objects must keep responding, and the allowed work, memory and transition peak",
];

/// How one of the five controls is decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Policy {
    /// No override: the scene's default reaches this occurrence through its assemblies.
    Inherit,
    /// An explicit choice that nothing may lower.
    Pin,
    /// The least costly qualified model that meets current needs, opt in.
    Automatic,
}

impl Policy {
    fn label(self) -> &'static str {
        match self {
            Policy::Inherit => "inherited",
            Policy::Pin => "pinned",
            Policy::Automatic => "automatic",
        }
    }
}

/// The detail state of one session, shared by its views.
pub(crate) struct Detail {
    /// The policy of each of the five controls.
    policies: RefCell<[Policy; 5]>,
    /// Which control `Pin`, `Automatic` and `Inherit` act on.
    focus: Cell<usize>,
    /// The substitute previewed but not yet accepted.
    preview: RefCell<Option<String>>,
    /// The recorded basis of the accepted substitute: assumed, or validated with its comparison.
    basis: RefCell<Option<String>>,
    /// A temporary `Run in detail` override and the policy it suspended.
    temporary: RefCell<Option<(usize, Policy)>>,
    /// The override `Run in detail` showed the conflict for, waiting for `Accept for this use`.
    requested: Cell<bool>,
    /// The copy whose internals are open for inspection.
    entered: Cell<Option<usize>>,
}

impl Detail {
    pub(crate) fn new() -> Detail {
        Detail {
            // Start with an explicit choice: automatic selection is opt in.
            policies: RefCell::new([Policy::Inherit; 5]),
            focus: Cell::new(2),
            preview: RefCell::default(),
            basis: RefCell::default(),
            temporary: RefCell::default(),
            requested: Cell::new(false),
            entered: Cell::new(None),
        }
    }

    /// The copy entered for inspection.
    pub(crate) fn entered(&self) -> Option<usize> {
        self.entered.get()
    }
}

/// The index of the behavior control among [`CONTROLS`]: the one the timed light pins.
const BEHAVIOR: usize = 2;

/// The Simulation detail group.
pub(crate) fn controls(w: &mut World, body: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, body, "Simulation detail");
    rows(w, section, view);
    policies(w, section, view);
    simplify(w, section, view);
    navigation(w, section, view);
    {
        let v = view.clone();
        look::status(w, section, "Simulation detail", move |w| detail_text(w, &v));
    }
}

/// The five independent controls, one row each.
fn rows(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    for (index, name) in CONTROLS.into_iter().enumerate() {
        let row = look::wrap_row(w, section);
        let v = view.clone();
        look::bound_button(
            w,
            row,
            name,
            {
                let v = view.clone();
                move |w| {
                    let Some(shared) = v.shared(w) else {
                        return Arc::from(format!("{name} · no project opened"));
                    };
                    let _ = w.get(shared.turn);
                    let detail = &shared.work.detail;
                    let policy = detail.policies.borrow()[index];
                    let chosen = detail.focus.get() == index;
                    Arc::from(format!(
                        "{name} · {} · {}{}",
                        policy.label(),
                        CHANGES[index],
                        if chosen { " · selected" } else { "" }
                    ))
                }
            },
            move |w| {
                let Some(shared) = v.shared(w) else {
                    return v.say(w, "Open or start a project first.");
                };
                shared.work.detail.focus.set(index);
                shared.changed(w);
                v.say(
                    w,
                    format!(
                        "{name} selected. Pin, Automatic and Inherit act on it alone; the other \
                         four and every other copy keep their settings."
                    ),
                );
            },
        );
    }
}

/// `Pin`, `Automatic` and `Inherit`, each acting on the selected control alone.
fn policies(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    for (label, policy) in [
        ("Pin", Policy::Pin),
        ("Automatic", Policy::Automatic),
        ("Inherit", Policy::Inherit),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let detail = &shared.work.detail;
            let at = detail.focus.get();
            // Inherit on a control a copy overrides drops the copy's override: the copy inherits
            // the room's setting again, which stays as it was. Pin and Automatic set the room's.
            let overridden = detail
                .temporary
                .borrow()
                .is_some_and(|(index, _)| index == at);
            if policy == Policy::Inherit && overridden {
                let suspended = detail.temporary.borrow_mut().take();
                if let Some((_, room)) = suspended {
                    detail.policies.borrow_mut()[at] = room;
                }
                let copy = detail.entered.get();
                let said = match copy {
                    Some(index) if at == BEHAVIOR => {
                        match super::lamps::time(w, &shared, &[index]) {
                            Ok(()) => format!(
                                "Copy {} inherits the room's timed light again: its phase carries \
                                 from the capacitor's voltage and its solver is released.",
                                index + 1
                            ),
                            Err(why) => format!("Copy {} could not go timed: {why}", index + 1),
                        }
                    }
                    _ => format!("{} inherits the room's setting again.", CONTROLS[at]),
                };
                shared.changed(w);
                return v.say(w, said);
            }
            detail.policies.borrow_mut()[at] = policy;
            // Changing the policy ends any temporary override of that control.
            let cleared = detail
                .temporary
                .borrow_mut()
                .take_if(|(index, _)| *index == at)
                .is_some();
            shared.changed(w);
            v.say(
                w,
                format!(
                    "{} is {} now.{} The most specific explicit setting wins inside the authorized \
                     scope, and the source of each setting stays visible.",
                    CONTROLS[at],
                    policy.label(),
                    if cleared {
                        " The temporary detail override was released."
                    } else {
                        ""
                    }
                ),
            );
        });
    }
}

/// `Use simpler behavior` and `Accept for this use`.
fn simplify(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Use simpler behavior", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let selected = shared
                .selected()
                .map(|o| describe(&o))
                .unwrap_or_else(|| "the whole assembly".to_owned());
            let half = super::lamps::Circuit::BLINK.half_ns() / 1e6;
            let previewed = format!(
                "Substitute for {selected}: a timed light with a power input, current phase and \
                 next edge, on {half:.3} ms and off {half:.3} ms from the circuit's τ ln 2, \
                 proposed rounded to 500 ms. Inputs: supply voltage and the control timeline. \
                 Retained outputs: light state, next edge instant, average power. Lost \
                 observations: internal currents, capacitor voltage, temperature and battery \
                 depletion — a timed blink cannot reveal any of them. Cost: one scheduled \
                 activity instead of one electrical solve."
            );
            *shared.work.detail.preview.borrow_mut() = Some(previewed.clone());
            // The room's behavior is pinned to the timed light: every copy that does not hold an
            // override of its own goes timed now, its phase carried from its circuit, and a copy
            // placed later starts timed.
            shared.work.room.borrow_mut().timed = true;
            shared.work.detail.policies.borrow_mut()[BEHAVIOR] = Policy::Pin;
            let overridden = shared
                .work
                .detail
                .temporary
                .borrow()
                .and_then(|_| shared.work.detail.entered.get());
            let copies: Vec<usize> = (0..shared.work.lamps.borrow().len())
                .filter(|i| Some(*i) != overridden)
                .collect();
            let switched = super::lamps::time(w, &shared, &copies);
            shared.changed(w);
            v.say(
                w,
                match switched {
                    Ok(()) => format!(
                        "{previewed} The room's behavior is pinned to it: {} copy(ies) went \
                         timed with their phase carried from their circuits.",
                        copies.len()
                    ),
                    Err(why) => format!("{previewed} The switch stopped: {why}"),
                },
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Accept for this use", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let detail = &shared.work.detail;
            // The temporary override `Run in detail` showed the conflict for: the entered copy
            // alone goes into detail, its capacitor rebuilt from its phase, and the room's pin
            // is suspended for it, not lowered.
            if detail.requested.replace(false)
                && let Some(index) = detail.entered.get()
            {
                *detail.temporary.borrow_mut() = Some((BEHAVIOR, Policy::Pin));
                let said = match super::lamps::detail(w, &shared, index) {
                    Ok(volts) => format!(
                        "Accepted the temporary override for copy {}: its circuit is solved in \
                         detail from a capacitor rebuilt at {volts:.6} V, and the timer's pending \
                         edge was retired. Every other copy keeps its timer.",
                        index + 1
                    ),
                    Err(why) => format!("Copy {} could not enter detail: {why}", index + 1),
                };
                shared.changed(w);
                return v.say(w, said);
            }
            if detail.preview.borrow().is_none() {
                return v.say(
                    w,
                    "Press Use simpler behavior first: nothing is accepted without its inputs, \
                     retained outputs, lost observations and cost shown.",
                );
            }
            // A validated approximation must point at its comparison, tolerance, range and source
            // revision. Without a landed comparison it is assumed, however good it looks.
            let compared = shared.work.report.borrow().as_ref().is_some_and(|report| {
                report
                    .findings
                    .iter()
                    .any(|f| f.expected.is_some() && f.observed.is_some())
            });
            let revision = shared
                .session
                .borrow()
                .base()
                .map(|r| r.0.clone())
                .unwrap_or_else(|| "the unsaved working draft".to_owned());
            let basis = if compared {
                format!(
                    "validated · compared against the check's expected and observed quantities at \
                     the solver tolerance, over the conditions the check read, at revision \
                     {revision}"
                )
            } else {
                format!(
                    "assumed · taken as given for this scenario at revision {revision}; no \
                     comparison, tolerance or range supports it, and it is not evidence about real \
                     hardware"
                )
            };
            *detail.basis.borrow_mut() = Some(basis.clone());
            shared.changed(w);
            v.say(w, format!("Accepted for this use · {basis}"));
        });
    }
    lens(w, section, view);
}

/// The lens shape: the Appearance control alone. A shape changes how the light output is drawn
/// on every copy and nothing else — the circuit, the copies' behaviors and their next edges are
/// read before and after and must not move.
fn lens(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    super::caption(w, row, "Lens shape");
    let field = look::input(
        w,
        row,
        lince_content::style::LayoutStyle::default()
            .w(lince_content::style::Sizing::Fixed(140.)),
        "Lens shape",
        "",
        24,
    );
    let shape = w.signal(Arc::<str>::from("dome"));
    let kept = w.signal(Arc::<str>::from("no shape applied yet"));
    {
        let v = view.clone();
        look::button(w, row, "Apply lens shape", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let typed = look::field_text(w, field).trim().to_owned();
            if !["dome", "sphere", "disc", "bar"].contains(&typed.as_str()) {
                return v.say(
                    w,
                    format!("Lens shape: {typed} is not one of dome, sphere, disc or bar."),
                );
            }
            // What the shape must leave alone, read before and after.
            let read = |shared: &super::Shared| {
                let lamps = shared.work.lamps.borrow();
                (
                    (0..lamps.len())
                        .map(|i| (lamps.detailed(i), lamps.due(i), lamps.edges(i)))
                        .collect::<Vec<_>>(),
                    lamps.solvers(),
                )
            };
            let before = read(&shared);
            w.set(shape, Arc::from(typed.as_str()));
            let after = read(&shared);
            let untouched = before == after;
            w.set(
                kept,
                Arc::from(if untouched {
                    format!(
                        "the circuit, {} copy(ies)' behaviors and their next edges are unchanged",
                        after.0.len()
                    )
                } else {
                    "the shape moved a behavior or an edge, which it must never do".to_owned()
                }),
            );
            shared.changed(w);
            v.say(w, format!("The light output is drawn as a {typed} on every copy."));
        });
    }
    look::status(w, section, "Lens appearance", move |w| {
        Arc::from(format!(
            "{} · appearance only · {}",
            w.get(shape),
            w.get(kept)
        ))
    });
}

/// `Enter`, `Return` and `Run in detail`.
fn navigation(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Enter", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            // The selected copy, or the first one: examining it starts no calculation.
            let copies = shared.work.lamps.borrow().len();
            let index = super::lamps::selected_copy(&shared).unwrap_or(0);
            if index >= copies {
                return v.say(w, "Place a copy in the Workspace before entering one.");
            }
            shared.work.detail.entered.set(Some(index));
            shared.changed(w);
            v.say(
                w,
                format!(
                    "Entered copy {} for inspection. Examining the drawing starts no calculation; \
                     Enter stays available with the solver stopped.",
                    index + 1
                ),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Run in detail", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let detail = &shared.work.detail;
            let Some(index) = detail.entered.get() else {
                return v.say(w, "Enter a copy first: Run in detail acts on the copy entered.");
            };
            let at = BEHAVIOR;
            detail.focus.set(at);
            let policy = detail.policies.borrow()[at];
            if policy != Policy::Pin {
                v.say(
                    w,
                    format!(
                        "{} is {}, so an internal probe needs no override: the detailed model is \
                         admitted directly.",
                        CONTROLS[at],
                        policy.label()
                    ),
                );
                return;
            }
            // The conflict is shown; the override waits for `Accept for this use`, and is then
            // temporary and explicit.
            detail.requested.set(true);
            shared.changed(w);
            v.say(
                w,
                format!(
                    "Conflict: an internal probe of copy {} needs more detail than the pinned {} \
                     allows. Accept for this use runs it in detail as a temporary explicit \
                     override; Return restores the pin if its conditions still hold. The pinned \
                     timer is never lowered silently.",
                    index + 1,
                    CONTROLS[at]
                ),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Return", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let detail = &shared.work.detail;
            let entered = detail.entered.take();
            detail.requested.set(false);
            let restored = detail.temporary.borrow_mut().take();
            let said = match restored {
                Some((at, policy)) => {
                    // The pin comes back only if its conditions still hold: an accepted substitute
                    // whose basis is only assumed does not re-establish a validated pin.
                    let holds = detail
                        .basis
                        .borrow()
                        .as_deref()
                        .is_none_or(|basis| basis.starts_with("validated"));
                    if holds {
                        detail.policies.borrow_mut()[at] = policy;
                        let timed = match entered {
                            Some(index) if at == BEHAVIOR => {
                                super::lamps::time(w, &shared, &[index]).err()
                            }
                            _ => None,
                        };
                        format!(
                            "Returned to the previous view and restored the pinned {}: its \
                             conditions still hold.{}",
                            CONTROLS[at],
                            timed
                                .map(|why| format!(" The copy could not go timed: {why}"))
                                .unwrap_or_default()
                        )
                    } else {
                        format!(
                            "Returned to the previous view. The pin on {} was not restored: the \
                             accepted substitute's basis is assumed, so the pin's conditions no \
                             longer hold. Resume the previous behavior, keep the study pinned or \
                             save the changed design as a new revision.",
                            CONTROLS[at]
                        )
                    }
                }
                None => "Returned to the previous view. Nothing was overridden.".to_owned(),
            };
            shared.changed(w);
            v.say(w, said);
        });
    }
}

/// What is running, who consumes it, what is inherited and why.
fn detail_text(w: &mut World, view: &Rc<Castle>) -> Arc<str> {
    let Some(shared) = view.shared(w) else {
        return Arc::from("no project opened · no model is active and none is requested");
    };
    let _ = w.get(shared.turn);
    let detail = &shared.work.detail;
    let policies = *detail.policies.borrow();
    let at = detail.focus.get();
    // Who consumes the outputs now. The instruments belong to the mounted experiment view, so
    // what this answer can see of its own is an open internal inspection and a pinned study.
    let consumers = {
        let mut each: Vec<&str> = Vec::new();
        if detail.entered.get().is_some() {
            each.push("an open internal inspection");
        }
        if detail.policies.borrow().iter().any(|p| *p == Policy::Pin) {
            each.push("a pinned study");
        }
        if each.is_empty() {
            "nobody".to_owned()
        } else {
            each.join(", ")
        }
    };
    let effective = CONTROLS
        .into_iter()
        .enumerate()
        .map(|(index, name)| format!("{name}: {}", policies[index].label()))
        .collect::<Vec<_>>()
        .join(" · ");
    // The behavior that runs the copy acted on, or the room's when none is.
    let running = {
        let lamps = shared.work.lamps.borrow();
        match super::lamps::acted_on(&shared).and_then(|i| lamps.detailed(i).map(|d| (i, d))) {
            Some((i, true)) => format!("copy {} runs the detailed circuit", i + 1),
            Some((i, false)) => format!("copy {} runs the timed light", i + 1),
            None if lamps.len() == 0 => "no copy placed".to_owned(),
            None if lamps.solvers() == 0 => {
                format!("all {} copy(ies) run the timed light", lamps.len())
            }
            None => format!(
                "{} of {} copy(ies) run the detailed circuit",
                lamps.solvers(),
                lamps.len()
            ),
        }
    };
    Arc::from(format!(
        "{running} · {effective} · acting on {} · consumed by {consumers} · requested {} · active \
         {} · {} · basis: {} · cost: {} solve(s) and {} transition(s) measured{}",
        CONTROLS[at],
        if detail.preview.borrow().is_some() {
            "a simpler behavior"
        } else {
            "the authored behavior"
        },
        if detail.temporary.borrow().is_some() {
            "the detailed model under a temporary override"
        } else {
            "the behavior the effective settings select"
        },
        w.get(shared.work.experiment.which()).name(),
        detail
            .basis
            .borrow()
            .clone()
            .unwrap_or_else(|| "no substitute accepted".to_owned()),
        w.get(shared.work.solvers),
        w.get(shared.work.edges),
        if detail.temporary.borrow().is_some() {
            " · a pin is suspended by an explicit override and Return will reconsider it"
        } else {
            ""
        }
    ))
}
