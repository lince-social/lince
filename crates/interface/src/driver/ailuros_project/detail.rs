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
//!
//! **Requests are not probes and not loads** (Fidelity, "A visible probe, an attached electrical
//! load and a request for measurement are distinct"). Accepting the override records the copy's
//! internal current request as a consumer ([`fidelity::Consumer`]); `Close probe display` ends its
//! subscription while the meter the experiment attached stays in the circuit until `Detach
//! meter`; `Add hidden assertion` keeps a requested current that no display shows. `Return`
//! removes the inspection's own request and goes back to the timed light only when that
//! substitute still supplies everything requested across its boundary ([`fidelity::replaceable`]);
//! otherwise the copy stays in detail and says which consumer holds it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;

use lince_ailuros_project::fidelity::{self, Consumer};

use super::{Castle, caption, describe, group};

/// The timed light the room is pinned to, as `Blink.lingua`'s policy states it: what it supplies
/// across the lamp's boundary is the light, and nothing electrical.
const TIMED_LIGHT: &str = r#"{
  "schema": "ailuros.fidelity/1",
  "scope": ["home", "hall", "lamp-01"],
  "domain": "electrical",
  "selection": "pin",
  "alternative": "timed-light",
  "basis": "assumed",
  "source_study": "blink-circuit",
  "required_outputs": ["light"],
  "inputs": {"enabled": "hall-power"},
  "outputs": {"light": "lens-emission"},
  "settings": {
    "on_ns": 500000000,
    "off_ns": 500000000,
    "starts_on": true,
    "power_loss": "off-and-reset"
  },
  "state_map": "schmitt-rc-phase/1"
}
"#;

/// The lamp's equivalent for its external terminals (Behavior, "an equivalent for its external
/// terminals"): the same timer, supplying the light and the current at the supply's terminals.
const TERMINAL_EQUIVALENT: &str = r#"{
  "schema": "ailuros.fidelity/1",
  "scope": ["home", "hall", "lamp-01"],
  "domain": "electrical",
  "selection": "pin",
  "alternative": "terminal-equivalent",
  "basis": "assumed",
  "source_study": "blink-circuit",
  "required_outputs": ["light", "current"],
  "inputs": {"enabled": "hall-power"},
  "outputs": {"light": "lens-emission", "current": "hall-power"},
  "settings": {
    "on_ns": 500000000,
    "off_ns": 500000000,
    "starts_on": true,
    "power_loss": "off-and-reset"
  },
  "state_map": "schmitt-rc-phase/1"
}
"#;

/// The id of copy `index`'s internal current request.
fn request_id(index: usize) -> String {
    format!("copy {} internal current", index + 1)
}

/// The id of copy `index`'s hidden assertion.
fn assertion_id(index: usize) -> String {
    format!("copy {} hidden assertion", index + 1)
}

/// The id of copy `index`'s connected battery study: another device that loads the copy.
fn battery_id(index: usize) -> String {
    format!("copy {} battery study", index + 1)
}

/// The id of copy `index`'s offscreen light sensor.
fn sensor_id(index: usize) -> String {
    format!("copy {} light sensor", index + 1)
}

/// The id of a saved experiment bound to copy `index`.
fn experiment_id(index: usize, name: &str) -> String {
    format!("copy {} experiment {name}", index + 1)
}

/// What a saved experiment requests across the copy's boundary: each probe's quantity by its
/// unit — `A` a current, `V` a voltage, `1` the light — and otherwise the probe's own name, so an
/// unfamiliar probe is requested rather than dropped.
fn experiment_outputs(bytes: &[u8]) -> Result<Vec<String>, String> {
    let experiment =
        lince_ailuros_project::study::Experiment::read(bytes).map_err(|e| e.to_string())?;
    Ok(probe_outputs(&experiment.probes))
}

/// The outputs `probes` request, by unit.
fn probe_outputs(probes: &[lince_ailuros_project::study::Probe]) -> Vec<String> {
    let mut outputs: Vec<String> = probes
        .iter()
        .map(|p| match p.unit.as_str() {
            "A" => "current".to_owned(),
            "V" => "voltage".to_owned(),
            "1" => "light".to_owned(),
            _ => p.name.clone(),
        })
        .collect();
    outputs.sort();
    outputs.dedup();
    outputs
}

/// Whether copy `index` may drop its terminals for the timed light alone: every consumer of the
/// copy must still be supplied across that boundary.
pub(crate) fn light_alone_allowed(shared: &super::Shared, index: usize) -> Result<(), String> {
    may_return(&shared.work.detail.consumers.borrow(), index, false)
}

