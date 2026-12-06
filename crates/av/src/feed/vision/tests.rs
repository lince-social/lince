//! Stage 095's completion check on the fixture's cameras, with scripted Fiote actors only.

use super::*;
use crate::feed::decode::SQUARE;
use crate::feed::fixture::{DOORWAY, FULL_HD, feeds, send_doorway};
use crate::feed::ingress::room_frame;
use crate::feed::{Access, Known};

const T0: u64 = 10_000_000_000;
const SECOND: u64 = 1_000_000_000;
const FRAME: u64 = 33_333_334;
const OWNER: Viewer = Viewer(1);
const VISITOR: Viewer = Viewer(2);
const OBSERVER: Viewer = Viewer(3);
const QUESTION: &str = "Is the light on, and where is the object?";

fn inspector() -> Inspector {
    Inspector::new(
        vec![Box::new(LightAndObject::default())],
        Budget { per_second: 2 },
    )
}

/// Fiote's script: the operator that reads images and needs no calibration.
fn pick(ask: &Ask) -> Result<Choice, String> {
    ask.operators
        .iter()
        .find(|o| o.modality == "luma image" && !o.needs_calibration)
        .map(|o| Choice {
            operator: o.name.clone(),
            reason: format!(
                "{} is uncalibrated here; an image-space operator answers",
                ask.descriptor.camera
            ),
        })
        .ok_or_else(|| "no operator reads images".to_string())
}

/// The fixture's own answer for the observed frame, independent of its pixels.
fn matches_the_fixture(o: &Observation) -> bool {
    let truth = room_frame(o.size, o.sequence);
    let half = f64::from(SQUARE) / 2.0 - 0.5;
    let centre = [
        f64::from(truth.square[0]) + half,
        f64::from(truth.square[1]) + half,
    ];
    let step = [f64::from(o.size[0]) / 64.0, f64::from(o.size[1]) / 48.0];
    o.light == Light::of_level(f64::from(truth.light))
        && o.object.is_some_and(|c| {
            (c[0] - centre[0]).abs() <= step[0] && (c[1] - centre[1]).abs() <= step[1]
        })
}

#[test]
fn fiote_and_the_native_control_see_the_input_change_as_the_fixture_says() {
    let (mut f, link, _room) = feeds().expect("the fixture");
    f.grant(DOORWAY, OWNER, Access::Pixels).unwrap();
    send_doorway(&link, FULL_HD, 1, 1);
    f.pump(T0);
    let mut ins = inspector();
    let p = ins
        .ask(
            &mut f,
            DOORWAY,
            OWNER,
            &mut Scripted(pick),
            QUESTION,
            false,
            T0,
        )
        .unwrap();
    assert_eq!(p.operator, LightAndObject::NAME);
    let first = ins.run(&mut f, p, T0).unwrap();
    assert!(matches_the_fixture(&first), "{first:?}");
    assert_eq!(
        (first.light, first.by, first.sequence),
        (Light::Off, By::Fiote, 1)
    );
    assert_eq!(first.model, "Light and object 1");
    assert!(first.confidence > 0.5);
    // The visible input changes: the light comes on and the object moves.
    send_doorway(&link, FULL_HD, 31, 31);
    f.pump(T0 + SECOND);
    let p = ins
        .native(&mut f, DOORWAY, OWNER, LightAndObject::NAME, T0 + SECOND)
        .unwrap();
    let second = ins.run(&mut f, p, T0 + SECOND).unwrap();
    assert!(matches_the_fixture(&second), "{second:?}");
    assert_eq!(
        (second.light, second.by, second.sequence),
        (Light::On, By::Native, 31)
    );
    assert_ne!(first.object, second.object);
    // And dims.
    send_doorway(&link, FULL_HD, 61, 61);
    f.pump(T0 + 2 * SECOND);
    let p = ins
        .native(
            &mut f,
            DOORWAY,
            OWNER,
            LightAndObject::NAME,
            T0 + 2 * SECOND,
        )
        .unwrap();
    let third = ins.run(&mut f, p, T0 + 2 * SECOND).unwrap();
    assert!(matches_the_fixture(&third), "{third:?}");
    assert_eq!(third.light, Light::Dim);
    assert_eq!(ins.runs, 3);
    // Every reference was spent: only the preview holds a surface.
    assert_eq!(f.refs_held(DOORWAY), 0);
    assert_eq!(f.pool().held(), 1);
}

#[test]
fn revoking_access_before_inference_is_refused_and_releases_the_frame() {
    let (mut f, link, _room) = feeds().expect("the fixture");
    f.grant(DOORWAY, OWNER, Access::Pixels).unwrap();
    f.grant(DOORWAY, VISITOR, Access::Pixels).unwrap();
    send_doorway(&link, FULL_HD, 1, 1);
    f.pump(T0);
    let mut ins = inspector();
    let p = ins
        .ask(
            &mut f,
            DOORWAY,
            VISITOR,
            &mut Scripted(pick),
            QUESTION,
            false,
            T0,
        )
        .unwrap();
    send_doorway(&link, FULL_HD, 2, 2);
    f.pump(T0 + FRAME);
    assert_eq!(
        f.pool().held(),
        2,
        "the new preview, and the first frame for the reference"
    );
    f.revoke(DOORWAY, VISITOR).unwrap();
    assert_eq!(f.pool().held(), 1, "the referenced frame was released");
    assert_eq!(f.refs_held(DOORWAY), 0);
    assert_eq!(
        ins.run(&mut f, p, T0 + FRAME),
        Err(Refusal::Reference(RefRefused::Revoked))
    );
    assert_eq!(ins.runs, 0, "nothing was inferred");
    // The owner, still permitted, is answered.
    let p = ins
        .native(&mut f, DOORWAY, OWNER, LightAndObject::NAME, T0 + FRAME)
        .unwrap();
    assert!(ins.run(&mut f, p, T0 + FRAME).is_ok());
}

