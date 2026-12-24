//! Stage 03 on a placement: **Bind device**, **Replay observations** and the live view, with the
//! unit, session, measured age, source and retention of the selected placement shown beside them
//! (`institute/trails/final/ailuros/03-bench.lingua`, the first Rust implementation checkbox).
//!
//! **The device choice is Karma's.** `Bind device` opens the live list of enrolled devices
//! ([`karma::DEVICES`]) and offers each through [`karma::choices`], with the stream its Signal is
//! configured as. Choosing one writes the placement's binding into `bench/devices.json`
//! ([`lince_ailuros::bench`]) under a new session. Nothing is enrolled, issued or enabled here, and
//! a reopened binding is present and inactive.
//!
//! **The unit is the one installed there.** A device is bound to the physical unit Physical units
//! installed at the placement ([`lince_ailuros_project::units`]): the binding names that
//! installation's serial, so `bench/devices.json` and the scene name the same unit. A placement
//! with no unit installed, or one inside a composition, where Physical units installs nothing, is
//! refused with that reason.
//!
//! **A binding names the device profile selected for it** ([`file::Profile`]): `Bind device` here
//! binds under the profile chosen in this view, and Karma Castle adds a device or a USB camera of
//! this computer to an open project's placement under the profile chosen there ([`from_karma`]).
//! A purchased USB camera and the separate RISC-V scalar head are the two to begin with; the two
//! ESP32-S3 profiles are migration cases, whose device is never carried over to the new
//! controller.
//!
//! **Every unit is watched through what Ailuros already has** ([`heads`]): a camera board through
//! the Cell's receiver and the camera feed's viewer, the scalar head through the readings the
//! Cell accepted from its enrolled device, a USB camera through the media adapter's camera,
//! painted into the same viewer. `Observation` shows beside the viewer the source, the units or
//! frame size, the sequence, the time, the freshness and the connection state ([`observed`]),
//! opening with whether it is a live reading, a recorded sample or a generated value.
//!
//! **The Rust firmware workflow names the same identity.** `Firmware identity` reads the
//! enrollment stage 14 staged for the placement's firmware folder, and binding a C3 there is
//! refused for any device but the one that folder enrolled.
//!
//! **The live view is the camera feed's own** ([`crate::driver::camera_feeds::live`]): `Watch live`
//! runs that session for the placement's Signal, with the placement as the sensor occurrence, the
//! bound unit and the session as the installation, and the age of each observation it takes comes
//! back beside the feed. `Stop live view` is its local stop.
//!
//! **The receiver supplies identity and timing** (the second checkbox). Each frame the live view
//! takes carries the enrolled device that signed it and its capture placed on the Cell receiver's
//! clock with its bound ([`engine::ailuros::receiver::Sourced`]); the age and verdict shown are
//! measured on that clock against the placement's expected interface.
//!
//! **A live binding resolves locally.** `Watch live` resolves the binding against this Cell's own
//! enrolment before attaching and every second after ([`lince_ailuros::bench::Binding::resolve`]),
//! and a frame from any other device or key epoch is refused as an observation of the unit.
//!
//! **A consented sample is evidence; the expected interface is design data.** `Keep sample`
//! stages the newest admitted frame and its timing record under `evidence/bench/`, only while the
//! session retains consented samples. The interface the placement expects is kept in
//! `bench/devices.json` beside the binding, and stays when the unit changes.
//!
//! **Every unit's observations may be retained.** `Keep sample` keeps the newest observation of
//! the running session, whichever unit it comes from: a camera board's admitted frame, the scalar
//! head's signed reading or a USB camera's frame at the size the camera opens at, each with its
//! timing record ([`keep_held`]). The operator chooses which: a session retains nothing until
//! `Retain consented samples`, and nothing is kept but what `Keep sample` keeps. `Capture` shows
//! what is being captured and that `Stop capture for all` ends it.
//!
//! **A disconnected rehearsal replays what was kept** ([`offline`]). `Rehearse kept samples`
//! decides the placement's kept samples against its binding now, reading the project alone: no
//! Cell, credential or camera, so it runs the same on a reopened project with no device. Real
//! device access stays separately granted: only `Watch live` reaches a device, through the Cell's
//! enrolment or this computer's camera list, and a rehearsal refuses to run while this view
//! captures.
//!
//! **A replay reaches nothing live.** `Replay observations` reads a recording through a file grant
//! and decides each row against the placement's unit, session and the bench consumer's freshness
//! ([`lince_av::feed::recording::rehearse`]); every row is handed to the replay consumer, whose
//! action type is uninhabited. A replay is never saved and never shown as a measurement.
//!
//! **A placement states what it measures** (Ailuros 16). `Set measure` reads a line such as
//! `temperature °C from counts 0=-40 4095=125` ([`lince_ailuros::bench::Measure::parse`]): the
//! quantity and unit become the placement's expected interface, and the curve after `from`
//! becomes the bound unit's correction, which a rebinding never inherits. A camera placement
//! measures frames; a scalar head's measures counts, temperature, airflow or inertial readings,
//! and a quantity of the other kind is refused by name. Each head's decimal is then observed as
//! that quantity ([`heads`]), and `Keep sample` keeps a reading's raw block — the decimals as
//! sent, the correction curve, the unit and the uncertainty — only where the session's retention
//! authorizes it ([`retained`]).
//!
//! **Calibrate sensor** (Ailuros 16, [`calibrate`]) stands under the live preview: on a camera
//! bound here it takes the placement's mounting frame from the assembly scene, captures reference
//! points from the feed and shows the clock uncertainty, freshness and pose error next to it, with
//! its own local stop.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros::bench::{
    self as file, Binding, Bindings, Candidate, Device, Host, Kind, Profile, Quantity, Retention,
    Stream,
};
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{ObjectKey, ObjectRef};
use lince_ailuros_project::session::Session;
use lince_av::feed::observation;
use lince_av::feed::recording::{self, Rehearsal};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use lince_life::form;
use lince_life::karma::ailuros as karma;
use tokio::sync::mpsc;

use super::{Castle, Shared, caption, describe, row_button};
use crate::driver::camera_feeds::live;

pub(super) mod calibrate;
mod from_karma;
mod hand;
mod heads;
pub(in crate::driver) mod leases;
mod observed;
mod offline;
mod synthetic;

/// The freshness the bench consumer of these observations requires, in milliseconds (03: "a
/// consumer requiring samples at most 100 ms old").
pub(crate) const FRESH_MS: u64 = 100;

/// The most bytes a recording may hold as it is read through its grant.
const MAX_RECORDING: u64 = 8 * 1024 * 1024;

pub(crate) fn end_station(w: &mut World, item: ItemId) {
    hand::invalidate(w, item, "The stationary registration ended. Confirm the assembly and check the new working surface.".into());
}

pub(super) fn detach(w: &mut World, item: ItemId) {
    if let Some(bench) = w.ext::<Bench>() {
        leases::release(w, &bench, |l| l.item == item, false);
    }
    calibrate::desk::leave(w, item);
    hand::revoke(w, item);
}

/// What the views of this window run besides the project: the replays attached to placements,
/// the placement each view asked the picker to replay into, and each view's live session.
#[derive(Default)]
struct Bench {
    replays: std::cell::RefCell<Vec<Replay>>,
    asked: std::cell::RefCell<Vec<(ItemId, ProjectId, String, String)>>,
    live: std::cell::RefCell<Vec<Live>>,
    /// The views mounted in this window, through which Karma Castle reaches the open projects.
    views: std::cell::RefCell<Vec<ItemId>>,
    /// The device profile each view selected for its next `Select device`.
    profiles: std::cell::RefCell<Vec<(ItemId, Profile)>>,
}

/// One recording, or the placement's kept samples, replayed against one placement.
struct Replay {
    project: ProjectId,
    placement: String,
    rehearsal: Rehearsal,
    /// Whether it rehearses the placement's kept samples rather than a granted recording.
    kept: bool,
    /// The timing record of each kept sample, in the order they were decided.
    members: Vec<String>,
    /// The newest accepted kept sample, as the bench shows it.
    shown: Option<observed::Observed>,
}

impl Replay {
    /// What it was read back from, in a builder's words.
    fn read_back_from(&self) -> String {
        if self.kept {
            self.rehearsal.recording.clone()
        } else {
            format!("the recording {}", self.rehearsal.recording)
        }
    }
}

/// One view's live session of one placement under one session.
struct Live {
    viewer: Option<leases::Viewer>,
    item: ItemId,
    project: ProjectId,
    placement: String,
    session: u32,
    stop: mpsc::Sender<()>,
    /// The newest observation a scalar head's or a USB camera's session holds for `Keep sample`.
    held: heads::Slot,
    /// The calibration revision the unit is observed under in this session (Ailuros 16).
    /// Selecting a new transform ends the session, so every observation it takes is of this
    /// revision.
    calibration: String,
}

impl Live {
    /// Whether the camera session is still running: it ends on `Stop live view`, on a refusal by
    /// the Cell or when the device's access changes.
    fn running(&self) -> bool {
        !self.stop.is_closed() && self.viewer.as_ref().is_none_or(leases::Viewer::current)
    }
}

fn bench(w: &mut World) -> Rc<Bench> {
    if let Some(bench) = w.ext::<Bench>() {
        return bench;
    }
    let bench = Rc::new(Bench::default());
    w.set_ext(bench.clone());
    bench
}

/// The selected placement, as `bench/devices.json` names it, or why the selection is not one.
///
/// A placement inside a composition is named with its occurrence path, so two occurrences of one
/// placement are two places a unit can stand.
pub(super) fn placement(shared: &Shared) -> Result<(String, ObjectRef), String> {
    let Some(object) = shared.selected() else {
        return Err(
            "Select the placement the unit stands in. A device is bound to a placement, not to a \
             design."
                .into(),
        );
    };
    let ObjectKey::Placement(slot) = &object.key else {
        return Err(format!(
            "{} is a {}, not a placement. Select the placement the unit stands in.",
            describe(&object),
            object.key.kind()
        ));
    };
    if shared.session.borrow().resolve(&object).is_err() {
        return Err(format!(
            "{} is not placed in this revision of the project, so nothing can stand in it.",
            describe(&object)
        ));
    }
    Ok((id_of(&object, slot), object))
}

/// A placement's name in `bench/devices.json`: its slot, behind its occurrence path inside a
/// composition.
fn id_of(object: &ObjectRef, slot: &lince_scene::ids::SlotId) -> String {
    if object.occurrence.is_empty() {
        slot.to_string()
    } else {
        format!("{}/{slot}", object.occurrence_path())
    }
}

/// The serial of the physical unit installed now at placement `object`, as Physical units recorded
/// it in the scene, or why no unit stands there to bind.
fn installed_unit(session: &Session, object: &ObjectRef) -> Result<String, String> {
    let ObjectKey::Placement(slot) = &object.key else {
        return Err(format!("{} is not a placement", describe(object)));
    };
    if !object.occurrence.is_empty() {
        return Err(format!(
            "{} is inside {}; Physical units installs a unit at a placement of the design \
             itself, so no serial stands here to bind",
            describe(object),
            object.occurrence_path()
        ));
    }
    let placed = session.scene().placements.get(slot).ok_or_else(|| {
        format!("{} is not placed in this revision of the project", describe(object))
    })?;
    if session.service_phase(*slot).map_err(|e| e.to_string())?
        .is_some_and(|phase| !phase.in_service())
    {
        return Err("Out of service. Finish the exchange in Physical units first.".to_owned());
    }
    placed
        .installed()
        .map(|installation| (*installation.unit).to_owned())
        .ok_or_else(|| {
            format!(
                "no physical unit is installed at {}. Install its serial in Physical units \
                 first: a device is bound to the unit standing there",
                describe(object)
            )
        })
}

/// The project's bound placements, read from the staged `bench/devices.json`.
fn bindings(shared: &Shared) -> Result<Bindings, String> {
    Bindings::read(shared.session.borrow().bytes_of(file::PATH))
}

/// Writes `bench/devices.json` through `Edit::Source` (the `bench-devices` family), previewed and
/// applied like every edit, so the next saved revision carries it and Undo and Redo take the
/// binding back and forth. The same bytes again change nothing.
pub(super) fn stage(session: &mut Session, bindings: &Bindings, what: &str) -> Result<(), String> {
    let bytes = bindings.bytes()?;
    if session.bytes_of(file::PATH) == Some(bytes.as_slice()) {
        return Ok(());
    }
    let edit = lince_ailuros_project::session::Edit::Source {
        path: file::PATH.to_owned(),
        bytes,
    };
    let preview = session
        .preview(&edit)
        .map_err(|e| super::refusal(what, &e))?;
    if let Some(conflict) = preview.conflicts.first() {
        return Err(format!("{what} was not applied: {conflict}"));
    }
    session
        .apply(preview)
        .map_err(|e| super::refusal(what, &e))?;
    Ok(())
}

/// Stages `bindings` in the project of `shared`, and lists the staged member in Project contents.
fn restage(shared: &Shared, bindings: &Bindings, what: &str) -> Result<(), String> {
    stage(&mut shared.session.borrow_mut(), bindings, what)?;
    *shared.work.contents.borrow_mut() = super::project::staged_contents(&shared.session.borrow());
    Ok(())
}

/// The device a Karma choice names, with the stream its Signal is configured as.
fn device_of(choice: &karma::Choice) -> Candidate {
    Candidate::Karma(Device {
        uid: choice.uid.clone(),
        name: choice.name.clone(),
        signal: choice.signal.clone(),
        stream: choice
            .stream
            .clone()
            .map(|(value_type, upstream)| Stream {
                value_type,
                upstream,
            }),
    })
}

/// Binds `candidate`, selected as a unit of `profile`, to the unit installed at placement
/// `object` of `session` under a new session number and stages the project's
/// `bench/devices.json`: the whole of what choosing a device does to the project.
fn bind_in(
    session: &mut Session,
    object: &ObjectRef,
    profile: Profile,
    candidate: &Candidate,
) -> Result<Binding, String> {
    let ObjectKey::Placement(slot) = &object.key else {
        return Err(format!("{} is not a placement", describe(object)));
    };
    let id = id_of(object, slot);
    let unit = installed_unit(session, object)?;
    let device = match candidate {
        Candidate::Karma(k) => Some(k.uid.as_str()),
        Candidate::Workspace(_) => None,
    };
    lince_ailuros_project::ledger::transfer::may_bind(session, &unit, device)?;
    // The C3's Rust firmware workflow enrolled one identity for this placement: the bound unit
    // is that identity, so its readings are the ones the firmware signs.
    if profile == Profile::Esp32C3
        && let Candidate::Karma(device) = candidate
        && let Some((path, enrolled)) = enrolled_here(session, &id)?
        && enrolled.device_uid != device.uid
    {
        return Err(format!(
            "{path} enrolled device {} for {} through the Rust firmware workflow, and {} is \
             device {}. Add the enrolled device, or enroll this unit from the exported folder \
             first",
            enrolled.device_uid,
            describe(object),
            device.name,
            device.uid
        ));
    }
    let mut all = Bindings::read(session.bytes_of(file::PATH))?;
    let bound = all
        .bind_at(&id, profile, candidate, &unit, session.installation_key(*slot))?
        .clone();
    stage(session, &all, "Bind device")?;
    Ok(bound)
}

/// What a new binding of `placement` ends, in every view: the previous session's live view and
/// its replay. Lists the staged member in Project contents and moves every view's labels.
fn bound_anew(w: &mut World, shared: &Shared, placement: &str) {
    *shared.work.contents.borrow_mut() = super::project::staged_contents(&shared.session.borrow());
    end_observations(w, shared, placement);
}

/// Powering down a placement also ends its active observations in every view.
pub(super) fn end_observations(w: &mut World, shared: &Shared, placement: &str) {
    let bench = bench(w);
    stop_placement(w, &shared.project, placement);
    bench
        .replays
        .borrow_mut()
        .retain(|r| !(r.project == shared.project && r.placement == placement));
    shared.changed(w);
}

