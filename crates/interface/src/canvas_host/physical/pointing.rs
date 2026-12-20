//! Route a measured fingertip through the same placement hit test and
//! revision-checked drag as the physical adapter. Only the gesture crosses
//! this boundary. The camera frame remains with the capture worker.
use super::*;
use crate::media::hand::{Authority, Observation};
use lince_stage::stage::input::HandMotion;
use stationary::Station;

pub(super) const HAND: &str = "local-hand";
#[derive(Clone)]
pub(crate) struct Route {
    tx: Mail,
    owner: Pid,
    station: Arc<Station>,
}

pub(crate) fn route(w: &World, item: ItemId) -> Result<Option<Route>, String> {
    let Some(desk) = w.ext::<stationary::Desk>() else {
        return Ok(None);
    };
    let station = desk.0.clone();
    if station.ended() || station.item != item {
        return Ok(None);
    }
    station.alignment()?;
    let owner = station
        .owner()
        .ok_or("Physical Workspace is unavailable.")?;
    let tx = w
        .ext::<Service>()
        .ok_or("Open Physical Workspace first.")?
        .0
        .clone();
    Ok(Some(Route { tx, owner, station }))
}

impl Route {
    pub(crate) fn live(&self) -> bool {
        self.station.live()
    }
    pub(crate) fn offer(&self, mut frame: Box<Observation>) {
        let reply = std::mem::replace(&mut frame.reply, Box::new(|_| {}));
        self.send(Some(frame), reply);
    }
    pub(crate) fn cancel(&self) {
        self.send(None, Box::new(|_| {}))
    }
    fn send(&self, frame: Option<Box<Observation>>, finish: Box<dyn FnOnce(String) + Send>) {
        let job = Request {
            owner: self.owner,
            op: Op::Hand(self.station.clone(), frame),
            reply: Box::new(move |result| {
                finish(match result {
                    Err(why) => format!("table refused · {why}"),
                    Ok(answer) => answer
                        .hand
                        .unwrap_or_else(|| "table pointer cancelled".into()),
                })
            }),
        };
        if let Err(e) = self.tx.try_send(topology::Job::Physical(job)) {
            if let topology::Job::Physical(job) = e.into_inner() {
                (job.reply)(Err("Physical Workspace is busy".into()))
            }
            // A lost release cannot leave an armed pointer waiting for a
            // subsequent pinch. The next installation tick will blank it.
            self.station.stop();
        }
    }
}

pub(super) struct Point {
    surface: String,
    local: [f64; 2],
    authority: Authority,
}

impl Point {
    pub(super) fn authority(&self) -> Authority {
        self.authority.clone()
    }
    pub(super) fn tip(&self, surface: &model::Surface) -> Option<[f64; 2]> {
        if surface.id != self.surface || !self.authority.current() {
            return None;
        }
        surface.projector_quad.map(self.local, false).ok()
    }
}

pub(super) fn cancel(s: &mut Session) {
    s.hand = None;
    s.model.pointers.remove(HAND);
    s.drags.remove(HAND);
}

pub(super) fn expire(s: &mut Session) {
    if s.hand.as_ref().is_some_and(|p| {
        !p.authority.current()
            || !s
                .registration
                .as_ref()
                .is_some_and(|r| r.allows(s, &p.surface))
            || !s.outputs.contains_key(&p.surface)
    }) {
        cancel(s);
    }
}

pub(super) fn apply(
    host: &mut Host,
    s: &mut Session,
    scene: &Scene,
    snap: &api::Snapshot,
    station: &Arc<Station>,
    frame: Option<Box<Observation>>,
) -> Result<String, String> {
    if !s
        .registration
        .as_ref()
        .is_some_and(|r| Arc::ptr_eq(station, &r.station))
    {
        return Err("That registration has ended.".into());
    }
    let Some(frame) = frame else {
        cancel(s);
        return Ok("table pointer withdrawn".into());
    };
    let (phase, point) = match frame.motion {
        HandMotion::Hover(p) => (None, p),
        HandMotion::Begin(p) => (Some(model::Phase::Begin), p),
        HandMotion::Move(p) => (Some(model::Phase::Update), p),
        HandMotion::End(p) => (Some(model::Phase::End), p),
        _ => {
            cancel(s);
            return Ok("table gesture cancelled".into());
        }
    };
    let aligned = station.alignment()?;
    let surface = &aligned.surface;
    if !frame.authority.current() || frame.item != station.item {
        return Err("Stale hand or revoked permission.".into());
    }
    if s.model.blanked || s.outputs.get(&surface.id).is_none_or(|o| o.pattern) {
        return Err("Open the registered projector output first.".into());
    }
    let local = aligned.hand(point)?.map(f64::from);
    let [width, height] = surface.size_meters;
    let where_at = format!(
        "({:.1}, {:.1}) mm",
        1000. * local[0] * width,
        1000. * local[1] * height
    );
    let device = surface
        .camera
        .as_ref()
        .ok_or("The surface camera was removed.")?;
    let connection = s
        .model
        .connections
        .get(device)
        .filter(|c| c.capture_enabled)
        .ok_or("Enable capture for this camera in Physical Workspace.")?;
    let marker = Point {
        surface: surface.id.clone(),
        local,
        authority: frame.authority.clone(),
    };
    let Some(phase) = phase else {
        cancel(s);
        s.hand = Some(marker);
        return Ok(format!("pointing at {where_at}"));
    };
    let now = at(host);
    let age = lince_wire::time::now_ns().saturating_sub(frame.authority.captured_ns);
    let evidence = model::Evidence {
        id: format!("hand-{}-{}", frame.sequence, frame.authority.captured_ns),
        device: device.clone(),
        session: connection.session.clone(),
        sequence: connection.next_sequence().ok_or("Reconnect the camera.")?,
        captured_ms: now.saturating_sub(age.div_ceil(1_000_000)),
        surface: surface.id.clone(),
        calibration_revision: surface.calibration_revision,
        confidence: f64::from(frame.confidence),
        media: None,
        projected_content: false,
    };
    let input = adapter::pointer(model::Interaction {
        evidence,
        pointer: HAND.into(),
        phase,
        camera_normalized: point.map(f64::from),
    });
    s.hand = Some(marker);
    let outcome = adapter::apply(host, s, input, scene, snap)?;
    if phase == model::Phase::End {
        // The release has been decided. The next hover will position the marker.
        s.hand = None;
    }
    let what = match phase {
        model::Phase::Begin => "selected",
        model::Phase::Update => "moving",
        model::Phase::End if outcome.is_some() => "released",
        _ => "cancelled",
    };
    Ok(format!("{what} at {where_at}"))
}
