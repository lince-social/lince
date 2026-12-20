//! The project names what can be requested. Actual authority remains in the Cell.
use super::*;
use std::collections::BTreeSet;
use system::Requirement;

fn names(text: &str) -> BTreeSet<String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
fn change_socket(s: &mut Session, fields: [String; 7], remove: bool) -> Result<String, String> {
    let [place, id, port, functions, permitted, drivers, speed] = fields;
    let mut r = system_of(s)?;
    let before = r.sockets.len();
    r.sockets.retain(|v| v.placement != place.trim());
    if remove {
        if r.sockets.len() == before {
            return Err("Choose a socket in this assembly".into());
        }
    } else {
        let socket = Requirement {
            placement: place.trim().into(),
            identity: id.trim().into(),
            port: port.trim().into(),
            capabilities: names(&functions),
            permitted: names(&permitted),
            drivers: names(&drivers),
            minimum_kbps: speed
                .trim()
                .parse()
                .map_err(|_| "State a minimum link rate in kbit/s, or 0 for a local part")?,
        };
        r.sockets.push(socket);
        r.sockets.sort_by(|a, b| a.placement.cmp(&b.placement));
    }
    keep(s, &r, "Change module requirements")?;
    Ok(format!(
        "{} · {} sockets · no permission granted",
        place.trim(),
        r.sockets.len()
    ))
}
fn show(values: &BTreeSet<String>) -> String {
    if values.is_empty() {
        "none".into()
    } else {
        values.iter().cloned().collect::<Vec<_>>().join(", ")
    }
}
pub(super) fn controls(w: &mut World, column: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, column, "Module requirements");
    offline_controls(w, column, view);
    caption(
        w,
        section,
        "List capabilities, observations and drivers with commas. Leave observations empty for none.",
    );
    let row = look::wrap_row(w, section);
    let fields = [
        ("Socket placement", ""),
        ("Hardware ID", ""),
        ("Port label", ""),
        ("Capabilities", ""),
        ("Allowed observations", ""),
        ("Required drivers", ""),
        ("Minimum kbit/s", "0"),
    ]
    .map(|(label, default)| field(w, row, label, default, 136.));
    for (label, remove) in [("Set requirements", false), ("Remove requirements", true)] {
        act(w, row, view, label, move |w, s| {
            change_socket(s, fields.map(|n| look::field_text(w, n)), remove)
        });
    }
    line(w, section, view, "Intended ports", |_, s| {
        match system_of(s) {
            Err(e) => e,
            Ok(r) if r.sockets.is_empty() => "No sockets specified".into(),
            Ok(r) => r
                .sockets
                .iter()
                .map(|p| {
                    format!(
                        "{} · {} on {} · {} · permitted {} · drivers {} · ≥ {} kbit/s",
                        p.placement,
                        p.identity,
                        p.port,
                        show(&p.capabilities),
                        show(&p.permitted),
                        show(&p.drivers),
                        p.minimum_kbps
                    )
                })
                .collect::<Vec<_>>()
                .join(" | "),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_policy_cannot_be_a_live_permission() {
        let mut r = SystemRecord::default();
        r.sockets.push(Requirement {
            placement: "head".into(),
            identity: "lens3".into(),
            port: "USB-A".into(),
            capabilities: names("frames,status"),
            permitted: names("frames"),
            drivers: names("uvcvideo"),
            minimum_kbps: 12000,
        });
        let bytes = r.bytes().unwrap();
        assert_eq!(r, SystemRecord::read(Some(&bytes)).unwrap());
        r.sockets[0].permitted.insert("drive".into());
        assert!(r.bytes().is_err());
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        value["sockets"][0]["grant"] = true.into();
        assert!(SystemRecord::read(Some(&serde_json::to_vec(&value).unwrap())).is_err());
    }
}

use crate::driver::ailuros_project::{Ask, pick, unpack};
use cell::module_transfer::{Proposal, Request};
struct Folder {
    view: std::rc::Weak<Castle>,
    grant: String,
    label: String,
    generation: u64,
    project: String,
}
#[derive(Default)]
struct Destinations(std::cell::RefCell<Vec<Folder>>);

pub(crate) fn selected(w: &mut World, view: &Rc<Castle>, source: &str, name: &str) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open a project before planning an exchange.");
    };
    if let Err(e) = unpack::folder_of(w, source, true) {
        return view.say(w, e);
    }
    let Some(destinations) = w.ext::<Destinations>() else {
        return view.say(w, "Open System to plan an exchange.");
    };
    let mut folders = destinations.0.borrow_mut();
    folders.retain(|f| f.view.upgrade().is_some_and(|v| !Rc::ptr_eq(view, &v)));
    folders.push(Folder {
        view: Rc::downgrade(view),
        grant: source.into(),
        label: name.into(),
        project: shared.project.0.clone(),
        generation: shared.session.borrow().generation().0,
    });
    drop(folders);
    shared.changed(w);
    view.say(
        w,
        format!("Selected {name} for private Cell data. Keep this storage protected."),
    );
}

