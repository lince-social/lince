//! Reserved resources, planned startup order and live service locations.
use super::discovery::Sight;
use super::*;
use engine::ailuros::modules::Inventory as Seen;
use std::collections::BTreeSet;
use system::placement::{Conditions, Demand, Preview, Resources, UNITS};

fn resources(fields: [String; 5]) -> Result<Resources, String> {
    let mut amounts = [0; 5];
    for (i, text) in fields.iter().enumerate() {
        amounts[i] = text
            .trim()
            .parse()
            .map_err(|_| format!("State {} as a nonnegative whole number", UNITS[i]))?;
    }
    Ok(amounts)
}
fn items(s: &str) -> BTreeSet<String> {
    s.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
fn preview(
    s: &Session,
    inventory: Option<Arc<Seen>>,
    stopped: &str,
    offline: bool,
) -> Result<Preview, String> {
    let (system, definition) = inventory_in(s)?;
    let mut conditions = Conditions {
        down: items(stopped),
        offline,
        ..Default::default()
    };
    for placement in &conditions.down {
        if placement != HOST && definition.module(placement).is_none() {
            return Err(format!("No placement {placement} to stop"));
        }
    }
    if let Some(inventory) = inventory {
        let live = inventory.reconcile(&system.sockets)?;
        for socket in &system.sockets {
            if let Some(device) = live.compatible.get(&socket.placement) {
                if let Some(kbps) = device.kbps {
                    conditions
                        .measured_kbps
                        .insert(socket.placement.clone(), kbps);
                }
                if offline && device.link == engine::ailuros::modules::Link::Network {
                    conditions.down.insert(socket.placement.clone());
                }
            } else {
                conditions.down.insert(socket.placement.clone());
            }
        }
    }
    Ok(system.execution.preview(&system, &conditions))
}
fn actual(system: SystemRecord, inventory: &Seen) -> String {
    let matched = inventory.reconcile(&system.sockets).unwrap_or_default();
    let mut names = BTreeSet::from([
        "Cell".to_owned(),
        "Workspace".into(),
        "Media processing".into(),
        "Device loop".into(),
    ]);
    names.extend(system.services.iter().map(|s| s.service.clone()));
    names
        .into_iter()
        .map(|name| {
            let plan = system
                .services
                .iter()
                .find(|s| s.service == name)
                .map_or("unassigned", |s| &s.runs_on);
            let running = inventory
                .devices
                .iter()
                .filter(|d| d.running.iter().any(|s| s.eq_ignore_ascii_case(&name)))
                .map(|d| {
                    matched
                        .compatible
                        .iter()
                        .find(|(_, found)| *found == d)
                        .map_or_else(
                            || d.port.clone(),
                            |(place, _)| format!("{place} ({})", d.port),
                        )
                })
                .collect::<Vec<_>>();
            let where_now = if running.is_empty() {
                "not observed".into()
            } else {
                running.join(", ")
            };
            format!("{name} · planned {plan} · {where_now}")
        })
        .collect::<Vec<_>>()
        .join(" | ")
}
pub(super) fn controls(w: &mut World, column: NodeIdx, view: &Rc<Castle>, sight: Sight) {
    let section = group(w, column, "Service startup");
    caption(
        w,
        section,
        "Enter the host or controller capacity, then a row of demand for each assigned service. Cooling is heat the placement can remove.",
    );
    let row = look::wrap_row(w, section);
    let host = field(w, row, "Budget placement", HOST, 120.);
    let service = field(w, row, "Assigned service", "", 140.);
    let amounts = UNITS.map(|label| field(w, row, label, "", 85.));
    act(w, row, view, "Set capacity", move |w, s| {
        let (mut r, inventory) = inventory_in(s)?;
        let place = look::field_text(w, host).trim().to_owned();
        if place != HOST && inventory.module(&place).is_none() {
            return Err(format!("Unknown host or controller {place}"));
        }
        r.execution.capacity.insert(
            place.clone(),
            resources(amounts.map(|f| look::field_text(w, f)))?,
        );
        keep(s, &r, "Set service capacity")?;
        Ok(format!("Reserved limits on {place}"))
    });
    let row = look::wrap_row(w, section);
    let after = field(w, row, "Start after services (comma list)", "", 190.);
    let online = field(w, row, "Needs network (yes/no)", "no", 74.);
    act(w, row, view, "Set service demand", move |w, s| {
        let mut r = system_of(s)?;
        let name = look::field_text(w, service).trim().to_owned();
        let network = match look::field_text(w, online).trim() {
            "yes" => true,
            "no" => false,
            _ => return Err("Choose yes or no for network use".into()),
        };
        r.execution.demand.insert(
            name.clone(),
            Demand {
                resources: resources(amounts.map(|f| look::field_text(w, f)))?,
                network,
                after: items(&look::field_text(w, after)),
            },
        );
        keep(s, &r, "Set service demand")?;
        Ok(format!("Updated dependencies and demand for {name}"))
    });
    let row = look::wrap_row(w, section);
    let stopped = field(w, row, "Without placements (comma list)", "", 184.);
    line(w, section, view, "Demand and limits", move |w, s| {
        preview(s, w.get(sight), &look::field_text(w, stopped), false)
            .map_or_else(|why| why, |p| p.summary())
    });
    for (label, offline) in [
        ("Startup order", false),
        ("Independent offline startup", true),
    ] {
        line(w, section, view, label, move |w, s| {
            let observation = w.get(sight);
            let mode = if observation.is_some() {
                "Current inventory"
            } else {
                "Plan only"
            };
            preview(s, observation, &look::field_text(w, stopped), offline)
                .map_or_else(|why| why, |p| format!("{mode} · {}", p.startup()))
        });
    }
    line(w, section, view, "Observed execution", move |w, s| {
        let Some(current) = w.get(sight) else {
            return "Discover the current devices to inspect execution".into();
        };
        system_of(s).map_or_else(|why| why, |r| actual(r, &current))
    });
}
