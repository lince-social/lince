//! Workspace 019a. Check the World route every frame, then sample real Stage
//! submissions at 60-frame intervals and in the house. These serials do not
//! establish a continuous 60 Hz presentation rate.
use super::*;
use lince_world::population::Pace;
use lince_world::scale::route::{ScaleRoute, WIDEN};

/// Use only records for serials observed after a successful submission. Probing
/// and the settled producer both add pauses between samples.
pub(super) fn finish_samples(stage: DeviceStage, samples: &[(&str, u64)]) {
    assert!(stage.settle(Duration::from_millis(100), PATIENCE));
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
    assert!(samples.windows(2).all(|p| p[0].1 < p[1].1));
    #[cfg(feature = "measure")]
    for &(name, serial) in samples {
        let rec = report.frames[0]
            .iter()
            .find(|r| r.serial == serial)
            .expect("sample frame");
        let elapsed = rec
            .t_presented
            .checked_sub(rec.t_latch)
            .filter(|_| rec.t_presented != 0);
        let gpu = (rec.gpu_total_ns != 0).then_some(rec.gpu_total_ns);
        eprintln!(
            "headless sample {name}, serial {serial}, Stage CPU {} ns, GPU {gpu:?} ns, latch to presentation {elapsed:?} ns, late {:?}",
            rec.cpu_ns,
            elapsed.map(|_| rec.late)
        );
    }
}

fn snapshot(route: &ScaleRoute, layer: &mut Layer, camera: usize) -> Arc<ScaleView> {
    layer.snapshot(route.picture(camera), &route.frames, route.lens, |k| {
        route.selection.contains(&k)
    })
}

fn check_selection(route: &ScaleRoute, view: &ScaleView) {
    let fx = &route.fixture;
    for (key, size, span) in [(fx.ball_element, 0.04, 2.0), (fx.die, 0.007, 1.0)] {
        let instance = view
            .instances
            .iter()
            .find(|i| (i.frame, i.index) == (key.frame.0, key.index));
        assert_eq!(instance.is_some(), route.picture(0).entry(key).is_some());
        if let Some(i) = instance {
            assert_eq!(i.tint, 0xff429eff, "selection lost");
            // Compare a local X edge of the unit box or diameter of the unit sphere.
            let m = i.model;
            let axis = DVec3::new(m[0].into(), m[4].into(), m[8].into());
            let drawn = axis.length() * span * view.metres_per_unit;
            assert!(
                (drawn - size).abs() <= size * 0.001,
                "{key:?} drawn at {drawn} m"
            );
        }
    }
}

