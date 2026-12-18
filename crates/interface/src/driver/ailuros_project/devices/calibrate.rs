//! **Calibrate sensor** on a bound camera head (Ailuros 16 "A Workspace on the table":
//! `institute/trails/ailuros/16-sensing.lingua`, the first Rust implementation checkbox).
//!
//! `Calibrate sensor` opens on the selected placement once 03's `Bind device` has bound a camera
//! there, and on nothing else: a placement with no binding, or a scalar head, which sees no
//! reference point, is refused with why. It calibrates that unit in that session only: a rebind
//! starts a new session and ends the calibration, so a replacement never inherits its
//! predecessor's reference points.
//!
//! **The mounting frame is 05's** ([`mounting`]): the placement's pose in the root frame of
//! `assembly/scene.json`, through the support it is mounted on (`Document::frame`), composed with
//! the measured pose calibration of the installation standing there when one is recorded. The
//! head's own frame is its camera's optical frame (+Z forward, +X right, +Y down the picture).
//!
//! **Reference points are captured from the feed** ([`capture`]). A press on the live preview
//! marks the pixel (every session paints the whole frame into the preview, so a press at a
//! fraction of its size is that fraction of the frame) or `Reference pixel` takes it typed;
//! `Reference at` takes where the point was surveyed, millimetres in the base frame. `Capture
//! reference point` takes it from the newest frame of this view's running live session of the
//! unit, and refuses a frame that is refused as an observation of the unit or stale by its whole
//! age interval. `Lens` gives the camera's focal lengths, principal point, the frame size they
//! hold for and k1, k2.
//!
//! **Next to the feed** the panel shows the newest frame's clock uncertainty (its capture bound,
//! and the device clock's offset and drift on the receiver's clock where the Cell's receiver
//! placed it), its freshness against the placement's limit, every captured point and the pose
//! error: how far the mounting frame misses each point, in pixels and in millimetres across the
//! line of sight ([`lince_av::feed::calibrate::pose_error`]).
//!
//! **Projection is a separate, stationary mode.** Calibrate sensor never drives a projector and
//! its line says so; the projected view is offered only on a stationary registered assembly
//! (16, Stationary projection), never from here.
//!
//! **The local stop is in this ordinary panel.** `Stop calibration capture` ends this view's
//! capture through the live session's own local stop. It reads no projected view, so it is
//! there and works whether or not a projected view is shown.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros::bench::{Binding, Bindings, Host, Interface, Kind};
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
use lince_ailuros_project::session::Session;
use lince_av::feed::calibrate::{self as lens_check, PoseError, Sighting};
use lince_av::feed::{Intrinsics, Pose as CameraPose};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, ValueHandler, ValueSpec};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use lince_scene::doc::Document;
use lince_scene::ids::SlotId;

use super::super::{Castle, Shared, caption, describe};
use super::observed::{self, Measure, Observed};
use super::{bench, bindings, placement, watching};
use crate::driver::camera_feeds::live;

/// The most reference points one calibration keeps.
pub(crate) const MAX_POINTS: usize = 32;

/// The calibrations of this window's views, one per view at most.
#[derive(Default)]
struct Calibrations(RefCell<Vec<Calibration>>);

/// One view's calibration of one bound camera under one session.
#[derive(Clone)]
struct Calibration {
    item: ItemId,
    project: ProjectId,
    placement: String,
    object: ObjectRef,
    unit: String,
    session: u32,
    points: Vec<Captured>,
}

fn calibrations(w: &mut World) -> Rc<Calibrations> {
    if let Some(found) = w.ext::<Calibrations>() {
        return found;
    }
    let made = Rc::new(Calibrations::default());
    w.set_ext(made.clone());
    made
}

/// One reference point as it was captured: the sighting and the frame it was marked in.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Captured {
    pub(crate) sighting: Sighting,
    pub(crate) sequence: u64,
    pub(crate) age_ms: u64,
    /// The bound on the frame's capture time, when its source states one.
    pub(crate) bound_ms: Option<u64>,
}

/// The camera a calibration is about: its placement, binding, expected interface and mounting
/// frame.
#[derive(Clone, Debug)]
pub(crate) struct Head {
    pub(crate) placement: String,
    pub(crate) binding: Binding,
    pub(crate) interface: Interface,
    pub(crate) mounting: Mounting,
}

/// The camera's mounting frame from 05, camera-to-base, and where it comes from in words.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mounting {
    pub(crate) camera: CameraPose,
    pub(crate) source: String,
}

impl Mounting {
    /// The frame in a builder's words: where the camera stands, millimetres, its turn, and why.
    pub(crate) fn line(&self) -> String {
        let [x, y, z] = self.camera.at.map(|m| m * 1000.0);
        let [qx, qy, qz, qw] = self.camera.rotation;
        format!(
            "camera at ({x:.1}, {y:.1}, {z:.1}) mm in the base frame, turned \
             [{qx:.4}, {qy:.4}, {qz:.4}, {qw:.4}] · {}",
            self.source
        )
    }
}

