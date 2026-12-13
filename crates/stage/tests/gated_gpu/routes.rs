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

/// One output and exactly one picture transaction per scheduled point. The
/// fixture's real-time producer paces the path. Only the warm-up and drain
/// probe the Stage, and all logging and record joins happen after playback.
#[cfg(feature = "measure")]
pub(super) mod playback {
    use super::*;
    use lince_stage::time::now_ns;
    use lince_wire::scale::ScaleDeadline;
    use serde_json::json;
    use std::collections::BTreeMap;

    struct Point {
        name: &'static str,
        turn: u64,
        due: u64,
        receipt: Arc<ScaleDeadline>,
        prepare_ns: u64,
        sent: u64,
        selected: usize,
        tiled: bool,
    }

    pub(crate) struct Playback {
        stage: DeviceStage,
        content: Content,
        phase: u64,
        period: u64,
        points: Vec<Point>,
    }

    impl Playback {
        pub(crate) fn warm(view: Arc<ScaleView>) -> Self {
            let (mut stage, mut content, (item, output)) = start(&["playback"], |s| {
                let (ws, _) = canvas(s);
                let item = s
                    .add_item(
                        ws,
                        Pose::flat(0., 0.),
                        [220., 110., 0.],
                        0xff202020,
                        Authority::Authored,
                    )
                    .unwrap();
                (item, s.output_descs().remove(0))
            })
            .expect("device playback requires Vulkan");
            let image = Prim::surface(
                Kind::Image,
                [0., 0., 440., 220.],
                FIRST,
                WHITE,
                0,
                slots::INNER,
                0,
            );
            let chunk = content.chunk(item, &[image], [440., 220.], chunk_flags::HAS_IMAGE);
            content.push(vec![chunk], vec![]);
            submit(&mut content, 0, view);
            let warm = submitted(&mut stage, 1);
            assert_eq!(warm.views[0].2, 1);
            assert!(stage.settle(Duration::from_millis(100), PATIENCE));
            assert_eq!(output.period_ns, 16_666_667);
            Self {
                stage,
                content,
                phase: output.phase.expect("headless vblank phase"),
                period: output.period_ns,
                points: Vec::with_capacity(1200),
            }
        }

        /// Align only once. A missed deadline never shifts the remainder of the run.
        pub(crate) fn begin(&mut self) -> Instant {
            let start = Instant::now();
            let now = now_ns();
            self.phase += ((now - self.phase) / self.period + 1) * self.period;
            std::thread::sleep(Duration::from_nanos(self.phase.saturating_sub(now_ns())));
            start + Duration::from_nanos(self.phase - now)
        }

        pub(crate) fn send(
            &mut self,
            name: &'static str,
            prepare: impl FnOnce() -> Arc<ScaleView>,
        ) {
            let due = self.phase + (self.points.len() as u64 + 1) * self.period;
            let start = now_ns();
            let view = prepare();
            let prepare_ns = now_ns() - start;
            let tiled = !view.tiles.is_empty();
            let selected = view.tiles.len() + view.instances.len();
            // Use the same deadline for the Stage receipt and the presentation check.
            // A point already overdue at publication keeps its original deadline.
            let instant = Instant::now();
            let now = now_ns();
            let deadline = if now <= due {
                instant + Duration::from_nanos(due - now)
            } else {
                instant - Duration::from_nanos(now - due)
            };
            let receipt = Arc::new(ScaleDeadline {
                run: None,
                deadline,
                on_time: Arc::default(),
                counted: Default::default(),
            });
            self.content.push(
                vec![],
                vec![ShellRequest::ScaleView {
                    slot: FIRST,
                    view,
                    timing: Some(receipt.clone()),
                }],
            );
            self.points.push(Point {
                name,
                turn: self.content.turn,
                due,
                receipt,
                prepare_ns,
                sent: now_ns(),
                selected,
                tiled,
            });
            while self.content.ends.free_rx.recv().is_some() {}
            while self.content.ends.ui_rx.recv().is_some() {}
        }

