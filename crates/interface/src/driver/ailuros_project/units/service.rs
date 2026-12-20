//! The builder records steps at the bench. These controls never switch hardware on or off.

use super::*;
use lince_ailuros_project::service::{Action, Phase};

pub(super) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    serial: NodeIdx,
    instant: NodeIdx,
) {
    caption(
        w,
        section,
        "Observed replacement · record what happened at the bench",
    );
    let v = view.clone();
    look::status(w, section, "Physical service", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from(NO_PROJECT);
        };
        let _ = w.get(shared.turn);
        let Some(slot) = selected_placement(&shared) else {
            return Arc::from("no placement selected");
        };
        let session = shared.session.borrow();
        Arc::from(match session.service_phase(slot) {
            Err(e) => return Arc::from(words(e)),
            Ok(None) => "No replacement recorded. Confirm power off before exchanging a unit.",
            Ok(Some(Phase::Commissioned)) => {
                "Initial installation recorded. Confirm power off before removal."
            }
            Ok(Some(Phase::PoweredDown)) => {
                "Power off confirmed. Remove the installed unit or fit one if empty."
            }
            Ok(Some(Phase::Removed)) => "Unit removed. Power off. Fit a unit by serial.",
            Ok(Some(Phase::Fitted)) => "Out of service. Read the serial on the fitted unit again.",
            Ok(Some(Phase::Identified)) => {
                "Identity confirmed. Return to service is a separate step."
            }
            Ok(Some(Phase::Returned)) => "Returned to service. No device was enabled.",
        })
    });
    let row = look::wrap_row(w, section);
    for (name, action) in [
        ("Confirm power off", Action::PowerDown),
        ("Remove unit", Action::Remove),
        ("Return to service", Action::Return),
    ] {
        let v = view.clone();
        look::button(w, row, name, move |w| {
            record(w, &v, name, instant, action.clone());
        });
    }
    let v = view.clone();
    look::button(w, row, "Install unit", move |w| {
        let typed = look::field_text(w, serial);
        record(w, &v, "Install unit", instant, Action::Fit(typed));
    });

    // Build a blank field only after the fit, in each view. A previous installation's
    // reading or the serial typed into the proposal cannot supply the second observation.
    let keys = view.clone();
    let built = view.clone();
    let host = look::column(w, section, 2.);
    look::keyed(
        w,
        host,
        move |w| {
            let Some(shared) = keys.shared(w) else {
                return Vec::new();
            };
            let _ = w.get(shared.turn);
            let Some(slot) = selected_placement(&shared) else {
                return Vec::new();
            };
            let session = shared.session.borrow();
            if matches!(session.service_phase(slot), Ok(Some(Phase::Fitted)))
                && let Some(fit) = session.installation_key(slot)
            {
                vec![(Rc::as_ptr(&shared.session), shared.project.clone(), slot, fit)]
            } else {
                Vec::new()
            }
        },
        move |w, parent, key| {
            let (owner, project, slot, fit) = key.clone();
            let row = look::wrap_row(w, parent);
            caption(w, row, "Fresh serial");
            let read = look::input(
                w,
                row,
                LayoutStyle::default().w(Sizing::Fixed(130.)),
                "Fresh serial",
                "",
                32,
            );
            let v = built.clone();
            look::button(w, row, "Identify unit", move |w| {
                if !v.shared(w).is_some_and(|shared| {
                    Rc::as_ptr(&shared.session) == owner
                        && shared.project == project
                        && selected_placement(&shared) == Some(slot)
                        && shared.session.borrow().installation_key(slot) == Some(fit)
                }) {
                    return v.say(w, "The installation changed. Read its serial again.");
                }
                let typed = look::field_text(w, read);
                record(w, &v, "Identify unit", instant, Action::Identify(typed));
            });
            row
        },
    );
}

fn record(w: &mut World, view: &Rc<Castle>, name: &str, instant: NodeIdx, action: Action) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first.");
    };
    let Some(slot) = selected_placement(&shared) else {
        return view.say(
            w,
            format!("{name}: select the placement at the bench first."),
        );
    };
    let at = match when(&look::field_text(w, instant)) {
        Ok(at) => at,
        Err(why) => return view.say(w, format!("{name} was refused: {why}")),
    };
    let down = action == Action::PowerDown;
    let before = shared.session.borrow().generation();
    apply_edit(w, view, &shared, name, Edit::Service { slot, at, action });
    if down && shared.session.borrow().generation() != before {
        super::super::devices::end_observations(w, &shared, &slot.to_string());
    }
}