/// The head standing at placement `id` (`object`) of `session` for `Calibrate sensor`, or why
/// none can be calibrated there.
pub(crate) fn head(
    session: &Session,
    bound: &Bindings,
    id: &str,
    object: &ObjectRef,
) -> Result<Head, String> {
    let Some(binding) = bound.of(id).cloned() else {
        return Err(format!(
            "Calibrate sensor: no unit is bound to {}. Bind device there first (03): a \
             calibration belongs to the unit bound at a placement",
            describe(object)
        ));
    };
    if binding.kind != Kind::Camera {
        return Err(format!(
            "Calibrate sensor: {} at {} is a {} ({}), which sees no reference point, so its \
             mounting frame cannot be checked from what it observes. Calibrate sensor \
             calibrates a camera",
            binding.unit,
            describe(object),
            binding.kind.name(),
            binding.profile.name()
        ));
    }
    let Some(interface) = bound.interface(id).cloned() else {
        return Err(format!("{} states no interface it expects", describe(object)));
    };
    let ObjectKey::Placement(slot) = &object.key else {
        return Err(format!("{} is not a placement", describe(object)));
    };
    let mounting = mounting(session.scene(), *slot, &binding.unit)?;
    Ok(Head {
        placement: id.to_owned(),
        binding,
        interface,
        mounting,
    })
}

/// The mounting frame of the camera `unit` installed at `slot`: the placement's pose in the root
/// frame (through its mount while attached), composed with the installation's measured pose
/// calibration when one is recorded.
pub(crate) fn mounting(doc: &Document, slot: SlotId, unit: &str) -> Result<Mounting, String> {
    let Some(placed) = doc.placements.get(&slot) else {
        return Err(format!(
            "placement {slot} is not in this revision of the project, so it has no mounting frame"
        ));
    };
    let Some(installed) = placed.installed() else {
        return Err(format!(
            "no physical unit is installed at placement {slot} now, so {unit} has no mounting \
             frame there. Install it in Physical units and bind it again"
        ));
    };
    if &*installed.unit != unit {
        return Err(format!(
            "{} is installed at placement {slot} now, not the bound {unit}. Bind the unit \
             standing there first",
            &*installed.unit
        ));
    }
    let frame = doc
        .frame(slot)
        .map_err(|e| format!("the mounting frame of placement {slot} does not resolve: {e}"))?;
    let (pose, measured) = match installed.calibration {
        Some(calibration) => (frame.compose(&calibration), true),
        None => (frame, false),
    };
    if (pose.scale - 1.0).abs() > 1e-9 {
        return Err(format!(
            "placement {slot} is scaled ×{}, and a scaled placement is no rigid mounting frame",
            pose.scale
        ));
    }
    let camera = CameraPose {
        at: pose.metres(),
        rotation: pose.rotation,
    };
    if !camera.valid() {
        return Err(format!("the mounting frame of placement {slot} is not a finite pose"));
    }
    let through = match &placed.mount {
        Some(mount) if mount.attached => {
            format!("mounted on placement {} in assembly/scene.json", mount.support)
        }
        Some(_) => "its mount is detached, so it stands at its last pose until repaired".to_owned(),
        None => "as placed in assembly/scene.json".to_owned(),
    };
    let calibrated = if measured {
        "with the measured pose calibration of this installation"
    } else {
        "no pose calibration is recorded for this installation"
    };
    Ok(Mounting {
        camera,
        source: format!("{through} · {calibrated}"),
    })
}

/// The newest frame of a running live session, as a reference point is captured from it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Newest {
    pub(crate) sequence: u64,
    pub(crate) size: [u32; 2],
    pub(crate) age_ns: u64,
    /// The bound on its capture time, when its source states one.
    pub(crate) bound_ns: Option<u64>,
    /// The device clock's offset into the receiver's monotonic clock and its drift bound, when
    /// the Cell's receiver placed the capture.
    pub(crate) mapping: Option<(i64, f64)>,
    pub(crate) limit_ms: u64,
    /// Why the frame is no observation of the bound unit, if it is not.
    pub(crate) refused: Option<String>,
}

impl Newest {
    /// A camera board's newest frame as the live view took it through the Cell's receiver.
    pub(crate) fn from_seen(seen: &live::Seen, limit_ms: u64) -> Result<Newest, String> {
        let Some(size) = observed::jpeg_size(&seen.bytes) else {
            return Err(format!(
                "frame {} states no size, so no pixel can be marked in it",
                seen.sequence
            ));
        };
        Ok(Newest {
            sequence: seen.sequence,
            size,
            age_ns: seen.age_ns,
            bound_ns: seen.error_ns,
            mapping: seen
                .source
                .as_ref()
                .map(|s| (s.received.timing.offset_ns, s.received.timing.drift_ppm)),
            limit_ms,
            refused: seen.refused.clone(),
        })
    }

    /// A USB camera's newest frame as its session posted it beside the viewer.
    pub(crate) fn from_observed(o: &Observed) -> Result<Newest, String> {
        let Measure::Frame(size) = o.measure else {
            return Err("the newest observation is not a frame".to_owned());
        };
        let Some((age_ms, bound_ms)) = o.age_ms else {
            return Err("the newest frame has no measured age".to_owned());
        };
        Ok(Newest {
            sequence: o.sequence.unwrap_or(0),
            size,
            age_ns: age_ms.saturating_mul(1_000_000),
            bound_ns: bound_ms.map(|b| b.saturating_mul(1_000_000)),
            mapping: None,
            limit_ms: o.limit_ms,
            refused: o
                .verdict
                .strip_prefix("refused: ")
                .map(str::to_owned),
        })
    }

    /// Its clock uncertainty, in words.
    pub(crate) fn clock(&self) -> String {
        let bound = match self.bound_ns {
            Some(b) => format!("capture time ± {:.1} ms", b as f64 / 1e6),
            None => "capture time not bounded: this camera states no bound on it, so its \
                     frames are never fresh enough for control"
                .to_owned(),
        };
        match self.mapping {
            Some((offset, drift)) => format!(
                "frame {} · {bound} · device clock offset {:.3} ms into the receiver's clock, \
                 drift within {drift:.1} ppm",
                self.sequence,
                offset as f64 / 1e6
            ),
            None => format!(
                "frame {} · {bound} · stamped on this computer's own clock",
                self.sequence
            ),
        }
    }