/// What a person is told once `binding` stands at `object` in place of a unit of `previous`.
fn bound_words(binding: &Binding, object: &ObjectRef, previous: Option<Profile>) -> String {
    format!(
        "Bound {} ({}) to {} as session {}. The binding is present and inactive: nothing was \
         enabled, and observations of any earlier session are refused from now on.{}",
        binding.unit,
        binding.source_line(),
        describe(object),
        binding.session,
        previous
            .and_then(|from| Profile::left_behind(from, binding.profile))
            .map(|note| format!(" {note}."))
            .unwrap_or_default()
    )
}

/// The selected placement and its binding, for a label: `Err` says what to show instead.
fn current(shared: &Shared) -> Result<(String, ObjectRef, Binding), String> {
    let (id, object) = placement(shared)?;
    let all = bindings(shared)?;
    match all.of(&id) {
        Some(binding) => {
            check_unit(&shared.session.borrow(), &object, binding)?;
            Ok((id, object, binding.clone()))
        }
        None => Err(format!("none · no unit is bound to {}", describe(&object))),
    }
}

fn check_unit(session: &Session, object: &ObjectRef, binding: &Binding) -> Result<(), String> {
    let serial = installed_unit(session, object)?;
    lince_ailuros_project::ledger::transfer::may_bind(session, &serial, binding.device.as_deref())?;
    if serial != binding.unit {
        return Err(format!(
            "The binding belongs to {}. Bind the installed unit {serial} before watching live.",
            binding.unit
        ));
    }
    if let ObjectKey::Placement(slot) = &object.key
        && binding.installation != session.installation_key(*slot)
    {
        return Err(format!(
            "Unit {serial} was refitted. Bind it again to start a new observation session."
        ));
    }
    Ok(())
}

/// The live session this view runs for `placement` under `session`, if it is still running.
/// How this view's live session of `placement` under `session` stands, in the words `Bound unit`
/// shows: watching; ended without Stop live view (by a refusal, a lost device or a change of
/// access), with the reason the session reported last (`reason`, the live view's status); or
/// present and inactive when this view never watched it or stopped it.
fn live_state(
    bench: &Bench,
    item: ItemId,
    project: &ProjectId,
    placement: &str,
    session: u32,
    reason: Option<&str>,
) -> String {
    let mine = bench.live.borrow().iter().rev().find_map(|l| {
        let same = l.item == item
            && &l.project == project
            && l.placement == placement
            && l.session == session;
        same.then(|| l.running())
    });
    match mine {
        Some(true) => "watching live in this view".to_owned(),
        Some(false) => {
            let reason = reason
                .map(|r| r.trim().trim_end_matches('.'))
                .filter(|r| !r.is_empty())
                .unwrap_or("no reason was reported");
            format!(
                "the live session ended: {reason}. Press Watch live to attach again once the \
                 device is reachable; the binding is kept"
            )
        }
        None => "present and inactive · binding and reopening enable nothing".to_owned(),
    }
}

/// A passive read of this view's existing observation. A saved binding, a
/// replay or another view's recording cannot serve as a new live interval.
pub(super) fn acceptance_input(
    w: &World,
    item: ItemId,
    project: &ProjectId,
    binding: &lince_ailuros_project::bench_devices::Binding,
    calibration: &str,
) -> Result<leases::Instrument, String> {
    let active = w.ext::<Bench>().and_then(|bench| {
        let sessions = bench.live.borrow();
        let live = sessions.iter().find(|l| {
            l.item == item && &l.project == project && l.placement == binding.placement
                && l.session == binding.session && l.calibration == calibration && l.running()
        })?;
        let viewer = live.viewer.as_ref().filter(|v| v.unit() == binding.unit)?;
        Some(viewer.instrument(w))
    });
    let source = active.ok_or_else(|| format!(
        "Measurement device {} is offline or inactive in this view. Connect it and use Watch live.", binding.unit
    ))??;
    if binding.retention != lince_ailuros_project::bench_devices::Retention::Consented {
        return Err("Choose Retain consented samples before recording a physical trace.".into());
    }
    Ok(source)
}

fn watching(
    bench: &Bench,
    item: ItemId,
    project: &ProjectId,
    placement: &str,
    session: u32,
) -> bool {
    bench.live.borrow().iter().any(|l| {
        l.item == item
            && &l.project == project
            && l.placement == placement
            && l.session == session
            && l.running()
    })
}

/// Ends every live session of `placement`, in any view: a rebinding starts a new session, and the
/// old one's frames no longer belong to the placement.
fn stop_placement(w: &mut World, project: &ProjectId, placement: &str) {
    let bench = bench(w);
    leases::release(w, &bench, |l| &l.project == project && l.placement == placement, false);
}

/// The stage 03 controls and answers, mounted in the Inspector group.
pub(crate) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    caption(w, section, "Bench devices");
    // Karma Castle reaches the open projects through the views mounted here.
    from_karma::register(w);
    {
        let bench = bench(w);
        let mut views = bench.views.borrow_mut();
        if !views.contains(&view.item) {
            views.push(view.item);
        }
    }
    let row = look::wrap_row(w, section);
    for profile in Profile::ALL {
        let v = view.clone();
        look::button(w, row, profile.name(), move |w| {
            {
                let bench = bench(w);
                let mut chosen = bench.profiles.borrow_mut();
                chosen.retain(|(item, _)| *item != v.item);
                chosen.push((v.item, profile));
            }
            if let Some(shared) = v.shared(w) {
                shared.changed(w);
            }
            v.say(
                w,
                format!(
                    "Device profile: {}. Select device binds the chosen unit under it.",
                    profile.line()
                ),
            );
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Device profile", move |w| {
            if let Some(shared) = v.shared(w) {
                let _ = w.get(shared.turn);
            }
            match chosen_profile(&bench(w), v.item) {
                Some(profile) => Arc::from(profile.line()),
                None => Arc::from(
                    "none chosen · choose the profile of the unit before selecting its device",
                ),
            }
        });
    }
    let row = look::wrap_row(w, section);
    {
        let v = view.clone();
        look::button(w, row, "Bind device", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let object = match placement(&shared) {
                Ok((_, object)) => object,
                Err(why) => return v.say(w, why),
            };
            // The existing Karma list of enrolled devices, read while this view is open. Nothing
            // here enrolls, issues or enables anything.
            let sub = match v.devices.get() {
                Some(sub) => {
                    form::close_rows(w, sub);
                    sub
                }
                None => {
                    let sub = w.own_sub();
                    v.devices.set(Some(sub));
                    sub
                }
            };
            form::open_rows(w, v.item, sub, karma::DEVICES, "");
            shared.changed(w);
            v.say(
                w,
                format!(
                    "Choose the unit standing in {} from Karma's enrolled devices below. Binding \
                     starts a new session and enables nothing.",
                    describe(&object)
                ),
            );
        });
    }
    {
        // A sensor placement needs no live device, firmware or lamp timer.
        let v = view.clone();
        look::button(w, row, "Place sensor", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let placed = super::placements::place_in(
                &mut shared.session.borrow_mut(), &shared.project, None, "Sensor head", 1,
            );
            match placed {
                Ok((_, mut placements)) => {
                    *shared.work.contents.borrow_mut() =
                        super::project::staged_contents(&shared.session.borrow());
                    shared.select(w, placements.pop());
                    v.say(w, "Sensor placement selected. No unit or device is bound.");
                }
                Err(why) => v.say(w, why),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Attach synthetic recording", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let Some(object) = shared.selected() else {
                return v.say(w, "Select an empty placement for the recording.");
            };
            let result = synthetic::attach(&mut shared.session.borrow_mut(), &object);
            match result {
                Ok(rehearsal) => {
                    *shared.work.contents.borrow_mut() =
                        super::project::staged_contents(&shared.session.borrow());
                    shared.changed(w);
                    v.say(w, synthetic::summary(&rehearsal));
                }
                Err(why) => v.say(w, why),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Replay observations", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (id, object) = match placement(&shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, why),
            };
            if let Some(rehearsal) = synthetic::selected(&shared) {
                return v.say(w, synthetic::summary(&rehearsal));
            }
            match bindings(&shared) {
                Ok(all) if all.of(&id).is_some() => {}
                Ok(_) => {
                    return v.say(
                        w,
                        format!(
                            "Bind a device to {} first: a replay is decided against the unit \
                             and session bound there.",
                            describe(&object)
                        ),
                    );
                }
                Err(why) => return v.say(w, why),
            }
            let bench = bench(w);
            {
                let mut asked = bench.asked.borrow_mut();
                asked.retain(|(item, ..)| *item != v.item);
                asked.push((v.item, shared.project.clone(), id, describe(&object)));
            }
            super::pick(w, v.item, super::Ask::Replay);
        });
    }
    let panel: Option<Rc<live::Panel>> = None;
    let panel = Rc::new(std::cell::RefCell::new(panel));
    // The newest observation a scalar head's or a USB camera's session posts beside the viewer.
    let observation = w.signal(None::<observed::Observed>);
    {
        let v = view.clone();
        let panel = panel.clone();
        look::button(w, row, "Watch live", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (id, object) = match placement(&shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, why),
            };
            let binding = match bindings(&shared).map(|all| all.of(&id).cloned()) {
                Ok(Some(binding)) => binding,
                Ok(None) => {
                    return v.say(
                        w,
                        format!("Bind a camera to {} before watching it.", describe(&object)),
                    );
                }
                Err(why) => return v.say(w, why),
            };
            if let Err(why) = check_unit(&shared.session.borrow(), &object, &binding) {
                return v.say(w, why);
            }
            let bench = bench(w);
            if bench
                .live
                .borrow()
                .iter()
                .any(|l| l.item == v.item && l.running())
            {
                return v.say(
                    w,
                    "This view is already watching a camera. Press Stop live view first.",
                );
            }
            let Some(shown) = panel.borrow().clone() else {
                return v.say(w, "The live preview could not be drawn in this view.");
            };
            let Some(interface) = bindings(&shared)
                .ok()
                .and_then(|all| all.interface(&id).cloned())
            else {
                return v.say(
                    w,
                    format!("{} states no interface it expects.", describe(&object)),
                );
            };
            if let Err(why)=super::system::allows_observation(&shared.session.borrow(), &id,
                &binding.unit,binding.device.as_deref(),interface.measure().quantity.name()) {
                return v.say(w,why);
            }
            // Each unit through what Ailuros already has: a camera board through the Cell's
            // receiver, a scalar head through its accepted readings, a USB camera through the
            // media adapter's camera.
            leases::release(w, &bench, |l| l.item == v.item, false);
            hand::revoke(w, v.item);
            let calibration = calibrate::revision_of(shared.session.borrow().scene(), &object);
            let running = bench.live.borrow().iter().find_map(|l| {
                let viewer = l.viewer.as_ref()?;
                (l.running() && l.project == shared.project && l.placement == id
                    && l.session == binding.session && l.calibration == calibration
                    && viewer.matches(&object, &binding, &interface))
                    .then(|| (viewer.source.clone(), l.held.clone(), l.stop.clone()))
            });
            let (source, held, existing) = if let Some((source, held, stop)) = running {
                (source, held, Some(stop))
            } else {
                let sensor = observation::SensorRef::occurrence(&describe(&object)).with_unit(&binding.unit);
                let source = match leases::Source::open(sensor) {
                    Ok(s) => s,
                    Err(why) => return v.say(w, why),
                };
                (source, heads::Slot::default(), None)
            };
            let viewer = match leases::Viewer::join(
                source.clone(), object.clone(), binding.clone(), interface.clone(), shown.clone(), observation,
            ) {
                Ok(viewer) => viewer,
                Err(why) => return v.say(w, why),
            };
            let started = if let Some(stop) = existing {
                w.set(shown.status, Arc::from("Sharing the active capture · waiting for the next observation"));
                Ok(stop)
            } else {
                let worker = source.worker(w);
                match (binding.host(), binding.kind) {
                (Host::Controller, Kind::Camera) => {
                    let target = live::Target {
                        occurrence: describe(&object),
                        installation: recording::installation(&id, binding.session),
                        bound: live::Bound {
                            binding: binding.clone(),
                            content_type: interface.content_type.clone(),
                            limit_ns: interface.max_age_ms.saturating_mul(1_000_000),
                            calibration: calibration.clone(),
                        },
                    };
                    live::start(w, &shown, target, worker)
                }
                (Host::Controller, Kind::Scalar) => {
                    // A head's observations are taken as a camera board's are: the placement as
                    // the occurrence, the placement under its session as the installation.
                    let at = observed::Occurrence {
                        occurrence: describe(&object),
                        installation: recording::installation(&id, binding.session),
                        calibration: calibration.clone(),
                    };
                    // Six inertial axes arrive on the device's stream; every other quantity
                    // as a signed reading.
                    if interface.measure().quantity == Quantity::Inertial {
                        heads::inertial(
                            w,
                            worker,
                            &shown,
                            observation,
                            held.clone(),
                            binding.clone(),
                            interface.clone(),
                            at,
                        )
                    } else {
                        heads::readings(
                            w,
                            worker,
                            &shown,
                            observation,
                            held.clone(),
                            binding.clone(),
                            interface.clone(),
                            at,
                        )
                    }
                }
                (Host::Workspace, _) => {
                    // Frames are numbered on past the session's kept samples.
                    let first = newest_kept(&shared.session.borrow(), &id, binding.session)
                        .map_or(0, |(_, kept, _)| kept.sequence.saturating_add(1));
                    heads::usb(
                        w,
                        worker,
                        v.item,
                        &shown,
                        observation,
                        heads::Numbered {
                            slot: held.clone(),
                            first,
                        },
                        binding.clone(),
                        interface.clone(),
                        source.hands.clone(),
                    )
                }
                }
            };
            match started {
                Ok(stop) => {
                    bench.live.borrow_mut().push(Live {
                        viewer: Some(viewer),
                        item: v.item,
                        project: shared.project.clone(),
                        placement: id,
                        session: binding.session,
                        stop,
                        held,
                        calibration,
                    });
                    shared.changed(w);
                    v.say(
                        w,
                        format!(
                            "Watching {} live at {}, session {}, as a {}. {} Stop live view releases this viewer. Stop capture for all ends the source.",
                            binding.unit,
                            describe(&object),
                            binding.session,
                            binding.profile.name(),
                            match binding.host() {
                                Host::Controller => {
                                    "The binding is resolved against this Cell's enrolment first; \
                                     observations arrive only while the Cell's receiver and the \
                                     device's own access allow."
                                }
                                Host::Workspace => {
                                    "The camera is opened on this computer through its camera \
                                     list, which refuses where physical cameras are not allowed."
                                }
                            }
                        ),
                    );
                }
                Err(why) => v.say(w, format!("The live view did not start: {why}")),
            }
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Stop live view", move |w| {
            let bench = bench(w);
            let stopped = leases::release(w, &bench, |l| l.item == v.item, false);
            if let Some(shared) = v.shared(w) {
                shared.changed(w);
            }
            v.say(
                w,
                if stopped > 0 {
                    "Stopped this live view. Capture ends when its last viewer leaves."
                } else {
                    "This view is not watching a camera."
                },
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Stop capture for all", move |w| {
            let stopped = leases::stop_source(w, v.item);
            if let Some(shared) = v.shared(w) { shared.changed(w); }
            v.say(w, format!("Released {stopped} live views and their input grants."));
        });
    }
    {
        let (v, p) = (view.clone(), panel.clone());
        look::button(w, row, "Keep sample", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let shown = p.borrow().clone();
            let seen = shown.and_then(|shown| w.peek(shown.seen)).flatten();
            let said = keep(w, &v, &shared, seen);
            v.say(w, said);
        });
    }
    {
        let (v, p) = (view.clone(), panel.clone());
        look::button(w, row, "Rehearse kept samples", move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (id, object) = match placement(&shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, why),
            };
            let bench = bench(w);
            if bench.live.borrow().iter().any(|l| l.item == v.item && l.running()) {
                return v.say(
                    w,
                    "Stop live view first: a rehearsal runs disconnected, and capture is the live \
                     view's alone.",
                );
            }
            let found = offline::rehearse(&shared.session.borrow(), &id, &describe(&object));
            let rehearsed = match found {
                Ok(rehearsed) => rehearsed,
                Err(why) => return v.say(w, why),
            };
            let r = &rehearsed.rehearsal;
            let said = format!(
                "Rehearsed {} kept sample(s) of {} offline against unit {} in session {}: {} \
                 accepted · {} live consumer(s) reached · {} device action(s) · {} Karma \
                 grant(s) used. No Cell, credential or camera was used; Watch live alone reaches \
                 the unit.",
                r.decisions.len(),
                describe(&object),
                r.bound.unit,
                r.bound.session,
                r.accepted(),
                r.consumers_reached,
                r.device_actions,
                r.karma_grants
            );
            // The viewer shows the newest accepted kept frame, marked as a rehearsal.
            if let Some(shown) = p.borrow().clone() {
                if let Some((size, rgba)) = rehearsed.latest().and_then(offline::picture) {
                    w.set_image_pixels(shown.key, size, rgba.into());
                }
                w.set(
                    shown.status,
                    Arc::from(format!(
                        "Rehearsal · recorded samples, not live · {} of {} accepted · nothing is \
                         captured",
                        r.accepted(),
                        r.decisions.len()
                    )),
                );
            }
            {
                let mut replays = bench.replays.borrow_mut();
                replays.retain(|r| !(r.project == shared.project && r.placement == id));
                replays.push(Replay {
                    project: shared.project.clone(),
                    placement: id,
                    members: rehearsed.kept.iter().map(|k| k.path.clone()).collect(),
                    rehearsal: rehearsed.rehearsal,
                    kept: true,
                    shown: rehearsed.shown,
                });
            }
            shared.changed(w);
            v.say(w, said);
        });
    }
    for (label, choice) in [
        ("Retain consented samples", Retention::Consented),
        ("Retain nothing", Retention::Nothing),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project first.");
            };
            let (id, object) = match placement(&shared) {
                Ok(found) => found,
                Err(why) => return v.say(w, why),
            };
            let mut all = match bindings(&shared) {
                Ok(all) => all,
                Err(why) => return v.say(w, why),
            };
            let session = match all.retain(&id, choice) {
                Ok(binding) => binding.session,
                Err(why) => return v.say(w, why),
            };
            if let Err(why) = restage(&shared, &all, label) {
                return v.say(w, why);
            }
            shared.changed(w);
            v.say(
                w,
                format!(
                    "{} for session {session} of {}: {}",
                    label,
                    describe(&object),
                    choice.describe()
                ),
            );
        });
    }
    measure_control(w, section, view);
    devices_list(w, section, view);
    answers(w, section, view, &panel, observation);
    *panel.borrow_mut() = live::panel(w, section).map(Rc::new);
    // Calibrate sensor (16) stands right under the preview, next to the feed.
    calibrate::controls(w, section, view, &panel, observation);
    // Closing one panel releases its view. The last subscriber stops the producer.
    let item = view.item;
    w.on_cleanup(move |w| {
        if let Some(bench) = w.ext::<Bench>() {
            leases::release(w, &bench, |l| l.item == item, false);
            bench.asked.borrow_mut().retain(|(asked, ..)| *asked != item);
            bench.views.borrow_mut().retain(|view| *view != item);
            bench.profiles.borrow_mut().retain(|(view, _)| *view != item);
        }
    });
}