        pub(crate) fn finish(mut self, run: &str) {
            assert!(!self.points.is_empty());
            assert_eq!(
                self.content.ends.txn_tx.spilled(),
                0,
                "producer still has unsent work"
            );
            assert!(
                self.stage
                    .wait_until(PATIENCE, |s| s.txns.load(Ordering::Relaxed)
                        >= self.content.turn)
            );
            assert!(self.stage.settle(Duration::from_millis(100), PATIENCE));
            let probe = submitted(&mut self.stage, 1);
            let report = self.stage.stop().unwrap();
            let mut records = BTreeMap::new();
            for r in &report.frames[0] {
                // A redraw of the same turn must never rescue a discarded first frame.
                records.entry(r.covers_turn).or_insert(r);
            }
            let uploads: BTreeMap<_, _> = probe.tile_uploads.into_iter().collect();
            let mut matched = 0usize;
            for group in self.points.chunk_by(|a, b| a.name == b.name) {
                let mut rows = Vec::with_capacity(group.len());
                let (mut presented, mut on_time, mut committed, mut before_deadline) =
                    (0usize, 0usize, 0usize, 0usize);
                let mut host_late = 0;
                let mut over_16_7_ms = 0;
                let mut peak_bytes = 0;
                for point in group {
                    let record = records.get(&point.turn).copied();
                    let early = point.receipt.counted.load(Ordering::Acquire);
                    if early {
                        before_deadline += 1;
                        assert!(record.is_some());
                    }
                    let mut bytes = None;
                    if let Some(r) = record {
                        committed += 1;
                        if point.tiled {
                            let n = uploads[&r.serial];
                            assert!((1..=8 << 20).contains(&n));
                            bytes = Some(n);
                            peak_bytes = peak_bytes.max(n);
                        }
                        if r.t_presented != 0 {
                            presented += 1;
                            host_late += usize::from(r.late);
                            if r.t_presented <= point.due && !r.late {
                                on_time += 1;
                            }
                            if r.t_presented.saturating_sub(r.t_latch) > 16_700_000 {
                                over_16_7_ms += 1;
                            }
                        }
                    }
                    rows.push(json!([
                        point.turn,
                        point.due,
                        point.prepare_ns,
                        point.sent,
                        point.selected,
                        early,
                        record.map(|r| r.serial),
                        record.map(|r| r.t_latch),
                        record.map(|r| r.t_submitted),
                        record.map(|r| r.t_presented).filter(|&v| v != 0),
                        record.map(|r| r.cpu_ns),
                        record.map(|r| r.gpu_total_ns).filter(|&v| v != 0),
                        bytes
                    ]));
                }
                matched += committed;
                eprintln!(
                    "playback {}",
                    json!({
                        "run": run, "phase": group[0].name, "scheduled": group.len(),
                        "committed": committed, "replaced": group.len() - committed,
                        "committed_by_deadline": before_deadline, "presented": presented,
                        "unpresented": committed - presented, "presented_on_time": on_time,
                        "misses": group.len() - on_time, "host_late": host_late,
                        "on_time_percent": 100.0 * on_time as f64 / group.len() as f64,
                        "latch_to_presentation_over_16_7_ms": over_16_7_ms,
                        "peak_tile_upload_bytes": peak_bytes,
                        "columns": ["turn","due_ns","prepare_ns","sent_ns","selected","committed_by_deadline",
                            "serial","latch_ns","submitted_ns","presented_ns","stage_cpu_ns","gpu_ns","tile_bytes"],
                    })
                );
                for block in rows.chunks(32) {
                    eprintln!(
                        "playback points {}",
                        json!({
                            "run": run, "phase": group[0].name, "points": block
                        })
                    );
                }
            }
            // The one excluded submission warmed this exact slot and target size.
            assert_eq!(
                matched as u64 + 1,
                probe.views[0].2,
                "turns must account for all submitted pictures"
            );
        }
    }
}

#[cfg(feature = "measure")]
#[test]
#[ignore = "isolated 60 Hz Vulkan playback, both extents, about 38 seconds"]
fn full_rate_routes() {
    for (widen, name) in [(1.0, "route_1x"), (WIDEN, "route_1000x")] {
        let mut route = ScaleRoute::open_with(widen);
        let legs = route.whole_route();
        let mut warm = ScaleRoute::open_with(widen);
        warm.travel("warm", &legs[..1], Pace::Unpaced, &mut |_| {});
        let mut layer = Layer::default();
        let mut player = playback::Playback::warm(snapshot(&warm, &mut layer, 0));
        let directions = [
            ("inward", route.inward_legs()),
            ("far", route.far_legs()),
            ("return", route.return_legs()),
            ("outward", route.outward_legs()),
        ]
        .into_iter()
        .flat_map(|(name, legs)| {
            std::iter::repeat_n(name, legs.iter().map(|l| l.frames as usize).sum())
        })
        .collect::<Vec<_>>();
        let mut i = 0;
        player.begin();
        let report = route.travel_with(name, &legs, Pace::RealTime, &mut |_| {}, &mut |r, _| {
            player.send(directions[i], || snapshot(r, &mut layer, 0));
            i += 1;
        });
        assert_eq!(i, directions.len());
        assert_eq!(report.views[0].selection_wrong, 0);
        player.finish(name);
    }
}
