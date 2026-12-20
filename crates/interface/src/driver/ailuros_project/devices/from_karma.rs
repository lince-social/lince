//! Karma Castle's **Add to Ailuros project** (Ailuros 03, the shortest usable path): an existing
//! device is added to a project from Karma Castle, under the profile the person selects, and bound
//! to the unit installed at the placement they choose.
//!
//! - [`register`] sets [`BenchProjects`], Karma's way to the projects open in this window, when the
//!   first Ailuros Project view mounts its bench device controls.
//! - [`targets_in`] lists every placement of a project with the unit Physical units installed there
//!   and what is bound to it now.
//! - [`bind_target`] binds the chosen unit through the same [`super::bind_in`] as `Bind device`:
//!   one `Edit::Source` of `bench/devices.json`, undoable, a new session that retains nothing,
//!   present and inactive.
//! - The cameras of the computer running the Workspace are listed through the media adapter's
//!   own camera list ([`cameras`]); a camera is kept by the name that computer gives it, never by
//!   its index or path.
//!
//! Adding enables nothing: an enrolled device's access stays Karma's own action.

use std::rc::Rc;

use lince_ailuros::bench::{Bindings, Candidate, LocalCamera, Profile};
use lince_ailuros_project::ProjectId;
use lince_ailuros_project::objects::{Discipline, ObjectKey, ObjectRef};
use lince_ailuros_project::session::Session;
use lince_content::runs::RunState;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_life::karma::ailuros::{Adding, BenchProjects, Cameras, ProfileChoice, Target};
use lince_media_components::{Request, request};

use super::super::{Shared, describe};
use super::{bench, bind_in, bound_anew, bound_words, device_of, file, id_of};

/// Lets Karma Castle add units to the projects open here. Once per World.
pub(super) fn register(w: &mut World) {
    if w.ext::<BenchProjects>().is_none() {
        w.set_ext(Rc::new(BenchProjects {
            profiles,
            targets,
            cameras,
            bind,
        }));
    }
}

/// Every device profile, the two to begin with first.
fn profiles() -> Vec<ProfileChoice> {
    Profile::ALL
        .into_iter()
        .map(|profile| ProfileChoice {
            id: profile.id().to_owned(),
            line: profile.line(),
        })
        .collect()
}

/// The projects open in this window, once each, through the views that show them.
fn open(w: &mut World) -> Vec<Rc<Shared>> {
    let items: Vec<ItemId> = bench(w).views.borrow().clone();
    let mut found: Vec<Rc<Shared>> = Vec::new();
    for item in items {
        let Some(view) = super::super::view_of(w, item) else {
            continue;
        };
        let Some(shared) = view.shared(w) else {
            continue;
        };
        if !found.iter().any(|s| s.project == shared.project) {
            found.push(shared);
        }
    }
    found
}

