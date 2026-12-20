//! Discovery is a time-limited observation, never a saved grant.
use super::*;
use crate::driver::furnish_room::live::Setup;
use engine::ailuros::modules;
use lince_content::reactive::Signal;

pub(super) type Sight = Signal<Option<Arc<modules::Inventory>>>;

pub(super) fn controls(w: &mut World, column: NodeIdx, view: &Rc<Castle>) {
    let section = group(w, column, "Observed computer");
    let sight: Sight = w.signal(None);
    let turn = w.signal(0u64);
    let status = w.signal(Arc::<str>::from("No current inventory"));
    let row = look::wrap_row(w, section);
    for (label, network) in [
        ("Discover wired modules", false),
        ("Include authorized network links", true),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            if w.cell_source(v.item).is_some() {
                return v.say(w, "Use the local Cell to inspect physical ports.");
            }
            let Some(backend) = w.ext::<Setup>() else {
                return v.say(
                    w,
                    "Cell unavailable. The saved requirements are available offline.",
                );
            };
            let (Some(handle), Some(engine)) = (backend.0.runtime(), backend.0.engine()) else {
                return v.say(w, "The Cell is still opening.");
            };
            let next = w.get(turn).wrapping_add(1);
            w.set(turn, next);
            w.set(sight, None);
            w.set(status, "Reading device descriptions…".into());
            let poster = w.poster();
            handle.spawn(async move {
                let found = cell::hardware::discover(&engine, network, true).await;
                poster.post(move |w| {
                    if w.peek(turn) != Some(next) {
                        return;
                    }
                    match found {
                        Ok(found) => {
                            w.set(sight, Some(Arc::new(found)));
                            w.set(
                                status,
                                Arc::from(if network {
                                    "USB and authenticated Signal traffic · no access granted"
                                } else {
                                    "Wired inventory only · no access granted"
                                }),
                            );
                        }
                        Err(e) => w.set(status, Arc::from(e)),
                    }
                });
                tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                poster.post(move |w| {
                    if w.peek(turn) == Some(next) {
                        w.set(sight, None);
                        w.set(status, "Inventory expired. Discover again.".into());
                    }
                });
            });
        });
    }
    super::services::controls(w,column,view,sight);
    look::status(w, section, "Discovery", move |w| w.get(status));
    line(w, section, view, "Identity and port", move |w, _| {
        w.get(sight)
            .map_or_else(|| "No observations".into(), |d| d.display())
    });
    line(w, section, view, "Assembly comparison", move |w, s| {
        let Some(devices) = w.get(sight) else {
            return "Discover devices first".into();
        };
        match system_of(s).and_then(|r| devices.reconcile(&r.sockets)) {
            Err(why) => why,
            Ok(report) => {
                let mut lines = report
                    .compatible
                    .iter()
                    .map(|(p, d)| format!("{p} matches {}", d.port))
                    .collect::<Vec<_>>();
                lines.extend(report.findings);
                if lines.is_empty() {
                    "No sockets or devices".into()
                } else {
                    lines.join(" | ")
                }
            }
        }
    });
}
