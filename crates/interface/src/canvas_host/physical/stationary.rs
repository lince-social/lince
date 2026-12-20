//! The operator confirms a verified assembly at rest in Ailuros. The
//! installation worker connects it to a measured physical surface. Neither
//! that confirmation nor permission to project survives a trip or reopen.

pub(crate) use super::pointing::{Route, route};
use super::{Pid, Session, model};
use lince_content::{
    jobs::Poster,
    reactive::{RtExt, Signal},
    vocab::ItemId,
    world::World,
};
use std::{
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
};

const WAITING: u8 = 0;
const CHECKING: u8 = 1;
const REGISTERED: u8 = 2;
const STOPPING: u8 = 3;
const ENDED: u8 = 4;

/// Weakly associated by the UI with the project session that supplied the
/// installation. The host owns the measured registration, including the
/// physical connections that were live when the points were taken.
pub(crate) struct Station {
    pub(crate) item: ItemId,
    pub(crate) label: String,
    camera: String,
    size: [u32; 2],
    phase: AtomicU8,
    owner: Mutex<Option<Pid>>,
    alignment: Mutex<Option<Alignment>>,
    status: Signal<Arc<str>>,
    poster: Poster,
}

pub(crate) struct Desk(pub(crate) Arc<Station>);

pub(crate) fn confirm(
    w: &mut World,
    item: ItemId,
    label: String,
    camera: String,
    size: [u32; 2],
    status: Signal<Arc<str>>,
) -> Result<Arc<Station>, String> {
    if let Some(d) = w.ext::<Desk>()
        && !d.0.ended()
    {
        return Err(
            "Prepare the current installation for travel before registering another desk.".into(),
        );
    }
    let station = Arc::new(Station {
        item,
        label,
        camera,
        size,
        phase: AtomicU8::new(WAITING),
        owner: Mutex::default(),
        alignment: Mutex::new(None),
        status,
        poster: w.poster(),
    });
    w.set_ext(Rc::new(Desk(station.clone())));
    w.set(status,format!("{} · stationary · connect its camera and projector in Physical Workspace, then check the surface there",station.label).into());
    Ok(station)
}

impl Station {
    pub(super) fn owner(&self) -> Option<Pid> {
        self.owner.lock().ok().and_then(|v| *v)
    }
    pub(crate) fn ended(&self) -> bool {
        self.phase.load(Ordering::Acquire) == ENDED
    }
    pub(crate) fn live(&self) -> bool {
        self.phase.load(Ordering::Acquire) == REGISTERED
    }
    fn report(self: &Arc<Self>, message: String, ended: bool) {
        let me = self.clone();
        self.poster.post(move |w| {
            if !w.ext::<Desk>().is_some_and(|s| Arc::ptr_eq(&me, &s.0)) {
                return;
            }
            if ended {
                crate::driver::ailuros_project::devices::end_station(w, me.item);
            }
            if w.peek(me.status).is_some() {
                w.set(me.status, message.into());
            }
        });
    }
    pub(crate) fn stop(self: &Arc<Self>) {
        let old = self
            .phase
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |old| match old {
                WAITING => Some(ENDED),
                CHECKING | REGISTERED => Some(STOPPING),
                _ => None,
            });
        match old {
            Ok(WAITING) => self.report(
                "Registration cancelled. Confirm the assembly and register again at the next desk."
                    .into(),
                true,
            ),
            Ok(_) => self.report(
                "Input disabled. Wait for the physical output to close before moving.".into(),
                true,
            ),
            _ => {}
        }
    }
    fn closed(self: &Arc<Self>, message: String) {
        if self.phase.swap(ENDED, Ordering::AcqRel) != ENDED {
            self.report(message, true);
        }
    }
    pub(crate) fn alignment(&self) -> Result<Alignment, String> {
        let alignment = self
            .alignment
            .lock()
            .map_err(|_| "Registration unavailable")?
            .clone();
        if !self.live() {
            return Err("Check the working surface for this stationary installation first.".into());
        }
        alignment.ok_or_else(|| "Surface registration unavailable".into())
    }
}

#[derive(Clone)]
pub(crate) struct Alignment {
    pub(crate) surface: model::Surface,
    projector: [u32; 2],
    camera: [u32; 2],
}