/// Every placement of every open project.
fn targets(w: &mut World) -> Vec<Target> {
    open(w)
        .iter()
        .flat_map(|shared| {
            let session = shared.session.borrow();
            targets_in(&session)
                .into_iter()
                .map(|(target, _)| target)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The placements of `session`'s scene, each with the unit installed there and its binding now.
pub(super) fn targets_in(session: &Session) -> Vec<(Target, ObjectRef)> {
    let bound = Bindings::read(session.bytes_of(file::PATH));
    let scene = session.scene();
    scene
        .placements
        .iter()
        .filter_map(|(slot, placed)| {
            let object = ObjectRef::new(
                session.project().clone(),
                Vec::new(),
                Discipline::Assembly,
                ObjectKey::Placement(*slot),
            )
            .ok()?;
            let placement = id_of(&object, slot);
            let design = scene
                .definitions
                .get(&placed.definition)
                .map_or_else(|| "a placement".to_owned(), |d| (*d.name).to_owned());
            let unit = placed.installed().map_or_else(
                || "no unit installed · install its serial in Physical units first".to_owned(),
                |installation| format!("unit {} installed", &*installation.unit),
            );
            let binding = match &bound {
                Ok(all) => all.of(&placement).map_or_else(
                    || "nothing bound".to_owned(),
                    |b| format!("bound: {} · session {}", b.source_line(), b.session),
                ),
                Err(why) => format!("its bench record does not read: {why}"),
            };
            let line = format!(
                "{} · {design} · {} · {unit} · {binding}",
                session.display(),
                describe(&object)
            );
            Some((
                Target {
                    project: session.project().0.clone(),
                    placement,
                    line,
                },
                object,
            ))
        })
        .collect()
}

/// The source Karma's unit names.
fn candidate_of(adding: &Adding) -> Candidate {
    match adding {
        Adding::Device(choice) => device_of(choice),
        Adding::Camera(name) => Candidate::Workspace(LocalCamera { name: name.clone() }),
    }
}

/// Binds `adding`, selected as a unit of profile `profile`, to `placement` of `session`, and
/// answers what the person is told. Refused whole, with nothing staged.
pub(super) fn bind_target(
    session: &mut Session,
    placement: &str,
    profile: &str,
    adding: &Adding,
) -> Result<(String, String), String> {
    let profile = Profile::parse(profile)?;
    let Some((_, object)) = targets_in(session)
        .into_iter()
        .find(|(target, _)| target.placement == placement)
    else {
        return Err(format!(
            "placement {placement} is not in this revision of the project; refresh the placements"
        ));
    };
    let previous = Bindings::read(session.bytes_of(file::PATH))?
        .of(placement)
        .map(|b| b.profile);
    let binding = bind_in(session, &object, profile, &candidate_of(adding))?;
    let mut said = bound_words(&binding, &object, previous);
    if let Adding::Device(choice) = adding
        && !(choice.enabled && !choice.expired)
    {
        said.push_str(" Its access in Karma is not enabled, so nothing will arrive until it is.");
    }
    Ok((binding.placement, said))
}

/// Karma's `Bind here`: the unit bound in the open project `target` names.
fn bind(w: &mut World, target: &Target, profile: &str, adding: &Adding) -> Result<String, String> {
    let shared = super::super::shared_of(w, &ProjectId(target.project.clone())).ok_or_else(|| {
        "that project is no longer open in this window; refresh the placements".to_owned()
    })?;
    let (placement, said) = bind_target(
        &mut shared.session.borrow_mut(),
        &target.placement,
        profile,
        adding,
    )?;
    // The previous session ends here: its live view stops and its replay no longer applies.
    bound_anew(w, &shared, &placement);
    Ok(said)
}

/// Lists the cameras of the computer running the Workspace through the media adapter, which
/// refuses where physical cameras are not allowed. Only the names come back.
fn cameras(w: &mut World, item: ItemId, done: Cameras) {
    let id = request(w, item, Request::Cameras);
    w.on_run_end(id, move |w, end| {
        let answer = match end {
            RunState::Done(Some(reply)) => reply
                .get::<Vec<(u32, String)>>()
                .map(|list| list.iter().map(|(_, name)| name.clone()).collect())
                .ok_or_else(|| "the camera list answered in an unknown form".to_owned()),
            RunState::Failed(why) => Err(why.to_string()),
            _ => Err("the camera list ended without an answer".to_owned()),
        };
        done(w, answer);
        w.forget_run(id);
    });
}

#[cfg(test)]
mod tests {
    use super::super::tests::{install, karma_rows, place, row};
    use super::*;
    use lince_ailuros::bench::{Host, Kind, Retention};
    use lince_ailuros_project::session::Seed;
    use lince_life::karma::ailuros as karma;
    use serde_json::json;

    /// Ailuros 03, the shortest usable path, as Karma Castle drives it: the person adds a
    /// purchased USB camera of this computer and the separate RISC-V scalar head T, each from
    /// Karma, selects its profile and binds it to the unit installed at a placement listed for
    /// the open project. The staged `bench/devices.json` is compared with the record written out
    /// by hand. A Karma device is refused as a USB camera and a camera of the computer as a
    /// microcontroller. Where an ESP32-S3 stood, its device is refused under the C3's profile,
    /// and the C3 enrolled as its own device binds as the next session, told that the S3's pins,
    /// images and access stayed with it.
    #[test]
    fn bench_add_device_from_karma() {
        // Karma's list, with an ESP32-S3 (T2) and the C3 that replaces it (C), both enrolled with
        // no stream configured for their Signal: readings are signed and posted by the device.
        let mut rows = karma_rows();
        for (id, uid, name) in [(15, "e_t2", "T2"), (16, "e_c", "C")] {
            rows.push(row(
                id,
                json!({"name": name, "revision": 1, "uid": uid, "public_key": "",
                    "signal_uid": format!("r_scalar_{name}"), "enabled": true, "expired": false,
                    "credential_epoch": 1, "cooldown_seconds": 1, "minimum": "0",
                    "maximum": "1", "expires_at": "2030-01-01T00:00:00+00:00",
                    "last_sequence": 0, "last_received": null}),
            ));
        }
        let offered = karma::choices(&rows);
        let karma_device = |name: &str| {
            Adding::Device(
                offered
                    .iter()
                    .find(|c| c.name == name)
                    .expect("the device is offered")
                    .clone(),
            )
        };
        let (mut session, _) = Session::new_project("Bench", Seed::Sheet).expect("a project");
        let [camera_at, head_at, bare] =
            <[ObjectRef; 3]>::try_from(place(&mut session, 3)).expect("three placements");
        install(&mut session, &camera_at, "CAM-1", 1);
        install(&mut session, &head_at, "C3-7", 1);

        // Every placement is listed, with its installed unit or why none can be bound yet.
        let listed = targets_in(&session);
        assert_eq!(listed.len(), 3);
        let target = |object: &ObjectRef| {
            listed
                .iter()
                .find(|(_, o)| o == object)
                .map(|(t, _)| t.clone())
                .expect("the placement is listed")
        };
        let (camera_target, head_target, bare_target) =
            (target(&camera_at), target(&head_at), target(&bare));
        assert!(camera_target.line.contains("unit CAM-1 installed"), "{}", camera_target.line);
        assert!(bare_target.line.contains("no unit installed"), "{}", bare_target.line);
        assert_eq!(camera_target.project, session.project().0);

        let usb = Adding::Camera("USB Camera".to_owned());
        // The computer's camera is no microcontroller, and a Karma device is no USB camera.
        let wrong = bind_target(&mut session, &camera_target.placement, "esp32c3", &usb)
            .expect_err("a camera of the computer is no controller");
        assert!(wrong.contains("enroll it in Karma Castle"), "{wrong}");
        let wrong = bind_target(
            &mut session,
            &camera_target.placement,
            "usb-camera",
            &karma_device("A"),
        )
        .expect_err("a Karma device is no USB camera");
        assert!(wrong.contains("is no Karma device"), "{wrong}");
        let wrong = bind_target(&mut session, &bare_target.placement, "usb-camera", &usb)
            .expect_err("no unit stands there");
        assert!(wrong.contains("no physical unit is installed"), "{wrong}");
        assert!(
            session.bytes_of(file::PATH).is_none(),
            "a refused binding stages nothing"
        );

        let (_, said) = bind_target(&mut session, &camera_target.placement, "usb-camera", &usb)
            .expect("the USB camera binds");
        assert!(said.contains("session 1"), "{said}");
        let (_, said) = bind_target(
            &mut session,
            &head_target.placement,
            "esp32c3",
            &karma_device("T"),
        )
        .expect("the scalar head binds");
        assert!(said.contains("not enabled"), "{said}");

        // The record, written out by hand: the computer's camera by name only, the head by its
        // Karma device and Signal, each placement expecting what its unit observes.
        let mut expected = vec![
            (
                camera_target.placement.clone(),
                json!({"placement": camera_target.placement, "profile": "usb-camera",
                    "camera": "USB Camera", "unit": "CAM-1", "installation": [1, 0], "kind": "camera", "session": 1,
                    "retention": "nothing"}),
                json!({"placement": camera_target.placement, "kind": "camera",
                    "content_type": "image/jpeg", "max_age_ms": 100,
                    "max_frame": [1920, 1080]}),
            ),
            (
                head_target.placement.clone(),
                json!({"placement": head_target.placement, "profile": "esp32c3",
                    "device": "e_t", "signal": "r_scalar_t", "unit": "C3-7", "installation": [1, 0], "kind": "scalar",
                    "session": 1, "retention": "nothing"}),
                json!({"placement": head_target.placement, "kind": "scalar",
                    "content_type": "text/decimal", "max_age_ms": 2000}),
            ),
        ];
        expected.sort_by(|a, b| a.0.cmp(&b.0));
        let staged: serde_json::Value =
            serde_json::from_slice(session.bytes_of(file::PATH).expect("the record is staged"))
                .expect("it is JSON");
        assert_eq!(
            staged,
            json!({
                "schema": "lince.bench-devices/2",
                "bindings": expected.iter().map(|e| e.1.clone()).collect::<Vec<_>>(),
                "interfaces": expected.iter().map(|e| e.2.clone()).collect::<Vec<_>>(),
            })
        );
        let all = Bindings::read(session.bytes_of(file::PATH)).expect("the record reads");
        let head = all.of(&head_target.placement).expect("the head is bound");
        assert_eq!((head.host(), head.kind), (Host::Controller, Kind::Scalar));
        let cam = all.of(&camera_target.placement).expect("the camera is bound");
        assert_eq!((cam.host(), cam.retention), (Host::Workspace, Retention::Nothing));
        assert!(
            targets_in(&session)
                .iter()
                .any(|(t, _)| t.line.contains("bound: ESP32-C3 RISC-V scalar head")),
            "the listing shows what is bound now"
        );

        // An ESP32-S3 stood at a third placement: its device is refused under the C3's profile.
        install(&mut session, &bare, "S3-1", 2);
        let s3 = karma_device("T2");
        bind_target(&mut session, &bare_target.placement, "esp32s3", &s3)
            .expect("the S3 binds as its migration case");
        let refused = bind_target(&mut session, &bare_target.placement, "esp32c3", &s3)
            .expect_err("the S3's access is not the C3's");
        assert!(refused.contains("cannot be transferred"), "{refused}");
        install(&mut session, &bare, "C3-8", 3);
        let (_, said) = bind_target(
            &mut session,
            &bare_target.placement,
            "esp32c3",
            &karma_device("C"),
        )
        .expect("the C3 enrolled as its own device binds");
        assert!(said.contains("session 2"), "{said}");
        assert!(
            said.contains("pins") && said.contains("firmware images"),
            "{said}"
        );
        let moved = Bindings::read(session.bytes_of(file::PATH))
            .expect("the record reads")
            .of(&bare_target.placement)
            .cloned()
            .expect("bound");
        assert_eq!(
            (moved.device.as_deref(), moved.unit.as_str()),
            (Some("e_c"), "C3-8")
        );
    }
}
