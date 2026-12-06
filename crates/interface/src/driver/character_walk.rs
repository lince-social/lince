//! The Laboratory's character walk (Workspace stage 035: Character starter 05.T14, D05.6, DEX.2),
//! on `lince_world::navigate`.
//!
//! The supplied starter character (stage 036's two copies) stands in the starter room: a floor, a
//! wall with a doorway and a step. Ana selects the first copy and walks it through the doorway and
//! over the step, a capsule against the room's distance field (no solver island); Ben observes
//! through bounded presence updates and may not move it. Ana's camera follows in third person,
//! switches to first person and flies free; none of it moves the body or Ben's camera. A third-
//! person camera behind the wall is pulled in front of it, and a copy placed off the floor is
//! shown unsupported and does not move.

use lince_scene::doc::character;
use lince_scene::doc::{Coordinate, Pose};
use lince_world::math::Vec3;
use lince_world::navigate::{
    Anchors, Body, Intent, Mode, Navigation, Participant, Presence, Remote, Room, STARTER_LIMITS,
    Support, View,
};

/// The panel's button.
pub const TITLE: &str = "Walk the supplied character";
pub const WORKING: &str = "Walk the supplied character: building the room…";
pub const NO_THREAD: &str = "Walk the supplied character: no thread could be started for the run";

const ANA: Participant = Participant(1);
const BEN: Participant = Participant(2);
const DT: f32 = 0.1;

fn point(v: Vec3) -> String {
    format!("({:.2}, {:.2}, {:.2})", v.x, v.y, v.z)
}

/// "Walk the supplied character": the status line and the lines under it.
pub fn showcase() -> (String, Vec<String>) {
    match run() {
        Ok(out) => out,
        Err(why) => (format!("{TITLE}: {why}"), Vec::new()),
    }
}