    /// The oldest it can be: its age plus its whole bound.
    fn oldest_ns(&self) -> u64 {
        self.age_ns.saturating_add(self.bound_ns.unwrap_or(0))
    }

    /// Its freshness against the placement's limit, in words.
    pub(crate) fn freshness(&self) -> String {
        let age = self.age_ns as f64 / 1e6;
        let verdict = match self.unusable() {
            Some(why) => why,
            None => "fresh: its whole age interval lies within the limit".to_owned(),
        };
        match self.bound_ns {
            Some(b) => format!(
                "{age:.1} ms old ± {:.1} ms · at most {} ms accepted · {verdict}",
                b as f64 / 1e6,
                self.limit_ms
            ),
            None => format!("{age:.1} ms old · at most {} ms accepted · {verdict}", self.limit_ms),
        }
    }

    /// Why no reference point can be captured from it, or `None` when one can.
    pub(crate) fn unusable(&self) -> Option<String> {
        if let Some(why) = &self.refused {
            return Some(format!(
                "frame {} is refused as an observation of the bound unit: {why}",
                self.sequence
            ));
        }
        if self.oldest_ns() > self.limit_ms.saturating_mul(1_000_000) {
            return Some(format!(
                "frame {} is stale: up to {:.1} ms old, past the {} ms limit",
                self.sequence,
                self.oldest_ns() as f64 / 1e6,
                self.limit_ms
            ));
        }
        None
    }
}

/// Three numbers or two, separated by commas, spaces, `x` or `×`.
fn numbers<const N: usize>(text: &str, what: &str) -> Result<[f64; N], String> {
    let parts: Vec<&str> = text
        .split(|c: char| c == ',' || c == '×' || c == 'x' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() != N {
        return Err(format!(
            "{what} takes {N} numbers separated by commas; {:?} has {}",
            text,
            parts.len()
        ));
    }
    let mut out = [0.0; N];
    for (slot, part) in out.iter_mut().zip(&parts) {
        *slot = part
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("{what}: {part:?} is not a finite number"))?;
    }
    Ok(out)
}

/// The lens the person gave: focal lengths and principal point in pixels, the frame size they
/// hold for, and the radial distortion k1, k2.
pub(crate) fn lens(
    focal: &str,
    centre: &str,
    frame: &str,
    distortion: &str,
) -> Result<Intrinsics, String> {
    let focal = numbers::<2>(focal, "Lens focal")?;
    let centre = numbers::<2>(centre, "Lens centre")?;
    let [w, h] = numbers::<2>(frame, "Lens frame")?;
    let distortion = if distortion.trim().is_empty() {
        [0.0, 0.0]
    } else {
        numbers::<2>(distortion, "Lens distortion")?
    };
    let whole = |v: f64| (v >= 1.0 && v.fract() == 0.0 && v <= f64::from(u16::MAX)).then_some(v as u32);
    let (Some(w), Some(h)) = (whole(w), whole(h)) else {
        return Err("Lens frame takes a width and height in whole pixels".to_owned());
    };
    let lens = Intrinsics {
        focal,
        centre,
        at: [w, h],
        distortion,
    };
    match lens_check::lens_refused(&lens) {
        Some(why) => Err(format!("Lens: {why}")),
        None => Ok(lens),
    }
}

/// Reads a surveyed place typed in millimetres, as metres.
pub(crate) fn surveyed(text: &str) -> Result<[f64; 3], String> {
    Ok(numbers::<3>(text, "Reference at (mm)")?.map(|mm| mm / 1000.0))
}

/// Reads a typed pixel.
pub(crate) fn pixel(text: &str) -> Result<[f64; 2], String> {
    numbers::<2>(text, "Reference pixel (px)")
}

/// Adds the reference point surveyed at `base` (metres) and marked at `pixel` in `frame` to
/// `points`, or says why it cannot be: the frame is refused or stale, the pixel lies outside it,
/// the point was captured already, or the calibration is full.
pub(crate) fn capture(
    points: &mut Vec<Captured>,
    frame: &Newest,
    base: [f64; 3],
    pixel: [f64; 2],
) -> Result<usize, String> {
    if let Some(why) = frame.unusable() {
        return Err(format!("No reference point was captured: {why}"));
    }
    let [w, h] = frame.size;
    if !(0.0..=f64::from(w)).contains(&pixel[0]) || !(0.0..=f64::from(h)).contains(&pixel[1]) {
        return Err(format!(
            "No reference point was captured: ({:.1}, {:.1}) px lies outside frame {}, which is \
             {w}×{h}",
            pixel[0], pixel[1], frame.sequence
        ));
    }
    if points.iter().any(|p| p.sighting.base == base) {
        return Err(
            "No reference point was captured: that surveyed place is captured already. Remove \
             last point to mark it again"
                .to_owned(),
        );
    }
    if points.len() >= MAX_POINTS {
        return Err(format!(
            "No reference point was captured: a calibration keeps at most {MAX_POINTS}"
        ));
    }
    points.push(Captured {
        sighting: Sighting {
            base,
            pixel,
            size: frame.size,
        },
        sequence: frame.sequence,
        age_ms: frame.age_ns / 1_000_000,
        bound_ms: frame.bound_ns.map(|b| b.div_ceil(1_000_000)),
    });
    Ok(points.len())
}

/// The pose error of `mounting` with `lens` at `points`, or why there is none yet.
pub(crate) fn pose_error(
    mounting: &Mounting,
    lens: &Intrinsics,
    points: &[Captured],
) -> Result<PoseError, String> {
    let sightings: Vec<Sighting> = points.iter().map(|p| p.sighting).collect();
    lens_check::pose_error(&mounting.camera, lens, &sightings)
}

