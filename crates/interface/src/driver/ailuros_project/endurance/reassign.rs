//! Both computers are open, each with its own project and local grants.
//! A handoff is an observation. Device enablement stays with Karma.
use super::*;
use crate::driver::ailuros_project::{devices, open_projects, project};
use lince_ailuros::bench::{self, Bindings};
use lince_ailuros_project::{
    ledger::transfer::{self, Handoff},
    session::sha256_hex,
};
use lince_life::{form, karma::ailuros as karma};
use std::collections::BTreeSet;

fn choices(w: &World, s: &Session) -> String {
    let mut out = Vec::new();
    for shared in open_projects(w) {
        if &shared.project == s.project() {
            continue;
        }
        let other = shared.session.borrow();
        for (id, p) in &other.scene().placements {
            if p.installed().is_some() {
                continue;
            }
            let name = other
                .scene()
                .definitions
                .get(&p.definition)
                .map(|d| d.name.to_string())
                .unwrap_or_default();
            out.push(format!(
                "{} · {} · {} · {}",
                other.display(),
                other.project().0,
                id,
                name
            ))
        }
    }
    if out.is_empty() {
        "Open another computer project and choose an empty placement.".into()
    } else {
        out.join("\n")
    }
}
/// A display name or an ordinal can change between visits. Resolve it once
/// for review and copy the actual identities into the confirmation form.
fn resolve(
    w: &World,
    from: &Session,
    computer: &str,
    placement: &str,
) -> Result<(String, String), String> {
    let mut matches = open_projects(w).into_iter().filter(|p| {
        &p.project != from.project()
            && (p.project.0 == computer || p.session.borrow().display() == computer)
    });
    let target = matches.next().ok_or("Open a different receiving project.")?;
    if matches.next().is_some() {
        return Err("Choose the project ID, more than one computer has this name.".into());
    }
    let s = target.session.borrow();
    let doc = s.scene();
    let slot = match doc.placements.keys().find(|id| id.to_string() == placement) {
        Some(id) => *id,
        None => super::super::placements::find(doc, placement)?,
    };
    if doc.placements[&slot].installed().is_some() {
        return Err("Choose an empty placement on the receiving computer.".into());
    }
    Ok((s.project().0.clone(), slot.to_string()))
}

fn destination(w: &World, id: &str, source: &Shared) -> Result<Rc<Shared>, String> {
    open_projects(w)
        .into_iter()
        .find(|p| p.project.0 == id && p.project != source.project)
        .ok_or_else(|| "Open a different receiving project and copy its project ID.".into())
}