/// `Set measure` (Ailuros 16): states what the selected placement measures and, after `from`, the
/// bound unit's correction curve, from the line typed beside it ([`Bindings::measure`]). A live
/// session of the placement ends, since it reads its decimals as the measure it started with.
fn measure_control(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    let field = look::input(
        w,
        row,
        lince_content::style::LayoutStyle::default().w(lince_content::style::Sizing::Fill(1.)),
        "Measures: frames · counts · temperature °C · airflow L/min · inertial · … from counts \
         0=-40 4095=125",
        "",
        160,
    );
    let v = view.clone();
    look::button(w, row, "Set measure", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open or start a project first.");
        };
        let (id, object) = match placement(&shared) {
            Ok(found) => found,
            Err(why) => return v.say(w, why),
        };
        let line = look::field_text(w, field);
        let said = match set_measure(&shared, &id, &line) {
            Ok(said) => said,
            Err(why) => return v.say(w, format!("The measure was not set: {why}")),
        };
        stop_placement(w, &shared.project, &id);
        shared.changed(w);
        v.say(
            w,
            format!(
                "{} {said}. Its live view, if any, ended: Watch live again to observe it.",
                describe(&object)
            ),
        );
    });
}

/// States what `placement` measures from `line` and stages `bench/devices.json`, answering what
/// was stated.
fn set_measure(shared: &Shared, placement: &str, line: &str) -> Result<String, String> {
    let mut all = bindings(shared)?;
    let (measure, correction) = all.measure(placement, line)?;
    restage(shared, &all, "Set measure")?;
    Ok(format!(
        "measures {}{}",
        measure.line(),
        correction.map_or_else(String::new, |c| format!(
            ", its unit sending {} corrected through {} points",
            c.sent,
            c.curve.len()
        ))
    ))
}

/// The raw block of a head's reading — the decimals as sent, the correction curve applied, the
/// unit they came in and their standard uncertainty — kept only where `binding`'s session
/// retention authorizes it (`lince_av::feed::observation::preserve`); otherwise withheld, with
/// the retention's own words as the reason.
fn retained(
    binding: &Binding,
    measured: &file::Measured,
) -> Result<file::Raw, observation::Withheld> {
    let raw = measured.raw();
    let retention = match binding.retention {
        Retention::Consented => observation::Retention::authorized(binding.retention.describe()),
        Retention::Nothing => observation::Retention::refused(binding.retention.describe()),
    };
    let kept = observation::preserve(
        observation::Raw {
            samples: raw.samples,
            correction: raw.correction.iter().map(|[sent, value]| (*sent, *value)).collect(),
            unit: raw.unit,
            uncertainty: raw.uncertainty,
        },
        &retention,
    )?;
    Ok(file::Raw {
        samples: kept.samples,
        correction: kept
            .correction
            .into_iter()
            .map(|(sent, value)| [sent, value])
            .collect(),
        unit: kept.unit,
        uncertainty: kept.uncertainty,
    })
}

/// The device profile view `item` chose, if any.
fn chosen_profile(bench: &Bench, item: ItemId) -> Option<Profile> {
    bench
        .profiles
        .borrow()
        .iter()
        .find_map(|(view, profile)| (*view == item).then_some(*profile))
}

/// The enrolled devices, once `Bind device` has opened the list; choosing one binds it.
fn devices_list(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    caption(w, section, "Enrolled devices");
    let host = look::column(w, section, 2.);
    let keys = view.clone();
    let built = view.clone();
    look::keyed(
        w,
        host,
        move |w| {
            // `Bind device` moves the turn when it opens the list, so the list follows it.
            if let Some(shared) = keys.shared(w) {
                let _ = w.get(shared.turn);
            }
            let Some(sub) = keys.devices.get() else {
                return Vec::new();
            };
            if let Some(why) = form::rows_refusal(w, sub) {
                return vec![format!("!Karma refused the device list: {}", form::plain(&why))];
            }
            let rows = form::rows(w, sub);
            karma::choices(&rows)
                .into_iter()
                .filter_map(|choice| {
                    let row = rows.iter().find(|r| r.id == choice.record)?;
                    Some(format!("{}\u{1f}{}", choice.record, choice.line(row)))
                })
                .collect()
        },
        move |w, parent, key| {
            let Some((record, line)) = key.split_once('\u{1f}') else {
                let shown = key.strip_prefix('!').unwrap_or(key.as_str());
                return look::paragraph(w, parent, look::SMALL, look::WARNING, shown);
            };
            let Ok(record) = record.parse::<u64>() else {
                return look::paragraph(w, parent, look::SMALL, look::WARNING, line);
            };
            let v = built.clone();
            row_button(w, parent, "Select device", line, move |w| choose(w, &v, record))
        },
    );
}

/// Keeps the newest observation of the selected placement's running session as evidence of it:
/// `seen`, the camera board's newest frame, or what a scalar head's or a USB camera's session
/// holds. The observation and its timing record are staged as immutable evidence members.
fn keep(w: &mut World, view: &Castle, shared: &Shared, seen: Option<live::Seen>) -> String {
    let (id, object, binding) = match current(shared) {
        Ok(found) => found,
        Err(why) => return format!("No sample was kept: {why}"),
    };
    let bench = bench(w);
    if !watching(&bench, view.item, &shared.project, &id, binding.session) {
        return format!(
            "Watch {} live first: only an observation of the running session is kept.",
            describe(&object)
        );
    }
    if binding.retention != Retention::Consented {
        return "Nothing was kept. Choose Retain consented samples first.".into();
    }
    let Some(_record) = bench.live.borrow().iter()
        .find(|l| l.item == view.item && l.running())
        .and_then(|l| l.viewer.as_ref()?.record()) else {
        return "Nothing was kept. Recording access has ended.".into();
    };
    // The calibration revision the running session observes the unit under.
    let calibration = bench
        .live
        .borrow()
        .iter()
        .find(|l| l.item == view.item && l.running())
        .map(|l| l.calibration.clone());
    if (binding.host(), binding.kind) != (Host::Controller, Kind::Camera) {
        let held = bench
            .live
            .borrow()
            .iter()
            .find(|l| l.item == view.item && l.running())
            .and_then(|l| l.held.lock().ok().and_then(|h| h.clone()));
        let Some(held) = held else {
            return "No observation has arrived yet, so nothing was kept.".into();
        };
        let kept = keep_held(
            &mut shared.session.borrow_mut(),
            &id,
            &held,
            calibration.as_deref(),
        );
        return match kept {
            Ok((sequence, path)) => {
                *shared.work.contents.borrow_mut() =
                    super::project::staged_contents(&shared.session.borrow());
                shared.changed(w);
                format!(
                    "Kept sequence {sequence} of {} (session {}) as evidence: {path} and its \
                     timing record. They are saved with the next revision and never change after.",
                    binding.unit, binding.session
                )
            }
            Err(why) => format!("Nothing was kept: {why}"),
        };
    }
    let Some(seen) = seen else {
        return "No frame has arrived yet, so nothing was kept.".into();
    };
    if let Some(why) = &seen.refused {
        return format!("Sequence {} was not kept: {why}.", seen.sequence);
    }
    let Some(source) = &seen.source else {
        return format!(
            "Sequence {} was not kept: the receiver states no device for it.",
            seen.sequence
        );
    };
    let t = source.received.timing;
    let sample = file::Sample {
        signer: Some((source.device.as_str(), source.key_epoch)),
        sequence: seen.sequence,
        captured_at_ms: seen.captured_at_ms,
        content_type: &seen.content_type,
        bytes: &seen.bytes,
        timing: Some(file::Timing {
            device_ns: t.device_ns,
            monotonic_ns: t.monotonic_ns,
            offset_ns: t.offset_ns,
            drift_ppm: t.drift_ppm,
            error_ns: t.error_ns,
        }),
        age_ns: seen.age_ns,
        verdict: &seen.verdict,
        // The revision the frame itself was observed under, as the session took it.
        calibration: seen
            .observation
            .as_ref()
            .map(|o| o.calibration.as_str())
            .or(calibration.as_deref()),
        raw: None,
    };
    let members = match bindings(shared).and_then(|all| all.evidence(&id, &sample)) {
        Ok(members) => members,
        Err(why) => return format!("Sequence {} was not kept: {why}", seen.sequence),
    };
    let staged = keep_in(&mut shared.session.borrow_mut(), &members);
    if let Err(why) = staged {
        return format!("Sequence {} was not kept: {why}", seen.sequence);
    }
    *shared.work.contents.borrow_mut() = super::project::staged_contents(&shared.session.borrow());
    shared.changed(w);
    format!(
        "Kept sequence {} of {} (session {}) as evidence: {} and its timing record. They are \
         saved with the next revision and never change after.",
        seen.sequence,
        binding.unit,
        binding.session,
        members[0].0
    )
}

/// Keeps `held`, what a scalar head's or a USB camera's session holds for `placement`, as
/// evidence in `session`: the reading as its decimal text, signed by the head, or the frame
/// encoded as JPEG, naming the camera. Answers its sequence and the kept body's path.
fn keep_held(
    session: &mut Session,
    placement: &str,
    held: &heads::Held,
    calibration: Option<&str>,
) -> Result<(u64, String), String> {
    let all = Bindings::read(session.bytes_of(file::PATH))?;
    let encoded;
    let raw;
    let sample = match held {
        heads::Held::Reading {
            device,
            key_epoch,
            sequence,
            value,
            received_at_ms,
            age_ns,
            verdict,
            content_type,
            timing,
            measured,
        } => {
            // Withheld unless the session retains consented samples; `evidence` then refuses
            // the whole sample with the same reason.
            raw = all
                .of(placement)
                .and_then(|binding| retained(binding, measured).ok());
            file::Sample {
                signer: Some((device.as_str(), *key_epoch)),
                sequence: *sequence,
                captured_at_ms: *received_at_ms,
                content_type,
                bytes: value.as_bytes(),
                timing: *timing,
                age_ns: *age_ns,
                verdict: verdict.as_str(),
                calibration,
                raw: raw.as_ref(),
            }
        }
        heads::Held::Frame {
            frame,
            sequence,
            captured_ms,
            age_ns,
            verdict,
        } => {
            encoded = jpeg(frame)?;
            file::Sample {
                signer: None,
                sequence: *sequence,
                captured_at_ms: *captured_ms,
                content_type: "image/jpeg",
                bytes: &encoded,
                timing: frame.error_ns.ok().map(|error_ns| file::Timing {
                    device_ns: frame.at,
                    monotonic_ns: frame.at,
                    offset_ns: 0,
                    drift_ppm: 0.0,
                    error_ns,
                }),
                age_ns: *age_ns,
                verdict: verdict.as_str(),
                calibration,
                raw: None,
            }
        }
    };
    let members = all.evidence(placement, &sample)?;
    keep_in(session, &members)?;
    Ok((sample.sequence, members[0].0.clone()))
}

/// A USB camera's frame as the JPEG a camera board would send.
fn jpeg(frame: &lince_av::camera::Frame) -> Result<Vec<u8>, String> {
    let [width, height] = frame.size;
    if frame.rgb.len() != width as usize * height as usize * 3 {
        return Err("the camera's frame is incomplete".into());
    }
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90)
        .encode(&frame.rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("the camera's frame could not be encoded: {e}"))?;
    Ok(bytes)
}

/// Stages a kept sample's members as evidence. A member already recorded is never replaced.
fn keep_in(session: &mut Session, members: &[(String, Vec<u8>); 2]) -> Result<(), String> {
    if let Some((path, _)) = members.iter().find(|(path, _)| session.bytes_of(path).is_some()) {
        return Err(format!("{path} is already recorded, and evidence never changes"));
    }
    for (path, bytes) in members {
        session
            .stage_source(path, bytes.clone(), lince_ailuros_package::Role::Evidence)
            .map_err(|e| super::refusal("Keep sample", &e))?;
    }
    Ok(())
}

/// Binds the device of Karma row `record` to the selected placement, under a new session.
fn choose(w: &mut World, view: &Rc<Castle>, record: u64) {
    let Some(shared) = view.shared(w) else {
        return view.say(w, "Open or start a project first.");
    };
    let (id, object) = match placement(&shared) {
        Ok(found) => found,
        Err(why) => return view.say(w, why),
    };
    let Some(profile) = chosen_profile(&bench(w), view.item) else {
        return view.say(
            w,
            "Choose the device profile first: a purchased USB camera, the ESP32-C3 scalar head, or \
             an ESP32-S3 migration case.",
        );
    };
    let Some(sub) = view.devices.get() else {
        return view.say(w, "Press Bind device to read Karma's enrolled devices first.");
    };
    let rows = form::rows(w, sub);
    let Some(choice) = karma::choices(&rows)
        .into_iter()
        .find(|c| c.record == record)
    else {
        return view.say(
            w,
            "That device is no longer in Karma's list. Press Bind device to read it again.",
        );
    };
    let previous = bindings(&shared)
        .ok()
        .and_then(|all| all.of(&id).map(|b| b.profile));
    let bound = match bind_in(
        &mut shared.session.borrow_mut(),
        &object,
        profile,
        &device_of(&choice),
    ) {
        Ok(bound) => bound,
        Err(why) => return view.say(w, format!("{} was not bound: {why}", choice.name)),
    };
    // The previous session ends here: its live view stops and its replay no longer applies.
    bound_anew(w, &shared, &id);
    view.say(
        w,
        format!(
            "{}{}",
            bound_words(&bound, &object, previous),
            if choice.enabled && !choice.expired {
                ""
            } else {
                " Its access in Karma is not enabled, so nothing will arrive until it is."
            }
        ),
    );
}