/// The `Pose error` line.
pub(crate) fn pose_line(head: &Head, lens: Result<Intrinsics, String>, points: &[Captured]) -> String {
    let lens = match lens {
        Ok(lens) => lens,
        Err(why) => return format!("not computed · {why}"),
    };
    match pose_error(&head.mounting, &lens, points) {
        Ok(e) => format!(
            "worst {:.1} px ({:.1} mm across the line of sight) at point {} · RMS {:.1} px over \
             {} point(s) · how far the mounting frame from 05 misses what {} sees",
            e.worst_px,
            e.worst_m * 1000.0,
            e.worst_point(),
            e.rms_px,
            e.points.len(),
            head.binding.unit
        ),
        Err(why) => format!("not computed · {why}"),
    }
}

/// The `Reference points` line: each point, the frame it was marked in and, once a pose error
/// can be computed, its own miss.
pub(crate) fn points_line(head: &Head, lens: Option<&Intrinsics>, points: &[Captured]) -> String {
    if points.is_empty() {
        return "none captured · mark a point in the preview, type where it was surveyed and \
                press Capture reference point"
            .to_owned();
    }
    let misses = lens.and_then(|lens| pose_error(&head.mounting, lens, points).ok());
    points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let [x, y, z] = p.sighting.base.map(|m| m * 1000.0);
            let [u, v] = p.sighting.pixel;
            let timing = match p.bound_ms {
                Some(b) => format!("{} ms old ± {b} ms", p.age_ms),
                None => format!("{} ms old, time not bounded", p.age_ms),
            };
            let miss = misses
                .as_ref()
                .and_then(|e| e.points.get(i))
                .map(|e| {
                    format!(
                        " → predicted ({:.1}, {:.1}) px · miss {:.1} px, {:.1} mm at {:.3} m",
                        e.predicted[0],
                        e.predicted[1],
                        e.px,
                        e.m * 1000.0,
                        e.depth_m
                    )
                })
                .unwrap_or_default();
            format!(
                "{}: ({x:.1}, {y:.1}, {z:.1}) mm seen at ({u:.1}, {v:.1}) px in frame {} ({timing}){miss}",
                i + 1,
                p.sequence
            )
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// This view's calibration and the head it is about now, or why there is none to show.
fn active(w: &mut World, view: &Castle, shared: &Shared) -> Result<(Calibration, Head), String> {
    let found = calibrations(w)
        .0
        .borrow()
        .iter()
        .find(|c| c.item == view.item && c.project == shared.project)
        .cloned();
    let Some(cal) = found else {
        return Err(
            "not calibrating · select a placement bound to a camera and press Calibrate sensor"
                .to_owned(),
        );
    };
    let all = bindings(shared)?;
    let head = head(&shared.session.borrow(), &all, &cal.placement, &cal.object)?;
    carries(&cal, &head)?;
    Ok((cal, head))
}

/// Whether `cal` still belongs to the unit and session bound at its placement now: a rebind
/// starts a new session, and a new unit or session starts uncalibrated.
fn carries(cal: &Calibration, head: &Head) -> Result<(), String> {
    if head.binding.session == cal.session && head.binding.unit == cal.unit {
        return Ok(());
    }
    Err(format!(
        "ended · {} was bound anew ({} in session {}), so the reference points of {} in session \
         {} do not carry over. Press Calibrate sensor again",
        describe(&cal.object),
        head.binding.unit,
        head.binding.session,
        cal.unit,
        cal.session
    ))
}

/// The newest frame of this view's running live session of the head, read through `peek` or
/// `get` as `track` says, or why there is none.
fn newest(
    w: &mut World,
    view: &Castle,
    shared: &Shared,
    head: &Head,
    panel: &Rc<RefCell<Option<Rc<live::Panel>>>>,
    observation: Signal<Option<Observed>>,
    track: bool,
) -> Result<Newest, String> {
    let shown = panel.borrow().clone();
    let (seen, posted) = if track {
        (shown.and_then(|p| w.get(p.seen)), w.get(observation))
    } else {
        (
            shown.and_then(|p| w.peek(p.seen)).flatten(),
            w.peek(observation).flatten(),
        )
    };
    if !watching(
        &bench(w),
        view.item,
        &shared.project,
        &head.placement,
        head.binding.session,
    ) {
        return Err(
            "not capturing · press Watch live: reference points are taken from the live feed"
                .to_owned(),
        );
    }
    match head.binding.host() {
        Host::Controller => match seen {
            Some(seen) => Newest::from_seen(&seen, head.interface.max_age_ms),
            None => Err("no frame yet from the Cell's receiver".to_owned()),
        },
        Host::Workspace => match posted {
            Some(o) => Newest::from_observed(&o),
            None => Err("no frame yet from the camera".to_owned()),
        },
    }
}

/// The lens typed in this view's fields.
fn typed_lens(w: &World, fields: &[NodeIdx; 4]) -> Result<Intrinsics, String> {
    let [focal, centre, frame, distortion] = fields.map(|f| look::field_text(w, f));
    lens(&focal, &centre, &frame, &distortion)
}

fn field(w: &mut World, row: NodeIdx, name: &str, initial: &str, width: f32) -> NodeIdx {
    caption(w, row, name);
    look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(width)),
        name,
        initial,
        48,
    )
}