fn norm(px: [f64; 2], resolution: [u32; 2]) -> [f64; 2] {
    [px[0] / resolution[0] as f64, px[1] / resolution[1] as f64]
}
fn distance(a: [f64; 2], b: [f64; 2], scale: [f64; 2]) -> f64 {
    ((a[0] - b[0]) * scale[0]).hypot((a[1] - b[1]) * scale[1])
}
fn numbers<const N: usize>(row: &str) -> Result<[f64; N], String> {
    let values: Vec<_> = row
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|v| !v.is_empty())
        .map(|v| {
            v.parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .ok_or("Use finite coordinates")
        })
        .collect::<Result<_, _>>()?;
    values
        .try_into()
        .map_err(|_| format!("Enter {N} numbers per row."))
}

impl Alignment {
    pub(crate) fn projected_mm(&self, px: [f64; 2]) -> Result<[f64; 2], String> {
        let [u, v] = self
            .surface
            .projector_quad
            .map(norm(px, self.projector), true)?;
        let [width, height] = self.surface.size_meters;
        Ok([1000. * u * width, 1000. * v * height])
    }
    pub(crate) fn hand(&self, point: [f32; 2]) -> Result<[f32; 2], String> {
        self.surface
            .camera_quad
            .map(point.map(f64::from), true)
            .map(|p| p.map(|x| x as f32))
    }