/// `Bound unit`, `Observation session`, `Observation source`, `Observation age`, `Retention` and
/// `Replay rehearsal` of the selected placement.
fn answers(
    w: &mut World,
    section: NodeIdx,
    view: &Rc<Castle>,
    panel: &Rc<std::cell::RefCell<Option<Rc<live::Panel>>>>,
    observation: lince_content::reactive::Signal<Option<observed::Observed>>,
) {
    // Every answer reads the live view's latest observation, so it follows the session as it
    // starts, reports and ends.
    let follow = |w: &mut World, panel: &Rc<std::cell::RefCell<Option<Rc<live::Panel>>>>| {
        let shown = panel.borrow().clone();
        shown.map(|p| (w.get(p.seen), w.get(p.status)))
    };
    {
        let (v, p) = (view.clone(), panel.clone());
        look::status(w, section, "Bound unit", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none");
            };
            let _ = w.get(shared.turn);
            if let Some(r) = synthetic::selected(&shared) {
                return Arc::from(format!("{} · synthetic recording only · no device bound", r.bound.unit));
            }
            let reason = follow(w, &p).map(|(_, status)| status);
            let (id, _, binding) = match current(&shared) {
                Ok(found) => found,
                Err(why) => return Arc::from(why),
            };
            let bench = bench(w);
            let state = live_state(
                &bench,
                v.item,
                &shared.project,
                &id,
                binding.session,
                reason.as_deref(),
            );
            Arc::from(format!(
                "{} · {} · {state} · a second unit inherits neither this one's access nor its \
                 calibration",
                binding.unit,
                binding.source_line()
            ))
        });
    }
    {
        let (v, p) = (view.clone(), panel.clone());
        look::status(w, section, "Capture", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("not capturing · no project opened");
            };
            let _ = w.get(shared.turn);
            let _ = follow(w, &p);
            let bench = bench(w);
            if let Some(panel) = p.borrow().as_ref() {
                let _ = w.get(panel.status);
            }
            {
                let sessions = bench.live.borrow();
                if let Some(active) = sessions.iter().find(|l| l.item == v.item && l.running())
                    && let Some(viewer) = &active.viewer {
                    let count = sessions.iter().filter(|other| other.viewer.as_ref()
                        .is_some_and(|v| Rc::ptr_eq(&v.source, &viewer.source))).count();
                    return Arc::from(format!(
                        "capturing {} · placement {} · session {} · {count} viewers · Stop live view leaves this feed · Stop capture for all ends it · recording, external inspection and control each require permission",
                        viewer.unit(), active.placement, active.session
                    ));
                }
            }
            let (id, _, binding) = match current(&shared) {
                Ok(found) => found,
                Err(why) => return Arc::from(format!("not capturing · {why}")),
            };
            Arc::from(capture_line(&bench, v.item, &shared.project, &id, &binding))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Observation session", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none");
            };
            let _ = w.get(shared.turn);
            if let Some(r) = synthetic::selected(&shared) {
                return Arc::from(format!("{} · synthetic replay session", r.bound.session));
            }
            match current(&shared) {
                Ok((_, object, binding)) => Arc::from(format!(
                    "{} · of {} · an observation of any other session is refused as \
                     unbound_session",
                    binding.session,
                    describe(&object)
                )),
                Err(why) => Arc::from(why),
            }
        });
    }
    {
        let (v, p) = (view.clone(), panel.clone());
        look::status(w, section, "Observation source", move |w| {
            let Some(shared) = v.shared(w) else {
                // Never blank and never defaulting to live.
                return Arc::from("simulated · no project opened");
            };
            let _ = w.get(shared.turn);
            if synthetic::selected(&shared).is_some() {
                return Arc::from("replay");
            }
            let _ = follow(w, &p);
            let (id, object, binding) = match current(&shared) {
                Ok(found) => found,
                Err(why) => return Arc::from(format!("simulated · nothing observed · {why}")),
            };
            let bench = bench(w);
            if watching(&bench, v.item, &shared.project, &id, binding.session) {
                return Arc::from(format!(
                    "live · unit {} · {} · reaches the view beside the feed",
                    binding.unit,
                    binding.source_line()
                ));
            }
            let replays = bench.replays.borrow();
            match replays.iter().find(|r| {
                r.project == shared.project
                    && r.placement == id
                    && r.rehearsal.bound.session == binding.session
            }) {
                Some(r) => Arc::from(format!(
                    "replay · read back from {} · reached {} live consumer(s) and performed {} \
                     device action(s)",
                    r.read_back_from(),
                    r.rehearsal.consumers_reached,
                    r.rehearsal.device_actions
                )),
                None => Arc::from(format!(
                    "simulated · nothing has been observed at {}; a model's value is not an \
                     observation",
                    describe(&object)
                )),
            }
        });
    }
    {
        let (v, p) = (view.clone(), panel.clone());
        look::status(w, section, "Observation age", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from(format!(
                    "no observation · the consumer requires at most {FRESH_MS} ms"
                ));
            };
            let _ = w.get(shared.turn);
            if let Some(r) = synthetic::selected(&shared) {
                return Arc::from(match r.latest().and_then(|row| row.age_ms()) {
                    Some(age) => format!("{age} ms · recording clock · limit {FRESH_MS} ms"),
                    None => "No accepted observation".into(),
                });
            }
            let seen = follow(w, &p).and_then(|(seen, _)| seen);
            let (id, _, binding) = match current(&shared) {
                Ok(found) => found,
                Err(why) => {
                    return Arc::from(format!(
                        "no observation · {why} · the consumer requires at most {FRESH_MS} ms"
                    ));
                }
            };
            let bench = bench(w);
            let posted = w.get(observation);
            if watching(&bench, v.item, &shared.project, &id, binding.session)
                && (binding.host(), binding.kind) != (Host::Controller, Kind::Camera)
            {
                return Arc::from(posted.map_or_else(
                    || "no observation yet · watching live".to_owned(),
                    |o| o.freshness(),
                ));
            }
            if watching(&bench, v.item, &shared.project, &id, binding.session) {
                let limit = bindings(&shared)
                    .ok()
                    .and_then(|all| all.interface(&id).map(|i| i.max_age_ms))
                    .unwrap_or(FRESH_MS);
                return Arc::from(match seen {
                    Some(seen) if seen.refused.is_some() => format!(
                        "no observation of {} · sequence {} refused: {}",
                        binding.unit,
                        seen.sequence,
                        seen.refused.unwrap_or_default()
                    ),
                    Some(seen) => format!(
                        "{} ms{} · sequence {} from device {} · measured on the Cell receiver's \
                         clock, its capture mapped there with the bound · at most {limit} ms \
                         accepted · {}",
                        seen.age_ns / 1_000_000,
                        match seen.error_ns {
                            Some(error) => format!(
                                " ± {}.{:03} ms",
                                error / 1_000_000,
                                (error % 1_000_000) / 1_000
                            ),
                            None => " ± unbounded".to_owned(),
                        },
                        seen.sequence,
                        seen.source.as_ref().map_or("?", |s| s.device.as_str()),
                        seen.verdict
                    ),
                    None => format!(
                        "no frame yet · watching live · the consumer requires at most {FRESH_MS} \
                         ms"
                    ),
                });
            }
            let replays = bench.replays.borrow();
            let replay = replays.iter().find(|r| {
                r.project == shared.project
                    && r.placement == id
                    && r.rehearsal.bound.session == binding.session
            });
            match replay.map(|r| (r.rehearsal.latest(), r)) {
                Some((Some(row), r)) if r.kept => Arc::from(format!(
                    "{} ms · kept sample {} of {} · measured on its own recorded clock, the age \
                     it was kept at · at most {} ms accepted · {} of {} accepted",
                    row.age_ms().unwrap_or(0),
                    row.line,
                    r.rehearsal.decisions.len(),
                    r.rehearsal.bound.limit_ms,
                    r.rehearsal.accepted(),
                    r.rehearsal.decisions.len()
                )),
                Some((Some(row), r)) => Arc::from(format!(
                    "{} ms · line {} · measured on the recording's clock, receive − capture · at \
                     most {} ms accepted · {} of {} row(s) accepted",
                    row.age_ms().unwrap_or(0),
                    row.line,
                    r.rehearsal.bound.limit_ms,
                    r.rehearsal.accepted(),
                    r.rehearsal.decisions.len()
                )),
                Some((None, r)) => Arc::from(format!(
                    "no observation accepted · none of {} replayed row(s) qualified · the \
                     consumer requires at most {} ms",
                    r.rehearsal.decisions.len(),
                    r.rehearsal.bound.limit_ms
                )),
                None => Arc::from(format!(
                    "no observation · the consumer requires at most {FRESH_MS} ms"
                )),
            }
        });
    }
    {
        let (v, p) = (view.clone(), panel.clone());
        look::status(w, section, "Observation", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from(observed::nothing("no project", FRESH_MS));
            };
            let _ = w.get(shared.turn);
            let followed = follow(w, &p);
            let posted = w.get(observation);
            Arc::from(observation_line(w, &v, &shared, followed, posted))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Firmware identity", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none · no project opened");
            };
            let _ = w.get(shared.turn);
            let (id, _) = match placement(&shared) {
                Ok(found) => found,
                Err(why) => return Arc::from(why),
            };
            let binding = bindings(&shared).ok().and_then(|all| all.of(&id).cloned());
            Arc::from(firmware_identity(&shared.session.borrow(), &id, binding.as_ref()))
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Expected interface", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("none · no project opened");
            };
            let _ = w.get(shared.turn);
            let (id, object) = match placement(&shared) {
                Ok(found) => found,
                Err(why) => return Arc::from(why),
            };
            let found = bindings(&shared)
                .map(|all| (all.interface(&id).cloned(), all.of(&id).cloned()));
            match found {
                Ok((Some(i), bound)) => Arc::from(format!(
                    "{} · {} · at most {} ms old · {} · measures {} · design data of {}, kept \
                     when the unit changes{}",
                    i.kind.name(),
                    i.content_type,
                    i.max_age_ms,
                    match i.max_frame {
                        Some([width, height]) => format!("frames up to {width}×{height}"),
                        None => "one decimal reading per observation".to_owned(),
                    },
                    i.measure().line(),
                    describe(&object),
                    bound
                        .and_then(|b| b.correction.map(|c| (b.unit, c)))
                        .map_or_else(String::new, |(unit, c)| format!(
                            " · unit {unit} sends {} and is corrected through {:?}",
                            c.sent, c.curve
                        ))
                )),
                Ok((None, _)) => Arc::from(format!(
                    "none · binding a unit to {} states it",
                    describe(&object)
                )),
                Err(why) => Arc::from(why),
            }
        });
    }
    {
        let v = view.clone();
        look::status(w, section, "Retention", move |w| {
            let Some(shared) = v.shared(w) else {
                return Arc::from("retain nothing · no project opened");
            };
            let _ = w.get(shared.turn);
            if synthetic::selected(&shared).is_some() {
                return Arc::from("Synthetic reference only · no physical samples or access");
            }
            match current(&shared) {
                Ok((_, _, binding)) => Arc::from(format!(
                    "{} · session {}",
                    binding.retention.describe(),
                    binding.session
                )),
                Err(why) => Arc::from(format!("retain nothing · {why}")),
            }
        });
    }
    let v = view.clone();
    look::status(w, section, "Replay rehearsal", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no recording replayed");
        };
        let _ = w.get(shared.turn);
        if let Some(r) = synthetic::selected(&shared) {
            return Arc::from(format!("{}\n{}", synthetic::summary(&r),
                r.decisions.iter().map(|d| d.line()).collect::<Vec<_>>().join("\n")));
        }
        let Ok((id, _, binding)) = current(&shared) else {
            return Arc::from("no recording replayed");
        };
        let bench = bench(w);
        let replays = bench.replays.borrow();
        let Some(r) = replays.iter().find(|r| {
            r.project == shared.project
                && r.placement == id
                && r.rehearsal.bound.session == binding.session
        }) else {
            return Arc::from("no recording replayed");
        };
        let mut lines: Vec<String> = r
            .rehearsal
            .decisions
            .iter()
            .zip(r.members.iter().map(Some).chain(std::iter::repeat(None)))
            .map(|(d, member)| match member {
                Some(member) => format!("{member} · {}", d.line()),
                None => d.line(),
            })
            .collect();
        lines.push(format!(
            "{} · unit {} · session {} · {} of {} accepted · {} live consumer(s) reached · {} \
             device action(s) · {} Karma grant(s) used",
            r.read_back_from(),
            r.rehearsal.bound.unit,
            r.rehearsal.bound.session,
            r.rehearsal.accepted(),
            r.rehearsal.decisions.len(),
            r.rehearsal.consumers_reached,
            r.rehearsal.device_actions,
            r.rehearsal.karma_grants
        ));
        Arc::from(lines.join("\n"))
    });
}

/// What view `item` captures of `placement`, bound as `binding`: whether a device is being read
/// and how to stop it, what the session retains, and that a rehearsal captures nothing.
fn capture_line(
    bench: &Bench,
    item: ItemId,
    project: &ProjectId,
    placement: &str,
    binding: &Binding,
) -> String {
    if watching(bench, item, project, placement, binding.session) {
        return format!(
            "capturing {} in session {} · {} · {} · Stop capture for all ends capture · Keep sample keeps \
             the newest observation",
            binding.unit,
            binding.session,
            binding.source_line(),
            binding.retention.describe()
        );
    }
    let rehearsing = bench
        .replays
        .borrow()
        .iter()
        .find(|r| &r.project == project && r.placement == placement && r.kept)
        .map(|r| {
            format!(
                " · rehearsing {} kept sample(s) offline, with no Cell, credential or camera",
                r.rehearsal.decisions.len()
            )
        })
        .unwrap_or_default();
    format!(
        "not capturing{rehearsing} · device access is granted only by Watch live: {}",
        match binding.host() {
            Host::Controller => "the Cell's enrolment of the bound device and its own access",
            Host::Workspace => "this computer's camera list, where physical cameras are allowed",
        }
    )
}

/// The line `Observation` shows for the selected placement: the live session's newest
/// observation while this view watches it, else the replay's newest accepted row, else the
/// session's newest kept sample, else that nothing was observed. `followed` is the camera
/// board's newest frame and the viewer's status; `posted` what a scalar head's or a USB camera's
/// session posted.
fn observation_line(
    w: &mut World,
    view: &Castle,
    shared: &Shared,
    followed: Option<(Option<live::Seen>, Arc<str>)>,
    posted: Option<observed::Observed>,
) -> String {
    let (id, object, binding) = match current(shared) {
        Ok(found) => found,
        Err(why) => return format!("no observation · {why}"),
    };
    let Ok(all) = bindings(shared) else {
        return observed::nothing(&describe(&object), FRESH_MS);
    };
    let Some(interface) = all.interface(&id).cloned() else {
        return observed::nothing(&describe(&object), FRESH_MS);
    };
    let (seen, status) = followed.unwrap_or((None, Arc::from("")));
    let bench = bench(w);
    if watching(&bench, view.item, &shared.project, &id, binding.session) {
        let found = match (binding.host(), binding.kind) {
            (Host::Controller, Kind::Camera) => seen
                .as_ref()
                .map(|seen| observed::from_seen(seen, &binding, &interface, &status)),
            _ => posted,
        };
        return found.map_or_else(
            || format!("live · no observation yet · connection: {status}"),
            |o| o.line(),
        );
    }
    let replays = bench.replays.borrow();
    if let Some(r) = replays.iter().find(|r| {
        r.project == shared.project
            && r.placement == id
            && r.rehearsal.bound.session == binding.session
    }) {
        if let Some(shown) = &r.shown {
            return shown.line();
        }
        if let Some(row) = r.rehearsal.latest() {
            return observed::from_row(&r.rehearsal, row).line();
        }
    }
    drop(replays);
    let session = shared.session.borrow();
    match newest_kept(&session, &id, binding.session) {
        Some((path, kept, body)) => observed::from_kept(
            &kept,
            &path,
            body.as_deref(),
            binding.profile.reading_unit(),
        )
        .line(),
        None => format!(
            "{} · {}",
            observed::nothing(&describe(&object), interface.max_age_ms),
            live_state(&bench, view.item, &shared.project, &id, binding.session, Some(&*status))
        ),
    }
}