/// `Calibrate sensor`, its fields, its local stop and its lines, mounted right under the live
/// preview so they stand next to the feed.
pub(crate) fn controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    panel: &Rc<RefCell<Option<Rc<live::Panel>>>>,
    observation: Signal<Option<Observed>>,
) {
    caption(w, section, "Calibrate sensor");
    let row = look::wrap_row(w, section);
    let lens_fields = [
        field(w, row, "Lens focal (px)", "", 90.),
        field(w, row, "Lens centre (px)", "", 90.),
        field(w, row, "Lens frame (px)", "", 90.),
        field(w, row, "Lens distortion", "0, 0", 70.),
    ];
    let row = look::wrap_row(w, section);
    let at_field = field(w, row, "Reference at (mm)", "", 140.);
    let pixel_field = field(w, row, "Reference pixel (px)", "", 110.);
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Calibrate sensor", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (id, object) = match placement(&shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, why),
            };
            let all = match bindings(&shared) {
                Ok(all) => all,
                Err(why) => return v.say(w, why),
            };
            let found = head(&shared.session.borrow(), &all, &id, &object);
            let head = match found {
                Ok(head) => head,
                Err(why) => return v.say(w, why),
            };
            {
                let made = calibrations(w);
                let mut all = made.0.borrow_mut();
                all.retain(|c| c.item != v.item);
                all.push(Calibration {
                    item: v.item,
                    project: shared.project.clone(),
                    placement: id.clone(),
                    object: object.clone(),
                    unit: head.binding.unit.clone(),
                    session: head.binding.session,
                    points: Vec::new(),
                });
            }
            shared.changed(w);
            let capturing = watching(
                &bench(w),
                v.item,
                &shared.project,
                &id,
                head.binding.session,
            );
            v.say(
                w,
                format!(
                    "Calibrating {} at {}, session {}, against its mounting frame: {}. {}Press \
                     the preview where a reference point shows, or type its pixel, type where it \
                     was surveyed in the base frame and press Capture reference point. Nothing \
                     is projected while calibrating.",
                    head.binding.unit,
                    describe(&object),
                    head.binding.session,
                    head.mounting.line(),
                    if capturing {
                        ""
                    } else {
                        "Press Watch live to see the feed. "
                    }
                ),
            );
        });
    }
    {
        let (v, p) = (view.clone(), panel.clone());
        look::button(w, row, "Capture reference point", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (cal, head) = match active(w, &v, &shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, format!("Capture reference point: {why}")),
            };
            let frame = match newest(w, &v, &shared, &head, &p, observation, false) {
                Ok(frame) => frame,
                Err(why) => return v.say(w, format!("Capture reference point: {why}")),
            };
            let base = match surveyed(&look::field_text(w, at_field)) {
                Ok(base) => base,
                Err(why) => return v.say(w, why),
            };
            let marked = match pixel(&look::field_text(w, pixel_field)) {
                Ok(marked) => marked,
                Err(why) => return v.say(w, why),
            };
            let mut points = cal.points.clone();
            let said = match capture(&mut points, &frame, base, marked) {
                Ok(count) => format!(
                    "Captured reference point {count} from frame {} of {}: {}",
                    frame.sequence,
                    head.binding.unit,
                    pose_line(&head, typed_lens(w, &lens_fields), &points)
                ),
                Err(why) => return v.say(w, why),
            };
            if let Some(kept) = calibrations(w)
                .0
                .borrow_mut()
                .iter_mut()
                .find(|c| c.item == v.item && c.project == shared.project)
            {
                kept.points = points;
            }
            shared.changed(w);
            v.say(w, said);
        });
    }
    for (label, all) in [("Remove last point", false), ("Clear reference points", true)] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let removed = calibrations(w)
                .0
                .borrow_mut()
                .iter_mut()
                .find(|c| c.item == v.item && c.project == shared.project)
                .map(|c| {
                    let before = c.points.len();
                    if all {
                        c.points.clear();
                    } else {
                        c.points.pop();
                    }
                    before - c.points.len()
                });
            shared.changed(w);
            v.say(
                w,
                match removed {
                    None => "Not calibrating: press Calibrate sensor first.".to_owned(),
                    Some(n) => format!("{label}: {n} reference point(s) removed."),
                },
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Stop calibration capture", move |w| {
            let stopped = stop_capture(w, v.item);
            if let Some(shared) = v.shared(w) {
                shared.changed(w);
            }
            v.say(
                w,
                if stopped > 0 {
                    "Stopped calibration capture here, in the ordinary panel: the live session \
                     ends and its views are revoked. The reference points already captured are \
                     kept in this view."
                } else {
                    "Nothing is capturing in this view."
                },
            );
        });
    }
    lines(w, section, view, panel, observation, &lens_fields);
    mark_on_preview(w, view, panel, observation, pixel_field);
    let item = view.item;
    w.on_cleanup(move |w| {
        if let Some(found) = w.ext::<Calibrations>() {
            found.0.borrow_mut().retain(|c| c.item != item);
        }
    });
}

/// Ends every live session of view `item` through its local stop: what `Stop calibration
/// capture` does, reading no projected view. Returns how many it stopped.
fn stop_capture(w: &mut World, item: ItemId) -> usize {
    let bench = bench(w);
    let mut stopped = 0usize;
    bench.live.borrow_mut().retain(|l| {
        let mine = l.item == item;
        if mine && live::local_stop(&l.stop) {
            stopped += 1;
        }
        !mine
    });
    stopped
}