/// Removes the consumer `id` of copy `index`, saying what it removed or that there was none.
fn remove_consumer(consumers: &mut Vec<Consumer>, id: &str, what: &str, index: usize) -> String {
    let before = consumers.len();
    consumers.retain(|c| c.id() != id);
    if consumers.len() < before {
        format!("Removed the {what} of copy {}.", index + 1)
    } else {
        format!("Copy {} has no {what}.", index + 1)
    }
}

/// The resolver's name for copy `index`.
fn copy_object(index: usize) -> String {
    format!("copy {}", index + 1)
}

/// What copy `index`'s consumers require, resolved through its dependencies (Fidelity line 47):
/// its supply current is read from the hall's power rail, so a request for current reaches the
/// rail as well; one owner holds the copy's electrical domain.
fn resolve(consumers: &[Consumer], index: usize) -> Result<fidelity::Resolved, String> {
    let object = copy_object(index);
    let prefix = format!("{object} ");
    let tagged: Vec<(String, Consumer)> = consumers
        .iter()
        .filter(|c| c.id().starts_with(&prefix))
        .map(|c| (object.clone(), c.clone()))
        .collect();
    let mut deps = fidelity::Dependencies::default();
    deps.reads.insert(
        (object.clone(), "current".to_owned()),
        vec![("hall-power".to_owned(), "voltage".to_owned())],
    );
    fidelity::resolve_demand(&tagged, &deps).map_err(|e| e.to_string())
}

/// Whether copy `index` may go back to the timed light: everything its active consumers still
/// request crosses the substitute's boundary. Refused naming each missing output and who asks.
fn may_return(consumers: &[Consumer], index: usize, equivalent: bool) -> Result<(), String> {
    let prefix = format!("copy {} ", index + 1);
    let own: Vec<Consumer> = consumers
        .iter()
        .filter(|c| c.id().starts_with(&prefix))
        .cloned()
        .collect();
    let (substitute, name) = if equivalent {
        (TERMINAL_EQUIVALENT, "the terminal equivalent")
    } else {
        (TIMED_LIGHT, "the timed light")
    };
    let (timed, _) = fidelity::Policy::read(substitute.as_bytes()).map_err(|e| e.to_string())?;
    // Resolved afresh on every request: what the copy's consumers need, followed through what
    // producing it reads, with who needs each output.
    let resolved = resolve(&own, index)?;
    let object = copy_object(index);
    let demand = resolved.required.get(&object).cloned().unwrap_or_default();
    fidelity::replaceable(&timed, &demand).map_err(|missing| {
        let askers: Vec<String> = missing
            .iter()
            .flat_map(|o| {
                resolved
                    .consumers_of
                    .get(&(object.clone(), o.clone()))
                    .into_iter()
                    .flatten()
                    .cloned()
            })
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        format!(
            "{name} does not supply {} across its boundary, still requested by {}",
            missing.join(", "),
            askers.join(", ")
        )
    })
}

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
    /// Who requests what of each copy now: internal requests, open displays, hidden assertions.
    consumers: RefCell<Vec<Consumer>>,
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
            consumers: RefCell::default(),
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
    requests(w, section, view);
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
                // The probe's request, apart from any load the experiment attaches.
                let mut consumers = detail.consumers.borrow_mut();
                consumers.retain(|c| c.id() != request_id(index));
                consumers.push(Consumer::Meter {
                    id: request_id(index),
                    closed: false,
                    outputs: vec!["light".to_owned(), "current".to_owned()],
                });
                drop(consumers);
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
            // The inspection's own request ends with it; what others request stays.
            if let Some(index) = entered {
                detail
                    .consumers
                    .borrow_mut()
                    .retain(|c| c.id() != request_id(index));
            }
            let held = entered.and_then(|index| {
                let equivalent = shared.work.lamps.borrow().equivalent(index);
                may_return(&detail.consumers.borrow(), index, equivalent)
                    .err()
                    .map(|why| (index, why))
            });
            if let Some((index, why)) = held {
                // The copy cannot go back to the substitute: it stays in detail, entered, under
                // its override.
                detail.entered.set(Some(index));
                shared.changed(w);
                return v.say(
                    w,
                    format!(
                        "Copy {} stays in detail: {why}. Remove that request, then Return.",
                        index + 1
                    ),
                );
            }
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