/// The newest sample kept for `placement`'s `session`: its timing record's path, the record, and
/// its kept body.
fn newest_kept(
    session: &Session,
    placement: &str,
    number: u32,
) -> Option<(String, file::KeptSample, Option<Vec<u8>>)> {
    let folder = format!("{}/", file::KeptSample::folder(placement, number));
    session
        .sources()
        .keys()
        .filter(|path| path.starts_with(&folder) && path.ends_with(".json"))
        .filter_map(|path| {
            let kept = file::KeptSample::read(session.bytes_of(path)?).ok()?;
            Some((path.clone(), kept))
        })
        .max_by_key(|(_, kept)| kept.sequence)
        .map(|(path, kept)| {
            let body = session
                .bytes_of(&format!("{folder}{}", kept.file))
                .map(<[u8]>::to_vec);
            (path, kept, body)
        })
}

/// What the Rust firmware workflow of stage 14 says about the unit at `placement`: the device
/// its exported folder enrolled there, and whether it is the bound one.
fn firmware_identity(session: &Session, placement: &str, binding: Option<&Binding>) -> String {
    if binding.is_some_and(|b| b.host() == Host::Workspace) {
        return "none · a camera of the computer running the Workspace runs no firmware of its \
                own"
            .to_owned();
    }
    match enrolled_here(session, placement) {
        Err(why) => format!("unreadable · {why}"),
        Ok(None) => "none · no Rust firmware folder of this placement has enrolled a unit; Export \
                     firmware folder, then enroll from it in Karma Castle"
            .to_owned(),
        Ok(Some((path, enrolled))) => match binding.and_then(|b| b.device.as_deref()) {
            Some(device) if device == enrolled.device_uid => format!(
                "{path} enrolled device {device}, the bound unit · its readings are signed by \
                 that identity"
            ),
            Some(device) => format!(
                "{path} enrolled device {}, and the bound unit is {device} · add the enrolled \
                 device, or enroll this unit from the folder",
                enrolled.device_uid
            ),
            None => format!(
                "{path} enrolled device {} · nothing is bound here yet",
                enrolled.device_uid
            ),
        },
    }
}

/// The enrollment record the Rust firmware workflow staged for `placement`, with its path.
pub(super) fn enrolled_here(
    session: &Session,
    placement: &str,
) -> Result<Option<(String, lince_ailuros::firmware::origin::Enrollment)>, String> {
    use lince_ailuros::firmware::{self, origin};
    let controllers = firmware::Controllers::read(session.bytes_of(firmware::PATH))?;
    let Some(controller) = controllers.of(placement) else {
        return Ok(None);
    };
    let path = controller.path(origin::ENROLLMENT_FILE);
    let Some(bytes) = session.bytes_of(&path) else {
        return Ok(None);
    };
    match origin::ProjectRecord::read(bytes)? {
        origin::ProjectRecord::Enrollment(enrolled) => Ok(Some((path, enrolled))),
        origin::ProjectRecord::Installation(_) => {
            Err(format!("{path} holds an installation record"))
        }
    }
}

/// A recording was granted for the placement this view asked to replay into: it is read through
/// the grant, decided against that placement's unit and session, and every row is handed to the
/// replay consumer. Zero live messages, zero device actions.
pub(crate) fn replay_granted(w: &mut World, view: &Rc<Castle>, source: &str, name: &str) {
    let bench = bench(w);
    let asked = {
        let mut asked = bench.asked.borrow_mut();
        let at = asked.iter().position(|(item, ..)| *item == view.item);
        at.map(|at| asked.remove(at))
    };
    let Some((_, project, placement, described)) = asked else {
        return view.say(
            w,
            "No placement asked for this recording. Select a bound placement and press Replay \
             observations.",
        );
    };
    view.say(w, format!("Reading {name} through its grant…"));
    let item = view.item;
    let label = name.to_owned();
    let id = w.fetch(source, MAX_RECORDING);
    let root = w.rt.root();
    let done = Cell::new(false);
    w.within(root, move |w| {
        w.effect(move |w| {
            if done.get() {
                return;
            }
            let Some(got) = w.fetched(id) else { return };
            done.set(true);
            let (project, placement, described, label) = (
                project.clone(),
                placement.clone(),
                described.clone(),
                label.clone(),
            );
            w.untrack(move |w| {
                let Some(view) = super::view_of(w, item) else {
                    return;
                };
                let said = replay(w, &view, got, &project, &placement, &described, &label);
                view.say(w, said);
            });
        });
    });
}

/// Decides the granted recording against `placement`'s binding and keeps the rehearsal.
fn replay(
    w: &mut World,
    view: &Rc<Castle>,
    got: Result<Arc<[u8]>, Arc<str>>,
    project: &ProjectId,
    placement: &str,
    described: &str,
    label: &str,
) -> String {
    let bytes = match got {
        Ok(bytes) => bytes,
        Err(why) => return format!("{label} could not be read: {why}"),
    };
    let Some(shared) = view.shared(w) else {
        return "The project closed before the recording arrived.".into();
    };
    if &shared.project != project {
        return format!(
            "{label} was not replayed: this view opened another project after asking for it."
        );
    }
    let rehearsal = match rehearse_in(&shared.session.borrow(), placement, described, label, &bytes)
    {
        Ok(rehearsal) => rehearsal,
        Err(why) => return why,
    };
    let bound = &rehearsal.bound;
    let said = format!(
        "{label} replayed against unit {} in session {} of {described}: {} of {} row(s) accepted · \
         {} live consumer(s) reached · {} device action(s). Observations are replayed, not live.",
        bound.unit,
        bound.session,
        rehearsal.accepted(),
        rehearsal.decisions.len(),
        rehearsal.consumers_reached,
        rehearsal.device_actions
    );
    let bench = bench(w);
    {
        let mut replays = bench.replays.borrow_mut();
        replays.retain(|r| !(&r.project == project && r.placement == placement));
        replays.push(Replay {
            project: project.clone(),
            placement: placement.to_owned(),
            rehearsal,
            kept: false,
            members: Vec::new(),
            shown: None,
        });
    }
    shared.changed(w);
    said
}

/// Replays the recording `bytes`, named `label`, against the unit and session bound to
/// `placement` in `session`: the whole of what `Replay observations` decides. It reads the project
/// alone and needs no Cell, credential or device, so a reopened project rehearses the same way.
/// Nothing is staged and nothing live is reached.
fn rehearse_in(
    session: &Session,
    placement: &str,
    described: &str,
    label: &str,
    bytes: &[u8],
) -> Result<Rehearsal, String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Err(format!("{label} is not UTF-8 text, so it is not a recording."));
    };
    let rows =
        recording::parse(text).map_err(|why| format!("{label} was not replayed: {why}"))?;
    let binding = match Bindings::read(session.bytes_of(file::PATH))
        .map(|all| all.of(placement).cloned())
    {
        Ok(Some(binding)) => binding,
        Ok(None) => return Err(format!("{label} was not replayed: {described} is no longer bound.")),
        Err(why) => return Err(format!("{label} was not replayed: {why}")),
    };
    let bound = recording::Bound {
        placement: placement.to_owned(),
        unit: binding.unit.clone(),
        session: binding.session,
        limit_ms: FRESH_MS,
    };
    Ok(recording::rehearse(label, &rows, &bound))
}