/// The lines next to the feed: the head, its mounting frame, the newest frame's clock
/// uncertainty and freshness, the reference points, the pose error, the mode and the local stop.
fn lines(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    panel: &Rc<RefCell<Option<Rc<live::Panel>>>>,
    observation: Signal<Option<Observed>>,
    lens_fields: &[NodeIdx; 4],
) {
    {
        let v = view.clone();
        look::status(w, section, "Calibration", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("not calibrating · no project opened");
            };
            let _ = w.get(shared.turn);
            match active(w, &v, &shared) {
                Ok((cal, head)) => Arc::from(format!(
                    "calibrating {} at {}, session {} · {} · mobile calibration: nothing is \
                     projected; projection is a separate stationary mode, offered only on a \
                     stationary registered assembly",
                    head.binding.unit,
                    describe(&cal.object),
                    cal.session,
                    head.binding.profile.name()
                )),
                Err(why) => Arc::from(why),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Mounting frame", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none");
            };
            let _ = w.get(shared.turn);
            match active(w, &v, &shared) {
                Ok((_, head)) => Arc::from(head.mounting.line()),
                Err(why) => Arc::from(why),
            }
        });
    }
    for (name, which) in [("Clock uncertainty", 0u8), ("Freshness", 1u8)] {
        let (v, p) = (view.clone(), panel.clone());
        look::status(w, section, name, move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none");
            };
            let _ = w.get(shared.turn);
            let head = match active(w, &v, &shared) {
                Ok((_, head)) => head,
                Err(why) => return Arc::from(why),
            };
            match newest(w, &v, &shared, &head, &p, observation, true) {
                Ok(frame) if which == 0 => Arc::from(frame.clock()),
                Ok(frame) => Arc::from(frame.freshness()),
                Err(why) => Arc::from(why),
            }
        });
    }
    {
        let (v, fields) = (view.clone(), *lens_fields);
        look::status(w, section, "Reference points", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none");
            };
            let _ = w.get(shared.turn);
            match active(w, &v, &shared) {
                Ok((cal, head)) => {
                    let lens = typed_lens(w, &fields).ok();
                    Arc::from(points_line(&head, lens.as_ref(), &cal.points))
                }
                Err(why) => Arc::from(why),
            }
        });
    }
    {
        let (v, fields) = (view.clone(), *lens_fields);
        look::status(w, section, "Pose error", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none");
            };
            let _ = w.get(shared.turn);
            match active(w, &v, &shared) {
                Ok((cal, head)) => {
                    Arc::from(pose_line(&head, typed_lens(w, &fields), &cal.points))
                }
                Err(why) => Arc::from(why),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Local stop", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("Stop calibration capture · nothing is capturing");
            };
            let _ = w.get(shared.turn);
            let capturing = bench(w)
                .live
                .borrow()
                .iter()
                .any(|l| l.item == v.item && l.running());
            Arc::from(format!(
                "Stop calibration capture, in this ordinary panel, ends capture whether or not \
                 any projected view is shown · {}",
                if capturing {
                    "capturing now"
                } else {
                    "nothing is capturing"
                }
            ))
        });
    }
}

/// A press on the live preview marks the pixel under it in the newest frame: the preview shows
/// the whole frame scaled into it, so the press's fraction of the preview is the pixel's
/// fraction of the frame.
fn mark_on_preview(
    w: &mut World,
    view: &Rc<Castle>,
    panel: &Rc<RefCell<Option<Rc<live::Panel>>>>,
    observation: Signal<Option<Observed>>,
    pixel_field: NodeIdx,
) {
    let Some(preview) = panel.borrow().as_ref().map(|p| p.preview) else {
        return;
    };
    let (v, p) = (view.clone(), panel.clone());
    let pressed: ValueHandler = Rc::new(
        move |w: &mut World, _: NodeIdx, at: [f32; 2], phase: lince_wire::ValuePhase| {
            if phase != lince_wire::ValuePhase::End {
                return;
            }
            let Some(shared) = v.shared(w) else {
                return;
            };
            let head = match active(w, &v, &shared) {
                Ok((_, head)) => head,
                Err(why) => return v.say(w, format!("Mark reference point: {why}")),
            };
            let frame = match newest(w, &v, &shared, &head, &p, observation, false) {
                Ok(frame) => frame,
                Err(why) => return v.say(w, format!("Mark reference point: {why}")),
            };
            let fraction = at.map(|a| f64::from(a).clamp(0.0, 1.0));
            let marked = [
                fraction[0] * f64::from(frame.size[0]),
                fraction[1] * f64::from(frame.size[1]),
            ];
            w.set_field_text(pixel_field, &format!("{:.1}, {:.1}", marked[0], marked[1]));
            v.say(
                w,
                format!(
                    "Marked ({:.1}, {:.1}) px in frame {} ({}×{}). Type where that point was \
                     surveyed in Reference at and press Capture reference point.",
                    marked[0], marked[1], frame.sequence, frame.size[0], frame.size[1]
                ),
            );
        },
    );
    let handlers = w.rows.handlers.entry(preview).or_default();
    handlers.value = Some((
        ValueSpec {
            axes: [true, true],
            ..Default::default()
        },
        pressed,
    ));
    w.hit_dirty.insert(w.rows.item[preview as usize]);
}

#[cfg(test)]
mod tests {
    use super::super::tests::{install, place};
    use super::super::{bind_in, observed};
    use super::*;
    use engine::ailuros::receiver::{Order, Received, Sourced, Timing};
    use lince_ailuros::bench::{Candidate, Device, LocalCamera, PATH, Profile};
    use lince_ailuros_project::session::{Edit, Seed};
    use lince_scene::doc::{Coordinate, DocOp, Pose};

