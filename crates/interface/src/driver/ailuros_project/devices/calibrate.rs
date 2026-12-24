//! **Calibrate sensor** on a bound camera head (Ailuros 16 "A Workspace on the table":
//! `institute/trails/final/ailuros/16-sensing.lingua`, the first Rust implementation checkbox).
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
//! **The lens stays with its camera; the mounting pose with the installation** (Ailuros 16).
//! `Keep lens` keeps the typed lens with the bound camera's unit in `bench/devices.json`
//! ([`keep_lens_in`]): it goes wherever that camera is installed, a replacement never inherits
//! it, and another lens on the same camera is its next revision. `Fit transform` fits with that
//! kept lens, and `Select fitted transform` records, beside the transform it writes into
//! `assembly/scene.json`, the installation, the lens revision and the mounting frame from 05 it
//! was measured against ([`select_pose_in`]). The pose holds only while all three stand
//! ([`selected_pose`]): an exchanged camera, a changed lens or a moved mount invalidates it,
//! naming what it invalidated (`lince_av`'s `invalidate_on`).
//!
//! **No spatial observation before the pose is verified** ([`camera_to_base`]). `Verify pose`
//! checks the selected pose at reference points captured after it was selected, so none of
//! those it was fitted to, each within [`VERIFY_TOLERANCE_MM`] ([`verify_in`]); until then, and
//! after every exchange, lens change or moved mount, `Grant hand input` is refused with why.
//!
//! **Projection is a separate, stationary mode.** Calibrate sensor never drives a projector and
//! its line says so; the projected view is offered only on a stationary registered assembly
//! (16, Stationary projection), never from here.
//!
//! **The local stop is in this ordinary panel.** `Stop calibration capture` ends this view's
//! capture through the live session's own local stop. It reads no projected view, so it is
//! there and works whether or not a projected view is shown.

pub(in crate::driver::ailuros_project) mod desk;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros::bench::{Binding, Bindings, Host, Interface, Kind, Retention};
use lince_ailuros::sensing;
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
use lince_ailuros_project::session::{Edit, Session};
use lince_av::feed::calibrate::{self as lens_check, PoseError, Sighting};
use lince_av::feed::model::rotate;
use lince_av::feed::observation::{self, Change, MountPose, ReferencePoint, SensorRef};
use lince_av::feed::recording;
use lince_av::feed::{Intrinsics, Pose as CameraPose};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, ValueHandler, ValueSpec};
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use lince_scene::doc::{Coordinate, Document, Pose};
use lince_scene::ids::SlotId;

use super::super::{Castle, Shared, caption, describe, refusal, system};
use super::observed::{self, Measure, Observed};
use super::{bench, bindings, hand, placement, stage, stop_placement, watching};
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
    /// The camera-to-base pose `Fit transform` fitted to the points, with the lens it used.
    fit: Option<(lens_check::Fit, Intrinsics)>,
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
    /// The calibration revision the frame was taken under.
    pub(crate) revision: String,
}

/// The calibration revision the unit at placement `object` is observed under now: its unit, the
/// instant its installation began and the pose calibration selected for it
/// ([`lince_ailuros::sensing::revision`]).
pub(crate) fn revision_of(doc: &Document, object: &ObjectRef) -> String {
    let ObjectKey::Placement(slot) = &object.key else {
        return "no placement · no calibration".to_owned();
    };
    match doc.placements.get(slot).and_then(|p| p.installed()) {
        Some(installed) => sensing::revision(
            &installed.unit,
            installed.from,
            installed.calibration.map(|pose| (pose.metres(), pose.rotation)),
        ),
        None => "no unit installed · no calibration".to_owned(),
    }
}

/// Whether a transform is selected for the installation standing at placement `object`.
fn selected(doc: &Document, object: &ObjectRef) -> bool {
    let ObjectKey::Placement(slot) = &object.key else {
        return false;
    };
    doc.placements
        .get(slot)
        .and_then(|p| p.installed())
        .is_some_and(|installed| installed.calibration.is_some())
}

/// `Select fitted transform`: records `fitted`, a camera-to-base pose, as the pose calibration
/// of the installation at placement `object`, read in the placement's own frame, as one guarded
/// scene edit saved in `assembly/scene.json`. Answers the calibration revision it makes.
pub(crate) fn select_in(
    session: &mut Session,
    object: &ObjectRef,
    fitted: &CameraPose,
) -> Result<String, String> {
    let ObjectKey::Placement(slot) = &object.key else {
        return Err(format!("{} is not a placement", describe(object)));
    };
    let frame = session
        .scene()
        .frame(*slot)
        .map_err(|e| format!("the mounting frame of {} does not resolve: {e}", describe(object)))?;
    let frame = CameraPose {
        at: frame.metres(),
        rotation: frame.rotation,
    };
    let local = lens_check::relative(&frame, fitted);
    let pose = Pose::at(local.at.map(Coordinate::binary)).turned_to(local.rotation);
    let what = "Select fitted transform";
    let ops = lince_ailuros_project::units::calibrate(session.scene(), *slot, pose)
        .map_err(|e| refusal(what, &e))?;
    let preview = session
        .preview(&Edit::Scene(ops))
        .map_err(|e| refusal(what, &e))?;
    if let Some(conflict) = preview.conflicts.first() {
        return Err(format!("{what} was not applied: {conflict}"));
    }
    session.apply(preview).map_err(|e| refusal(what, &e))?;
    Ok(revision_of(session.scene(), object))
}

/// The record `Keep calibration` keeps: the points with their misses against the mounting frame,
/// the lens, the pose error and the fitted transform when it was fitted with this lens.
fn record(
    head: &Head,
    revision: &str,
    lens: &Intrinsics,
    points: &[Captured],
    fit: Option<&(lens_check::Fit, Intrinsics)>,
) -> sensing::Calibration {
    let error = pose_error(&head.mounting, lens, points).ok();
    let pose = |p: &CameraPose| sensing::Pose {
        at_m: p.at,
        rotation: p.rotation,
    };
    sensing::Calibration {
        schema: sensing::SCHEMA.to_owned(),
        placement: head.placement.clone(),
        unit: head.binding.unit.clone(),
        session: head.binding.session,
        revision: revision.to_owned(),
        lens: sensing::Lens {
            focal: lens.focal,
            centre: lens.centre,
            at: lens.at,
            distortion: lens.distortion,
        },
        mounting: pose(&head.mounting.camera),
        points: points
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let miss = error.as_ref().and_then(|e| e.points.get(i));
                sensing::Point {
                    base_m: p.sighting.base,
                    pixel: p.sighting.pixel,
                    frame: p.sighting.size,
                    sequence: p.sequence,
                    age_ms: p.age_ms,
                    bound_ms: p.bound_ms,
                    revision: p.revision.clone(),
                    miss_px: miss.map(|m| m.px),
                    miss_mm: miss.map(|m| m.m * 1000.0),
                }
            })
            .collect(),
        worst_px: error.as_ref().map(|e| e.worst_px),
        worst_mm: error.as_ref().map(|e| e.worst_m * 1000.0),
        rms_px: error.as_ref().map(|e| e.rms_px),
        fitted: fit
            .filter(|(_, used)| used == lens)
            .map(|(f, _)| pose(&f.camera)),
        retention: Retention::Nothing,
    }
}

/// Whether every point in `points` was captured under `current`, the revision the unit is
/// observed under now: points of an earlier unit, installation or transform check nothing about
/// this one.
pub(crate) fn under(points: &[Captured], current: &str) -> Result<(), String> {
    match points.iter().find(|p| p.revision != current) {
        None => Ok(()),
        Some(p) => Err(format!(
            "the point from frame {} was captured under {}, and the unit is observed under {} \
             now. Clear reference points and capture them again",
            p.sequence, p.revision, current
        )),
    }
}