/// The measurement part of `What supports it?` for the selected placement: a replay is a
/// rehearsal and never a measurement, and a bound unit that is not being watched has observed
/// nothing.
pub(crate) fn measurement(w: &mut World, view: &Castle, shared: &Shared) -> String {
    if let Some(r) = synthetic::selected(shared) {
        return format!("measurement: untested · synthetic recording {} · replay only", r.recording);
    }
    let (id, _, binding) = match current(shared) {
        Ok(found) => found,
        Err(_) => {
            return "measurement: untested, no physical unit is bound to the selected placement"
                .to_owned();
        }
    };
    let bench = bench(w);
    if watching(&bench, view.item, &shared.project, &id, binding.session) {
        return format!(
            "measurement: live observations of identified unit {} in session {}; nothing has \
             been compared with them yet",
            binding.unit, binding.session
        );
    }
    let replays = bench.replays.borrow();
    if let Some(r) = replays.iter().find(|r| {
        r.project == shared.project && r.placement == id && r.rehearsal.bound.session == binding.session
    }) {
        return format!(
            "measurement: untested, the observations are a replay of {}, a rehearsal and not a \
             measurement",
            r.read_back_from()
        );
    }
    format!(
        "measurement: untested, unit {} is bound in session {} and nothing has been observed",
        binding.unit, binding.session
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_ailuros_package::Limits;
    use lince_ailuros_package::read::Archive;
    use lince_ailuros_package::write::Expectation;
    use lince_ailuros_project::session::{SaveOutcome, Seed};
    use lince_av::feed::observation::Verdict;
    use serde_json::{Value as J, json};

    /// The camera board's profile, the one Karma's JPEG Signal cameras A and B bind under.
    const CAM: Profile = Profile::GoouuuEsp32S3Cam;

    /// Authoring 50, a lost device: a live session of this view, placement and session that
    /// closed without Stop live view says it ended, with the reason the session reported, and
    /// how to attach again; a running one is watching; another view, another session or a
    /// stopped one (its entry removed) is present and inactive.
    #[test]
    fn bench_live_session_lost_without_stop_names_its_reason() {
        let project = ProjectId("p".to_owned());
        let bench = Bench::default();
        let (running, _held) = mpsc::channel::<()>(1);
        let (lost, gone) = mpsc::channel::<()>(1);
        drop(gone);
        let live = |item, session, stop| Live {
            viewer: None,
            item,
            project: project.clone(),
            placement: "slot-1".to_owned(),
            session,
            stop,
            held: heads::Slot::default(),
            calibration: "A installed from 1 · no pose calibration".to_owned(),
        };
        bench.live.borrow_mut().push(live(1, 3, running));
        bench.live.borrow_mut().push(live(2, 3, lost));
        let reason = Some("The device stopped answering: connection reset.");
        assert_eq!(
            live_state(&bench, 1, &project, "slot-1", 3, reason),
            "watching live in this view"
        );
        assert_eq!(
            live_state(&bench, 2, &project, "slot-1", 3, reason),
            "the live session ended: The device stopped answering: connection reset. Press \
             Watch live to attach again once the device is reachable; the binding is kept"
        );
        assert_eq!(
            live_state(&bench, 2, &project, "slot-1", 3, None),
            "the live session ended: no reason was reported. Press Watch live to attach again \
             once the device is reachable; the binding is kept"
        );
        for (item, session) in [(3, 3), (2, 4)] {
            assert_eq!(
                live_state(&bench, item, &project, "slot-1", session, reason),
                "present and inactive · binding and reopening enable nothing"
            );
        }
    }

    /// A row of Karma's live device list, as `form::rows` hands it to the device choice.
    pub(super) fn row(id: u64, data: J) -> form::Row {
        form::Row {
            id,
            name: data
                .get("name")
                .and_then(J::as_str)
                .unwrap_or("")
                .into(),
            slug: "".into(),
            head: "".into(),
            revision: 1,
            data: Rc::new(data),
        }
    }

    /// The list as the product writes it (`crate::adapter::life::karma::device_row` and the
    /// audience row after it): camera A on a memory-only JPEG Signal, camera B likewise, and the
    /// separate Rust sensor T on a scalar Signal.
    pub(super) fn karma_rows() -> Vec<form::Row> {
        let device = |uid: &str, name: &str, signal: &str| {
            json!({"name": name, "revision": 1, "uid": uid, "public_key": "", "signal_uid": signal,
                "enabled": false, "expired": false, "credential_epoch": 1, "cooldown_seconds": 1,
                "minimum": "0", "maximum": "1", "expires_at": "2030-01-01T00:00:00+00:00",
                "last_sequence": 0, "last_received": null})
        };
        vec![
            row(11, device("e_a", "A", "r_camera_a")),
            row(12, device("e_b", "B", "r_camera_b")),
            row(13, device("e_t", "T", "r_scalar_t")),
            row(
                14,
                json!({"audience": "cell", "streams": [
                    {"signal_uid": "r_camera_a", "revision": 1, "value_type": "jpeg", "source_url": ""},
                    {"signal_uid": "r_camera_b", "revision": 1, "value_type": "jpeg", "source_url": ""},
                    {"signal_uid": "r_scalar_t", "revision": 1, "value_type": "scalar", "source_url": ""}
                ]}),
            ),
        ]
    }

    /// 03's five rows, as a recording file.
    const RECORDING: &str = "unit,session,sequence,capture_ms,receive_ms,expected\n\
                             A,1,40,1000,1090,accept\n\
                             A,1,40,1000,1095,duplicate\n\
                             A,1,41,1100,1201,stale\n\
                             B,1,42,1200,1204,wrong_unit\n\
                             A,2,1,1300,1301,unbound_session\n";

    /// `count` real placements of one new part design in `session`'s scene, through
    /// `placements::place_in`, the edit `Place in Workspace` publishes (a new part definition
    /// and a placement of it per copy, each with no physical unit).
    pub(super) fn place(session: &mut Session, count: usize) -> Vec<ObjectRef> {
        let project = session.project().clone();
        super::super::placements::place_in(session, &project, None, "Camera pod", count as u64)
            .expect("the placements are published")
            .1
    }

    /// Physical units' `Install unit`: the unit `serial` installed at `object` from instant `at`.
    pub(super) fn install(session: &mut Session, object: &ObjectRef, serial: &str, at: u64) {
        let ObjectKey::Placement(slot) = &object.key else {
            panic!("not a placement")
        };
        use lince_ailuros_project::service::Action::*;
        use lince_ailuros_project::session::Edit;
        let steps = if session.scene().placements[slot].installed().is_some() {
            vec![PowerDown, Remove, Fit(serial.into()), Identify(serial.into()), Return]
        } else {
            vec![Fit(serial.into())]
        };
        for action in steps {
            let preview = session.preview(&Edit::Service { slot: *slot, at, action }).unwrap();
            session.apply(preview).unwrap();
        }
    }

    /// The placement's name in `bench/devices.json`.
    fn named(object: &ObjectRef) -> String {
        let ObjectKey::Placement(slot) = &object.key else {
            panic!("not a placement")
        };
        id_of(object, slot)
    }

    #[test]
    fn replacement_pauses_binding_until_return_and_requires_the_new_serial() {
        use lince_ailuros_project::service::Action;
        use lince_ailuros_project::session::Edit;

        let offered = karma::choices(&karma_rows());
        let camera = device_of(offered.iter().find(|c| c.name == "A").unwrap());
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).unwrap();
        let here = place(&mut session, 1).pop().unwrap();
        let ObjectKey::Placement(slot) = &here.key else {
            panic!("expected a placement")
        };
        let record = |s: &mut Session, at, action| {
            let preview = s.preview(&Edit::Service { slot: *slot, at, action }).unwrap();
            s.apply(preview).unwrap();
        };
        record(&mut session, 1, Action::Fit("A".into()));
        let first = bind_in(&mut session, &here, CAM, &camera).unwrap();
        check_unit(&session, &here, &first).unwrap();
        for (at, action) in [
            (2, Action::PowerDown),
            (3, Action::Remove),
            (4, Action::Fit("B".into())),
            (5, Action::Identify("B".into())),
        ] {
            record(&mut session, at, action);
            assert!(check_unit(&session, &here, &first).is_err());
            assert!(bind_in(&mut session, &here, CAM, &camera).is_err());
        }
        record(&mut session, 6, Action::Return);
        assert!(check_unit(&session, &here, &first).unwrap_err().contains("unit B"));
        let camera = device_of(offered.iter().find(|c| c.name == "B").unwrap());
        let next = bind_in(&mut session, &here, CAM, &camera).unwrap();
        assert_eq!(next.unit, "B");
        check_unit(&session, &here, &next).unwrap();
        for (at, action) in [
            (7, Action::PowerDown),
            (8, Action::Remove),
            (9, Action::Fit("B".into())),
            (10, Action::Identify("B".into())),
            (11, Action::Return),
        ] {
            record(&mut session, at, action);
        }
        let saved = Bindings::read(session.bytes_of(file::PATH)).unwrap();
        let stale = saved.of(&next.placement).unwrap();
        assert_eq!(stale.installation, next.installation);
        assert!(check_unit(&session, &here, stale).unwrap_err().contains("refitted"));
        let fresh = bind_in(&mut session, &here, CAM, &camera).unwrap();
        assert_eq!(fresh.session, next.session + 1);
        assert_ne!(fresh.installation, next.installation);
        check_unit(&session, &here, &fresh).unwrap();
    }

    /// Ailuros 03, Bind device and Replay observations on a placement: the device is chosen from
    /// Karma's list, bound under session 1, saved with the project and read back from the reopened
    /// archive as the same unit, session and retention. Rebinding starts session 2. The Rust sensor
    /// and a unit already standing elsewhere are refused. A replay against session 1 accepts only
    /// the first row, at the age a hand subtraction gives (1090 − 1000 = 90 ms), and against
    /// session 2 that same row is from an unbound session.
    #[test]
    fn bench_bind_device() {
        let offered = karma::choices(&karma_rows());
        assert_eq!(offered.len(), 3, "the audience row is not a device");
        let pick = |name: &str| {
            device_of(
                offered
                    .iter()
                    .find(|c| c.name == name)
                    .expect("the device is offered"),
            )
        };
        let (a, b, t) = (pick("A"), pick("B"), pick("T"));

        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let [here, other, empty] = <[ObjectRef; 3]>::try_from(place(&mut session, 3))
            .expect("three placements");
        let placement = named(&here);
        let bare = bind_in(&mut session, &empty, CAM, &a).expect_err("no unit stands there");
        assert!(bare.contains("no physical unit is installed"), "{bare}");
        install(&mut session, &here, "A", 1);
        install(&mut session, &other, "C", 1);

        let refused = bind_in(&mut session, &here, CAM, &t).expect_err("T is no camera board");
        assert!(refused.contains("it is a scalar head"), "{refused}");
        assert!(
            session.bytes_of(file::PATH).is_none(),
            "a refused binding stages nothing"
        );

        let first = bind_in(&mut session, &here, CAM, &a).expect("camera A binds");
        assert_eq!(
            (
                first.unit.as_str(),
                first.device.as_deref(),
                first.signal.as_deref(),
                first.session
            ),
            ("A", Some("e_a"), Some("r_camera_a"), 1)
        );
        assert_eq!(first.placement, placement);
        // The bound unit is the serial Physical units installed there.
        assert_eq!(
            session.scene().installed_at(&first.unit).map(|slot| slot.to_string()),
            Some(placement.clone())
        );
        assert_eq!(first.retention, Retention::Nothing);
        let elsewhere =
            bind_in(&mut session, &other, CAM, &a).expect_err("A stands in one placement");
        assert!(elsewhere.contains("one placement at a time"), "{elsewhere}");

        // Saved with the project and read back from the reopened archive alone.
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
        let read = Bindings::read(reopened.bytes_of(file::PATH)).expect("the record reads");
        assert_eq!(read.of(&placement), Some(&first));
        assert_eq!(read.all().len(), 1);

        // Replay against session 1: one row qualifies, measured at 90 ms on the recording's clock.
        let rows = recording::parse(RECORDING).expect("the recording reads");
        let bound = |binding: &Binding| recording::Bound {
            placement: placement.clone(),
            unit: binding.unit.clone(),
            session: binding.session,
            limit_ms: FRESH_MS,
        };
        let one = recording::rehearse("rehearsal.csv", &rows, &bound(&first));
        let words: Vec<&str> = one.decisions.iter().map(|d| d.verdict.word()).collect();
        assert_eq!(
            words,
            ["accept", "duplicate", "stale", "wrong_unit", "unbound_session"]
        );
        assert_eq!(one.accepted(), 1);
        assert_eq!(one.latest().and_then(Row::age_ms), Some(90));
        assert_eq!(
            (one.consumers_reached, one.device_actions, one.karma_grants),
            (0, 0, 0)
        );

        // Rebinding, even to the same unit, starts session 2 and retains nothing again.
        stage(
            &mut reopened,
            &{
                let mut all = read.clone();
                all.retain(&placement, Retention::Consented).expect("bound");
                all
            },
            "Retain consented samples",
        )
        .expect("the choice stages");
        let second = bind_in(&mut reopened, &here, CAM, &a).expect("A binds again");
        assert_eq!(second.session, 2);
        assert_eq!(second.retention, Retention::Nothing);
        // B is installed where A stood; binding B's device names B's serial.
        install(&mut reopened, &here, "B", 2);
        let swapped = bind_in(&mut reopened, &here, CAM, &b).expect("B replaces A");
        assert_eq!((swapped.unit.as_str(), swapped.session), ("B", 3));
        let two = recording::rehearse("rehearsal.csv", &rows, &bound(&second));
        assert_eq!(two.accepted(), 1, "row 5 is session 2's first fresh row");
        assert!(matches!(
            two.decisions[0].verdict,
            Verdict::UnboundSession { .. }
        ));
        assert_eq!(two.latest().map(|r| r.line), Some(6));
    }

    /// Authoring 74: a bound placement stays present and inactive through everything that is not
    /// Karma's own action. After a delivered job result, after Undo then Redo of Bind device
    /// itself (Bind is an `Edit::Source` of the `bench-devices` family), after a reopen from
    /// the saved archive and after a shared copy is opened elsewhere: no live session starts in
    /// any view, the binding read back is the one bound, it resolves only by this Cell's own
    /// enrolment (absent: refused; disabled: refused; enabled: its key epoch), and a handoff of
    /// the project carries no live authority.
    #[test]
    fn bench_bound_placement_stays_inactive_through_results_undo_reopen_and_copies() {
        use lince_ailuros::bench::Enrolled;
        use lince_ailuros_project::jobs::{
            JobKind, JobSpec, Jobs, Landed, Outcome, Reply, Running,
        };
        use lince_ailuros_project::session::{Capability, Recipient};

        /// A runner that offers one job kind and answers nothing itself.
        struct Offering;
        impl Jobs for Offering {
            fn capabilities(&self) -> Vec<Capability> {
                vec![Capability {
                    id: JobKind::KicadNetlist.id(),
                    available: true,
                    reason: None,
                }]
            }
            fn dispatch(&self, spec: &JobSpec) -> Result<Running, lince_ailuros_project::Error> {
                Ok(Running {
                    id: 7,
                    kind: spec.kind,
                    read_digest: spec.read_digest(),
                })
            }
            fn cancel(&self, _: &Running) -> Result<(), lince_ailuros_project::Error> {
                Ok(())
            }
        }

        let offered = karma::choices(&karma_rows());
        let a = device_of(offered.iter().find(|c| c.name == "A").expect("A is offered"));
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let [here] = <[ObjectRef; 1]>::try_from(place(&mut session, 1)).expect("a placement");
        install(&mut session, &here, "A", 1);
        let bound = bind_in(&mut session, &here, CAM, &a).expect("camera A binds");
        let placement = named(&here);
        let project = session.project().clone();
        let bench = Bench::default();

        // What every stage below must still say: nothing live, the same binding, and resolution
        // decided here by the local enrolment alone.
        let inactive = |session: &Session, when: &str| {
            assert!(bench.live.borrow().is_empty(), "{when}: a live session started");
            for item in [1, 2] {
                assert!(!watching(&bench, item, &project, &placement, bound.session), "{when}");
                assert_eq!(
                    live_state(&bench, item, &project, &placement, bound.session, None),
                    "present and inactive · binding and reopening enable nothing",
                    "{when}"
                );
            }
            let read = Bindings::read(session.bytes_of(file::PATH)).expect("the record reads");
            assert_eq!(read.of(&placement), Some(&bound), "{when}");
            let enrolled = |enabled| Enrolled {
                device: bound.device.clone().expect("a Karma device"),
                signal: bound.signal.clone().expect("its Signal"),
                key_epoch: 4,
                enabled,
                expired: false,
            };
            let absent = bound.resolve(None).expect_err("not enrolled in this Cell");
            assert!(absent.contains("is not enrolled in this Cell"), "{when}: {absent}");
            let disabled = bound.resolve(Some(&enrolled(false))).expect_err("disabled here");
            assert!(disabled.contains("access is disabled in Karma"), "{when}: {disabled}");
            assert_eq!(bound.resolve(Some(&enrolled(true))), Ok(4), "{when}");
            let recipient = Recipient {
                id: "a colleague".to_owned(),
                operations: Vec::new(),
                services: false,
                local_libraries: false,
                tokens: false,
            };
            let handoff = session.prepare_handoff(&recipient).expect("a handoff is prepared");
            assert!(!handoff.live_authority, "{when}: a handoff carried live authority");
        };
        inactive(&session, "bound");

        // A delivered job result over the bound record.
        let path = file::PATH.to_owned();
        let digest = session.sources()[&path].digest.clone();
        let spec = JobSpec::new(
            JobKind::KicadNetlist,
            [(path, digest)].into_iter().collect(),
            json!({ "experiment": "bench-inactive" }),
        );
        session.offer(&Offering);
        let running = session.run(spec.clone(), &Offering).expect("the job starts");
        let reply = Reply {
            running,
            outcome: Outcome::Completed {
                outputs: spec
                    .expect
                    .iter()
                    .map(|name| ((*name).to_owned(), b"answer".to_vec()))
                    .collect(),
                diagnostics: Vec::new(),
                tool: None,
            },
        };
        let landed = session.deliver(reply).expect("the result is delivered");
        assert!(matches!(landed, Landed::Current { .. }), "{landed:?}");
        inactive(&session, "after a delivered result");

        // Undo then Redo of Bind device itself, as the Castle's buttons do: undone, the binding
        // is gone and nothing went live; redone, it is the same binding, still inactive.
        session.undo().expect("Bind device undoes");
        assert!(session.bytes_of(file::PATH).is_none(), "the undone bind leaves no binding");
        assert!(bench.live.borrow().is_empty(), "undoing a bind started a live session");
        session.redo().expect("and redoes");
        inactive(&session, "after Undo then Redo of Bind device");

        // Saved, then reopened from the archive alone.
        let dir = tempfile::tempdir().expect("a scratch directory");
        let saved = dir.path().join("Bench.ailuros");
        let outcome = session
            .save_revision(&saved, Expectation::absent())
            .expect("the save");
        assert!(matches!(outcome, SaveOutcome::Saved { .. }), "{outcome:?}");
        let copy = dir.path().join("Shared copy.ailuros");
        session.save_copy(&copy).expect("a shared copy");
        drop(session);
        let mut archive = Archive::open_path(&saved).expect("the archive opens");
        let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
        drop(archive);
        inactive(&reopened, "after a reopen");

        // The shared copy, opened elsewhere: a session of its own, with no view of this one's.
        let mut archive = Archive::open_path(&copy).expect("the copy opens");
        let (elsewhere, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it opens");
        inactive(&elsewhere, "after a shared copy is opened elsewhere");
    }

    /// Ailuros 03, the second checkbox, on a saved project: the binding states the interface the
    /// placement expects as design data, a consented sample of the bound unit is staged as two
    /// evidence members with its receiver timing, both survive save and reopen byte for byte
    /// with their roles, and a recorded sample is never replaced.
    #[test]
    fn bench_keep_sample() {
        let offered = karma::choices(&karma_rows());
        let a = device_of(offered.iter().find(|c| c.name == "A").expect("A is offered"));
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let here = place(&mut session, 1).remove(0);
        install(&mut session, &here, "A", 1);
        let placement = named(&here);
        let bound = bind_in(&mut session, &here, CAM, &a).expect("camera A binds");
        let mut all = Bindings::read(session.bytes_of(file::PATH)).expect("the record reads");
        let interface = all.interface(&placement).expect("binding states it").clone();
        assert_eq!(
            (interface.content_type.as_str(), interface.max_age_ms),
            ("image/jpeg", FRESH_MS)
        );

        let frame = [0xff, 0xd8, 0xff, 0xd9];
        let sample = file::Sample {
            signer: Some(("e_a", 1)),
            sequence: 9,
            captured_at_ms: 1_900_000_000_210,
            content_type: "image/jpeg",
            bytes: &frame,
            timing: Some(file::Timing {
                device_ns: 1_900_000_000_210_000_000,
                monotonic_ns: 5_000_000_000,
                offset_ns: -1_899_999_995_210_000_000,
                drift_ppm: 0.0,
                error_ns: 500_000,
            }),
            age_ns: 42_000_000,
            verdict: "admitted",
            calibration: None,
            raw: None,
        };
        let refused = all.evidence(&placement, &sample).expect_err("no consent yet");
        assert!(refused.contains("retains nothing"), "{refused}");
        all.retain(&placement, Retention::Consented).expect("bound");
        stage(&mut session, &all, "Retain consented samples").expect("the choice stages");
        let members = all.evidence(&placement, &sample).expect("a consented sample");
        keep_in(&mut session, &members).expect("the sample stages");
        let again = keep_in(&mut session, &members).expect_err("evidence never changes");
        assert!(again.contains("already recorded"), "{again}");

        let dir = tempfile::tempdir().expect("a scratch directory");
        let path = dir.path().join("Bench.ailuros");
        let outcome = session
            .save_revision(&path, Expectation::absent())
            .expect("the save");
        assert!(matches!(outcome, SaveOutcome::Saved { .. }), "{outcome:?}");
        drop(session);
        let mut archive = Archive::open_path(&path).expect("the archive opens");
        let (reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
        drop(archive);
        for (member, bytes) in &members {
            let staged = reopened.sources().get(member).expect("the member is saved");
            assert_eq!(staged.role, lince_ailuros_package::Role::Evidence, "{member}");
            assert_eq!(&staged.bytes, bytes, "{member} reads back byte for byte");
        }
        let record: J = serde_json::from_slice(&members[1].1).expect("the record is JSON");
        assert_eq!(record["unit"], bound.unit.as_str());
        assert_eq!(record["session"], bound.session);
        assert_eq!(record["receiver"]["error_ns"], 500_000);
        let read = Bindings::read(reopened.bytes_of(file::PATH)).expect("the record reads");
        assert_eq!(read.interface(&placement), Some(&interface));
        assert_eq!(
            reopened.sources().get(file::PATH).map(|s| s.role),
            Some(lince_ailuros_package::Role::Source),
            "the expected interface is design data"
        );
    }

    /// The live Rule a bound placement's observations would drive: it takes live observations of
    /// `binding`'s unit, in its session, at most [`FRESH_MS`] old, and asks the device to act on
    /// each one that qualifies. Counted here, never granted.
    fn rule(binding: &Binding, now_ms: u64) -> Requirement {
        Requirement {
            unit: binding.unit.clone(),
            installation: recording::installation(&binding.placement, binding.session),
            max_age_ns: FRESH_MS * 1_000_000,
            origin: Origin::Live,
            last_sequence: None,
            now_ns: now_ms * 1_000_000,
        }
    }

    /// Ailuros 03 `bench_replay`: the five rows through `Replay observations`' own decision, on a
    /// project reopened from its archive with no Cell, credential, camera or Signal. Only the
    /// first row qualifies and none of the others replaces it. Not one replayed row reaches the
    /// live Rule, a live consumer or a device. Rebinding changes the session: the old session's
    /// delayed rows are then refused as unbound, and still nothing live is reached. The replay
    /// stages nothing.
    #[test]
    fn bench_replay() {
        let offered = karma::choices(&karma_rows());
        let a = device_of(offered.iter().find(|c| c.name == "A").expect("A is offered"));
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let here = place(&mut session, 1).remove(0);
        install(&mut session, &here, "A", 1);
        let placement = named(&here);
        let first = bind_in(&mut session, &here, CAM, &a).expect("camera A binds");
        assert_eq!(first.session, 1, "only head A, session 1, is selected");
        let dir = tempfile::tempdir().expect("a scratch directory");
        let path = dir.path().join("Bench.ailuros");
        let outcome = session
            .save_revision(&path, Expectation::absent())
            .expect("the save");
        assert!(matches!(outcome, SaveOutcome::Saved { .. }), "{outcome:?}");
        drop(session);

        // Reopened from the archive alone: nothing in this test can reach hardware.
        let mut archive = Archive::open_path(&path).expect("the archive opens");
        let (mut reopened, _) = Session::open(&mut archive, Limits::DEFAULT).expect("it reopens");
        drop(archive);
        let staged_before: Vec<(String, Vec<u8>)> = reopened
            .sources()
            .iter()
            .map(|(p, s)| (p.clone(), s.bytes.clone()))
            .collect();

        let one = rehearse_in(&reopened, &placement, "A placement", "bench.csv", RECORDING.as_bytes())
            .expect("the recording replays");
        let words: Vec<&str> = one.decisions.iter().map(|d| d.verdict.word()).collect();
        assert_eq!(
            words,
            ["accept", "duplicate", "stale", "wrong_unit", "unbound_session"]
        );
        assert_eq!(one.accepted(), 1, "accept exactly one event");
        let held = one.latest().expect("the first row is held");
        assert_eq!((held.line, held.sequence, held.age_ms()), (2, 40, Some(90)));
        assert_eq!(
            one.decisions[2].verdict,
            Verdict::Stale {
                age_ns: 101_000_000,
                limit_ns: 100_000_000
            },
            "stale by one millisecond, and says so"
        );

        // The live Rule and the device: offered every replayed row, it takes none.
        let origin = Origin::Replay {
            recording: one.recording.clone(),
        };
        let live = |rehearsal: &Rehearsal, binding: &Binding| -> usize {
            rehearsal
                .decisions
                .iter()
                .filter(|d| {
                    let obs = recording::observed(&d.row, &rehearsal.bound, &origin);
                    qualifies(&obs, &rule(binding, d.row.receive_ms))
                })
                .count()
        };
        assert_eq!(live(&one, &first), 0, "the Rule is never triggered by a replay");
        assert_eq!(
            (one.consumers_reached, one.device_actions, one.karma_grants),
            (0, 0, 0),
            "zero live messages, zero device actions, zero Karma grants"
        );
        // The same first row, had it arrived live, would have driven the Rule: the refusal above
        // is the replay's origin, not the row.
        let as_live = recording::observed(&one.decisions[0].row, &one.bound, &Origin::Live);
        assert!(qualifies(&as_live, &rule(&first, 1_090)));

        // Change the session: rebinding A starts session 2, and session 1's delayed rows are
        // refused as unbound. Row 5, session 2's own, is the one that qualifies now.
        let second = bind_in(&mut reopened, &here, CAM, &a).expect("A binds again");
        assert_eq!(second.session, 2);
        let two = rehearse_in(&reopened, &placement, "A placement", "bench.csv", RECORDING.as_bytes())
            .expect("the recording replays again");
        let words: Vec<&str> = two.decisions.iter().map(|d| d.verdict.word()).collect();
        assert_eq!(
            words,
            ["unbound_session", "unbound_session", "unbound_session", "wrong_unit", "accept"]
        );
        assert_eq!(two.latest().map(|r| r.line), Some(6));
        assert_eq!(live(&two, &second), 0, "still no Rule triggered");
        assert_eq!(
            (two.consumers_reached, two.device_actions, two.karma_grants),
            (0, 0, 0)
        );

        // A replay stages nothing: only the rebinding changed the project.
        let staged_after: Vec<(String, Vec<u8>)> = reopened
            .sources()
            .iter()
            .filter(|(p, _)| p.as_str() != file::PATH)
            .map(|(p, s)| (p.clone(), s.bytes.clone()))
            .collect();
        let before_without: Vec<(String, Vec<u8>)> = staged_before
            .into_iter()
            .filter(|(p, _)| p.as_str() != file::PATH)
            .collect();
        assert_eq!(staged_after, before_without);
        assert!(
            !reopened.sources().keys().any(|p| p.starts_with("evidence/")),
            "a replay is never kept as evidence"
        );
    }

    use lince_av::feed::observation::{Origin, Requirement, qualifies};
    use lince_av::feed::recording::Row;

    /// Ailuros 03, reusing enrollment and connecting the Rust firmware workflow: a builder's own
    /// controller exports its firmware folder, Karma enrolls device `e_c` from it, and the record
    /// is staged in the project as 14 stages it. The C3 scalar head is then bound at that
    /// placement: another device is refused, because the firmware enrolled `e_c` there, and `e_c`
    /// binds and is named the bound unit by `Firmware identity`. A camera sample kept as
    /// evidence reads back as a recorded sample, with the frame size its JPEG header states
    /// (written out by hand), never as live.
    #[test]
    fn bench_observation_identity_follows_the_firmware_workflow() {
        use super::super::firmware::origin::tests::project;
        use super::super::firmware::origin::{export_files, record_in};
        use lince_ailuros::firmware::origin::{self as folder, Origin as FolderOrigin};

        let (mut session, controller) = project();
        let files = export_files(&session, &controller).expect("an export");
        let (_, origin_bytes) = files.last().expect("the origin is written last");
        let found = FolderOrigin::read(origin_bytes).expect("the origin reads");
        let enrolled = folder::enrollment(
            &found,
            None,
            "e_c",
            1,
            "pk-c",
            folder::Said {
                authorized: "this Cell's own Karma access, asked from this program",
                evidence: "key pk-c saved as device e_c at revision 1, its access disabled",
                at: "2026-12-18T00:00:01Z",
            },
        );
        record_in(
            &mut session,
            &json!({
                "origin": found,
                "record": String::from_utf8(enrolled.bytes().unwrap()).unwrap(),
            }),
        )
        .expect("the enrollment is staged");

        let (target, head) = from_karma::targets_in(&session)
            .into_iter()
            .find(|(t, _)| t.placement == controller.placement)
            .expect("the controller's placement is listed");
        install(&mut session, &head, "C3-1", 1);
        let device = |uid: &str, name: &str| {
            Candidate::Karma(Device {
                uid: uid.into(),
                name: name.into(),
                signal: format!("r_{uid}"),
                stream: None,
            })
        };
        assert!(
            firmware_identity(&session, &target.placement, None)
                .contains("enrolled device e_c · nothing is bound here yet")
        );
        let refused = bind_in(&mut session, &head, Profile::Esp32C3, &device("e_x", "X"))
            .expect_err("the firmware enrolled another identity here");
        assert!(refused.contains("enrolled device e_c"), "{refused}");
        let bound = bind_in(&mut session, &head, Profile::Esp32C3, &device("e_c", "C"))
            .expect("the enrolled head binds");
        let line = firmware_identity(&session, &target.placement, Some(&bound));
        assert!(line.contains("enrolled device e_c, the bound unit"), "{line}");
        assert!(line.starts_with(&controller.path(folder::ENROLLMENT_FILE)), "{line}");

        // A camera placement: its consented sample, kept, reads back as a recorded sample.
        let [camera] = <[ObjectRef; 1]>::try_from(place(&mut session, 1)).expect("one placement");
        install(&mut session, &camera, "CAM-1", 2);
        let a = device_of(
            karma::choices(&karma_rows())
                .iter()
                .find(|c| c.name == "A")
                .expect("A is offered"),
        );
        bind_in(&mut session, &camera, CAM, &a).expect("camera A binds");
        let id = named(&camera);
        let mut all = Bindings::read(session.bytes_of(file::PATH)).expect("the record reads");
        all.retain(&id, Retention::Consented).expect("bound");
        stage(&mut session, &all, "Retain consented samples").expect("the choice stages");
        // SOI, an APP0 of 16 bytes, then SOF0: precision 8, height 480, width 640.
        let jpeg: [u8; 33] = [
            0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1,
            0, 0, 0xff, 0xc0, 0x00, 0x11, 0x08, 0x01, 0xe0, 0x02, 0x80, 0x03, 0x01, 0xff, 0xd9,
        ];
        let members = all
            .evidence(
                &id,
                &file::Sample {
                    signer: Some(("e_a", 1)),
                    sequence: 9,
                    captured_at_ms: 1_000,
                    content_type: "image/jpeg",
                    bytes: &jpeg,
                    timing: Some(file::Timing {
                        device_ns: 1_000_000_000,
                        monotonic_ns: 1_040_000_000,
                        offset_ns: 40_000_000,
                        drift_ppm: 0.0,
                        error_ns: 1_000_000,
                    }),
                    age_ns: 40_000_000,
                    verdict: "fresh",
                    calibration: None,
                    raw: None,
                },
            )
            .expect("a consented sample of the bound unit");
        keep_in(&mut session, &members).expect("kept");
        let (path, kept, body) = newest_kept(&session, &id, 1).expect("the kept sample");
        assert_eq!(path, members[1].0);
        assert_eq!(body.as_deref().and_then(observed::jpeg_size), Some([640, 480]));
        let shown = observed::from_kept(&kept, &path, body.as_deref(), None);
        assert!(!shown.keepable(), "a recorded sample is never kept again as live");
        let line = shown.line();
        for part in [
            "recorded sample · read back from evidence/bench/",
            "device e_a on Signal r_camera_a",
            "frame 640×480 px",
            "sequence 9",
            "40 ms old ± 1 ms · at most 100 ms accepted · fresh when kept",
            "connection: none",
        ] {
            assert!(line.contains(part), "{part:?} in {line}");
        }
    }

    /// Ailuros 03, a disconnected rehearsal with recorded observations: the operator retains a
    /// scalar head's signed readings and a USB camera's frames, as `Keep sample` keeps what each
    /// session holds, and `Rehearse kept samples` decides them on their own recorded clocks. The
    /// expected decisions are worked out by hand from the kept ages and the interfaces' limits
    /// (2000 ms for a reading, 100 ms for a frame). The rehearsal reads the project alone: it is
    /// the same twice, the same after save and reopen with no Cell, credential or camera, and it
    /// reaches no consumer, device or grant. A rebinding leaves the old session's samples
    /// `unbound_session`.
    #[test]
    fn bench_offline_rehearsal_replays_kept_scalar_and_usb_samples() {
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let [head, camera] = <[ObjectRef; 2]>::try_from(place(&mut session, 2)).expect("two");
        install(&mut session, &head, "T-1", 1);
        install(&mut session, &camera, "U-1", 2);
        let t = Candidate::Karma(Device {
            uid: "e_t".into(),
            name: "T".into(),
            signal: "r_e_t".into(),
            stream: None,
        });
        let usb = Candidate::Workspace(lince_ailuros::bench::LocalCamera {
            name: "USB Camera".into(),
        });
        bind_in(&mut session, &head, Profile::Esp32C3, &t).expect("the head binds");
        bind_in(&mut session, &camera, Profile::UsbCamera, &usb).expect("the camera binds");
        let (h, c) = (named(&head), named(&camera));
        let all = Bindings::read(session.bytes_of(file::PATH)).expect("the record");
        let (head_binding, head_interface) = (
            all.of(&h).cloned().expect("the head is bound"),
            all.interface(&h).cloned().expect("the head's interface"),
        );
        let retain = |session: &mut Session, placement: &str| {
            let mut all = Bindings::read(session.bytes_of(file::PATH)).expect("the record");
            all.retain(placement, Retention::Consented).expect("bound");
            stage(session, &all, "Retain consented samples").expect("the choice stages");
        };
        let reading = |sequence: u64, value: &str, received_at_ms: i64, age_ms: u64| {
            heads::Held::Reading {
                device: "e_t".into(),
                key_epoch: 1,
                sequence,
                value: value.into(),
                received_at_ms,
                age_ns: age_ms * 1_000_000,
                verdict: if age_ms <= 2_000 { "fresh" } else { "stale" }.into(),
                content_type: "text/decimal",
                timing: None,
                measured: file::measured(&head_interface, &head_binding, value)
                    .expect("a count is a reading of a counts placement"),
            }
        };
        let frame = |index: u64, captured_ms: i64, age_ms: u64| heads::Held::Frame {
            frame: lince_av::camera::Frame {
                size: [4, 2],
                rgb: (0..24u8).map(|v| v * 10).collect(),
                at: 2_000_000_000,
                error_ns: Ok(5_000_000),
                index,
            },
            sequence: index,
            captured_ms,
            age_ns: age_ms * 1_000_000,
            verdict: if age_ms <= 100 { "fresh" } else { "stale" }.into(),
        };

        // Nothing is retained until the operator chooses to.
        let refused = keep_held(&mut session, &c, &frame(7, 5_000, 40), None).expect_err("no consent");
        assert!(refused.contains("retains nothing"), "{refused}");
        retain(&mut session, &h);
        retain(&mut session, &c);
        let (sequence, body) = keep_held(&mut session, &h, &reading(41, "2048", 10_000, 1_500), None)
            .expect("a fresh reading is kept");
        assert_eq!(sequence, 41);
        assert!(body.ends_with("/session-1/sequence-41.txt"), "{body}");
        assert_eq!(session.bytes_of(&body), Some(&b"2048"[..]));
        keep_held(&mut session, &h, &reading(42, "2050", 12_000, 2_500), None).expect("kept stale");
        keep_held(&mut session, &c, &frame(7, 5_000, 40), None).expect("a frame is kept");
        keep_held(&mut session, &c, &frame(8, 5_100, 150), None).expect("a late frame is kept");
        let again = keep_held(&mut session, &c, &frame(8, 5_100, 150), None).expect_err("kept once");
        assert!(again.contains("already recorded"), "{again}");
        // A camera that reopens numbers its frames on past the kept ones.
        let (_, newest, _) = newest_kept(&session, &c, 1).expect("frames are kept");
        assert_eq!(newest.sequence + 1, 9);

        let decided = |o: &offline::Offline| -> Vec<(u64, u32, &'static str)> {
            o.rehearsal
                .decisions
                .iter()
                .map(|d| (d.row.sequence, d.row.session, d.verdict.word()))
                .collect()
        };
        let heads_offline = offline::rehearse(&session, &h, "the head").expect("it rehearses");
        assert_eq!(decided(&heads_offline), [(41, 1, "accept"), (42, 1, "stale")]);
        let shown = heads_offline.shown.clone().expect("the accepted reading is shown");
        assert!(!shown.keepable(), "a rehearsed sample is never kept again as live");
        let line = shown.line();
        for part in [
            "recorded sample · read back from evidence/bench/",
            "device e_t on Signal r_e_t, signed under key epoch 1, as kept",
            "reading 2048 · unit: ADC counts (12-bit, 0–4095, uncalibrated)",
            "sequence 41",
            "on the Cell's clock",
            "1500 ms old · at most 2000 ms accepted · fresh when kept",
        ] {
            assert!(line.contains(part), "{part:?} in {line}");
        }
        let frames = offline::rehearse(&session, &c, "the camera").expect("it rehearses");
        assert_eq!(decided(&frames), [(7, 1, "accept"), (8, 1, "stale")]);
        let latest = frames.latest().expect("frame 7 was accepted");
        assert_eq!(latest.record.camera.as_deref(), Some("USB Camera"));
        assert_eq!(latest.record.device, None);
        assert_eq!(latest.record.receiver.unwrap().error_ns, 5_000_000);
        assert_eq!(latest.record.validity_ns, Some([1_995_000_000, 2_105_000_000]));
        assert_eq!(observed::jpeg_size(&latest.body), Some([4, 2]));
        let (size, rgba) = offline::picture(latest).expect("the kept frame decodes");
        assert_eq!((size, rgba.len()), (live::PREVIEW, (size[0] * size[1] * 4) as usize));
        let line = frames.shown.as_ref().expect("shown").line();
        assert!(line.contains("camera \"USB Camera\" attached to the computer"), "{line}");
        assert!(line.contains("frame 4×2 px"), "{line}");
        for o in [&heads_offline, &frames] {
            let r = &o.rehearsal;
            assert_eq!((r.consumers_reached, r.device_actions, r.karma_grants), (0, 0, 0));
        }

        // Reproducible: again, and after save and reopen with nothing connected.
        let twice = offline::rehearse(&session, &h, "the head").expect("again");
        assert_eq!(twice.rehearsal, heads_offline.rehearsal);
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
        let after = offline::rehearse(&reopened, &h, "the head").expect("offline after reopen");
        assert_eq!(after.rehearsal, heads_offline.rehearsal);
        assert_eq!(after.shown, heads_offline.shown);
        let after = offline::rehearse(&reopened, &c, "the camera").expect("offline after reopen");
        assert_eq!(after.rehearsal, frames.rehearsal);

        // A rebinding starts session 2: the samples of session 1 no longer qualify.
        bind_in(&mut reopened, &head, Profile::Esp32C3, &t).expect("rebinds");
        retain(&mut reopened, &h);
        keep_held(&mut reopened, &h, &reading(43, "2047", 14_000, 500), None).expect("kept");
        let rebound = offline::rehearse(&reopened, &h, "the head").expect("it rehearses");
        assert_eq!(
            decided(&rebound),
            [(41, 1, "unbound_session"), (42, 1, "unbound_session"), (43, 2, "accept")]
        );
    }

    /// Ailuros 16, "Extend Camera feeds and the Ailuros Signal receiver to associate observations
    /// with an actual sensor occurrence, calibration, capture time, clock uncertainty, sequence
    /// and validity interval. Support a camera alongside temperature, airflow and inertial
    /// readings. Preserve raw readings, correction curves, units and uncertainty where retention
    /// is authorized."
    ///
    /// One Cell receiver, on a deterministic clock, times a camera board's frame and three heads'
    /// samples: a C3 sending ADC counts at a temperature placement, corrected through
    /// 0 → −40 °C and 4095 → 125 °C; an airflow head in litres a minute; and an inertial head's
    /// six axes on its stream. Each observation names its placement, unit, installation,
    /// calibration revision, sequence, capture ± bound and validity window. Every expected number
    /// is worked by hand: the receiver places a capture at the least observed delay, its bound is
    /// half the stamp's quantum (½ ms for a millisecond frame stamp, ½ s for a reading's
    /// seconds), its window opens at the earliest capture for twice the bound plus the
    /// placement's limit (100 ms for a camera, 2000 ms for a head); 2048 counts on that curve are
    /// −40 + 2048 × 165 / 4095 = 42.520146… °C = 315.670146… K; 12.0 L/min is 12 / 60 000 =
    /// 0.0002 m³/s; a decimal known to its last digit q has a standard uncertainty of q / √12.
    /// The raw block is kept with the reading under consent and withheld under Retain nothing;
    /// a quantity of the wrong kind, a reading of the wrong count and one outside the curve are
    /// refused by name.
    #[test]
    fn sensing_observations_name_their_sensor_calibration_timing_and_raw_reading() {
        const MS: u64 = 1_000_000;
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let [camera, thermo, flow, imu] =
            <[ObjectRef; 4]>::try_from(place(&mut session, 4)).expect("four placements");
        for (object, serial, at) in [
            (&camera, "U-CAM", 1),
            (&thermo, "U-T", 2),
            (&flow, "U-F", 3),
            (&imu, "U-I", 4),
        ] {
            install(&mut session, object, serial, at);
        }
        let device = |uid: &str, stream: Option<&str>| {
            Candidate::Karma(Device {
                uid: uid.into(),
                name: uid.into(),
                signal: format!("r_{uid}"),
                stream: stream.map(|value_type| Stream {
                    value_type: value_type.into(),
                    upstream: false,
                }),
            })
        };
        bind_in(&mut session, &camera, CAM, &device("e_cam", Some("jpeg"))).expect("camera");
        for (object, uid) in [(&thermo, "e_t"), (&flow, "e_f"), (&imu, "e_i")] {
            bind_in(&mut session, object, Profile::Esp32C3, &device(uid, None)).expect("a head");
        }
        let [cam, t, f, i] = [&camera, &thermo, &flow, &imu].map(named);

        // Set measure: a quantity of the other kind is refused by its name.
        let mut all = Bindings::read(session.bytes_of(file::PATH)).expect("the record");
        let wrong = all.measure(&cam, "temperature °C").expect_err("a camera measures frames");
        assert!(
            wrong.contains("temperature") && wrong.contains("expects a camera's frames"),
            "{wrong}"
        );
        let wrong = all.measure(&t, "frames").expect_err("a head measures no frames");
        assert!(wrong.contains("frames come from a camera"), "{wrong}");
        let wrong = all
            .measure(&i, "inertial from counts 0=0 1=1")
            .expect_err("six axes take no one curve");
        assert!(wrong.contains("take no correction curve"), "{wrong}");
        all.measure(&t, "temperature C from counts 0=-40 4095=125")
            .expect("a corrected temperature");
        all.measure(&f, "airflow l/min").expect("an airflow");
        all.measure(&i, "inertial").expect("an inertial head");
        stage(&mut session, &all, "Set measure").expect("the measures stage");

        // Saved in bench/devices.json and read back from the reopened archive.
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
        let all = Bindings::read(reopened.bytes_of(file::PATH)).expect("the record reads");
        let interface = |id: &str| all.interface(id).cloned().expect("an interface");
        let binding = |id: &str| all.of(id).cloned().expect("a binding");
        assert_eq!(
            interface(&t).measure(),
            file::Measure {
                quantity: Quantity::Temperature,
                unit: Some("°C".into()),
            }
        );
        assert_eq!(
            binding(&t).correction,
            Some(file::Correction {
                sent: "counts".into(),
                curve: vec![[0.0, -40.0], [4095.0, 125.0]],
            })
        );
        assert_eq!(interface(&f).measure().unit.as_deref(), Some("L/min"));
        assert_eq!(interface(&i).content_type, file::INERTIAL);
        assert_eq!(interface(&cam).measure().quantity, Quantity::Frames);

        // The Cell's receiver times each arrival at 1 900 000 000 250 ms on its clock.
        let clock =
            nucleus::execution::Execution::new([16; 32], 1_900_000_000_250).expect("a clock");
        let receiver = engine::ailuros::receiver::Receiver::default();
        let (frame, temperature, airflow, inertial) = clock.with(|| {
            (
                receiver.receive_picture("e_cam", 1, 7, 1_900_000_000_210),
                receiver.receive("e_t", 1, 41, 1_900_000_000),
                receiver.receive("e_f", 1, 12, 1_900_000_000),
                receiver.receive_picture("e_i", 1, 3, 1_900_000_000_240),
            )
        });
        // A reading's timing travels in its fact payload and reads back whole.
        let stored = |r: &engine::ailuros::receiver::Received| {
            engine::ailuros::receiver::Received::timing_of(&r.json()).expect("the timing")
        };
        assert_eq!(stored(&temperature), temperature.timing);
        let arrived = 1_900_000_000_250 * MS;

        let revision = |object: &ObjectRef| calibrate::revision_of(reopened.scene(), object);
        let revisions = [&camera, &thermo, &flow, &imu].map(revision);
        assert_eq!(
            revisions,
            [
                "U-CAM installed from 1 · no pose calibration",
                "U-T installed from 2 · no pose calibration",
                "U-F installed from 3 · no pose calibration",
                "U-I installed from 4 · no pose calibration",
            ]
        );
        let at = |object: &ObjectRef, id: &str, calibration: &str| observed::Occurrence {
            occurrence: describe(object),
            installation: recording::installation(id, 1),
            calibration: calibration.to_owned(),
        };

        // The camera board's frame: captured 40 ms before it arrived, stamped in milliseconds.
        let seen = live::observation(
            observation::SensorRef::occurrence(&describe(&camera)).with_unit("U-CAM"),
            &recording::installation(&cam, 1),
            &live::Bound {
                binding: binding(&cam),
                content_type: "image/jpeg".into(),
                limit_ns: 100 * MS,
                calibration: revisions[0].to_owned(),
            },
            7,
            &frame.timing,
        );
        // The three heads' samples, read as their placements' quantities.
        let (t_measured, t_seen) = observed::scalar(
            &at(&thermo, &t, &revisions[1]),
            &binding(&t),
            &interface(&t),
            41,
            "2048",
            &stored(&temperature),
        )
        .expect("a corrected temperature");
        let (f_measured, f_seen) = observed::scalar(
            &at(&flow, &f, &revisions[2]),
            &binding(&f),
            &interface(&f),
            12,
            "12.0",
            &stored(&airflow),
        )
        .expect("an airflow");
        let (i_measured, i_seen) = observed::scalar(
            &at(&imu, &i, &revisions[3]),
            &binding(&i),
            &interface(&i),
            3,
            "0.00,0.00,9.81,0.000,0.000,0.500",
            &inertial.timing,
        )
        .expect("six axes");

        // Occurrence, unit, installation, calibration, sequence, capture ± bound, validity.
        let identity = |o: &observation::Observation<observation::Reading>| {
            (
                o.sensor.occurrence.clone(),
                o.sensor.unit.clone(),
                o.installation.clone(),
                o.calibration.clone(),
                o.sequence,
                o.origin.clone(),
            )
        };
        let timed = |c: &observation::Capture, v: &observation::Validity| {
            (c.device_ns, c.monotonic_ns, c.offset_ns, c.error_ns, v.from_ns, v.to_ns)
        };
        assert_eq!(
            (
                seen.sensor.occurrence.clone(),
                seen.sensor.unit.clone(),
                seen.installation.clone(),
                seen.calibration.clone(),
                seen.sequence
            ),
            (
                describe(&camera),
                Some("U-CAM".to_owned()),
                format!("{cam}/1"),
                revisions[0].to_owned(),
                7
            )
        );
        assert_eq!(
            timed(&seen.captured, &seen.validity),
            (
                1_900_000_000_210 * MS,
                arrived,
                40_000_000,
                40 * MS,
                arrived - 40 * MS,
                arrived + 40 * MS + 100 * MS
            )
        );
        for (o, object, id, unit, sequence, calibration) in [
            (&t_seen, &thermo, &t, "U-T", 41, &revisions[1]),
            (&f_seen, &flow, &f, "U-F", 12, &revisions[2]),
            (&i_seen, &imu, &i, "U-I", 3, &revisions[3]),
        ] {
            assert_eq!(
                identity(o),
                (
                    describe(object),
                    Some(unit.to_owned()),
                    format!("{id}/1"),
                    calibration.to_owned(),
                    sequence,
                    observation::Origin::Live
                )
            );
        }
        // A reading stamped in whole seconds, 250 ms before its arrival: bound ½ s.
        for o in [&t_seen, &f_seen] {
            assert_eq!(
                timed(&o.captured, &o.validity),
                (
                    1_900_000_000 * 1_000 * MS,
                    arrived,
                    250_000_000,
                    500 * MS,
                    arrived - 500 * MS,
                    arrived - 500 * MS + 1_000 * MS + 2_000 * MS
                )
            );
        }
        // The inertial head's stream is stamped in milliseconds, 10 ms before arrival.
        assert_eq!(
            timed(&i_seen.captured, &i_seen.validity),
            (
                1_900_000_000_240 * MS,
                arrived,
                10_000_000,
                10 * MS,
                arrived - 10 * MS,
                arrived + 10 * MS + 2_000 * MS
            )
        );
        // At 60 ms after delivery the 40 ms already in flight reaches the
        // limit exactly. Waiting 90 ms after delivery is too late.
        assert_eq!(seen.usable(arrived + 60 * MS, 100 * MS), observation::Usable::Yes);
        assert_eq!(
            seen.usable(arrived + 90 * MS, 100 * MS),
            observation::Usable::Stale {
                age_ns: 130 * MS,
                limit_ns: 100 * MS
            }
        );
        assert_eq!(t_seen.usable(arrived + 90 * MS, 2_000 * MS), observation::Usable::Yes);
        assert_eq!(
            t_seen.usable(arrived + 1_600 * MS, 2_000 * MS),
            observation::Usable::Stale {
                age_ns: 2_100 * MS,
                limit_ns: 2_000 * MS
            }
        );

        // The values, in the units the observations keep them in.
        let observation::Reading::Temperature(kelvin) = t_seen.value else {
            panic!("a temperature: {:?}", t_seen.value)
        };
        assert!((kelvin - 315.670_146_520_146_5).abs() < 1e-9, "{kelvin}");
        let observation::Reading::Airflow(flow_m3s) = f_seen.value else {
            panic!("an airflow: {:?}", f_seen.value)
        };
        assert!((flow_m3s - 0.000_2).abs() < 1e-15, "{flow_m3s}");
        assert_eq!(
            i_seen.value,
            observation::Reading::Inertial([0.0, 0.0, 9.81, 0.0, 0.0, 0.5])
        );
        for (measured, uncertainty) in [
            (&t_measured, 0.288_675_134_594_812_9),
            (&f_measured, 0.028_867_513_459_481_29),
            (&i_measured, 0.002_886_751_345_948_129),
        ] {
            assert!(
                (measured.uncertainty - uncertainty).abs() < 1e-12,
                "{} against {uncertainty}",
                measured.uncertainty
            );
        }
        assert_eq!((t_measured.raw.clone(), t_measured.sent.as_str()), (vec![2048.0], "counts"));
        assert_eq!(f_measured.sent, "L/min");

        // Refused by name: one value where six are measured, and a count outside the curve.
        let short = observed::scalar(
            &at(&imu, &i, &revisions[3]),
            &binding(&i),
            &interface(&i),
            4,
            "9.81",
            &inertial.timing,
        )
        .expect_err("one value is no inertial reading");
        assert!(short.contains("inertial, which takes 6"), "{short}");
        let beyond = observed::scalar(
            &at(&thermo, &t, &revisions[1]),
            &binding(&t),
            &interface(&t),
            42,
            "5000",
            &stored(&temperature),
        )
        .expect_err("past the curve");
        assert!(beyond.contains("outside the correction curve"), "{beyond}");

        // Keep sample: the raw block is withheld until the session retains consented samples.
        let held = heads::Held::Reading {
            device: "e_t".into(),
            key_epoch: 1,
            sequence: 41,
            value: "2048".into(),
            received_at_ms: 1_900_000_000_250,
            age_ns: 90 * MS,
            verdict: "fresh".into(),
            content_type: "text/decimal",
            timing: Some(file::Timing {
                device_ns: temperature.timing.device_ns,
                monotonic_ns: temperature.timing.monotonic_ns,
                offset_ns: temperature.timing.offset_ns,
                drift_ppm: temperature.timing.drift_ppm,
                error_ns: temperature.timing.error_ns,
            }),
            measured: t_measured.clone(),
        };
        let withheld = retained(&binding(&t), &t_measured).expect_err("nothing is retained");
        assert_eq!(withheld.reason, Retention::Nothing.describe());
        let refused = keep_held(&mut reopened, &t, &held, Some(revisions[1].as_str()))
            .expect_err("nothing is kept without consent");
        assert!(refused.contains("retains nothing"), "{refused}");
        let mut consented = Bindings::read(reopened.bytes_of(file::PATH)).expect("the record");
        consented.retain(&t, Retention::Consented).expect("bound");
        stage(&mut reopened, &consented, "Retain consented samples").expect("the choice");
        let (_, body) = keep_held(&mut reopened, &t, &held, Some(revisions[1].as_str()))
            .expect("kept under consent");
        assert_eq!(reopened.bytes_of(&body), Some(&b"2048"[..]));
        let (_, kept, _) = newest_kept(&reopened, &t, 1).expect("the timing record");
        let raw = kept.raw.clone().expect("the raw block is kept under consent");
        assert_eq!(raw.samples, vec![2048.0]);
        assert_eq!(raw.correction, vec![[0.0, -40.0], [4095.0, 125.0]]);
        assert_eq!(raw.unit, "counts");
        assert!((raw.uncertainty - 0.288_675_134_594_812_9).abs() < 1e-12);
        assert_eq!(kept.calibration.as_deref(), Some(revisions[1].as_str()));
        assert_eq!(kept.receiver.map(|r| r.error_ns), Some(500 * MS));
        assert_eq!(
            kept.validity_ns,
            Some([arrived - 500 * MS, arrived - 500 * MS + 3_000 * MS])
        );
    }
}