    /// Applies one scene edit to `session`, as a view's guarded edit does.
    fn scene_edit(session: &mut Session, ops: Vec<DocOp>) {
        let preview = session.preview(&Edit::Scene(ops)).expect("the edit previews");
        if let Some(conflict) = preview.conflicts.first() {
            panic!("the edit conflicts: {conflict}");
        }
        session.apply(preview).expect("the edit applies");
    }

    fn slot_of(object: &ObjectRef) -> SlotId {
        let ObjectKey::Placement(slot) = &object.key else {
            panic!("not a placement")
        };
        *slot
    }

    /// Moves `object` to stand 1 m above the base origin looking straight down: half a turn about
    /// +X, so the camera's +Z (forward) is the base's −Z and its +Y (down the picture) the base's
    /// −Y.
    fn overhead(session: &mut Session, object: &ObjectRef) {
        let slot = slot_of(object);
        let from = session.scene().placements[&slot].pose;
        let to = Pose::at([0.0, 0.0, 1.0].map(Coordinate::binary)).turned_to([1.0, 0.0, 0.0, 0.0]);
        scene_edit(session, vec![DocOp::Move { slot, from, to }]);
    }

    /// A JPEG frame header stating 640×480, all `jpeg_size` reads.
    fn jpeg_640x480() -> Arc<[u8]> {
        Arc::from(
            &[
                0xff, 0xd8, 0xff, 0xc0, 0x00, 0x11, 0x08, 0x01, 0xe0, 0x02, 0x80, 0x03, 0x01,
            ][..],
        )
    }

    /// A camera board's frame as the live view takes it through the Cell's receiver, `age_ms`
    /// old with a capture bound of `bound_ms`.
    fn seen(sequence: u64, age_ms: u64, bound_ms: u64) -> live::Seen {
        live::Seen {
            sequence,
            captured_at_ms: 1_900_000_000_000,
            content_type: "image/jpeg".into(),
            source: Some(Sourced {
                device: "e_a".into(),
                key_epoch: 1,
                received: Received {
                    order: Order::Advanced,
                    timing: Timing {
                        device_ns: 5_000_000_000,
                        monotonic_ns: 5_250_000_000,
                        offset_ns: 250_000_000,
                        drift_ppm: 20.0,
                        error_ns: bound_ms * 1_000_000,
                    },
                    clock_reset: false,
                },
            }),
            age_ns: age_ms * 1_000_000,
            error_ns: Some(bound_ms * 1_000_000),
            verdict: String::new(),
            refused: None,
            bytes: jpeg_640x480(),
        }
    }