fn run() -> Result<(String, Vec<String>), String> {
    let (mut doc, [copy, other]) = character::starter_character();
    let anchors = Anchors::of_starter(&doc).ok_or("the starter declares no anchors")?;
    let room = Room::starter();
    let mut nav = Navigation::new(anchors, STARTER_LIMITS);
    let mut out = Vec::new();
    let mut outside: Vec<&str> = Vec::new();
    let text = |e: lince_world::navigate::Refused| e.to_string();

    let start = nav.claim(&doc, &room, ANA, copy).map_err(text)?;
    out.push(format!(
        "Selected the first copy of the Starter character · eye {:.1} m, forward +Y from its back \
         anchor, feet at {} · movement owner Ana",
        anchors.eye,
        point(start.feet)
    ));
    let refused = nav
        .drive(
            &room,
            BEN,
            copy,
            Intent {
                forward: 1.0,
                ..Intent::default()
            },
            DT,
        )
        .err();
    if refused.is_none() {
        outside.push("the movement owner");
    }
    out.push(format!(
        "Ben asked to move it · refused: {}",
        refused.map_or("accepted".to_string(), |r| r.to_string())
    ));

    let mut ana_view = View::new(
        Mode::ThirdPerson {
            distance: 3.0,
            height: 0.5,
        },
        Vec3::ZERO,
        Vec3::Y,
    );
    let ben_view = View::new(
        Mode::Fly,
        Vec3::new(2.5, -2.5, 3.0),
        Vec3::new(-0.5, 1.0, -0.5),
    );
    let ben_before = ben_view;
    let mut ben = Remote::default();
    let mut highest = 0.0f32;
    for _ in 0..40 {
        let body = nav
            .drive(
                &room,
                ANA,
                copy,
                Intent {
                    forward: 1.0,
                    ..Intent::default()
                },
                DT,
            )
            .map_err(text)?;
        highest = highest.max(body.feet.z);
        ana_view.follow(&room, &body, nav.anchors());
        if let Some(p) = nav.presence(copy) {
            ben.apply(&p.encode());
        }
    }
    let body = *nav.body(copy).ok_or("the body went")?;
    if body.feet.y <= 5.0 || (highest - 0.2).abs() > 0.05 || body.support != Support::Standing {
        outside.push("the walk");
    }
    out.push(format!(
        "Walked through the doorway and over the 0.2 m step · feet {} after 40 turns of 0.1 s · \
         highest {highest:.2} m · {} · solver starts {}",
        point(body.feet),
        body.presentation(),
        nav.solver_starts
    ));
    let seen = ben.get(copy).copied();
    let agrees = seen.is_some_and(|p| p.feet == body.feet.to_array());
    if !agrees || ben_view != ben_before {
        outside.push("the presence");
    }
    out.push(format!(
        "Ben observed through {} presence updates of {} bytes · he sees the character at {} · his \
         camera unchanged",
        ben.applied,
        Presence::BYTES,
        seen.map_or("nowhere".to_string(), |p| point(Vec3::from_array(p.feet)))
    ));

    // Ana's camera: first person, then free fly; the body and Ben's picture stay.
    ana_view.switch(Mode::FirstPerson);
    ana_view.follow(&room, &body, nav.anchors());
    let first = ana_view.at;
    ana_view.switch(Mode::Fly);
    ana_view.fly(Vec3::new(0.0, 0.0, 1.0));
    ana_view.follow(&room, &body, nav.anchors());
    let unchanged =
        nav.body(copy) == Some(&body) && ben.get(copy).map(|p| p.seq) == seen.map(|p| p.seq);
    if !unchanged || (first - (body.feet + Vec3::Z * anchors.eye)).length() > 1e-4 {
        outside.push("the camera");
    }
    out.push(format!(
        "Ana switched to first person (camera at the eye, {}) and flew up 1 m (camera at {}) · \
         body and Ben's picture unchanged",
        point(first),
        point(ana_view.at)
    ));

    // A third-person camera behind the dividing wall.
    let by_wall = Body {
        feet: Vec3::new(2.0, 2.6, 0.0),
        heading: std::f32::consts::FRAC_PI_2,
        velocity: [0.0; 2],
        ..body
    };
    let mut behind = View::new(
        Mode::ThirdPerson {
            distance: 3.0,
            height: 0.5,
        },
        Vec3::ZERO,
        Vec3::Y,
    );
    behind.follow(&room, &by_wall, &anchors);
    if !behind.obstructed || behind.at.y <= 2.15 {
        outside.push("the camera obstruction");
    }
    out.push(format!(
        "Camera obstruction · standing 0.45 m past the wall, the third-person camera is pulled in \
         to {}, on the near side",
        point(behind.at)
    ));

    // A copy placed off the floor.
    if let Some(p) = doc.placements.get_mut(&other) {
        p.pose = Pose::at([10.0, 10.0, 0.0].map(Coordinate::binary));
    }
    let lost = nav.claim(&doc, &room, BEN, other).map_err(text)?;
    if lost.support != Support::Missing {
        outside.push("the missing support");
    }
    out.push(format!(
        "Ben selected the second copy, placed off the floor · {} · it does not move",
        match lost.support {
            Support::Missing => "no support under its feet",
            Support::Standing => "standing",
            Support::Blocked(why) => why,
        }
    ));

    let status = if outside.is_empty() {
        format!(
            "{TITLE}: walked through the room while Ben observed; the camera, the movement owner \
             and the presence stayed apart"
        )
    } else {
        format!("{TITLE}: outside the expectation at {}", outside.join(", "))
    };
    Ok((status, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_character_walk_keeps_camera_owner_and_presence_apart() {
        let (status, lines) = showcase();
        assert_eq!(
            status,
            "Walk the supplied character: walked through the room while Ben observed; the camera, \
             the movement owner and the presence stayed apart",
            "{lines:#?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Ben asked to move it · refused: participant 1 moves it"))
        );
    }
}