    /// Each row gives an independently surveyed target in mm and the two
    /// corresponding image locations, in native projector and camera pixels.
    /// None of these points participate in the four-corner fit.
    fn check(&self, rows: &str, limits: &str) -> Result<String, String> {
        let [max_px, max_mm] = numbers(limits)?;
        if max_px <= 0. || max_mm <= 0. {
            return Err("Set positive pixel and millimetre tolerances.".into());
        }
        let size = self.surface.size_meters.map(|m| m * 1000.);
        let mut report = Vec::new();
        let mut targets = Vec::new();
        let mut within = true;
        for row in rows
            .split([';', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let [x, y, u, v, cx, cy] = numbers(row)?;
            let local = [x / size[0], y / size[1]];
            if targets.len() >= 32
                || targets
                    .iter()
                    .chain(model::Quad::default().0.iter())
                    .any(|p| distance(local, *p, size) < 0.01)
            {
                return Err(
                    "Use up to 32 distinct targets separate from the four fit corners.".into(),
                );
            }
            targets.push(local);
            let mm = self.projected_mm([u, v])?;
            let p_err = distance(
                self.surface.projector_quad.map(local, false)?,
                norm([u, v], self.projector),
                self.projector.map(f64::from),
            );
            let c_err = distance(
                self.surface.camera_quad.map(local, false)?,
                norm([cx, cy], self.camera),
                self.camera.map(f64::from),
            );
            let p_mm = distance(mm, [x, y], [1.; 2]);
            let c_mm = distance(
                self.surface
                    .camera_quad
                    .map(norm([cx, cy], self.camera), true)?,
                local,
                size,
            );
            within &= p_err.max(c_err) <= max_px && p_mm.max(c_mm) <= max_mm;
            report.push(format!("({u},{v}) px → ({:.2},{:.2}) mm · projector error {p_err:.2} px / {p_mm:.2} mm · camera error {c_err:.2} px / {c_mm:.2} mm",mm[0],mm[1]));
        }
        if targets.len() < 3
            || !targets.iter().skip(1).any(|a| {
                targets.iter().skip(1).any(|b| {
                    let [x, y] = targets[0];
                    ((a[0] - x) * (b[1] - y) - (a[1] - y) * (b[0] - x)).abs() > 1e-6
                })
            })
        {
            return Err("Check at least three independent, non-collinear targets near the centre and edges.".into());
        }
        let report = format!("limits {max_px} px / {max_mm} mm\n{}", report.join("\n"));
        if !within {
            return Err(format!("Projection withheld · {report}"));
        }
        Ok(report)
    }
}

pub(super) struct Registration {
    pub(super) station: Arc<Station>,
    aligned: Alignment,
    camera_session: String,
    output_session: String,
    pub(super) report: String,
}

impl Registration {
    fn valid(&self, s: &Session) -> bool {
        let surface = &self.aligned.surface;
        self.station.live()
            && s.model.surface(&surface.id, s.ws).ok() == Some(surface)
            && surface
                .camera
                .as_ref()
                .and_then(|id| s.model.connections.get(id))
                .is_some_and(|c| c.session == self.camera_session)
            && s.model
                .connections
                .get(&surface.projector)
                .is_some_and(|c| c.session == self.output_session)
    }
    pub(super) fn allows(&self, s: &Session, id: &str) -> bool {
        self.aligned.surface.id == id && self.valid(s)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.station.closed("Projection closed. Confirm the stationary assembly and repeat registration before use.".into());
    }
}

pub(super) fn register(
    s: &mut Session,
    station: Arc<Station>,
    id: &str,
    rows: &str,
    limits: &str,
) -> Result<(), String> {
    if s.registration.is_some() {
        return Err("End the current stationary registration first.".into());
    }
    let surface = s.model.surface(id, s.ws)?.clone();
    let device = |name: &str| {
        s.model
            .configuration
            .devices
            .iter()
            .find(|d| d.id == name)
            .ok_or("Unknown device")
    };
    let camera = device(
        surface
            .camera
            .as_deref()
            .ok_or("This surface needs a camera.")?,
    )?;
    let projector = device(&surface.projector)?;
    if (camera.id != station.camera && camera.name != station.camera)
        || camera.resolution != station.size
    {
        return Err(format!(
            "Link the surface camera ID or name to unit {} at {} × {} px.",
            station.camera, station.size[0], station.size[1]
        ));
    }
    let camera_session = s
        .model
        .connections
        .get(&camera.id)
        .ok_or("Connect the measured camera.")?
        .session
        .clone();
    let output_session = s
        .model
        .connections
        .get(&projector.id)
        .ok_or("Connect the measured projector.")?
        .session
        .clone();
    let aligned = Alignment {
        surface,
        projector: projector.resolution,
        camera: camera.resolution,
    };
    let report = aligned.check(rows, limits)?;
    let report = format!(
        "{} · camera {} · projector {} · surface {} revision {} · {report}",
        station.label, camera.id, projector.id, id, aligned.surface.calibration_revision
    );
    let mut owner = station
        .owner
        .lock()
        .map_err(|_| "Installation unavailable")?;
    let mut slot = station
        .alignment
        .lock()
        .map_err(|_| "Registration unavailable")?;
    station
        .phase
        .compare_exchange(WAITING, CHECKING, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "Reconfirm this stationary assembly in Ailuros.")?;
    *owner = Some(s.owner);
    drop(owner);
    *slot = Some(aligned.clone());
    drop(slot);
    if station
        .phase
        .compare_exchange(CHECKING, REGISTERED, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        station.closed("Registration cancelled before projection.".into());
        return Err("Registration cancelled".into());
    }
    station.report(report.clone(), false);
    s.registration = Some(Registration {
        station,
        aligned,
        camera_session,
        output_session,
        report,
    });
    Ok(())
}

pub(super) fn reconcile(s: &mut Session) {
    super::pointing::expire(s);
    if s.registration.as_ref().is_some_and(|r| !r.valid(s)) {
        close(s);
    }
}

pub(super) fn close(s: &mut Session) {
    let Some(registration) = s.registration.take() else {
        return;
    };
    super::pointing::cancel(s);
    s.drags.clear();
    s.model.pointers.clear();
    s.model.blank(true);
    s.pattern = None;
    let failed = s
        .outputs
        .values_mut()
        .filter_map(|o| o.blank().err())
        .next();
    s.outputs.clear();
    if let Some(error) = failed {
        registration.station.closed(format!(
            "Outputs closed. Check the projector is dark before moving. {error}"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn withheld_camera_and_projector_pixels_check_the_same_surveyed_plane() {
        let alignment = Alignment {
            projector: [2000, 1000],
            camera: [1000, 500],
            surface: model::Surface {
                id: "desk".into(),
                name: "Desk".into(),
                workspace: 1,
                projector: "lamp".into(),
                camera: Some("eye".into()),
                physical_pose_meters: nucleus::canvas::room::identity_pose(),
                size_meters: [1., 0.5],
                calibration_revision: 4,
                camera_quad: model::Quad::default(),
                projector_quad: model::Quad([[0.1, 0.1], [0.9, 0.1], [0.9, 0.9], [0.1, 0.9]]),
            },
        };
        let checks = "500 250 1000 500 500 250;100 100 360 260 100 100;900 150 1640 340 900 150";
        let point = alignment.projected_mm([360., 260.]).unwrap();
        assert!(distance(point, [100., 100.], [1., 1.]) < 1e-8);
        assert!(alignment.check(checks, "1 1").is_ok());
        let miss = alignment
            .check(&checks.replace("360 260", "376 260"), "1 1")
            .unwrap_err();
        assert!(miss.contains("16.00 px / 10.00 mm"));
        assert!(
            alignment
                .check(&checks.replace("100 100;", "110 100;"), "1 1")
                .is_err()
        );
        assert!(alignment.check("0 0 200 100 0 0", "1 1").is_err());
        assert!(alignment.projected_mm([0., 0.]).is_err());
        assert!(alignment.check(checks, "NaN 3").is_err());
    }
}