/// How far a selected camera-to-base pose may miss an independent reference point, across the
/// line of sight, and still be verified: 5 mm, the bench's agreed limit (the same the
/// Laboratory's mount check holds a camera to).
pub(crate) const VERIFY_TOLERANCE_MM: f64 = 5.0;

/// The lens as `bench/devices.json` keeps it with its camera.
fn kept_lens(lens: &Intrinsics) -> sensing::Lens {
    sensing::Lens {
        focal: lens.focal,
        centre: lens.centre,
        at: lens.at,
        distortion: lens.distortion,
    }
}

/// A kept lens as the camera model reads it.
fn intrinsics(lens: &sensing::Lens) -> Intrinsics {
    Intrinsics {
        focal: lens.focal,
        centre: lens.centre,
        at: lens.at,
        distortion: lens.distortion,
    }
}

/// The lens kept with camera `unit` in `session`, its revision and the lens, or why none is.
pub(crate) fn lens_kept(session: &Session, unit: &str) -> Result<(u32, Intrinsics), String> {
    let all = Bindings::read(session.bytes_of(lince_ailuros::bench::PATH))?;
    all.lens_of(unit)
        .map(|kept| (kept.revision, intrinsics(&kept.lens)))
        .ok_or_else(|| {
            format!(
                "no lens is kept with {unit}. Type its lens and press Keep lens first: the lens \
                 stays with the camera"
            )
        })
}

/// The transforms `change` invalidates, in words.
fn invalidated(change: Change) -> String {
    observation::invalidate_on(change).join(", ")
}

/// Whether two rigid poses are the same: within a micrometre and a microradian.
fn same_pose(a: &sensing::Pose, b: &CameraPose) -> bool {
    let dot: f64 = (0..4).map(|i| a.rotation[i] * b.rotation[i]).sum();
    (0..3).all(|i| (a.at_m[i] - b.at[i]).abs() <= 1e-6) && dot.abs() >= 1.0 - 1e-12
}

/// The camera-to-base pose selected for the installation standing at placement `id`
/// (`object`), when it still holds (Ailuros 16): the same unit in the same installation, the
/// lens kept with that unit still the one it was fitted with, the placement's mounting frame
/// from 05 where it stood, and the installation's pose calibration in `assembly/scene.json`
/// still the pose selected. Otherwise why not, naming the transforms the change invalidated.
pub(crate) fn selected_pose<'a>(
    doc: &Document,
    all: &'a Bindings,
    id: &str,
    object: &ObjectRef,
) -> Result<&'a sensing::SelectedPose, String> {
    let ObjectKey::Placement(slot) = &object.key else {
        return Err(format!("{} is not a placement", describe(object)));
    };
    let Some(installed) = doc.placements.get(slot).and_then(|p| p.installed()) else {
        return Err(format!(
            "no unit is installed at {}, so no camera-to-base pose holds there",
            describe(object)
        ));
    };
    let unit = &*installed.unit;
    let Some(pose) = all.pose_of(id) else {
        return Err(format!(
            "no camera-to-base pose is selected for {unit} at {}. Keep lens, Fit transform, \
             Select fitted transform, then Verify pose at independent reference points",
            describe(object)
        ));
    };
    if pose.unit != unit || pose.installed_from != installed.from {
        return Err(format!(
            "the camera at {} was exchanged: the pose was selected for {} installed from {}, and \
             {unit} installed from {} stands there now, which invalidates {}. Calibrate the \
             camera standing there: Keep lens, Fit transform, Select fitted transform and Verify \
             pose",
            describe(object),
            pose.unit,
            pose.installed_from,
            installed.from,
            invalidated(Change::CameraExchanged {
                camera: pose.unit.clone()
            })
        ));
    }
    let lens = all.lens_of(unit).map(|l| l.revision);
    if lens != Some(pose.lens_revision) {
        return Err(format!(
            "the lens of {unit} changed since its pose was selected (revision {} then, {} now), \
             which invalidates {}. Fit transform, Select fitted transform and Verify pose again",
            pose.lens_revision,
            lens.map_or("none".to_owned(), |r| format!("revision {r}")),
            invalidated(Change::LensChanged {
                camera: unit.to_owned()
            })
        ));
    }
    let frame = doc
        .frame(*slot)
        .map_err(|e| format!("the mounting frame of {} does not resolve: {e}", describe(object)))?;
    let mount = CameraPose {
        at: frame.metres(),
        rotation: frame.rotation,
    };
    if !same_pose(&pose.mount, &mount) {
        let [x, y, z] = mount.at.map(|m| m * 1000.0);
        let [ox, oy, oz] = pose.mount.at_m.map(|m| m * 1000.0);
        return Err(format!(
            "the mount of {} moved since the pose was selected (from ({ox:.1}, {oy:.1}, {oz:.1}) \
             mm to ({x:.1}, {y:.1}, {z:.1}) mm in the base frame, or turned), which invalidates \
             {}. Capture reference points, Fit transform, Select fitted transform and Verify \
             pose again",
            describe(object),
            invalidated(Change::MountMoved {
                installation: id.to_owned()
            })
        ));
    }
    let now = mounting(doc, *slot, unit)?;
    if !same_pose(&pose.camera, &now.camera) {
        return Err(format!(
            "the pose calibration of {unit} at {} in assembly/scene.json is not the \
             camera-to-base pose selected here. Select fitted transform again",
            describe(object)
        ));
    }
    Ok(pose)
}

/// The camera-to-base pose of the installation at placement `id` (`object`), when spatial
/// observations may be supplied through it (Ailuros 16 "Verify the new camera-to-base pose
/// before supplying spatial observations"): it still holds ([`selected_pose`]) and it was
/// verified at independent reference points ([`verify_in`]).
pub(crate) fn camera_to_base<'a>(
    doc: &Document,
    all: &'a Bindings,
    id: &str,
    object: &ObjectRef,
) -> Result<&'a sensing::SelectedPose, String> {
    let pose = selected_pose(doc, all, id, object)?;
    if pose.verified.is_none() {
        return Err(format!(
            "the camera-to-base pose of {} at {} is selected and not yet verified, so it supplies \
             no spatial observation. Capture at least {} new reference points, not those it was \
             fitted to, and press Verify pose",
            pose.unit,
            describe(object),
            MountPose::MIN_POINTS
        ));
    }
    Ok(pose)
}

/// `Keep lens`: keeps `lens` with the camera of `head`, by its unit (Ailuros 16 "Keep lens
/// calibration with its camera"), as one staged change of `bench/devices.json`. Answers the kept
/// lens and whether it is a new revision.
pub(crate) fn keep_lens_in(
    session: &mut Session,
    head: &Head,
    lens: &Intrinsics,
) -> Result<(sensing::KeptLens, bool), String> {
    if let Some(why) = lens_check::lens_refused(lens) {
        return Err(why);
    }
    let mut all = Bindings::read(session.bytes_of(lince_ailuros::bench::PATH))?;
    let (kept, changed) = all.keep_lens(&head.binding.unit, kept_lens(lens))?;
    if changed {
        stage(session, &all, "Keep lens")?;
    }
    Ok((kept, changed))
}