/// `Close probe display`, `Add hidden assertion` and `Remove hidden assertion` on the entered
/// copy: requests, not loads.
fn requests(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    caption(w, row, "Saved experiment");
    let experiment = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(140.)),
        "Saved experiment",
        "",
        64,
    );
    for label in [
        "Close probe display",
        "Add hidden assertion",
        "Remove hidden assertion",
        "Connect battery study",
        "Disconnect battery study",
        "Add offscreen sensor",
        "Remove offscreen sensor",
        "Bind saved experiment",
        "Unbind saved experiment",
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let detail = &shared.work.detail;
            let Some(index) = detail.entered.get() else {
                return v.say(w, format!("Enter a copy first: {label} acts on the copy entered."));
            };
            let name = look::field_text(w, experiment).trim().to_owned();
            // A saved experiment's requests come from its own file, read before anything changes.
            let bound = if label == "Bind saved experiment" {
                let path = format!("experiments/{name}.json");
                let read = shared
                    .session
                    .borrow()
                    .bytes_of(&path)
                    .map(experiment_outputs)
                    .unwrap_or_else(|| Err(format!("the project holds no {path}")));
                match read {
                    Ok(outputs) => Some(outputs),
                    Err(why) => return v.say(w, format!("Bind saved experiment refused: {why}")),
                }
            } else {
                None
            };
            let said = {
                let mut consumers = detail.consumers.borrow_mut();
                match label {
                    "Disconnect battery study" => {
                        remove_consumer(&mut consumers, &battery_id(index), "battery study", index)
                    }
                    "Remove offscreen sensor" => {
                        remove_consumer(&mut consumers, &sensor_id(index), "offscreen sensor", index)
                    }
                    "Unbind saved experiment" => remove_consumer(
                        &mut consumers,
                        &experiment_id(index, &name),
                        &format!("experiment {name}"),
                        index,
                    ),
                    "Connect battery study" => {
                        consumers.retain(|c| c.id() != battery_id(index));
                        consumers.push(Consumer::Device {
                            id: battery_id(index),
                            outputs: vec!["current".to_owned()],
                        });
                        format!(
                            "A battery study now loads copy {}: it needs the copy's current as \
                             well as its light.",
                            index + 1
                        )
                    }
                    "Add offscreen sensor" => {
                        consumers.retain(|c| c.id() != sensor_id(index));
                        consumers.push(Consumer::Sensor {
                            id: sensor_id(index),
                            offscreen: true,
                            outputs: vec!["light".to_owned()],
                        });
                        format!(
                            "An offscreen sensor reads copy {}'s light; being offscreen does not \
                             make it inactive.",
                            index + 1
                        )
                    }
                    "Bind saved experiment" => {
                        let outputs = bound.unwrap_or_default();
                        let id = experiment_id(index, &name);
                        consumers.retain(|c| c.id() != id);
                        let listed = outputs.join(", ");
                        consumers.push(Consumer::Experiment { id, outputs });
                        format!(
                            "Experiment {name} is bound to copy {} and requests {}.",
                            index + 1,
                            if listed.is_empty() { "nothing".to_owned() } else { listed }
                        )
                    }
                    "Close probe display" => {
                        match consumers.iter_mut().find(|c| c.id() == request_id(index)) {
                            Some(Consumer::Meter { closed, .. }) => {
                                *closed = true;
                                format!(
                                    "Closed the probe display of copy {}: its subscription ended. \
                                     A meter attached in the experiment stays in the circuit \
                                     until Detach meter.",
                                    index + 1
                                )
                            }
                            _ => format!("Copy {} has no probe display open.", index + 1),
                        }
                    }
                    "Add hidden assertion" => {
                        consumers.retain(|c| c.id() != assertion_id(index));
                        consumers.push(Consumer::Assertion {
                            id: assertion_id(index),
                            outputs: vec!["current".to_owned()],
                        });
                        format!(
                            "A hidden assertion now requests copy {}'s current; no display \
                             shows it, and it keeps its output requested.",
                            index + 1
                        )
                    }
                    _ => {
                        let before = consumers.len();
                        consumers.retain(|c| c.id() != assertion_id(index));
                        if consumers.len() < before {
                            format!("Removed copy {}'s hidden assertion.", index + 1)
                        } else {
                            format!("Copy {} has no hidden assertion.", index + 1)
                        }
                    }
                }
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
        let requests: Vec<String> = detail
            .consumers
            .borrow()
            .iter()
            .filter(|c| c.active())
            .map(|c| format!("{} ({})", c.id(), c.outputs().join(", ")))
            .collect();
        let mut each: Vec<String> = each.into_iter().map(str::to_owned).collect();
        each.extend(requests);
        // The reverse index, resolved now: each output the entered copy owes and who needs it.
        if let Some(index) = detail.entered.get()
            && let Ok(resolved) = resolve(&detail.consumers.borrow(), index)
        {
            for ((object, output), askers) in &resolved.consumers_of {
                each.push(format!(
                    "{object} {output} ← {}",
                    askers.iter().cloned().collect::<Vec<_>>().join(", ")
                ));
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Fidelity line 48: an open current request holds a copy in detail; closing its display
    /// ends that subscription; a hidden assertion keeps the current requested and holds the copy
    /// alone; with only light requested the timed light's boundary matches again.
    #[test]
    fn a_copy_returns_to_the_timed_light_only_when_its_boundary_still_matches() {
        let mut consumers = vec![Consumer::Meter {
            id: request_id(0),
            closed: false,
            outputs: vec!["light".to_owned(), "current".to_owned()],
        }];
        let held = may_return(&consumers, 0, false).unwrap_err();
        assert!(held.contains("does not supply current"), "{held}");
        assert!(held.contains("copy 1 internal current"), "{held}");
        assert_eq!(may_return(&consumers, 1, false), Ok(()), "another copy is not held");
        if let Consumer::Meter { closed, .. } = &mut consumers[0] {
            *closed = true;
        }
        assert_eq!(may_return(&consumers, 0, false), Ok(()), "a closed display requests nothing");
        consumers.push(Consumer::Assertion {
            id: assertion_id(0),
            outputs: vec!["current".to_owned()],
        });
        let hidden = may_return(&consumers, 0, false).unwrap_err();
        assert!(hidden.contains("copy 1 hidden assertion"), "{hidden}");
        consumers.retain(|c| c.id() != assertion_id(0));
        consumers.push(Consumer::Assertion {
            id: assertion_id(0),
            outputs: vec!["light".to_owned()],
        });
        assert_eq!(may_return(&consumers, 0, false), Ok(()), "light crosses the boundary");
    }

    /// Fidelity line 38: demand comes from every active consumer. An offscreen sensor asks only
    /// for light, so the room may run the timed light; a connected battery study also needs the
    /// copy as a load, and a saved experiment probing a current holds it in detail too. Each
    /// refusal names the missing output and who asks for it.
    #[test]
    fn demand_comes_from_devices_sensors_and_saved_experiments_as_well() {
        use lince_ailuros_project::study::Probe;
        let mut consumers = vec![Consumer::Sensor {
            id: sensor_id(0),
            offscreen: true,
            outputs: vec!["light".to_owned()],
        }];
        assert_eq!(may_return(&consumers, 0, false), Ok(()), "a room may need only light");
        consumers.push(Consumer::Device {
            id: battery_id(0),
            outputs: vec!["current".to_owned()],
        });
        let held = may_return(&consumers, 0, false).unwrap_err();
        assert!(held.contains("current") && held.contains("copy 1 battery study"), "{held}");
        assert_eq!(
            may_return(&consumers, 0, true),
            Ok(()),
            "the terminal equivalent supplies the battery study's current"
        );
        assert_eq!(may_return(&consumers, 1, false), Ok(()), "another copy is not held");
        let removed = remove_consumer(&mut consumers, &battery_id(0), "battery study", 0);
        assert!(removed.starts_with("Removed"), "{removed}");
        assert_eq!(may_return(&consumers, 0, false), Ok(()));

        let probe = |name: &str, unit: &str| Probe {
            name: name.to_owned(),
            plus: "SENSE".to_owned(),
            minus: None,
            loading: None,
            unit: unit.to_owned(),
        };
        let outputs = probe_outputs(&[probe("drain", "A"), probe("glow", "1"), probe("odd", "lx")]);
        assert_eq!(outputs, vec!["current", "light", "odd"]);
        consumers.push(Consumer::Experiment {
            id: experiment_id(0, "drain"),
            outputs,
        });
        let held = may_return(&consumers, 0, false).unwrap_err();
        assert!(held.contains("copy 1 experiment drain"), "{held}");
        // Fidelity line 47: the request for current reaches the rail it is read from.
        let resolved = resolve(&consumers, 0).unwrap();
        assert!(resolved.required["hall-power"].contains("voltage"));
        assert!(
            resolved.consumers_of[&("hall-power".to_owned(), "voltage".to_owned())]
                .contains("copy 1 experiment drain")
        );
        assert!(!resolved.required.contains_key("copy 2"), "another copy owes nothing");
        assert!(held.contains("current") && held.contains("odd"), "{held}");
    }
}