fn offline_controls(w: &mut World, column: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, column, "Move the Cell");
    if w.ext::<crate::sync::Backup>().is_none() || w.cell_source(view.item).is_some() {
        caption(
            w,
            section,
            "Only the local owner’s installed window can stop this Cell for exchange.",
        );
        return;
    }
    if w.ext::<Destinations>().is_none() {
        w.set_ext(Rc::new(Destinations::default()));
    }
    caption(
        w,
        section,
        "Save the project separately. Choose an empty private folder on the mounted replacement, or the previous retired Cell. The copy contains personal work and is not encrypted.",
    );
    let row = look::wrap_row(w, section);
    let place = field(w, row, "Host or storage placement", "host", 134.);
    let item = view.item;
    look::button(w, row, "Choose transfer folder…", move |w| {
        pick(w, item, Ask::ModuleDestination)
    });
    let v = view.clone();
    line(w, section, view, "Private destination", move |w, _| {
        w.ext::<Destinations>()
            .and_then(|d| {
                d.0.borrow()
                    .iter()
                    .find(|f| f.view.ptr_eq(&Rc::downgrade(&v)))
                    .map(|f| f.label.clone())
            })
            .unwrap_or_else(|| "No folder chosen".into())
    });
    caption(
        w,
        section,
        "Close Lince and copy after saving. Both copies will be read-only. Use lince --module-transfer status on the source to retire or cancel. Power off before moving hardware.",
    );
    let v = view.clone();
    look::button(w, section, "Stop Cell and prepare exchange", move |w| {
        let mut action = || -> Result<(Rc<crate::sync::Backup>, Request), String> {
            let shared = v.shared(w).ok_or("Open a project first")?;
            if shared.pending.borrow().is_some()
                || shared.unreconciled.borrow().is_some()
                || shared.running.borrow().is_some()
            {
                return Err("Finish pending saves and runs before moving this Cell".into());
            }
            let s = shared.session.borrow();
            let base = s.base().ok_or("Save a project revision first")?;
            let saved = s.at(base).map_err(|e| e.to_string())?;
            if saved.sources().len() != s.sources().len()
                || s.sources()
                    .iter()
                    .any(|(p, file)| saved.bytes_of(p) != Some(file.bytes.as_slice()))
            {
                return Err(
                    "Save the current project and requirements before moving this Cell".into(),
                );
            }
            let proposal = Proposal {
                replacement: look::field_text(w, place).trim().to_string(),
                sockets: system_of(&s)?.sockets,
            };
            proposal.validate().map_err(|e| e.to_string())?;
            let destinations = w
                .ext::<Destinations>()
                .ok_or("Choose a private destination")?;
            let folders = destinations.0.borrow();
            let choice = folders
                .iter()
                .find(|f| {
                    f.view.ptr_eq(&Rc::downgrade(&v))
                        && f.project == shared.project.0
                        && f.generation == s.generation().0
                })
                .ok_or("Choose a destination for this saved project revision")?;
            let destination = unpack::folder_of(w, &choice.grant, true)?;
            Ok((
                w.ext::<crate::sync::Backup>()
                    .ok_or("No installed Cell to move")?,
                Request {
                    destination,
                    proposal,
                },
            ))
        };
        let result = action().and_then(|(host, request)| host.request_exchange(w, item, request));
        match result {
            Ok(()) => v.say(
                w,
                "Stopping the Cell. Use module-transfer status before reopening.",
            ),
            Err(e) => v.say(w, e),
        }
    });
}