fn old_access(
    w: &mut World,
    v: &Castle,
    s: &Session,
    serial: &str,
    slot: &str,
) -> Result<(BTreeSet<String>, bool), String> {
    let all = Bindings::read(s.bytes_of(bench::PATH))?;
    let mut retired = BTreeSet::new();
    let mut pose = false;
    for b in all.all().iter().filter(|b| b.unit == serial) {
        pose |= b.kind == bench::Kind::Camera;
        if let Some(uid) = &b.device {
            retired.insert(uid.clone());
        }
    }
    if let Some((_, e)) = devices::enrolled_here(s, slot)? {
        retired.insert(e.device_uid);
    }
    if !retired.is_empty() {
        let sub = v
            .devices
            .get()
            .ok_or("Refresh Karma access and disable each previous device first.")?;
        if form::rows_refusal(w, sub).is_some() {
            return Err("Cannot verify disabled device access in Karma.".into());
        }
        let rows = form::rows(w, sub);
        let choices = karma::choices(&rows);
        for id in &retired {
            if !choices.iter().any(|c| &c.uid == id && !c.enabled) {
                return Err(format!(
                    "Disable {id} in Karma and refresh access before release."
                ));
            }
        }
    }
    Ok((
        retired
            .iter()
            .map(|uid| sha256_hex(uid.as_bytes()))
            .collect(),
        pose,
    ))
}
fn ticket(
    w: &mut World,
    v: &Castle,
    s: &Session,
    [id, serial, to, slot, mount, mode, evidence]: [String; 7],
) -> Result<Handoff, String> {
    campaign::name(&id)?;
    let calibrate = match mode.as_str() {
        "dependent" => true,
        "independent" => false,
        _ => return Err("Choose dependent or independent for mounting sensitivity.".into()),
    };
    let allowed = evidence
        .split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(String::from)
        .collect::<Vec<_>>();
    if s.bytes_of(&Handoff::path(&id)).is_some() {
        let t = transfer::read(s, &id)?;
        if t.source != s.project().0 || t.serial != serial || t.destination != to || t.slot != slot
        {
            return Err(
                "Resume the exact assignment by serial and destination or choose a new name."
                    .into(),
            );
        }
        if t.mount != mount || t.visits.iter().map(|v| &v.id).ne(allowed.iter()) {
            return Err(
                "Resume with the original mount and permitted inspections. Review the recorded assignment."
                    .into(),
            );
        }
        if calibrate && !t.calibrate {
            return Err("The recorded assignment does not require calibration. Review the mount before continuing.".into());
        }
        return Ok(t);
    }
    let m = s.confirmed_recovery(&serial).map_err(|e| e.to_string())?;
    let old = m
        .installation
        .split('/')
        .next()
        .ok_or("Unknown source placement.")?;
    let (retired, camera) = old_access(w, v, s, &serial, old)?;
    Handoff::plan(
        s,
        id,
        serial,
        to,
        slot,
        mount,
        calibrate || camera,
        retired,
        &allowed,
    )
}
fn close_access(w: &mut World, p: &Rc<Shared>, serial: &str) -> Result<(), String> {
    let mut all = Bindings::read(p.session.borrow().bytes_of(bench::PATH))?;
    let placements = all
        .all()
        .iter()
        .filter(|b| b.unit == serial)
        .map(|b| b.placement.clone())
        .collect::<Vec<_>>();
    let before = all.clone();
    all.retire(serial);
    if all != before {
        devices::stage(&mut p.session.borrow_mut(), &all, "Retire old binding")?;
        for id in placements {
            devices::end_observations(w, p, &id)
        }
    }
    Ok(())
}
fn commit(
    w: &mut World,
    view: &Castle,
    p: &Rc<Shared>,
    inputs: [String; 7],
) -> Result<String, String> {
    let to = destination(w, &inputs[2], p)?;
    let t = ticket(w, view, &p.session.borrow(), inputs)?;
    let pending = t.needs_receipt(&to.session.borrow())?;
    let result = (|| {
        t.release(&mut p.session.borrow_mut())?;
        close_access(w, p, &t.serial)?;
        if pending {
            close_access(w, &to, &t.serial)?;
        }
        t.receive(&p.session.borrow(), &mut to.session.borrow_mut())?;
        Ok::<_, String>(format!(
            "{}\nRecord the physical fit and identify the module separately in Physical units on the receiving computer. Save both revisions.",
            t.summary()
        ))
    })();
    for shared in [p, &to] {
        *shared.work.contents.borrow_mut() = project::staged_contents(&shared.session.borrow());
        shared.changed(w);
    }
    result.map_err(|e|format!("{e} · Review the handoff by name. Resume with the same serial and destination if retirement was recorded."))
}

pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    section(w, body, v, "Reassign recovered module", |w, panel, v| {
        caption(
            w,
            panel,
            "Open both computer projects. Confirm removal here and power off the empty destination in Physical units. Disable former Karma devices. Choose only inspections permitted for the recipient. Leave the list blank for none. Resolve a receiving project name and placement number to review their exact IDs.",
        );
        let inputs = fields(
            w,
            panel,
            [
                ("Assignment name", "", 135.),
                ("Released serial", "", 125.),
                ("Receiving project ID", "", 240.),
                ("Destination placement", "", 205.),
                ("New mount revision", "", 150.),
                ("Mount sensitivity", "dependent", 130.),
                ("Permitted inspection names", "", 235.),
            ],
        );
        let row = look::wrap_row(w, panel);
        action(w, row, v, "Resolve receiving placement", move |w, s| {
            let computer = string(w, inputs[2]);
            let placement = string(w, inputs[3]);
            let (project, slot) = resolve(w, s, &computer, &placement)?;
            w.set_field_text(inputs[2], &project);
            w.set_field_text(inputs[3], &slot);
            Ok(format!("Check the receiving project {project} and placement {slot} before confirming."))
        });
        let view = v.clone();
        look::button(w, row, "Refresh Karma access", move |w| {
            let sub = if let Some(sub) = view.devices.get() {
                form::close_rows(w, sub);
                sub
            } else {
                let sub = w.own_sub();
                view.devices.set(Some(sub));
                sub
            };
            form::open_rows(w, view.item, sub, karma::DEVICES, "");
            if let Some(s) = view.shared(w) {
                s.changed(w)
            }
        });
        show(w, panel, v, "Receiving computers", |w, s| Ok(choices(w, s)));
        let review = v.clone();
        show(w, panel, v, "Released evidence and access", move |w, s| {
            let words = values(w, inputs);
            let id = &words[0];
            campaign::name(id)?;
            if s.bytes_of(&Handoff::path(id)).is_some() {
                return Ok(transfer::read(s, id)?.summary());
            }
            Ok(ticket(w, &review, s, words)?.summary())
        });
        let view = v.clone();
        look::button(w, row, "Confirm reassignment or resume", move |w| {
            let Some(shared) = view.shared(w) else {
                return view.say(w, "Open the issuing project.");
            };
            let words = values(w, inputs);
            let result = commit(w, &view, &shared, words).unwrap_or_else(|e| e);
            view.say(w, result);
        });
    })
}