/// Records `fitted`, fitted with lens revision `lens_revision` of the camera of `head`, as the
/// camera-to-base pose selected for the installation at placement `object`, unverified, beside
/// the mounting frame from 05 it was measured against. Called with [`select_in`], which writes
/// the transform itself into `assembly/scene.json`.
pub(crate) fn select_pose_in(
    session: &mut Session,
    head: &Head,
    object: &ObjectRef,
    lens_revision: u32,
    fitted: &CameraPose,
) -> Result<(), String> {
    let ObjectKey::Placement(slot) = &object.key else {
        return Err(format!("{} is not a placement", describe(object)));
    };
    let Some(installed) = session
        .scene()
        .placements
        .get(slot)
        .and_then(|p| p.installed())
        .cloned()
    else {
        return Err(format!("no unit is installed at {}", describe(object)));
    };
    let frame = session
        .scene()
        .frame(*slot)
        .map_err(|e| format!("the mounting frame of {} does not resolve: {e}", describe(object)))?;
    let pose = sensing::SelectedPose {
        placement: head.placement.clone(),
        unit: String::from(&*installed.unit),
        installed_from: installed.from,
        lens_revision,
        mount: sensing::Pose {
            at_m: frame.metres(),
            rotation: frame.rotation,
        },
        camera: sensing::Pose {
            at_m: fitted.at,
            rotation: fitted.rotation,
        },
        verified: None,
    };
    let mut all = Bindings::read(session.bytes_of(lince_ailuros::bench::PATH))?;
    all.select_pose(pose)?;
    stage(session, &all, "Select fitted transform")
}

/// `camera`, camera-to-base, as a row-major rigid transform in metres.
fn matrix(camera: &CameraPose) -> [[f64; 4]; 4] {
    let columns = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .map(|axis| rotate(camera.rotation, axis));
    std::array::from_fn(|row| match row {
        3 => [0.0, 0.0, 0.0, 1.0],
        _ => [
            columns[0][row],
            columns[1][row],
            columns[2][row],
            camera.at[row],
        ],
    })
}

/// `Verify pose` (Ailuros 16 "Check independent reference points after each exchange ... Verify
/// the new camera-to-base pose before supplying spatial observations"): checks the pose selected
/// for the camera of `head` at placement `object`, which must still hold, at `points`.
///
/// The points must all be of the revision the unit is observed under now, so captured after the
/// pose was selected and none of them a point it was fitted to. Each marked pixel's line of
/// sight, through the kept lens, is carried to the surveyed point's depth in the camera frame
/// and through the camera-to-base pose into the base frame (`lince_av`'s [`MountPose`]): at
/// least three non-collinear points must each land within [`VERIFY_TOLERANCE_MM`] of their
/// survey. The verification is staged in `bench/devices.json`; a failed one records nothing.
pub(crate) fn verify_in(
    session: &mut Session,
    head: &Head,
    object: &ObjectRef,
    points: &[Captured],
) -> Result<sensing::Verified, String> {
    let mut all = Bindings::read(session.bytes_of(lince_ailuros::bench::PATH))?;
    selected_pose(session.scene(), &all, &head.placement, object)?;
    under(points, &revision_of(session.scene(), object))?;
    let (_, lens) = lens_kept(session, &head.binding.unit)?;
    let sightings: Vec<Sighting> = points.iter().map(|p| p.sighting).collect();
    let camera = &head.mounting.camera;
    let error = lens_check::pose_error(camera, &lens, &sightings)?;
    let reference: Vec<ReferencePoint> = sightings
        .iter()
        .map(|s| {
            let seen = lens_check::in_camera(camera, s.base);
            let ray = lens.scaled_to(s.size).ray(s.pixel);
            ReferencePoint {
                base: s.base,
                observed: [ray[0] * seen[2], ray[1] * seen[2], seen[2]],
            }
        })
        .collect();
    let mut pose = MountPose::unchecked(
        &recording::installation(&head.placement, head.binding.session),
        matrix(camera),
    );
    let worst_m = pose.verify(&reference, VERIFY_TOLERANCE_MM / 1000.0)?;
    let verified = sensing::Verified {
        points_m: pose.checked_against.clone(),
        worst_px: error.worst_px,
        worst_mm: worst_m * 1000.0,
        tolerance_mm: VERIFY_TOLERANCE_MM,
    };
    all.verify_pose(&head.placement, verified.clone())?;
    stage(session, &all, "Verify pose")?;
    Ok(verified)
}