#[test]
fn both_routes_preserve_selected_geometry_across_a_thousandfold_empty_extent() {
    let Some((mut stage, mut content)) = layers(1) else {
        return;
    };
    let mut samples = Vec::new();
    let mut serial = 0;
    let mut baseline = Vec::new();
    let mut paths = Vec::new();
    for widen in [1.0, WIDEN] {
        let mut route = ScaleRoute::open_with(widen);
        let mut layer = Layer::default();
        let selection = route.selection.clone();
        let sizes = route.measures();
        assert!((sizes.ball_house - 0.04).abs() <= 1e-6);
        assert!((sizes.die_table - 0.007).abs() <= 1e-7);
        let mut i = 0;
        let mut die_seen = false;
        for (direction, name) in ["inward", "far", "return", "outward"]
            .into_iter()
            .enumerate()
        {
            let legs = match name {
                "inward" => route.inward_legs(),
                "far" => route.far_legs(),
                "return" => route.return_legs(),
                _ => route.outward_legs(),
            };
            let mut frame = 0;
            let mut house_seen = false;
            let report = route.travel_with(name, &legs, Pace::Unpaced, &mut |_| {}, &mut |r, _| {
                frame += 1;
                let house = r.unit(0).0 == r.fixture.house;
                let die = r.picture(0).entry(r.fixture.die).is_some();
                if frame % 60 != 0 && (!house || house_seen) && (!die || die_seen) {
                    return;
                }
                house_seen |= house;
                die_seen |= die;
                let expected = snapshot(r, &mut layer, 0);
                submit(&mut content, 0, expected.clone());
                let p = submitted_after(&mut stage, 1, serial);
                let (slot, committed, updates, view) = &p.views[0];
                serial = *committed;
                samples.push((name, serial));
                assert_eq!((*slot, *updates), (FIRST, samples.len() as u64));
                assert!(
                    view == expected.as_ref(),
                    "wrong camera or geometry at {name} {frame}"
                );
                check_selection(r, view);
                if widen == 1.0 {
                    baseline.push(expected);
                } else {
                    assert!(
                        view == baseline[i].as_ref(),
                        "empty extent changed {name} {frame}"
                    );
                }
                eprintln!(
                    "{widen}× {name} frame {frame}, serial {serial}, {} submitted instances",
                    view.instances.len()
                );
                i += 1;
            });
            assert_eq!(report.limits, 0);
            let v = &report.views[0];
            assert_eq!(v.selection_wrong, 0);
            assert!(v.worst_ratio < 1e-3 && v.shift_px < 0.05);
            assert_eq!(route.selection, selection);
            if widen == 1.0 {
                paths.push(v.per_frame.clone());
            } else {
                assert!(
                    v.per_frame == paths[direction],
                    "draw digest changed on {name}"
                );
            }
        }
        assert!(die_seen, "the route must draw the selected die");
        assert_eq!(i, baseline.len());
        assert_eq!(route.measures(), sizes);
    }
    finish_samples(stage, &samples);
}

#[test]
fn orbiting_the_distant_camera_keeps_the_ball_submission_unchanged() {
    let Some((mut stage, mut content)) = layers(2) else {
        return;
    };
    let mut route = ScaleRoute::open();
    let legs = route.inward_legs();
    route.travel("inward", &legs, Pace::Unpaced, &mut |_| {});
    let ball = snapshot(&route, &mut Layer::default(), 0);
    submit(&mut content, 0, ball.clone());
    let alone = submitted(&mut stage, 1);
    let stationary = &alone.views[0];
    assert!(stationary.3 == *ball && !ball.instances.is_empty());
    assert!((f64::from(ball.near) * ball.metres_per_unit - 5e-6).abs() < 1e-15);
    route.second_view("open distant camera", 1, Pace::Unpaced);
    let mut layer = Layer::default();
    let far = snapshot(&route, &mut layer, 1);
    submit(&mut content, 1, far.clone());
    let both = submitted(&mut stage, 2);
    assert!(&both.views[0] == stationary);
    assert!(both.views[1].3 == *far && !far.instances.is_empty());
    assert!((f64::from(far.near) * far.metres_per_unit - 0.390625e-6).abs() < 1e-15);
    route.orbit_second("orbit distant camera");
    let moved = snapshot(&route, &mut layer, 1);
    assert_ne!(moved.projection, far.projection);
    assert_eq!(
        (moved.metres_per_unit, moved.near),
        (far.metres_per_unit, far.near)
    );
    submit(&mut content, 1, moved.clone());
    // Only slot 1 should acquire a new serial, so waiting for both would mask a redraw.
    let until = Instant::now() + PATIENCE;
    let serial = loop {
        let (reply, rx) = mpsc::channel();
        stage.send(StageCtl::ProbeScale { reply });
        let p = rx.recv_timeout(PATIENCE).expect("scale probe");
        assert!(p.views.contains(stationary));
        if let Some((_, serial, _, view)) = p
            .views
            .iter()
            .find(|v| v.0 == FIRST + 1 && v.1 > both.views[1].1)
        {
            assert!(view == moved.as_ref());
            break *serial;
        }
        assert!(Instant::now() < until, "distant camera did not move");
        std::thread::sleep(Duration::from_millis(10));
    };
    finish_samples(
        stage,
        &[
            ("ball", stationary.1),
            ("distant", both.views[1].1),
            ("orbit", serial),
        ],
    );
}
