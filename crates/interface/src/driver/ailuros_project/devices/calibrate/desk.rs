//! The desk is an explicit, local operating mode. Project evidence and
//! lens data persist, but a saved project grants no desktop or camera access.

use super::*;
use crate::canvas_host::physical::stationary::{self, Station};

struct Installed {
    station: Arc<Station>,
    project: ProjectId,
    mapping: hand::Mapping,
    session: u32,
    revision: String,
}

pub(in crate::driver::ailuros_project) fn check(w: &mut World, shared: &Shared) {
    let Some(active) = w.ext::<Installed>() else {
        return;
    };
    if active.project != shared.project || active.station.ended() {
        return;
    }
    if shared.session.try_borrow().is_err() {
        return;
    }
    let live = watching(
        &bench(w),
        active.station.item,
        &shared.project,
        &active.mapping.placement,
        active.session,
    );
    if !live || mapping_holds(shared, &active.mapping, &active.revision).is_err() {
        active.station.stop();
        hand::invalidate(
            w,
            active.station.item,
            "The camera session, mount or lens changed. Check the working surface again.".into(),
        );
    }
}

pub(in crate::driver::ailuros_project) fn leave(w: &mut World, item: ItemId) {
    if let Some(active) = w.ext::<Installed>()
        && active.station.item == item
    {
        active.station.stop();
    }
}

pub(super) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    panel: &Rc<RefCell<Option<Rc<live::Panel>>>>,
    observation: Signal<Option<Observed>>,
) {
    caption(w, section, "Stationary projection");
    look::paragraph(
        w,
        section,
        look::SMALL,
        look::MUTED,
        "Secure the assembly at rest. Watch the verified camera here. In Physical Workspace give the surface camera the same unit name and resolution, then check the working surface. Before moving, stop the equipment and wait for projection to close.",
    );
    let status = w.signal(Arc::<str>::from(
        "Projection disabled · no installation registered",
    ));
    let row = look::wrap_row(w, section);
    let (v, p) = (view.clone(), panel.clone());
    let button = look::button(w, row, "Confirm stationary assembly", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open the assembly first.");
        };
        let mut start = || -> Result<(), String> {
            let (cal, head) = active(w, &v, &shared)?;
            let frame = newest(w, &v, &shared, &head, &p, observation, false)?;
            if let Some(why) = frame.unusable() {
                return Err(why);
            }
            let mapping = hand::Mapping {
                placement: cal.placement.clone(),
                object: cal.object,
            };
            let revision = revision_of(shared.session.borrow().scene(), &mapping.object);
            mapping_holds(&shared, &mapping, &revision)?;
            let label = format!(
                "{} · {} · unit {} · installation {} · {} × {} px · {}",
                shared.project.0,
                describe(&mapping.object),
                cal.unit,
                recording::installation(&cal.placement, cal.session),
                frame.size[0],
                frame.size[1],
                revision
            );
            let station = stationary::confirm(w, v.item, label, cal.unit, frame.size, status)?;
            hand::revoke(w, v.item);
            w.set_ext(Rc::new(Installed {
                station,
                project: shared.project.clone(),
                mapping,
                session: cal.session,
                revision,
            }));
            Ok(())
        };
        match start() {
            Ok(()) => {
                shared.changed(w);
                v.say(
                    w,
                    "Ready for the independent surface check in Physical Workspace.",
                );
            }
            Err(why) => v.say(w, why),
        }
    });
    w.part_key(button, "geist-authority");
    let v = view.clone();
    look::button(w, row, "Prepare for travel", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open the assembly first.");
        };
        let bench = bench(w);
        if let Some(active) = w.ext::<Installed>()
            && active.project == shared.project
        {
            active.station.stop();
            hand::stop(w, active.station.item);
        }
        let count =
            super::super::leases::release(w, &bench, |l| l.project == shared.project, false);
        shared.changed(w);
        v.say(w,format!("Stopped {count} live views and cancelled input. Wait for the output to close, power down, then move. Register again at the new desk."));
    });
    let pixel = field(w, row, "Projector pixel x y", "", 120.);
    let v = view.clone();
    look::button(w, row, "Locate projected pixel", move |w| {
        let result = (|| -> Result<_, String> {
            let installed = w
                .ext::<Installed>()
                .ok_or("Confirm the stationary assembly first")?;
            if installed.station.item != v.item {
                return Err("Use the view which registered this surface.".into());
            }
            let coordinates = look::field_text(w, pixel);
            let xy = coordinates
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|s| !s.is_empty())
                .map(str::parse::<f64>)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "Enter two pixel coordinates")?;
            let alignment = installed.station.alignment()?;
            let mm = alignment.projected_mm(xy.try_into().map_err(|_| "Enter x and y pixels")?)?;
            let xyz = alignment.surface.physical_point([
                mm[0] / 1000. / alignment.surface.size_meters[0],
                mm[1] / 1000. / alignment.surface.size_meters[1],
            ])?;
            Ok(format!(
                "{} · ({:.2}, {:.2}) mm on the surface · ({:.3}, {:.3}, {:.3}) m in Workspace",
                alignment.surface.name, mm[0], mm[1], xyz[0], xyz[1], xyz[2]
            ))
        })();
        v.say(w, result.unwrap_or_else(|e| e));
    });
    let v = view.clone();
    look::status(w, section, "Stationary registration", move |w| {
        if let Some(shared) = v.shared(w) {
            let _ = w.get(shared.turn);
            check(w, &shared);
        }
        w.get(status)
    });
}