/// `Keep calibration`: stages the calibration observations of `head` at placement `object` as
/// evidence of the placement's session, only where its retention permits
/// ([`sensing::Calibration::evidence`]) and only while every point is of the revision the unit
/// is observed under now, numbered after the ones kept already. Evidence is never replaced.
/// Answers the path.
pub(crate) fn keep_in(
    session: &mut Session,
    head: &Head,
    object: &ObjectRef,
    lens: &Intrinsics,
    points: &[Captured],
    fit: Option<&(lens_check::Fit, Intrinsics)>,
) -> Result<String, String> {
    let revision = revision_of(session.scene(), object);
    under(points, &revision)?;
    let all = Bindings::read(session.bytes_of(lince_ailuros::bench::PATH))?;
    let number = (1..=10_000)
        .find(|n| {
            session
                .bytes_of(&sensing::Calibration::path(
                    &head.placement,
                    head.binding.session,
                    *n,
                ))
                .is_none()
        })
        .ok_or("this session already keeps 10 000 calibrations")?;
    let kept = record(head, &revision, lens, points, fit);
    let (path, bytes) = kept.evidence(&all, number)?;
    session
        .stage_source(&path, bytes, lince_ailuros_package::Role::Evidence)
        .map_err(|e| refusal("Keep calibration", &e))?;
    Ok(path)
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
    sensing_module(session, id, &binding, object)?;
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

/// Whether 15's computing inventory holds the head bound at placement `id` as a sensing module
/// of this placement: a module there whose binding is this camera unit, in this session. A head
/// the inventory does not hold, or holds as another unit, session or kind, is refused.
pub(crate) fn sensing_module(
    session: &Session,
    id: &str,
    binding: &Binding,
    object: &ObjectRef,
) -> Result<(), String> {
    let module = system::module_in(session, id).map_err(|why| {
        format!(
            "Calibrate sensor: the computing inventory (15) holds no sensing module at {}: {why}",
            describe(object)
        )
    })?;
    let Some(held) = &module.binding else {
        return Err(format!(
            "Calibrate sensor: the computing inventory (15) holds the module at {} with no \
             device bound, so it is no sensing module. Bind device there first",
            describe(object)
        ));
    };
    if held.kind != lince_ailuros_project::bench_devices::Kind::Camera
        || held.unit != binding.unit
        || held.session != binding.session
    {
        return Err(format!(
            "Calibrate sensor: the computing inventory (15) holds {} at {} in session {}, not \
             the camera {} in session {}. Bind the camera there again",
            held.unit,
            describe(object),
            held.session,
            binding.unit,
            binding.session
        ));
    }
    Ok(())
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
    pub(crate) fn from_seen(seen: &live::Seen, limit_ms: u64, now: u64) -> Result<Newest, String> {
        let Some(size) = observed::jpeg_size(&seen.bytes) else {
            return Err(format!(
                "frame {} states no size, so no pixel can be marked in it",
                seen.sequence
            ));
        };
        Ok(Newest {
            sequence: seen.sequence,
            size,
            age_ns: seen.age_ns.saturating_add(
                now.checked_sub(seen.measured_at_ns).ok_or("the observation clock went backwards")?
            ),
            bound_ns: seen.error_ns,
            mapping: seen
                .source
                .as_ref()
                .map(|s| (s.received.timing.offset_ns, s.received.timing.drift_ppm)),
            limit_ms,
            refused: seen.refused.clone().or_else(|| {
                let Some(source) = &seen.source else {
                    return Some("missing receiver clock mapping".into());
                };
                source.received.unusable_for_control().map(str::to_owned)
            }),
        })
    }

    /// A USB camera's newest frame as its session posted it beside the viewer.
    pub(crate) fn from_observed(o: &Observed, binding: &Binding, now: u64) -> Result<Newest, String> {
        let Measure::Frame(size) = o.measure else {
            return Err("the newest observation is not a frame".to_owned());
        };
        let local = o.local_frame.as_ref()
            .filter(|_| o.origin == observed::Origin::Live)
            .ok_or("the newest observation is not a live camera frame")?;
        if local.placement != binding.placement || local.unit != binding.unit
            || local.session != binding.session
        {
            return Err("this frame belongs to another camera installation".into());
        }
        Ok(Newest {
            sequence: o.sequence.ok_or("the frame has no sequence")?,
            size,
            age_ns: now.checked_sub(local.at).ok_or("the camera clock went backwards")?,
            bound_ns: local.error_ns.ok(),
            mapping: None,
            limit_ms: o.limit_ms,
            refused: o.verdict.strip_prefix("refused: ").map(str::to_owned)
                .or_else(|| local.error_ns.err().map(str::to_owned)),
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
        self.age_ns.saturating_add(self.bound_ns.unwrap_or(u64::MAX))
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
        if self.bound_ns.is_none_or(|b| b == u64::MAX) {
            return Some(format!("frame {} has no bounded capture time", self.sequence));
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
    revision: &str,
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
        revision: revision.to_owned(),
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
            Some(seen) => Newest::from_seen(&seen, head.interface.max_age_ms, lince_wire::now_ns()),
            None => Err("no frame yet from the Cell's receiver".to_owned()),
        },
        Host::Workspace => match posted {
            Some(o) => Newest::from_observed(&o, &head.binding, lince_wire::now_ns()),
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
                    fit: None,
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
            // The revision the running session observes the unit under.
            let revision = bench(w)
                .live
                .borrow()
                .iter()
                .find(|l| l.item == v.item && l.running())
                .map(|l| l.calibration.clone())
                .unwrap_or_else(|| revision_of(shared.session.borrow().scene(), &cal.object));
            let mut points = cal.points.clone();
            let said = match capture(&mut points, &frame, &revision, base, marked) {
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
                kept.fit = None;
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
                    c.fit = None;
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
            let hands = hand::stop(w, v.item);
            let stopped = stop_capture(w, v.item);
            if let Some(shared) = v.shared(w) {
                shared.changed(w);
            }
            v.say(
                w,
                format!(
                    "{} Hand input stopped: {} drag cancelled, {} control lease(s) given back; a \
                     fresh grant is needed.",
                    if stopped > 0 {
                        "Stopped calibration capture here, in the ordinary panel: the live \
                         session ends and its views are revoked. The reference points already \
                         captured are kept in this view."
                    } else {
                        "Nothing is capturing in this view."
                    },
                    if hands.drag_cancelled { "a" } else { "no" },
                    hands.leases_released
                ),
            );
        });
    }
    transform_controls(w, section, view, &lens_fields);
    lines(w, section, view, panel, observation, &lens_fields);
    desk::controls(w, section, view, panel, observation);
    look::paragraph(w, section, look::SMALL, look::MUTED,
        "Point with one open hand. Pinch for two frames to select, then open to release. Escape or Revoke hand input cancels. To control the table, register first, enable camera capture in Physical Workspace and open the projector.");
    let view_for_trace = view.clone();
    let traced = view.item;
    look::status(w, section, "Input trace", move |w| {
        let _ = w.get(observation);
        if let Some(shared) = view_for_trace.shared(w) { let _ = w.get(shared.turn); }
        Arc::from(hand::trace(w, traced))
    });
    mark_on_preview(w, view, panel, observation, pixel_field);
    let item = view.item;
    w.on_cleanup(move |w| {
        if let Some(found) = w.ext::<Calibrations>() {
            found.0.borrow_mut().retain(|c| c.item != item);
        }
    });
}

/// `Fit transform`, `Select fitted transform`, `Keep calibration` and the hand input grant, with
/// their lines.
fn transform_controls(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    lens_fields: &[NodeIdx; 4],
) {
    let row = look::wrap_row(w, section);
    {
        let (v, fields) = (view.clone(), *lens_fields);
        look::button(w, row, "Keep lens", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (_, head) = match active(w, &v, &shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, format!("Keep lens: {why}")),
            };
            let lens = match typed_lens(w, &fields) {
                Ok(lens) => lens,
                Err(why) => return v.say(w, format!("Keep lens: {why}")),
            };
            let kept = keep_lens_in(&mut shared.session.borrow_mut(), &head, &lens);
            let said = match kept {
                Ok((kept, false)) => format!(
                    "{} already keeps this lens, revision {}; nothing changed.",
                    kept.unit, kept.revision
                ),
                Ok((kept, true)) if kept.revision == 1 => format!(
                    "Kept the lens with {} in bench/devices.json, revision 1: it goes wherever \
                     the camera is installed.",
                    kept.unit
                ),
                Ok((kept, true)) => {
                    // A grant named the pose fitted with the earlier lens.
                    hand::revoke(w, v.item);
                    format!(
                        "Kept a new lens with {}, revision {}. A pose fitted with an earlier \
                         lens no longer holds: invalidated {}. Hand input was revoked.",
                        kept.unit,
                        kept.revision,
                        invalidated(Change::LensChanged {
                            camera: kept.unit.clone()
                        })
                    )
                }
                Err(why) => format!("Keep lens: nothing was kept. {why}"),
            };
            shared.changed(w);
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Fit transform", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (cal, head) = match active(w, &v, &shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, format!("Fit transform: {why}")),
            };
            // The camera's own lens, kept with it, never a lens typed for this fit alone.
            let kept = lens_kept(&shared.session.borrow(), &head.binding.unit);
            let lens = match kept {
                Ok((_, lens)) => lens,
                Err(why) => return v.say(w, format!("Fit transform: {why}")),
            };
            let current = revision_of(shared.session.borrow().scene(), &cal.object);
            if let Err(why) = under(&cal.points, &current) {
                return v.say(w, format!("Fit transform: {why}"));
            }
            let sightings: Vec<Sighting> = cal.points.iter().map(|p| p.sighting).collect();
            let fitted = match lens_check::fit(&head.mounting.camera, &lens, &sightings) {
                Ok(fitted) => fitted,
                Err(why) => return v.say(w, format!("Fit transform: {why}")),
            };
            let said = format!("Fitted: {}", fit_line(&fitted));
            if let Some(kept) = calibrations(w)
                .0
                .borrow_mut()
                .iter_mut()
                .find(|c| c.item == v.item && c.project == shared.project)
            {
                kept.fit = Some((fitted, lens));
            }
            shared.changed(w);
            v.say(w, said);
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Select fitted transform", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (cal, head) = match active(w, &v, &shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, format!("Select fitted transform: {why}")),
            };
            let kept = lens_kept(&shared.session.borrow(), &head.binding.unit);
            let (lens_revision, lens) = match kept {
                Ok(found) => found,
                Err(why) => return v.say(w, format!("Select fitted transform: {why}")),
            };
            let Some((fitted, used)) = cal.fit.clone().filter(|(_, used)| *used == lens) else {
                return v.say(
                    w,
                    "Select fitted transform: no transform is fitted to these points with the \
                     lens kept with this camera. Press Fit transform first",
                );
            };
            // The observations go to evidence first, where the session permits: they are what
            // the transform was measured from.
            let kept = keep_in(
                &mut shared.session.borrow_mut(),
                &head,
                &cal.object,
                &used,
                &cal.points,
                Some(&(fitted.clone(), used.clone())),
            );
            let made = select_in(&mut shared.session.borrow_mut(), &cal.object, &fitted.camera);
            // Beside it, what it was measured against; it supplies nothing until verified.
            let made = made.and_then(|revision| {
                select_pose_in(
                    &mut shared.session.borrow_mut(),
                    &head,
                    &cal.object,
                    lens_revision,
                    &fitted.camera,
                )
                .map(|()| revision)
            });
            let revision = match made {
                Ok(revision) => revision,
                Err(why) => return v.say(w, format!("Select fitted transform: {why}")),
            };
            // A new revision: the running session observed the old one, and a grant of hand
            // input named it.
            stop_placement(w, &shared.project, &cal.placement);
            hand::revoke(w, v.item);
            if let Some(found) = calibrations(w)
                .0
                .borrow_mut()
                .iter_mut()
                .find(|c| c.item == v.item && c.project == shared.project)
            {
                found.points.clear();
                found.fit = None;
            }
            shared.changed(w);
            v.say(
                w,
                format!(
                    "Selected the fitted transform as the pose calibration of {} at {} in \
                     assembly/scene.json: {} · revision {revision}. The live session ended; \
                     Watch live observes the new revision. It supplies no spatial observation \
                     until Verify pose checks it at new reference points. Observations: {}.",
                    head.binding.unit,
                    describe(&cal.object),
                    fit_line(&fitted),
                    match kept {
                        Ok(path) => format!("kept in {path}"),
                        Err(why) => format!("not kept, {why}"),
                    }
                ),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Verify pose", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (cal, head) = match active(w, &v, &shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, format!("Verify pose: {why}")),
            };
            let verified =
                verify_in(&mut shared.session.borrow_mut(), &head, &cal.object, &cal.points);
            shared.changed(w);
            v.say(
                w,
                match verified {
                    Ok(done) => format!(
                        "Verified the camera-to-base pose of {} at {} independent reference \
                         points: the worst lands {:.1} mm ({:.1} px) from its survey, within {} \
                         mm. Spatial observations may be supplied through it.",
                        head.binding.unit,
                        done.points_m.len(),
                        done.worst_mm,
                        done.worst_px,
                        done.tolerance_mm
                    ),
                    Err(why) => format!(
                        "Verify pose: not verified, and no spatial observation is supplied. {why}"
                    ),
                },
            );
        });
    }
    {
        let (v, fields) = (view.clone(), *lens_fields);
        look::button(w, row, "Keep calibration", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (cal, head) = match active(w, &v, &shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, format!("Keep calibration: {why}")),
            };
            let lens = match typed_lens(w, &fields) {
                Ok(lens) => lens,
                Err(why) => return v.say(w, format!("Keep calibration: {why}")),
            };
            let kept = keep_in(
                &mut shared.session.borrow_mut(),
                &head,
                &cal.object,
                &lens,
                &cal.points,
                cal.fit.as_ref(),
            );
            shared.changed(w);
            v.say(
                w,
                match kept {
                    Ok(path) => format!("Kept the calibration observations as evidence in {path}."),
                    Err(why) => format!("Keep calibration: nothing was kept. {why}"),
                },
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Grant hand input", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (cal, head) = match active(w, &v, &shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, format!("Grant hand input: {why}")),
            };
            if head.binding.host() != Host::Workspace {
                return v.say(
                    w,
                    format!(
                        "Grant hand input: {} is a {}, whose frames reach this computer through \
                         the Cell's receiver; hands are read from a camera of this computer",
                        head.binding.unit,
                        head.binding.profile.name()
                    ),
                );
            }
            // Hands are spatial observations: none is supplied through a pose that no longer
            // holds or was never verified.
            let spatial = bindings(&shared).and_then(|all| {
                camera_to_base(shared.session.borrow().scene(), &all, &cal.placement, &cal.object)
                    .map(|_| ())
            });
            if let Err(why) = spatial {
                return v.say(w, format!("Grant hand input: {why}"));
            }
            let (revision, chosen) = {
                let session = shared.session.borrow();
                (
                    revision_of(session.scene(), &cal.object),
                    selected(session.scene(), &cal.object),
                )
            };
            let now = lince_wire::time::now_ns();
            let installation = recording::installation(&cal.placement, cal.session);
            let granted = hand::registration(&installation, &revision, chosen, now).and_then(
                |registration| {
                    if !watching(&bench(w), v.item, &shared.project, &cal.placement, cal.session) {
                        return Err("Watch this installation live before granting hand input.".into());
                    }
                    let leases = hand::grant(
                        w,
                        v.item,
                        registration,
                        SensorRef::occurrence(&describe(&cal.object)).with_unit(&cal.unit),
                        now,
                    )?;
                    if let Err(why) = super::leases::controller(w, v.item) {
                        hand::revoke(w, v.item);
                        return Err(why);
                    }
                    Ok(leases)
                },
            );
            if granted.is_ok() {
                hand::mapped(
                    w,
                    v.item,
                    hand::Mapping {
                        placement: cal.placement.clone(),
                        object: cal.object.clone(),
                    },
                );
            }
            shared.changed(w);
            v.say(
                w,
                match granted {
                    Ok(leases) => format!(
                        "Granted hand input from {} for {} minutes under {revision}: hands in \
                         its frames reach Workspace input while Watch live runs · {leases} \
                         control lease(s) held.",
                        cal.unit,
                        hand::GRANT_NS / 60_000_000_000
                    ),
                    Err(why) => why,
                },
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Revoke hand input", move |w| {
            let ended = hand::revoke(w, v.item);
            if let Some(shared) = v.shared(w) {
                shared.changed(w);
            }
            v.say(
                w,
                format!(
                    "Revoked hand input: {} drag cancelled, {} control lease(s) given back.",
                    if ended.drag_cancelled { "a" } else { "no" },
                    ended.leases_released
                ),
            );
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Fitted transform", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none");
            };
            let _ = w.get(shared.turn);
            match active(w, &v, &shared) {
                Ok((cal, _)) => Arc::from(match &cal.fit {
                    Some((fitted, _)) => fit_line(fitted),
                    None => format!(
                        "none fitted · observed under {}",
                        revision_of(shared.session.borrow().scene(), &cal.object)
                    ),
                }),
                Err(why) => Arc::from(why),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Camera-to-base pose", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none");
            };
            let _ = w.get(shared.turn);
            let (cal, _) = match active(w, &v, &shared) {
                Ok(found) => found,
                Err(why) => return Arc::from(why),
            };
            let all = match bindings(&shared) {
                Ok(all) => all,
                Err(why) => return Arc::from(why),
            };
            let session = shared.session.borrow();
            Arc::from(
                match camera_to_base(session.scene(), &all, &cal.placement, &cal.object) {
                    Ok(pose) => {
                        let done = pose.verified.as_ref();
                        format!(
                            "{} · lens revision {} · verified at {} independent points, worst \
                             {:.1} mm within {} mm · supplies spatial observations",
                            pose.unit,
                            pose.lens_revision,
                            done.map_or(0, |d| d.points_m.len()),
                            done.map_or(0.0, |d| d.worst_mm),
                            done.map_or(0.0, |d| d.tolerance_mm)
                        )
                    }
                    Err(why) => format!("supplies no spatial observation · {why}"),
                },
            )
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Hand input", move |w| {
            if let Some(shared) = v.shared(w) {
                let _ = w.get(shared.turn);
                // Each turn the mapping a grant stands on is checked again: a moved mount, a new
                // lens, an exchanged camera or a new pose calibration ends the grant.
                if let Some((mapping, registration)) = hand::mapping(w, v.item) {
                    let holds = mapping_holds(&shared, &mapping, &registration.calibration);
                    if let Err(why) = holds {
                        hand::invalidate(w, v.item, why);
                    }
                }
            }
            Arc::from(hand::line(w, v.item, lince_wire::time::now_ns()))
        });
    }
}