#[test]
fn expired_and_stale_references_are_refused_and_released() {
    let (mut f, link, _room) = feeds().expect("the fixture");
    f.grant(DOORWAY, OWNER, Access::Pixels).unwrap();
    send_doorway(&link, FULL_HD, 1, 1);
    f.pump(T0);
    let mut ins = inspector();
    let p = ins
        .native(&mut f, DOORWAY, OWNER, LightAndObject::NAME, T0)
        .unwrap();
    assert_eq!(
        ins.run(&mut f, p, T0 + REF_TTL_NS + 1),
        Err(Refusal::Reference(RefRefused::Expired))
    );
    assert_eq!(f.refs_held(DOORWAY), 0);
    // A reference never used is swept when it expires.
    let later = T0 + 5 * SECOND;
    let _unused = ins
        .native(&mut f, DOORWAY, OWNER, LightAndObject::NAME, later)
        .unwrap();
    assert_eq!(f.refs_held(DOORWAY), 1);
    assert_eq!(f.expire(later + REF_TTL_NS + 1), 1);
    assert_eq!(f.refs_held(DOORWAY), 0);
    // The camera's pose changes between the ask and the run: the frame no longer maps to it.
    let p = ins
        .native(&mut f, DOORWAY, OWNER, LightAndObject::NAME, later)
        .unwrap();
    f.set_pose(DOORWAY, Known::Unknown).unwrap();
    assert_eq!(
        ins.run(&mut f, p, later),
        Err(Refusal::Reference(RefRefused::Stale))
    );
    assert_eq!(f.refs_held(DOORWAY), 0);
}

#[test]
fn the_budget_caps_inspections_before_any_frame_is_held() {
    let (mut f, link, _room) = feeds().expect("the fixture");
    f.grant(DOORWAY, OWNER, Access::Pixels).unwrap();
    send_doorway(&link, FULL_HD, 1, 1);
    f.pump(T0);
    let mut ins = inspector();
    let p = ins
        .native(&mut f, DOORWAY, OWNER, LightAndObject::NAME, T0)
        .unwrap();
    ins.run(&mut f, p, T0).unwrap();
    assert_eq!(
        ins.native(
            &mut f,
            DOORWAY,
            OWNER,
            LightAndObject::NAME,
            T0 + SECOND / 10
        ),
        Err(Refusal::Budget {
            next_ns: T0 + SECOND / 2
        })
    );
    assert_eq!(f.refs_held(DOORWAY), 0);
    assert_eq!(ins.refused, 1);
    assert!(
        ins.native(
            &mut f,
            DOORWAY,
            OWNER,
            LightAndObject::NAME,
            T0 + SECOND / 2
        )
        .is_ok()
    );
}

#[test]
fn pixels_reach_fiote_only_when_granted_and_metadata_access_gets_no_reference() {
    let (mut f, link, _room) = feeds().expect("the fixture");
    f.grant(DOORWAY, OWNER, Access::Pixels).unwrap();
    f.grant(DOORWAY, OBSERVER, Access::Metadata).unwrap();
    send_doorway(&link, FULL_HD, 1, 1);
    f.pump(T0);
    let mut ins = Inspector::new(
        vec![Box::new(LightAndObject::default())],
        Budget { per_second: 30 },
    );
    assert_eq!(
        ins.ask(
            &mut f,
            DOORWAY,
            OBSERVER,
            &mut Scripted(pick),
            QUESTION,
            true,
            T0
        ),
        Err(Refusal::Reference(RefRefused::Denied))
    );
    let mut seen: Vec<Ask> = Vec::new();
    for (k, pixels) in [false, true].into_iter().enumerate() {
        let now = T0 + (k as u64) * SECOND;
        let mut fiote = Scripted(|ask: &Ask| -> Result<Choice, String> {
            seen.push(ask.clone());
            pick(ask)
        });
        let p = ins
            .ask(&mut f, DOORWAY, OWNER, &mut fiote, QUESTION, pixels, now)
            .unwrap();
        ins.run(&mut f, p, now).unwrap();
    }
    assert_eq!(seen.len(), 2);
    assert!(
        seen[0].image.is_none(),
        "metadata alone without the permission"
    );
    let image = seen[1]
        .image
        .as_ref()
        .expect("a thumbnail with the permission");
    assert_eq!(image.len(), (THUMB[0] * THUMB[1]) as usize);
    assert_eq!(image[0], room_frame(FULL_HD, 1).luma(0, 0));
    assert_eq!(seen[1].reference.meta.size, FULL_HD);
    assert_eq!(seen[1].descriptor.camera, "ESP doorway camera");
    assert_eq!(seen[1].operators[0].runs_on, "CPU, on a 64 × 48 sampling");
    // A provider that gives no answer spends nothing: the reference is given back.
    let mut offline = Scripted(|_: &Ask| -> Result<Choice, String> {
        Err("the provider is offline".to_string())
    });
    assert_eq!(
        ins.ask(
            &mut f,
            DOORWAY,
            OWNER,
            &mut offline,
            QUESTION,
            false,
            T0 + 3 * SECOND
        ),
        Err(Refusal::Actor("the provider is offline".into()))
    );
    assert_eq!(f.refs_held(DOORWAY), 0);
}