    /// Ailuros 16, `Calibrate sensor` on a bound camera head, through the functions its buttons
    /// call. A USB camera bound by 03 stands 1 m above the base looking straight down (its 05
    /// frame); the lens is fx = fy = 800 px, centre (320, 240) at 640×480.
    ///
    /// The independent answers, by hand: base (0.1, 0, 0) m is 1 m in front and 0.1 m right, so
    /// u = 320 + 800 × 0.1 = 400; (0, 0.1, 0) is 0.1 m up the picture, v = 240 − 80 = 160.
    /// Marked 8 px right of 400, the miss is 8 px and 8 / 800 × 1 m = 10 mm. With the
    /// installation's measured calibration lifting the camera 0.1 m (−0.1 m along its own +Z),
    /// the point is 1.1 m deep and predicted at u = 320 + 80 / 1.1 = 392.73 px.
    ///
    /// The freshness numbers are 16's: at the 100 ms limit a camera board frame 90 ± 5 ms old
    /// gives a reference point and one 98 ± 5 ms old is refused, up to 103 ms old.
    #[test]
    fn calibrate_sensor_reports_pose_error_against_the_mounting_frame() {
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let [camera, probe, empty] =
            <[ObjectRef; 3]>::try_from(place(&mut session, 3)).expect("three placements");
        install(&mut session, &camera, "U-1", 1);
        install(&mut session, &probe, "T-1", 1);
        overhead(&mut session, &camera);
        let usb = Candidate::Workspace(LocalCamera {
            name: "USB Camera".into(),
        });
        let t = Candidate::Karma(Device {
            uid: "e_t".into(),
            name: "T".into(),
            signal: "r_e_t".into(),
            stream: None,
        });
        bind_in(&mut session, &camera, Profile::UsbCamera, &usb).expect("the camera binds");
        bind_in(&mut session, &probe, Profile::Esp32C3, &t).expect("the head binds");
        let id = |object: &ObjectRef| slot_of(object).to_string();
        let all = Bindings::read(session.bytes_of(PATH)).expect("the record");

        // Only a bound camera is calibrated.
        let unbound = head(&session, &all, &id(&empty), &empty).unwrap_err();
        assert!(unbound.contains("Bind device there first"), "{unbound}");
        let scalar = head(&session, &all, &id(&probe), &probe).unwrap_err();
        assert!(scalar.contains("sees no reference point"), "{scalar}");
        let cam = head(&session, &all, &id(&camera), &camera).expect("the camera head");
        assert_eq!(cam.binding.unit, "U-1");
        let at = cam.mounting.camera.at;
        assert!(at[0].abs() < 1e-12 && at[1].abs() < 1e-12 && (at[2] - 1.0).abs() < 1e-12);
        assert!(cam.mounting.source.contains("as placed in assembly/scene.json"));
        assert!(cam.mounting.source.contains("no pose calibration is recorded"));

        let lens = lens("800, 800", "320, 240", "640×480", "0, 0").expect("the lens");
        assert!(super::lens("800", "320, 240", "640×480", "").unwrap_err().contains("2 numbers"));
        assert!(super::lens("800, 0", "320, 240", "640x480", "").unwrap_err().contains("positive"));

        // A USB camera's frame, as its session posts it beside the viewer: unbounded, so its
        // clock line says so, and fresh by its age.
        let posted = observed::from_frame(
            &cam.binding,
            &cam.interface,
            [640, 480],
            7,
            30_000_000,
            1_900_000_000_000,
            "open on this computer",
        );
        let frame = Newest::from_observed(&posted).expect("a frame");
        assert_eq!((frame.size, frame.sequence), ([640, 480], 7));
        assert!(frame.clock().contains("capture time not bounded"), "{}", frame.clock());
        assert!(frame.freshness().starts_with("30.0 ms old · at most 100 ms accepted · fresh"));

        let mut points = Vec::new();
        for (base_mm, pixel) in [
            ("0, 0, 0", "320, 240"),
            ("100, 0, 0", "408, 240"),
            ("0, 100, 0", "320, 160"),
        ] {
            capture(
                &mut points,
                &frame,
                surveyed(base_mm).expect("a place"),
                super::pixel(pixel).expect("a pixel"),
            )
            .expect("captured");
        }
        let again = capture(&mut points, &frame, [0.1, 0.0, 0.0], [400.0, 240.0]).unwrap_err();
        assert!(again.contains("captured already"), "{again}");
        let outside = capture(&mut points, &frame, [0.2, 0.2, 0.0], [700.0, 10.0]).unwrap_err();
        assert!(outside.contains("outside frame 7"), "{outside}");

        let e = pose_error(&cam.mounting, &lens, &points).expect("three points");
        assert!((e.points[1].predicted[0] - 400.0).abs() < 1e-9, "{e:?}");
        assert!((e.points[2].predicted[1] - 160.0).abs() < 1e-9, "{e:?}");
        assert!((e.worst_px - 8.0).abs() < 1e-9 && (e.worst_m - 0.010).abs() < 1e-12);
        assert_eq!(e.worst_point(), 2);
        let line = pose_line(&cam, Ok(lens.clone()), &points);
        assert!(
            line.starts_with("worst 8.0 px (10.0 mm across the line of sight) at point 2"),
            "{line}"
        );
        assert!(points_line(&cam, Some(&lens), &points).contains("2: (100.0, 0.0, 0.0) mm seen at (408.0, 240.0) px in frame 7 (30 ms old, time not bounded) → predicted (400.0, 240.0) px · miss 8.0 px, 10.0 mm at 1.000 m"));
        assert!(pose_line(&cam, Ok(lens.clone()), &points[..2]).contains("at least 3"));

        // The installation's measured pose calibration is part of the mounting frame.
        let lifted = Pose::at([0.0, 0.0, -0.1].map(Coordinate::binary));
        let ops = lince_ailuros_project::units::calibrate(session.scene(), slot_of(&camera), lifted)
            .expect("the installation is calibrated");
        scene_edit(&mut session, ops);
        let all = Bindings::read(session.bytes_of(PATH)).expect("the record");
        let measured = head(&session, &all, &id(&camera), &camera).expect("the camera head");
        assert!((measured.mounting.camera.at[2] - 1.1).abs() < 1e-12);
        assert!(measured.mounting.source.contains("with the measured pose calibration"));
        let e = pose_error(&measured.mounting, &lens, &points).expect("three points");
        assert!((e.points[1].predicted[0] - (320.0 + 80.0 / 1.1)).abs() < 1e-9, "{e:?}");
        assert!((e.points[1].depth_m - 1.1).abs() < 1e-12);

        // A camera board's frame: 90 ± 5 ms gives a point at the 100 ms limit, 98 ± 5 ms does
        // not, and a frame refused as an observation of the unit never does.
        let fresh = Newest::from_seen(&seen(41, 90, 5), 100).expect("a frame");
        assert!(fresh.unusable().is_none(), "{:?}", fresh.unusable());
        assert!(
            fresh.clock().contains("± 5.0 ms")
                && fresh.clock().contains("offset 250.000 ms")
                && fresh.clock().contains("drift within 20.0 ppm"),
            "{}",
            fresh.clock()
        );
        let mut board = Vec::new();
        capture(&mut board, &fresh, [0.0, 0.0, 0.0], [320.0, 240.0]).expect("captured");
        assert_eq!(board[0].bound_ms, Some(5));
        let late = Newest::from_seen(&seen(42, 98, 5), 100).expect("a frame");
        let refused = capture(&mut board, &late, [0.1, 0.0, 0.0], [400.0, 240.0]).unwrap_err();
        assert!(refused.contains("stale: up to 103.0 ms old, past the 100 ms limit"), "{refused}");
        let mut foreign = seen(43, 10, 5);
        foreign.refused = Some("signed by device e_b, not the bound e_a".into());
        let foreign = Newest::from_seen(&foreign, 100).expect("a frame");
        assert!(capture(&mut board, &foreign, [0.1, 0.0, 0.0], [400.0, 240.0]).is_err());
        assert_eq!(board.len(), 1);

        // A rebind starts session 2: the calibration of session 1 does not carry over.
        let cal = Calibration {
            item: 1,
            project: session.project().clone(),
            placement: id(&camera),
            object: camera.clone(),
            unit: "U-1".into(),
            session: 1,
            points,
        };
        assert!(carries(&cal, &measured).is_ok());
        bind_in(&mut session, &camera, Profile::UsbCamera, &usb).expect("bound anew");
        let all = Bindings::read(session.bytes_of(PATH)).expect("the record");
        let rebound = head(&session, &all, &id(&camera), &camera).expect("the camera head");
        assert_eq!(rebound.binding.session, 2);
        let ended = carries(&cal, &rebound).unwrap_err();
        assert!(ended.contains("do not carry over"), "{ended}");
    }
}