/// Whether the surface mapping a grant stands on still holds: the camera-to-base pose of its
/// installation is still selected, verified and true to the mount, lens and camera there, and the
/// calibration revision is the one the grant named.
fn mapping_holds(shared: &Shared, mapping: &hand::Mapping, granted: &str) -> Result<(), String> {
    let all = bindings(shared)?;
    let session = shared.session.borrow();
    camera_to_base(session.scene(), &all, &mapping.placement, &mapping.object)?;
    let now = revision_of(session.scene(), &mapping.object);
    if now != granted {
        return Err(format!(
            "the calibration revision changed from {granted} to {now}"
        ));
    }
    Ok(())
}

/// A fitted transform in a builder's words: where it puts the camera, how far it moved and
/// turned it from the mounting frame, and how far it still misses the points.
pub(crate) fn fit_line(fitted: &lens_check::Fit) -> String {
    let [x, y, z] = fitted.camera.at.map(|m| m * 1000.0);
    format!(
        "camera at ({x:.1}, {y:.1}, {z:.1}) mm in the base frame · moved {:.1} mm and turned \
         {:.2}° from the mounting frame · misses its points by at most {:.2} px ({:.2} mm), \
         {:.2} px rms",
        fitted.moved_m * 1000.0,
        fitted.turned_deg,
        fitted.error.worst_px,
        fitted.error.worst_m * 1000.0,
        fitted.error.rms_px
    )
}

/// Ends every live session of view `item` through its local stop: what `Stop calibration
/// capture` does, reading no projected view. Returns how many it stopped.
fn stop_capture(w: &mut World, item: ItemId) -> usize {
    super::leases::stop_source(w, item)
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
    use super::super::bind_in;
    use super::*;
    use engine::ailuros::receiver::{Order, Received, Sourced, Timing};
    use lince_ailuros::bench::{Candidate, Device, LocalCamera, PATH, Profile};
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_package::write::Expectation;
    use lince_ailuros_project::session::{SaveOutcome, Seed};
    use lince_scene::doc::DocOp;

    /// The revision the bound camera is observed under in these tests.
    const REV: &str = "U-1 installed from 1 · no pose calibration";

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
            measured_at_ns: 1_000_000_000,
            error_ns: Some(bound_ms * 1_000_000),
            verdict: String::new(),
            refused: None,
            bytes: jpeg_640x480(),
            observation: None,
        }
    }

    #[test]
    fn a_delayed_reversed_or_reset_frame_cannot_become_a_calibration_point() {
        let now = 1_000_000_000;
        let posted = seen(41, 90, 5);
        let read = |s: &live::Seen, at| Newest::from_seen(s, 100, at).unwrap();
        assert!(read(&posted, now + 5_000_000).unusable().is_none());
        assert!(read(&posted, now + 5_000_001).unusable().unwrap().contains("stale"));
        assert!(Newest::from_seen(&posted, 100, now - 1).is_err());
        let mut reset = posted.clone();
        reset.source.as_mut().unwrap().received.clock_reset = true;
        let mut reversed = posted.clone();
        reversed.source.as_mut().unwrap().received.order = Order::Reversed;
        let mut unknown = posted.clone();
        unknown.error_ns = None;
        let mut unsigned = posted.clone();
        unsigned.source = None;
        let mut points = Vec::new();
        for refused in [reset, reversed, unknown, unsigned] {
            let frame = read(&refused, now);
            assert!(frame.unusable().is_some());
            assert!(capture(&mut points, &frame, "lens", [0., 0., 1.], [320., 240.]).is_err());
        }
        assert!(points.is_empty());
        assert_eq!(capture(&mut points, &read(&posted, now), "lens", [0., 0., 1.], [320., 240.]), Ok(1));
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
        // 15's inventory holds the camera as the sensing module bound there, in this session
        // only: another session's binding, or a placement with no module, is refused.
        let mut stale = cam.binding.clone();
        stale.session += 1;
        let other = sensing_module(&session, &id(&camera), &stale, &camera).unwrap_err();
        assert!(other.contains("computing inventory (15) holds U-1"), "{other}");
        let none = sensing_module(&session, &id(&empty), &cam.binding, &empty).unwrap_err();
        assert!(none.contains("holds no sensing module"), "{none}");
        let at = cam.mounting.camera.at;
        assert!(at[0].abs() < 1e-12 && at[1].abs() < 1e-12 && (at[2] - 1.0).abs() < 1e-12);
        assert!(cam.mounting.source.contains("as placed in assembly/scene.json"));
        assert!(cam.mounting.source.contains("no pose calibration is recorded"));

        let lens = lens("800, 800", "320, 240", "640×480", "0, 0").expect("the lens");
        assert!(super::lens("800", "320, 240", "640×480", "").unwrap_err().contains("2 numbers"));
        assert!(super::lens("800, 0", "320, 240", "640x480", "").unwrap_err().contains("positive"));

        // A local capture retains the driver's timestamp bound through calibration.
        let posted = observed::from_frame(
            &cam.binding,
            &cam.interface,
            [640, 480],
            7,
            observed::LocalFrame::new(&cam.binding, 970_000_000, Ok(5_000_000)),
            1_000_000_000,
            1_900_000_000_000,
            "open on this computer",
        );
        let frame = Newest::from_observed(&posted, &cam.binding, 1_000_000_000).expect("a frame");
        assert_eq!((frame.size, frame.sequence), ([640, 480], 7));
        assert!(frame.clock().contains("capture time ± 5.0 ms"), "{}", frame.clock());
        assert!(frame.freshness().starts_with("30.0 ms old ± 5.0 ms · at most 100 ms accepted · fresh"));

        let mut points = Vec::new();
        for (base_mm, pixel) in [
            ("0, 0, 0", "320, 240"),
            ("100, 0, 0", "408, 240"),
            ("0, 100, 0", "320, 160"),
        ] {
            capture(
                &mut points,
                &frame,
                REV,
                surveyed(base_mm).expect("a place"),
                super::pixel(pixel).expect("a pixel"),
            )
            .expect("captured");
        }
        let again = capture(&mut points, &frame, REV, [0.1, 0.0, 0.0], [400.0, 240.0]).unwrap_err();
        assert!(again.contains("captured already"), "{again}");
        let outside = capture(&mut points, &frame, REV, [0.2, 0.2, 0.0], [700.0, 10.0]).unwrap_err();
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
        assert!(points_line(&cam, Some(&lens), &points).contains("2: (100.0, 0.0, 0.0) mm seen at (408.0, 240.0) px in frame 7 (30 ms old ± 5 ms) → predicted (400.0, 240.0) px · miss 8.0 px, 10.0 mm at 1.000 m"));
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
        let fresh = Newest::from_seen(&seen(41, 90, 5), 100, 1_000_000_000).expect("a frame");
        assert!(fresh.unusable().is_none(), "{:?}", fresh.unusable());
        assert!(
            fresh.clock().contains("± 5.0 ms")
                && fresh.clock().contains("offset 250.000 ms")
                && fresh.clock().contains("drift within 20.0 ppm"),
            "{}",
            fresh.clock()
        );
        let mut board = Vec::new();
        capture(&mut board, &fresh, REV, [0.0, 0.0, 0.0], [320.0, 240.0]).expect("captured");
        assert_eq!(board[0].bound_ms, Some(5));
        let late = Newest::from_seen(&seen(42, 98, 5), 100, 1_000_000_000).expect("a frame");
        let refused = capture(&mut board, &late, REV, [0.1, 0.0, 0.0], [400.0, 240.0]).unwrap_err();
        assert!(refused.contains("stale: up to 103.0 ms old, past the 100 ms limit"), "{refused}");
        let mut foreign = seen(43, 10, 5);
        foreign.refused = Some("signed by device e_b, not the bound e_a".into());
        let foreign = Newest::from_seen(&foreign, 100, 1_000_000_000).expect("a frame");
        assert!(capture(&mut board, &foreign, REV, [0.1, 0.0, 0.0], [400.0, 240.0]).is_err());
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
            fit: None,
        };
        assert!(carries(&cal, &measured).is_ok());
        bind_in(&mut session, &camera, Profile::UsbCamera, &usb).expect("bound anew");
        let all = Bindings::read(session.bytes_of(PATH)).expect("the record");
        let rebound = head(&session, &all, &id(&camera), &camera).expect("the camera head");
        assert_eq!(rebound.binding.session, 2);
        let ended = carries(&cal, &rebound).unwrap_err();
        assert!(ended.contains("do not carry over"), "{ended}");
    }

    /// Ailuros 16, the second box: a calibration's observations are kept under `evidence/` only
    /// where the session permits, and the selected transform goes to `assembly/scene.json`.
    ///
    /// The camera really stands 10 mm along +X from its 05 mounting frame (1 m over the base,
    /// looking down: base +X is image +u, base +Y is image −v). With fx = fy = 800 px and the
    /// centre at (320, 240), a point (x, y, 0) is seen at u = 320 + 800 (x − 0.01),
    /// v = 240 − 800 y, so the four corners of a 100 mm square are at 312 and 392 px across,
    /// 240 and 160 px down. The fit moves the camera 10 mm; in the placement's own frame (a half
    /// turn about X, which leaves X alone) the transform is 10 mm along X with no turn.
    #[test]
    fn calibration_keeps_evidence_and_selects_the_transform_into_assembly() {
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let [camera] = <[ObjectRef; 1]>::try_from(place(&mut session, 1)).expect("a placement");
        install(&mut session, &camera, "U-1", 1);
        overhead(&mut session, &camera);
        let usb = Candidate::Workspace(LocalCamera {
            name: "USB Camera".into(),
        });
        bind_in(&mut session, &camera, Profile::UsbCamera, &usb).expect("the camera binds");
        let id = slot_of(&camera).to_string();
        let all = Bindings::read(session.bytes_of(PATH)).expect("the record");
        let cam = head(&session, &all, &id, &camera).expect("the camera head");
        assert_eq!(revision_of(session.scene(), &camera), REV);
        assert!(!selected(session.scene(), &camera));

        let lens = lens("800, 800", "320, 240", "640×480", "0, 0").expect("the lens");
        let posted = observed::from_frame(
            &cam.binding,
            &cam.interface,
            [640, 480],
            7,
            observed::LocalFrame::new(&cam.binding, 970_000_000, Ok(5_000_000)),
            1_000_000_000,
            1_900_000_000_000,
            "open on this computer",
        );
        let frame = Newest::from_observed(&posted, &cam.binding, 1_000_000_000).expect("a frame");
        let mut points = Vec::new();
        for (base, pixel) in [
            ([0.0, 0.0, 0.0], [312.0, 240.0]),
            ([0.1, 0.0, 0.0], [392.0, 240.0]),
            ([0.0, 0.1, 0.0], [312.0, 160.0]),
            ([0.1, 0.1, 0.0], [392.0, 160.0]),
        ] {
            capture(&mut points, &frame, REV, base, pixel).expect("captured");
        }
        let sightings: Vec<Sighting> = points.iter().map(|p| p.sighting).collect();
        let fitted = lens_check::fit(&cam.mounting.camera, &lens, &sightings).expect("a fit");
        let [x, y, z] = fitted.camera.at;
        assert!((x - 0.01).abs() < 1e-6 && y.abs() < 1e-6 && (z - 1.0).abs() < 1e-6, "{fitted:?}");
        assert!(fitted.error.worst_px < 1e-3, "{fitted:?}");
        assert!((fitted.moved_m - 0.01).abs() < 1e-6, "{fitted:?}");
        let fit = (fitted.clone(), lens.clone());

        // Retaining nothing, nothing is kept.
        let refused = keep_in(&mut session, &cam, &camera, &lens, &points, Some(&fit)).unwrap_err();
        assert!(refused.contains("retains nothing"), "{refused}");
        let mut all = Bindings::read(session.bytes_of(PATH)).expect("the record");
        all.retain(&id, Retention::Consented).expect("bound");
        super::super::stage(&mut session, &all, "Retain consented samples").expect("staged");
        let path = keep_in(&mut session, &cam, &camera, &lens, &points, Some(&fit)).expect("kept");
        assert_eq!(path, format!("evidence/calibration/{id}/session-1/calibration-1.json"));
        let kept = sensing::Calibration::read(session.bytes_of(&path).expect("staged"))
            .expect("the record reads");
        assert_eq!((kept.unit.as_str(), kept.session, kept.revision.as_str()), ("U-1", 1, REV));
        assert_eq!(kept.points.len(), 4);
        assert!(kept.points.iter().all(|p| p.revision == REV && p.sequence == 7));
        // Against the unmoved mounting frame every point misses by 8 px, 10 mm.
        assert!(kept.points.iter().all(|p| {
            (p.miss_px.expect("a miss") - 8.0).abs() < 1e-9
                && (p.miss_mm.expect("a miss") - 10.0).abs() < 1e-9
        }));
        let at = kept.fitted.expect("the fitted transform").at_m;
        assert!((at[0] - 0.01).abs() < 1e-6, "{at:?}");
        let second = keep_in(&mut session, &cam, &camera, &lens, &points, Some(&fit)).expect("kept");
        assert!(second.ends_with("calibration-2.json"), "{second}");

        // Selecting the transform records it in assembly/scene.json, in the placement's frame.
        let revision = select_in(&mut session, &camera, &fitted.camera).expect("selected");
        assert!(revision.starts_with("U-1 installed from 1 · pose calibration "), "{revision}");
        assert_ne!(revision, REV);
        assert!(selected(session.scene(), &camera));
        let calibration = session.scene().placements[&slot_of(&camera)]
            .installed()
            .and_then(|i| i.calibration)
            .expect("a pose calibration");
        let [cx, cy, cz] = calibration.metres();
        assert!((cx - 0.01).abs() < 1e-6 && cy.abs() < 1e-6 && cz.abs() < 1e-6, "{calibration:?}");
        let [qx, qy, qz, _] = calibration.rotation;
        assert!(qx.abs() < 1e-6 && qy.abs() < 1e-6 && qz.abs() < 1e-6, "{calibration:?}");
        let all = Bindings::read(session.bytes_of(PATH)).expect("the record");
        let moved = head(&session, &all, &id, &camera).expect("the camera head");
        assert!((moved.mounting.camera.at[0] - 0.01).abs() < 1e-6);
        // Points of the earlier revision check nothing about the new one.
        let old = keep_in(&mut session, &moved, &camera, &lens, &points, None).unwrap_err();
        assert!(old.contains("Clear reference points"), "{old}");
    }

    /// Ailuros 16, "Keep lens calibration with its camera and mounting pose with the observed
    /// installation. Check independent reference points after each exchange. Invalidate the
    /// affected transforms on a moved mount or changed lens. Verify the new camera-to-base pose
    /// before supplying spatial observations."
    ///
    /// The camera hangs 1 m above the base origin looking straight down, with an 800 px lens
    /// centred at (320, 240) in 640×480; the fit puts it 10 mm along +X. A base point (x, y, 0)
    /// therefore falls at u = 320 + 800 (x − 0.01), v = 240 − 800 y, worked by hand for each
    /// independent point below; 8 px at 1 m is 10 mm, past the 5 mm limit.
    #[test]
    fn the_lens_stays_with_its_camera_and_a_pose_supplies_nothing_until_verified() {
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let [camera] = <[ObjectRef; 1]>::try_from(place(&mut session, 1)).expect("a placement");
        install(&mut session, &camera, "U-1", 1);
        overhead(&mut session, &camera);
        let usb = Candidate::Workspace(LocalCamera {
            name: "USB Camera".into(),
        });
        bind_in(&mut session, &camera, Profile::UsbCamera, &usb).expect("the camera binds");
        let id = slot_of(&camera).to_string();
        let read = |s: &Session| Bindings::read(s.bytes_of(PATH)).expect("the record");
        let cam = head(&session, &read(&session), &id, &camera).expect("the camera head");
        let none = camera_to_base(session.scene(), &read(&session), &id, &camera).unwrap_err();
        assert!(none.contains("no camera-to-base pose is selected for U-1"), "{none}");

        // Keep lens: kept with the unit, once; the same lens again is no new revision.
        let wider = lens("810, 810", "320, 240", "640×480", "0, 0").expect("another lens");
        let lens = lens("800, 800", "320, 240", "640×480", "0, 0").expect("the lens");
        let fit_refused = lens_kept(&session, "U-1").unwrap_err();
        assert!(fit_refused.contains("no lens is kept with U-1"), "{fit_refused}");
        let (kept, changed) = keep_lens_in(&mut session, &cam, &lens).expect("kept");
        assert_eq!((kept.unit.as_str(), kept.revision, changed), ("U-1", 1, true));
        assert!(!keep_lens_in(&mut session, &cam, &lens).expect("kept again").1);
        assert_eq!(lens_kept(&session, "U-1").expect("a lens"), (1, lens.clone()));

        // Fit to four points and select: recorded beside the mounting frame, unverified.
        let posted = observed::from_frame(
            &cam.binding,
            &cam.interface,
            [640, 480],
            7,
            observed::LocalFrame::new(&cam.binding, 970_000_000, Ok(5_000_000)),
            1_000_000_000,
            1_900_000_000_000,
            "open on this computer",
        );
        let frame = Newest::from_observed(&posted, &cam.binding, 1_000_000_000).expect("a frame");
        let mut fitted_to = Vec::new();
        for (base, pixel) in [
            ([0.0, 0.0, 0.0], [312.0, 240.0]),
            ([0.1, 0.0, 0.0], [392.0, 240.0]),
            ([0.0, 0.1, 0.0], [312.0, 160.0]),
            ([0.1, 0.1, 0.0], [392.0, 160.0]),
        ] {
            capture(&mut fitted_to, &frame, REV, base, pixel).expect("captured");
        }
        let sightings: Vec<Sighting> = fitted_to.iter().map(|p| p.sighting).collect();
        let fitted = lens_check::fit(&cam.mounting.camera, &lens, &sightings).expect("a fit");
        select_in(&mut session, &camera, &fitted.camera).expect("selected");
        select_pose_in(&mut session, &cam, &camera, 1, &fitted.camera).expect("recorded");
        let unverified = camera_to_base(session.scene(), &read(&session), &id, &camera).unwrap_err();
        assert!(unverified.contains("selected and not yet verified"), "{unverified}");
        assert!(unverified.contains("supplies no spatial observation"), "{unverified}");

        // The points it was fitted to check nothing: they are of the revision before it.
        let calibrated = head(&session, &read(&session), &id, &camera).expect("the camera head");
        let again = verify_in(&mut session, &calibrated, &camera, &fitted_to).unwrap_err();
        assert!(again.contains("Clear reference points"), "{again}");

        // Independent points, captured under the new revision; one marked 8 px off is refused.
        let revision = revision_of(session.scene(), &camera);
        assert_ne!(revision, REV);
        let independent = |first: [f64; 2]| {
            let mut points = Vec::new();
            for (base, pixel) in [
                ([0.05, 0.05, 0.0], first),
                ([0.2, 0.0, 0.0], [472.0, 240.0]),
                ([0.0, 0.2, 0.0], [312.0, 80.0]),
                ([-0.1, -0.1, 0.0], [232.0, 320.0]),
            ] {
                capture(&mut points, &frame, &revision, base, pixel).expect("captured");
            }
            points
        };
        let off = verify_in(&mut session, &calibrated, &camera, &independent([360.0, 200.0]))
            .unwrap_err();
        assert!(
            off.contains("Reference point 1 lands 10.0 mm from its surveyed position; the limit \
                          is 5.0 mm"),
            "{off}"
        );
        assert!(read(&session).pose_of(&id).expect("selected").verified.is_none());
        let verified = verify_in(&mut session, &calibrated, &camera, &independent([352.0, 200.0]))
            .expect("verified");
        assert_eq!(verified.points_m.len(), 4);
        assert!(verified.worst_mm < 0.01 && verified.worst_px < 0.01, "{verified:?}");
        assert_eq!(verified.tolerance_mm, VERIFY_TOLERANCE_MM);

        // Saved and reopened, the lens is still the camera's and the pose still supplies.
        let dir = tempfile::tempdir().expect("a scratch directory");
        let path = dir.path().join("Bench.ailuros");
        let outcome = session
            .save_revision(&path, Expectation::absent())
            .expect("the save");
        assert!(matches!(outcome, SaveOutcome::Saved { .. }), "{outcome:?}");
        drop(session);
        let mut archive = Archive::open_path(&path).expect("the archive opens");
        let (mut reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
        drop(archive);
        let all = read(&reopened);
        let pose = camera_to_base(reopened.scene(), &all, &id, &camera).expect("it supplies");
        assert_eq!((pose.unit.as_str(), pose.installed_from, pose.lens_revision), ("U-1", 1, 1));
        assert_eq!(lens_kept(&reopened, "U-1").expect("a lens"), (1, lens.clone()));

        // A moved mount: 20 mm lower than the frame the pose was measured against.
        let slot = slot_of(&camera);
        let from = reopened.scene().placements[&slot].pose;
        let to = Pose::at([0.0, 0.0, 1.02].map(Coordinate::binary)).turned_to([1.0, 0.0, 0.0, 0.0]);
        scene_edit(&mut reopened, vec![DocOp::Move { slot, from, to }]);
        let moved = camera_to_base(reopened.scene(), &read(&reopened), &id, &camera).unwrap_err();
        assert!(moved.contains("moved since the pose was selected"), "{moved}");
        assert!(moved.contains("to (0.0, 0.0, 1020.0) mm"), "{moved}");
        assert!(
            moved.contains("camera-to-base, camera-to-installation, surface mapping, spatial \
                            observations"),
            "{moved}"
        );

        // A changed lens on the same camera: its next revision; the pose fitted with the first
        // no longer holds.
        let cam = head(&reopened, &read(&reopened), &id, &camera).expect("the camera head");
        let (kept, changed) = keep_lens_in(&mut reopened, &cam, &wider).expect("kept");
        assert_eq!((kept.revision, changed), (2, true));
        let changed = camera_to_base(reopened.scene(), &read(&reopened), &id, &camera).unwrap_err();
        assert!(
            changed.contains("the lens of U-1 changed since its pose was selected (revision 1 \
                              then, revision 2 now)"),
            "{changed}"
        );
        assert!(changed.contains("camera intrinsics"), "{changed}");

        // An exchange: U-2 stands there now. The pose was U-1's installation's, and U-1's lens
        // stays with U-1; U-2 inherits neither.
        install(&mut reopened, &camera, "U-2", 6);
        let exchanged =
            camera_to_base(reopened.scene(), &read(&reopened), &id, &camera).unwrap_err();
        assert!(
            exchanged.contains("selected for U-1 installed from 1, and U-2 installed from 6"),
            "{exchanged}"
        );
        assert!(exchanged.contains("lens calibration"), "{exchanged}");
        assert_eq!(lens_kept(&reopened, "U-1").expect("U-1's lens"), (2, wider));
        assert!(lens_kept(&reopened, "U-2").unwrap_err().contains("no lens is kept with U-2"));
    }
}
