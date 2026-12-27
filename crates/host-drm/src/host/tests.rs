use super::*;
use crate::config::OutputConfig;
use crate::input::keys;
use crate::kms::formats::{I915_Y_TILED, I915_Y_TILED_GEN12_RC_CCS};
use crate::kms::model::{Connection, Mode};
use crate::testing::*;
use lince_stage::geom::IRect;
use lince_stage::stage::PointerCtl;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Rig {
    host: DrmHost,
    dev: Arc<MockDevice>,
    session: Rc<RefCell<crate::testing::SessionLog>>,
    input: Rc<RefCell<crate::testing::InputLog>>,
    plug: Rc<Cell<bool>>,
    rings: Rc<RefCell<Vec<RingRequest>>>,
}

fn rig_with(snap: KmsSnapshot, cfg: DrmConfig, tweak: impl FnOnce(&MockDevice)) -> Rig {
    let dev = Arc::new(MockDevice::new(snap));
    tweak(&dev);
    let kms: Arc<dyn KmsDevice> = dev.clone();
    let (session, slog) = MockSession::new();
    let (input, ilog) = MockInput::new();
    let (plug, pending) = MockHotplug::new();
    let alloc = MockAlloc::new();
    let rings = alloc.rings.clone();
    let parts = Parts {
        session: Box::new(session),
        dev: kms.clone(),
        path: "/dev/dri/card1".into(),
        node: (226, 1),
        input: Some(Box::new(input)),
        hotplug: Some(Box::new(plug)),
        worker: Worker::inline(kms).expect("worker"),
    };
    let host = DrmHost::new(parts, Box::new(alloc), cfg).expect("the host starts");
    Rig {
        host,
        dev,
        session: slog,
        input: ilog,
        plug: pending,
        rings,
    }
}

fn rig() -> Rig {
    rig_with(laptop(), DrmConfig::default(), |_| {})
}

fn full() -> Region {
    let mut r = Region::default();
    r.set_full();
    r
}

fn rects(rs: &[[i32; 4]]) -> Region {
    let mut r = Region::default();
    let out = IRect {
        x0: 0,
        y0: 0,
        x1: 1366,
        y1: 768,
    };
    for q in rs {
        r.add(
            IRect {
                x0: q[0],
                y0: q[1],
                x1: q[2],
                y1: q[3],
            },
            0,
            out,
        );
    }
    r
}

impl Rig {
    fn poll(&mut self, now: Ns) -> Vec<HostEvent> {
        let mut ev = Vec::new();
        self.host.poll(now, &mut ev);
        ev
    }

    fn frame(
        &mut self,
        o: usize,
        serial: u64,
        fence: bool,
        damage: &Region,
        cursor: CursorUpdate,
    ) -> AcquiredTarget {
        let t = self.host.acquire(o).expect("a target");
        if fence {
            let fd = eventfd(0, EventfdFlags::CLOEXEC).expect("eventfd");
            self.host.render_done(o, serial, fd.as_fd());
        }
        self.host.present(
            o,
            PresentInfo {
                serial,
                target_vblank: 0,
                target: t.image,
                present_wait: None,
            },
            damage,
            cursor,
        );
        t
    }

    fn crtc(&self, o: usize) -> u32 {
        self.host.slots[o].asg.crtc
    }

    fn primary(&self, o: usize) -> u32 {
        self.host.slots[o].asg.primary
    }

    fn cursor_plane(&self, o: usize) -> u32 {
        self.host.slots[o].asg.cursor.expect("a cursor plane")
    }

    fn fb(&self, o: usize, buf: usize) -> u64 {
        u64::from(self.host.slots[o].ring[buf].buf.fb)
    }

    fn key(&self, code: u32, pressed: bool) {
        self.input.borrow_mut().queue.push_back(RawInput::Key {
            code,
            pressed,
            seat_count: u32::from(pressed),
            t: 5,
        });
    }
}

const P: fn(&str) -> u32 = prop_id;

#[test]
fn start_sets_every_mode_in_one_tested_blocking_commit() {
    let r = rig();
    let commits = r.dev.commits.lock().expect("lock").clone();
    assert_eq!(commits.len(), 2, "one test, one mode set");
    assert!(commits[0].1.test_only && commits[0].1.allow_modeset);
    let (req, flags) = &commits[1];
    assert_eq!(
        *flags,
        CommitFlags::MODESET,
        "blocking, with an event that gives the phase"
    );
    assert_eq!(req.get(77, P("CRTC_ID")), Some(51));
    assert_eq!(req.get(88, P("CRTC_ID")), Some(52));
    assert_eq!(req.get(51, P("ACTIVE")), Some(1));
    let blob = req.get(51, P("MODE_ID")).expect("a mode") as u32;
    let payload = r
        .dev
        .blobs
        .lock()
        .expect("lock")
        .get(&blob)
        .cloned()
        .expect("blob");
    assert_eq!(Mode::from_blob(&payload), Some(panel_mode()));
    assert!(
        r.dev.destroyed_blobs.lock().expect("lock").contains(&blob),
        "the blob goes once the commit holds it"
    );
    assert_eq!(
        req.get(52, P("VRR_ENABLED")),
        Some(1),
        "VRR is on where the connector supports it"
    );
    assert_eq!(req.get(31, P("FB_ID")), Some(r.fb(0, 0)));
    assert_eq!(req.get(31, P("SRC_W")), Some(1366 << 16));
    assert_eq!(req.get(41, P("CRTC_H")), Some(1080));
    let rings = r.rings.borrow();
    assert_eq!(rings.len(), 2);
    assert_eq!(rings[0].count, 2);
    assert_eq!(rings[0].modifiers[0], I915_Y_TILED_GEN12_RC_CCS);
    assert_eq!(
        r.dev.fb_modifier(r.fb(0, 0) as u32),
        Some(I915_Y_TILED_GEN12_RC_CCS)
    );
    let d = r.host.outputs();
    assert_eq!(
        d.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(),
        vec!["eDP-1", "HDMI-A-1"]
    );
    assert_eq!(
        (d[0].width, d[0].height, d[1].width, d[1].height),
        (1366, 768, 1920, 1080)
    );
    assert_eq!(d[0].period_ns, panel_mode().period_ns());
    assert_eq!(d[1].period_ns, 16_666_667);
    assert_eq!(d[0].phase, Some(1_000_000_000));
    assert!(
        !d[0].shows_at_once_when_idle && !d[0].reports_presentation && d[0].present_latency_ns == 0
    );
    assert_eq!(
        r.host.sources().len(),
        1,
        "one epoll fd gathers every source"
    );
}

#[test]
fn compression_falls_back_to_single_plane_modifiers_when_the_kernel_refuses_it() {
    let mut r = rig_with(laptop(), DrmConfig::default(), |d| {
        d.refuse_modifiers
            .lock()
            .expect("lock")
            .push(I915_Y_TILED_GEN12_RC_CCS)
    });
    {
        let rings = r.rings.borrow();
        assert_eq!(rings.len(), 4, "two outputs, two tiers");
        assert_eq!(
            rings[2].modifiers,
            vec![
                I915_Y_TILED,
                crate::kms::formats::I915_X_TILED,
                crate::kms::formats::MOD_LINEAR
            ]
        );
    }
    assert_eq!(r.dev.fb_modifier(r.fb(0, 0) as u32), Some(I915_Y_TILED));
    r.poll(now_ns());
    assert_eq!(r.dev.removed_fbs.lock().expect("lock").len(), 4);
}

#[test]
fn a_frame_is_one_nonblocking_commit_with_its_fence_damage_and_the_moved_cursor() {
    let mut r = rig();
    let before = r.dev.commit_count();
    let t = r.frame(
        0,
        1,
        true,
        &rects(&[[10, 20, 110, 70], [500, 300, 520, 310]]),
        CursorUpdate::Unchanged,
    );
    assert_eq!(t.image.index, 1, "the mode set shows buffer 0");
    assert_eq!(t.image.age, 0, "never rendered: redraw everything");
    assert_eq!(r.dev.commit_count(), before + 1);
    let (req, flags) = r.dev.last_commit();
    assert_eq!(flags, CommitFlags::FLIP);
    let pp = r.primary(0);
    assert_eq!(req.get(pp, P("FB_ID")), Some(r.fb(0, 1)));
    assert!(
        req.get(pp, P("IN_FENCE_FD")).is_some_and(|fd| fd > 2),
        "the sync file goes in as IN_FENCE_FD"
    );
    let blob = req.get(pp, P("FB_DAMAGE_CLIPS")).expect("damage clips") as u32;
    let clips = r
        .dev
        .blobs
        .lock()
        .expect("lock")
        .get(&blob)
        .cloned()
        .expect("blob");
    let v: Vec<i32> = clips
        .chunks(4)
        .map(|c| i32::from_ne_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    assert_eq!(v, vec![10, 20, 110, 70, 500, 300, 520, 310]);
    let cp = r.cursor_plane(0);
    assert_eq!(req.get(cp, P("CRTC_ID")), Some(u64::from(r.crtc(0))));
    assert_eq!(req.get(cp, P("CRTC_X")), Some(0));
    assert!(!req.touches(r.crtc(0)), "no mode or routing in a frame");
    assert_eq!(r.host.slots[0].stats.fenced, 1);
}

#[test]
fn magnification_tracks_the_accepted_crop_and_restores_the_whole_display() {
    use lince_stage::host::OutputChange::Magnification;

    let mut r = rig();
    let before = r.host.output_state(1).unwrap();
    r.dev.fail_next(22);
    assert!(r.host.change_output(1, Magnification(1.25)).is_err());
    assert_eq!(r.host.output_state(1), Some(before));
    for (serial, factor, width, height) in [(1, 1.25, 1536, 864), (2, 1.0, 1920, 1080)] {
        r.host.change_output(1, Magnification(factor)).unwrap();
        assert_eq!(r.host.output_state(1).unwrap().magnification, factor);
        r.frame(1, serial, true, &full(), CursorUpdate::Unchanged);
        let (req, flags) = r.dev.last_commit();
        assert!(!flags.test_only);
        assert_eq!(req.get(r.primary(1), P("SRC_W")), Some(width << 16));
        assert_eq!(req.get(r.primary(1), P("SRC_H")), Some(height << 16));
        r.dev.flip(r.crtc(1), now_ns());
        r.poll(now_ns());
    }
    assert_eq!(r.host.output_state(1), Some(before));
}

#[test]
fn the_page_flip_is_the_outputs_clock_and_buffers_age_by_frames() {
    let mut r = rig();
    r.frame(0, 1, true, &full(), CursorUpdate::Unchanged);
    r.dev.flip(r.crtc(0), 2_000_016_000);
    let ev = r.poll(now_ns());
    assert!(ev.contains(&HostEvent::Flip {
        output: 0,
        serial: 1,
        ts: 2_000_016_000
    }));
    assert!(ev.contains(&HostEvent::TargetReady { output: 0 }));
    assert_eq!(r.host.last_vblank(0), Some(2_000_016_000));
    let t = r.frame(0, 2, true, &full(), CursorUpdate::Unchanged);
    assert_eq!((t.image.index, t.image.age), (0, 0));
    r.dev.flip(r.crtc(0), 2_000_032_000);
    r.poll(now_ns());
    let t = r.host.acquire(0).expect("target");
    assert_eq!((t.image.index, t.image.age), (1, 2));
    assert_eq!(r.host.acquire(0).map(|t| t.image.index), Some(1));
    assert!(
        !ev.iter()
            .any(|e| matches!(e, HostEvent::Flip { output: 1, .. }))
    );
}

#[test]
fn a_frame_without_a_sync_file_had_completed_and_goes_out_without_a_fence() {
    let mut r = rig();
    r.frame(0, 1, false, &full(), CursorUpdate::Unchanged);
    let (req, _) = r.dev.last_commit();
    assert_eq!(req.get(r.primary(0), P("IN_FENCE_FD")), None);
    assert_eq!(
        req.get(r.primary(0), P("FB_DAMAGE_CLIPS")),
        Some(0),
        "full damage: no clips"
    );
    assert_eq!(r.host.slots[0].stats.after_completion, 1);
}

#[test]
fn a_frame_on_a_busy_crtc_goes_out_at_the_flip() {
    let mut r = rig();
    r.input.borrow_mut().queue.push_back(RawInput::Motion {
        delta: [100.0, 50.0],
        unaccel: [100.0, 50.0],
        t: 1,
    });
    let now = now_ns();
    r.poll(now);
    let due = r.host.slots[0]
        .cursor_due
        .expect("a cursor commit is scheduled");
    r.poll(due);
    let (req, _) = r.dev.last_commit();
    assert_eq!(r.host.slots[0].pending, Some(Pending::Cursor));
    assert!(
        req.entries()
            .iter()
            .all(|(o, _, _)| *o == r.cursor_plane(0)),
        "a cursor-only commit touches only the cursor plane"
    );
    let count = r.dev.commit_count();
    r.frame(0, 1, true, &full(), CursorUpdate::Unchanged);
    assert_eq!(r.dev.commit_count(), count, "held while the CRTC is busy");
    r.dev.flip(r.crtc(0), due + 750_000);
    let ev = r.poll(due + 800_000);
    assert_eq!(r.dev.commit_count(), count + 1, "committed at the flip");
    assert_eq!(
        r.host.slots[0].pending,
        Some(Pending::Frame { serial: 1, buf: 1 })
    );
    assert!(
        !ev.iter().any(|e| matches!(e, HostEvent::Flip { .. })),
        "a cursor commit's flip is not a frame's"
    );
}

#[test]
fn a_busy_crtc_with_nothing_of_ours_pending_is_retried_shortly() {
    let mut r = rig();
    r.dev.fail_next(16);
    r.frame(0, 1, true, &full(), CursorUpdate::Unchanged);
    let due = r.host.slots[0].retry_due.expect("retry");
    assert!(r.host.slots[0].waiting.is_some());
    let count = r.dev.commit_count();
    r.poll(due);
    assert_eq!(r.dev.commit_count(), count + 1);
    assert_eq!(
        r.host.slots[0].pending,
        Some(Pending::Frame { serial: 1, buf: 1 })
    );
    assert_eq!(r.host.slots[0].stats.busy, 1);
}

#[test]
fn a_refused_frame_is_discarded_and_its_buffer_returns() {
    let mut r = rig();
    r.dev.fail_next(22);
    r.frame(0, 1, true, &full(), CursorUpdate::Unchanged);
    let ev = r.poll(now_ns());
    assert!(ev.contains(&HostEvent::Discarded {
        output: 0,
        serial: 1
    }));
    assert!(ev.contains(&HostEvent::TargetReady { output: 0 }));
    let t = r.host.acquire(0).expect("target");
    assert_eq!((t.image.index, t.image.age), (1, 1));
}

#[test]
fn a_virtual_terminal_switch_pauses_and_the_return_sets_modes_and_redraws_everything() {
    let mut r = rig();
    r.key(30, true);
    r.poll(now_ns());
    r.frame(0, 1, true, &full(), CursorUpdate::Unchanged);
    r.session.borrow_mut().queue.push_back(SessionEvent::Paused);
    let ev = r.poll(now_ns());
    assert!(
        ev.contains(&HostEvent::Discarded {
            output: 0,
            serial: 1
        }),
        "the frame in flight is never shown"
    );
    assert!(
        ev.contains(&HostEvent::KeyboardLeft),
        "held keys are released to their holder"
    );
    assert!(
        ev.contains(&HostEvent::Session { active: false }),
        "the Stage cancels its grabs"
    );
    assert!(
        ev.contains(&HostEvent::Presentable {
            output: 0,
            presentable: false
        }) && ev.contains(&HostEvent::Presentable {
            output: 1,
            presentable: false
        }),
        "no clock is armed while away"
    );
    assert_eq!(
        r.session.borrow().acks,
        1,
        "the pause is acknowledged once the devices are idle"
    );
    assert!(r.input.borrow().suspended);
    assert!(
        r.host.acquire(0).is_none() && !r.host.presentable(0),
        "no frames while away"
    );
    r.dev.flip(r.crtc(0), 3_000_000_000);
    assert!(
        !r.poll(now_ns())
            .iter()
            .any(|e| matches!(e, HostEvent::Flip { .. }))
    );

    let probes = r
        .dev
        .forced_probes
        .load(std::sync::atomic::Ordering::Relaxed);
    let commits = r.dev.commit_count();
    r.session
        .borrow_mut()
        .queue
        .push_back(SessionEvent::Resumed);
    let ev = r.poll(now_ns());
    assert_eq!(
        r.dev
            .forced_probes
            .load(std::sync::atomic::Ordering::Relaxed),
        probes + 1,
        "the outputs are probed again"
    );
    let (req, flags) = r.dev.last_commit();
    assert!(r.dev.commit_count() >= commits + 2, "a test and a mode set");
    assert_eq!(flags, CommitFlags::WORKER_MODESET);
    assert_eq!(
        (req.get(51, P("ACTIVE")), req.get(52, P("ACTIVE"))),
        (Some(1), Some(1)),
        "every output is set again"
    );
    assert!(ev.contains(&HostEvent::Session { active: true }));
    assert!(
        ev.contains(&HostEvent::Presentable {
            output: 0,
            presentable: true
        }),
        "the Stage redraws everything"
    );
    assert!(ev.contains(&HostEvent::Presentable {
        output: 1,
        presentable: true
    }));
    assert!(
        !ev.iter().any(|e| matches!(
            e,
            HostEvent::OutputChanged { .. } | HostEvent::Resized { .. }
        )),
        "the same modes: nothing changed"
    );
    assert!(!r.input.borrow().suspended);
    let t = r.host.acquire(0).expect("presentable again");
    assert_eq!(t.image.age, 0);
}

#[test]
fn a_target_acquired_before_a_pause_is_never_shown() {
    let mut r = rig();
    let t = r.host.acquire(0).expect("target");
    r.session.borrow_mut().queue.push_back(SessionEvent::Paused);
    r.poll(now_ns());
    r.session
        .borrow_mut()
        .queue
        .push_back(SessionEvent::Resumed);
    r.poll(now_ns());
    let count = r.dev.commit_count();
    r.host.present(
        0,
        PresentInfo {
            serial: 9,
            target_vblank: 0,
            target: t.image,
            present_wait: None,
        },
        &full(),
        CursorUpdate::Unchanged,
    );
    assert_eq!(r.dev.commit_count(), count);
    assert!(r.poll(now_ns()).contains(&HostEvent::Discarded {
        output: 0,
        serial: 9
    }));
}

#[test]
fn an_unplugged_output_goes_off_and_a_plugged_one_takes_its_slot() {
    let mut r = rig();
    r.frame(1, 1, true, &full(), CursorUpdate::Unchanged);
    {
        let mut snap = r.dev.snap.lock().expect("lock");
        snap.connectors[1].connection = Connection::Disconnected;
        snap.connectors[1].modes.clear();
    }
    r.plug.set(true);
    let ev = r.poll(now_ns());
    assert!(ev.contains(&HostEvent::Discarded {
        output: 1,
        serial: 1
    }));
    assert!(ev.contains(&HostEvent::Presentable {
        output: 1,
        presentable: false
    }));
    let (req, _) = r.dev.last_commit();
    assert_eq!(
        req.get(88, P("CRTC_ID")),
        Some(0),
        "the connector is unrouted"
    );
    assert_eq!(req.get(52, P("ACTIVE")), Some(0), "its CRTC is off");
    assert!(r.host.acquire(1).is_none());
    assert!(r.host.acquire(0).is_some(), "the panel is untouched");

    {
        let mut snap = r.dev.snap.lock().expect("lock");
        snap.connectors[2].connection = Connection::Connected;
        snap.connectors[2].modes = vec![mode(2560, 1440, 241_500, 2720, 1481, true)];
    }
    r.plug.set(true);
    let ev = r.poll(now_ns());
    let changed = ev
        .iter()
        .position(|e| *e == HostEvent::OutputChanged { output: 1 })
        .expect("the new monitor's description");
    let shown = ev
        .iter()
        .position(|e| {
            *e == HostEvent::Presentable {
                output: 1,
                presentable: true,
            }
        })
        .expect("presentable again");
    assert!(
        changed < shown,
        "the Stage reads the new mode before it re-arms"
    );
    assert_eq!(r.host.outputs()[1].name, "DP-1");
    assert_eq!(
        (r.host.outputs()[1].width, r.host.outputs()[1].height),
        (2560, 1440)
    );
    let (req, flags) = r.dev.last_commit();
    assert_eq!(flags, CommitFlags::WORKER_MODESET);
    assert_eq!(req.get(99, P("CRTC_ID")), Some(52));
    r.poll(now_ns());
    assert_eq!(r.host.slots[1].stats.stray_events, 0);
    assert!(r.host.acquire(1).is_some());
}

#[test]
fn a_plugged_connector_without_a_free_slot_is_left_for_the_next_start() {
    let mut r = rig();
    {
        let mut snap = r.dev.snap.lock().expect("lock");
        snap.connectors[2].connection = Connection::Connected;
        snap.connectors[2].modes = vec![monitor_mode()];
    }
    r.plug.set(true);
    r.poll(now_ns());
    assert_eq!(r.host.outputs().len(), 2);
    assert_eq!(r.host.stats.ignored_connectors, 1);
}

#[test]
fn ctrl_alt_f_keys_switch_terminals_through_the_session() {
    let mut r = rig();
    r.key(keys::LEFTCTRL, true);
    r.key(keys::LEFTALT, true);
    r.key(keys::F1 + 2, true);
    let ev = r.poll(now_ns());
    assert_eq!(r.session.borrow().switches, vec![3]);
    assert!(
        !ev.iter()
            .any(|e| matches!(e, HostEvent::Key { code, .. } if *code == keys::F1 + 2))
    );
}

#[test]
fn the_cursor_plane_follows_the_pointer_with_cursor_only_commits_before_the_vblank() {
    let mut r = rig();
    r.input.borrow_mut().queue.push_back(RawInput::Motion {
        delta: [100.0, 50.0],
        unaccel: [100.0, 50.0],
        t: 1,
    });
    let now = now_ns();
    let ev = r.poll(now);
    assert!(ev.contains(&HostEvent::Pointer {
        output: 0,
        pos: [100.0, 50.0],
        kind: PointerCtl::Relative {
            delta: [100.0, 50.0],
            unaccel: [100.0, 50.0]
        },
        t_dev: 1
    }));
    let due = r.host.slots[0].cursor_due.expect("scheduled");
    let s = &r.host.slots[0];
    let v = slot::next_vblank(s.last_vblank, s.period_ns, now);
    assert!(
        due == v - slot::CURSOR_LEAD_NS || due == v + s.period_ns - slot::CURSOR_LEAD_NS,
        "just before a vblank"
    );
    r.poll(due);
    let (req, flags) = r.dev.last_commit();
    assert_eq!(flags, CommitFlags::FLIP);
    let cp = r.cursor_plane(0);
    assert_eq!(
        (req.get(cp, P("CRTC_X")), req.get(cp, P("CRTC_Y"))),
        (Some(100), Some(50))
    );
    assert_eq!(
        req.get(cp, P("CRTC_W")),
        Some(64),
        "the smallest plane that holds the arrow"
    );
    r.dev.flip(r.crtc(0), due + 750_000);
    r.input.borrow_mut().queue.push_back(RawInput::Motion {
        delta: [1300.0, 0.0],
        unaccel: [1300.0, 0.0],
        t: 2,
    });
    r.poll(due + 1_000_000);
    let (d0, d1) = (
        r.host.slots[0].cursor_due.expect("panel"),
        r.host.slots[1].cursor_due.expect("monitor"),
    );
    r.poll(d0.max(d1));
    let commits = r.dev.commits.lock().expect("lock").clone();
    let hid = commits
        .iter()
        .rev()
        .take(2)
        .any(|(q, _)| q.get(cp, P("FB_ID")) == Some(0));
    let shown = commits
        .iter()
        .rev()
        .take(2)
        .any(|(q, _)| q.get(r.cursor_plane(1), P("CRTC_X")) == Some(34));
    assert!(
        hid && shown,
        "hidden on the panel, shown at x 34 on the monitor"
    );
}

#[test]
fn the_stage_takes_the_cursor_over_when_it_sends_positions() {
    let mut r = rig();
    r.frame(0, 1, true, &full(), CursorUpdate::Move { x: 10.0, y: 20.0 });
    let (req, _) = r.dev.last_commit();
    let cp = r.cursor_plane(0);
    assert_eq!(
        (req.get(cp, P("CRTC_X")), req.get(cp, P("CRTC_Y"))),
        (Some(10), Some(20))
    );
    r.input.borrow_mut().queue.push_back(RawInput::Motion {
        delta: [300.0, 300.0],
        unaccel: [300.0, 300.0],
        t: 1,
    });
    r.poll(now_ns());
    assert_eq!(r.host.slots[0].cursor.want, Some([10, 20]));
    assert!(r.host.slots.iter().all(|s| s.cursor_due.is_none()));
}

#[test]
fn outputs_turned_off_by_configuration_are_unrouted_with_their_crtc() {
    let mut snap = laptop();
    snap.encoders[1].crtc = 52;
    snap.connectors[1].encoder = 62;
    snap.crtcs[1].props.0.iter_mut().for_each(|p| {
        if p.name == "ACTIVE" {
            p.value = 1;
        }
    });
    snap.planes[2].crtc = 52;
    let cfg = DrmConfig {
        outputs: vec![OutputConfig {
            enabled: false,
            ..OutputConfig::named("HDMI-A-1")
        }],
        ..DrmConfig::default()
    };
    let r = rig_with(snap, cfg, |_| {});
    assert_eq!(r.host.outputs().len(), 1);
    let (req, _) = r.dev.last_commit();
    assert_eq!(req.get(88, P("CRTC_ID")), Some(0));
    assert_eq!(
        (req.get(52, P("ACTIVE")), req.get(52, P("MODE_ID"))),
        (Some(0), Some(0))
    );
    assert_eq!(
        (req.get(41, P("FB_ID")), req.get(41, P("CRTC_ID"))),
        (Some(0), Some(0)),
        "its plane is detached"
    );
}

#[test]
fn vrr_is_on_where_the_connector_and_the_crtc_support_it_unless_turned_off() {
    let cfg = DrmConfig {
        outputs: vec![OutputConfig {
            vrr: Some(true),
            ..OutputConfig::named("eDP-1")
        }],
        ..DrmConfig::default()
    };
    let r = rig_with(laptop(), cfg, |_| {});
    let (req, _) = r.dev.last_commit();
    assert_eq!(
        req.get(52, P("VRR_ENABLED")),
        Some(1),
        "the monitor is capable: on by default"
    );
    assert_eq!(
        req.get(51, P("VRR_ENABLED")),
        Some(0),
        "the panel is not, whatever the configuration says"
    );
    assert!(
        r.host.outputs()[1].shows_at_once_when_idle,
        "under VRR a frame shows as soon as it is committed"
    );
    assert!(!r.host.outputs()[0].shows_at_once_when_idle);
    let cfg = DrmConfig {
        outputs: vec![OutputConfig {
            vrr: Some(false),
            ..OutputConfig::named("HDMI-A-1")
        }],
        ..DrmConfig::default()
    };
    let r = rig_with(laptop(), cfg, |_| {});
    assert_eq!(
        r.dev.last_commit().0.get(52, P("VRR_ENABLED")),
        Some(0),
        "vrr=0 keeps it off"
    );
}

#[test]
fn a_configured_mode_and_position_are_used() {
    let cfg = DrmConfig {
        outputs: vec![
            OutputConfig {
                mode: crate::kms::modes::ModeRequest::parse("1280x720"),
                position: Some([0, 0]),
                ..OutputConfig::named("HDMI-A-1")
            },
            OutputConfig {
                position: Some([1280, 0]),
                ..OutputConfig::named("eDP-1")
            },
        ],
        ..DrmConfig::default()
    };
    let mut r = rig_with(laptop(), cfg, |_| {});
    assert_eq!(
        (r.host.outputs()[1].width, r.host.outputs()[1].height),
        (1280, 720)
    );
    r.input.borrow_mut().queue.push_back(RawInput::Motion {
        delta: [1.0, 1.0],
        unaccel: [1.0, 1.0],
        t: 1,
    });
    let ev = r.poll(now_ns());
    assert!(
        ev.iter()
            .any(|e| matches!(e, HostEvent::Pointer { output: 1, .. }))
    );
}

#[test]
fn describe_and_stats_name_the_outputs() {
    let r = rig();
    let d = r.host.describe();
    assert_eq!(d["host"], "drm");
    assert_eq!(d["outputs"][0]["name"], "eDP-1");
    assert_eq!(d["outputs"][1]["mode"], "1920x1080@60.000");
    assert_eq!(d["outputs"][0]["modifier"], "I915_Y_TILED_GEN12_RC_CCS");
    let s = r.host.stats();
    assert_eq!(s["outputs"][0]["stats"]["modesets"], 1);
}

fn reference_laptop() -> KmsSnapshot {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("../../fixtures/reference-laptop.json"))
            .expect("the fixture parses");
    serde_json::from_value(v["snapshot"].clone()).expect("a snapshot")
}

#[test]
fn on_the_reference_laptop_each_connector_keeps_its_pipe_and_gets_its_preferred_mode() {
    let r = rig_with(reference_laptop(), DrmConfig::default(), |_| {});
    let (s0, s1) = (&r.host.slots[0], &r.host.slots[1]);
    assert_eq!(
        (s0.name.as_str(), s0.asg.crtc, s0.asg.primary, s0.asg.cursor),
        ("eDP-1", 108, 33, Some(103))
    );
    assert_eq!(
        (s1.name.as_str(), s1.asg.crtc, s1.asg.primary, s1.asg.cursor),
        ("HDMI-A-1", 185, 110, Some(180))
    );
    assert_eq!(
        (s0.mode_label.as_str(), s0.period_ns),
        ("1366x768@60.059", 16_650_275)
    );
    assert_eq!(
        (s1.mode_label.as_str(), s1.period_ns),
        ("1920x1080@60.000", 16_666_667)
    );
    assert!(!s0.vrr && !s1.vrr, "neither connector is VRR-capable");
    for s in [s0, s1] {
        assert!(s.props.primary.in_fence_fd.is_some() && s.props.primary.fb_damage_clips.is_some());
        assert!(s.props.cursor.is_some() && s.cursor.exists());
        assert_eq!(s.cursor.size, [64, 64]);
    }
    let (req, flags) = r.dev.last_commit();
    assert_eq!(flags, CommitFlags::MODESET);
    assert!(
        !req.touches(262) && !req.touches(339),
        "the idle pipes are left alone"
    );
    assert!(
        !req.touches(43) && !req.touches(120),
        "no overlay is attached, none is touched"
    );
    assert_eq!(
        r.dev.fb_modifier(r.fb(0, 0) as u32),
        Some(I915_Y_TILED_GEN12_RC_CCS)
    );
    assert_eq!(r.host.outputs()[0].period_ns, 16_650_275);
}

fn dmabuf(w: u32, h: u32, fourcc: u32, modifier: u64) -> lince_stage::surfaces::DmabufDesc {
    let fd = eventfd(0, EventfdFlags::CLOEXEC).expect("eventfd");
    lince_stage::surfaces::DmabufDesc {
        fourcc,
        width: w,
        height: h,
        modifier,
        y_inverted: false,
        planes: vec![lince_stage::surfaces::DmabufPlane {
            fd,
            offset: 0,
            stride: w * 4,
        }],
    }
}

fn full_screen(buffer: u64, d: &lince_stage::surfaces::DmabufDesc) -> PlaneCandidate<'_> {
    PlaneCandidate {
        buffer,
        dmabuf: d,
        src: [0, 0, d.width, d.height],
        dst: [0, 0, d.width as i32, d.height as i32],
        opaque: true,
    }
}

#[test]
fn a_full_screen_opaque_window_is_scanned_out_with_nothing_composed() {
    use crate::kms::formats::XRGB8888;
    let mut r = rig();
    let b7 = dmabuf(1366, 768, XRGB8888, I915_Y_TILED);
    let plan = r.host.plan_planes(0, &[full_screen(7, &b7)]);
    assert_eq!(
        plan,
        PlanePlan {
            direct: Some(7),
            overlays: vec![]
        }
    );
    assert_eq!(
        r.host.slots[0].stats.plane_tests, 1,
        "the shape is checked by the kernel once"
    );
    assert!(r.host.present_direct(0, 1, CursorUpdate::Unchanged));
    let (req, flags) = r.dev.last_commit();
    assert_eq!(flags, CommitFlags::FLIP);
    let fb7 = r.host.client_fbs[&7].fb;
    assert_eq!(
        req.get(r.primary(0), P("FB_ID")),
        Some(u64::from(fb7)),
        "the program's own buffer on the primary plane"
    );
    assert_eq!(
        req.get(r.primary(0), P("IN_FENCE_FD")),
        None,
        "a latched buffer is complete"
    );
    r.dev.flip(r.crtc(0), 2_000_016_000);
    assert!(
        r.poll(now_ns()).contains(&HostEvent::Flip {
            output: 0,
            serial: 1,
            ts: 2_000_016_000
        }),
        "a direct frame drives the clock like any"
    );
    let b8 = dmabuf(1366, 768, XRGB8888, I915_Y_TILED);
    assert_eq!(
        r.host.plan_planes(0, &[full_screen(8, &b8)]).direct,
        Some(8)
    );
    assert_eq!(r.host.slots[0].stats.plane_tests, 1);
    assert!(r.host.present_direct(0, 2, CursorUpdate::Unchanged));
    assert!(
        r.host.take_released(0).is_empty(),
        "7 is still on screen until the flip"
    );
    r.dev.flip(r.crtc(0), 2_000_032_000);
    r.poll(now_ns());
    assert_eq!(
        r.host.take_released(0),
        vec![7],
        "released when the commit that replaced it flipped"
    );
    r.host.plan_planes(0, &[]);
    let t = r.frame(0, 3, true, &full(), CursorUpdate::Unchanged);
    assert_eq!(t.image.age, 0);
    r.dev.flip(r.crtc(0), 2_000_048_000);
    r.poll(now_ns());
    assert_eq!(r.host.take_released(0), vec![8]);
    assert_eq!(r.host.slots[0].stats.direct_frames, 2);
}

#[test]
fn a_program_that_accepts_tearing_gets_async_flips_where_the_driver_offers_them() {
    use crate::kms::formats::XRGB8888;
    let mut snap = laptop();
    snap.caps.atomic_async_page_flip = true;
    let mut r = rig_with(snap, DrmConfig::default(), |_| {});
    let bufs: Vec<_> = (0..4)
        .map(|_| dmabuf(1366, 768, XRGB8888, I915_Y_TILED))
        .collect();
    let present = |r: &mut Rig, k: usize, serial: u64| {
        assert_eq!(
            r.host
                .plan_planes(0, &[full_screen(k as u64 + 1, &bufs[k])])
                .direct,
            Some(k as u64 + 1)
        );
        r.host.slots[0].planes.next_tearing = true;
        assert!(r.host.present_direct(0, serial, CursorUpdate::Unchanged));
        let flags = r.dev.last_commit().1;
        r.dev.flip(r.crtc(0), 2_000_000_000 + serial * 16_000);
        r.poll(now_ns());
        flags
    };
    assert_eq!(present(&mut r, 0, 1), CommitFlags::FLIP);
    assert_eq!(present(&mut r, 1, 2), CommitFlags::FLIP_ASYNC);
    r.dev.fail_next(22);
    assert_eq!(present(&mut r, 2, 3), CommitFlags::FLIP, "retried vsynced");
    assert_eq!(present(&mut r, 3, 4), CommitFlags::FLIP);
    assert!(r.host.slots[0].planes.async_refused);
    let mut r = rig();
    assert_eq!(
        r.host.plan_planes(0, &[full_screen(1, &bufs[0])]).direct,
        Some(1)
    );
    r.host.slots[0].planes.next_tearing = true;
    assert!(r.host.present_direct(0, 1, CursorUpdate::Unchanged));
    r.dev.flip(r.crtc(0), 2_000_016_000);
    r.poll(now_ns());
    assert_eq!(
        r.host.plan_planes(0, &[full_screen(2, &bufs[1])]).direct,
        Some(2)
    );
    r.host.slots[0].planes.next_tearing = true;
    assert!(r.host.present_direct(0, 2, CursorUpdate::Unchanged));
    assert_eq!(r.dev.last_commit().1, CommitFlags::FLIP);
}

#[test]
fn the_scan_out_tranche_is_the_primary_planes_in_formats_on_the_device_node() {
    let r = rig();
    let t = lince_stage::host::Host::scanout_tranche(&r.host, 0).expect("an active output");
    assert_eq!(t.device, rustix::fs::makedev(226, 1));
    let plane = r
        .host
        .snapshot
        .plane(r.primary(0))
        .expect("the primary plane");
    let want: Vec<(u32, Vec<u64>)> = if plane.in_formats.is_empty() {
        plane
            .formats
            .iter()
            .map(|&f| (f, vec![crate::kms::formats::MOD_INVALID]))
            .collect()
    } else {
        plane
            .in_formats
            .iter()
            .map(|f| (f.fourcc, f.modifiers.clone()))
            .collect()
    };
    assert_eq!(t.formats, want);
    assert!(!t.formats.is_empty());
    assert_eq!(
        lince_stage::host::Host::scanout_tranche(&r.host, 9),
        None,
        "no such output"
    );
}

#[test]
fn direct_scan_out_needs_the_whole_output_opacity_a_format_the_plane_takes_and_the_kernels_test() {
    use crate::kms::formats::{I915_X_TILED, XRGB8888};
    let mut r = rig_with(laptop(), DrmConfig::default(), |d| {
        d.refuse_modifiers.lock().expect("lock").push(I915_X_TILED)
    });
    let small = dmabuf(1280, 720, XRGB8888, I915_Y_TILED);
    assert_eq!(
        r.host.plan_planes(0, &[full_screen(1, &small)]).direct,
        None,
        "does not cover the output"
    );
    let b = dmabuf(1366, 768, XRGB8888, I915_Y_TILED);
    assert_eq!(
        r.host
            .plan_planes(
                0,
                &[PlaneCandidate {
                    opaque: false,
                    ..full_screen(2, &b)
                }]
            )
            .direct,
        None,
        "translucent"
    );
    let nv12 = dmabuf(
        1366,
        768,
        crate::kms::formats::fourcc(b'N', b'V', b'1', b'2'),
        I915_Y_TILED,
    );
    assert_eq!(
        r.host.plan_planes(0, &[full_screen(3, &nv12)]).direct,
        None,
        "a format the primary plane lacks"
    );
    let x = dmabuf(1366, 768, XRGB8888, I915_X_TILED);
    assert_eq!(
        r.host.plan_planes(0, &[full_screen(4, &x)]).direct,
        None,
        "the kernel's test refuses it"
    );
    let tests = r.host.slots[0].stats.plane_tests;
    assert_eq!(r.host.plan_planes(0, &[full_screen(5, &x)]).direct, None);
    assert_eq!(
        r.host.slots[0].stats.plane_tests, tests,
        "a refused shape is not tested again"
    );
    assert!(
        !r.host.present_direct(0, 1, CursorUpdate::Unchanged),
        "no direct plan: the Stage composes"
    );
}

#[test]
fn a_video_rides_an_overlay_plane_in_the_composed_frames_and_is_released_when_it_leaves() {
    use crate::kms::formats::XRGB8888;
    let mut r = rig();
    let v = dmabuf(640, 360, XRGB8888, I915_Y_TILED);
    let c = PlaneCandidate {
        buffer: 9,
        dmabuf: &v,
        src: [0, 0, 640, 360],
        dst: [300, 200, 640, 360],
        opaque: true,
    };
    let plan = r.host.plan_planes(0, &[c]);
    assert_eq!(
        plan,
        PlanePlan {
            direct: None,
            overlays: vec![(9, 35)]
        },
        "the lowest overlay plane of the CRTC"
    );
    r.frame(0, 1, true, &full(), CursorUpdate::Unchanged);
    let (req, _) = r.dev.last_commit();
    let fb9 = u64::from(r.host.client_fbs[&9].fb);
    assert_eq!(
        (req.get(35, P("FB_ID")), req.get(35, P("CRTC_ID"))),
        (Some(fb9), Some(u64::from(r.crtc(0))))
    );
    assert_eq!(
        (
            req.get(35, P("SRC_W")),
            req.get(35, P("CRTC_X")),
            req.get(35, P("CRTC_W"))
        ),
        (Some(640 << 16), Some(300), Some(640))
    );
    r.dev.flip(r.crtc(0), 2_000_016_000);
    r.poll(now_ns());
    r.host.plan_planes(0, &[]);
    r.frame(0, 2, true, &full(), CursorUpdate::Unchanged);
    let (req, _) = r.dev.last_commit();
    assert_eq!(
        (req.get(35, P("FB_ID")), req.get(35, P("CRTC_ID"))),
        (Some(0), Some(0))
    );
    assert!(r.host.take_released(0).is_empty());
    r.dev.flip(r.crtc(0), 2_000_032_000);
    r.poll(now_ns());
    assert_eq!(r.host.take_released(0), vec![9]);
    assert_eq!(r.host.slots[0].stats.overlay_frames, 1);
}

#[test]
fn a_video_frame_on_an_overlay_is_an_overlay_only_commit_and_its_old_buffer_goes_back_at_its_flip()
{
    use crate::kms::formats::XRGB8888;
    let mut r = rig();
    let (v1, v2) = (
        dmabuf(640, 360, XRGB8888, I915_Y_TILED),
        dmabuf(640, 360, XRGB8888, I915_Y_TILED),
    );
    let cand = |buffer: u64, d| PlaneCandidate {
        buffer,
        dmabuf: d,
        src: [0, 0, 640, 360],
        dst: [300, 200, 640, 360],
        opaque: true,
    };
    assert!(
        !r.host.present_overlays(0, 1, CursorUpdate::Unchanged),
        "nothing planned"
    );
    assert_eq!(
        r.host.plan_planes(0, &[cand(9, &v1)]).overlays,
        vec![(9, 35)]
    );
    r.frame(0, 1, true, &full(), CursorUpdate::Unchanged);
    r.dev.flip(r.crtc(0), 2_000_016_000);
    r.poll(now_ns());
    assert_eq!(
        r.host.plan_planes(0, &[cand(10, &v2)]).overlays,
        vec![(10, 35)]
    );
    assert!(r.host.present_overlays(0, 2, CursorUpdate::Unchanged));
    let (req, flags) = r.dev.last_commit();
    assert_eq!(flags, CommitFlags::FLIP);
    let fb10 = u64::from(r.host.client_fbs[&10].fb);
    assert_eq!(req.get(35, P("FB_ID")), Some(fb10));
    assert!(
        req.entries().iter().all(|(o, _, _)| *o == 35),
        "nothing but the overlay plane: {:?}",
        req.entries()
    );
    assert!(!r.host.present_overlays(0, 3, CursorUpdate::Unchanged));
    assert!(
        r.host.take_released(0).is_empty(),
        "buffer 9 is shown until the flip"
    );
    r.dev.flip(r.crtc(0), 2_000_032_000);
    let ev = r.poll(now_ns());
    assert!(
        ev.contains(&HostEvent::Flip {
            output: 0,
            serial: 2,
            ts: 2_000_032_000
        }),
        "reported like a frame's: {ev:?}"
    );
    assert!(
        !ev.iter()
            .any(|e| matches!(e, HostEvent::TargetReady { .. })),
        "the composed buffers did not change"
    );
    assert_eq!(r.host.take_released(0), vec![9]);
    assert_eq!(r.host.slots[0].stats.overlay_only_frames, 1);
}

#[test]
fn overlays_follow_paint_order_and_drop_from_the_top_when_the_kernel_refuses() {
    use crate::kms::formats::{I915_X_TILED, XRGB8888};
    let mut r = rig_with(laptop(), DrmConfig::default(), |d| {
        d.refuse_modifiers.lock().expect("lock").push(I915_X_TILED)
    });
    let a = dmabuf(320, 240, XRGB8888, I915_Y_TILED);
    let b = dmabuf(320, 240, XRGB8888, I915_X_TILED);
    let plan = r.host.plan_planes(
        0,
        &[
            PlaneCandidate {
                buffer: 1,
                dmabuf: &a,
                src: [0, 0, 320, 240],
                dst: [10, 10, 320, 240],
                opaque: true,
            },
            PlaneCandidate {
                buffer: 2,
                dmabuf: &b,
                src: [0, 0, 320, 240],
                dst: [400, 10, 320, 240],
                opaque: true,
            },
        ],
    );
    assert_eq!(
        plan.overlays,
        vec![(1, 35)],
        "the upper one was refused; the lower keeps its plane"
    );
}

#[test]
fn a_destroyed_buffer_loses_its_framebuffer_only_once_no_plane_shows_it() {
    use crate::kms::formats::XRGB8888;
    let mut r = rig();
    let b = dmabuf(1366, 768, XRGB8888, I915_Y_TILED);
    r.host.plan_planes(0, &[full_screen(7, &b)]);
    assert!(r.host.present_direct(0, 1, CursorUpdate::Unchanged));
    let fb7 = r.host.client_fbs[&7].fb;
    r.host.forget_buffer(7);
    assert!(
        !r.dev.removed_fbs.lock().expect("lock").contains(&fb7),
        "still on screen"
    );
    r.dev.flip(r.crtc(0), 2_000_016_000);
    r.poll(now_ns());
    r.host.plan_planes(0, &[]);
    r.frame(0, 2, true, &full(), CursorUpdate::Unchanged);
    r.dev.flip(r.crtc(0), 2_000_032_000);
    r.poll(now_ns());
    assert!(
        r.dev.removed_fbs.lock().expect("lock").contains(&fb7),
        "gone after the flip that replaced it"
    );
    assert!(!r.host.client_fbs.contains_key(&7));
}

#[test]
fn a_pause_gives_every_program_buffer_back() {
    use crate::kms::formats::XRGB8888;
    let mut r = rig();
    let b = dmabuf(1366, 768, XRGB8888, I915_Y_TILED);
    r.host.plan_planes(0, &[full_screen(7, &b)]);
    assert!(r.host.present_direct(0, 1, CursorUpdate::Unchanged));
    r.session.borrow_mut().queue.push_back(SessionEvent::Paused);
    let ev = r.poll(now_ns());
    assert!(ev.contains(&HostEvent::Discarded {
        output: 0,
        serial: 1
    }));
    assert_eq!(r.host.take_released(0), vec![7]);
    assert!(!r.host.present_direct(0, 2, CursorUpdate::Unchanged));
}

#[test]
fn present_cursor_is_a_cursor_only_commit_whose_flip_drives_the_clock() {
    let mut r = rig();
    assert!(
        r.host
            .present_cursor(0, 5, 0, CursorUpdate::Move { x: 100.0, y: 50.0 })
    );
    let (req, flags) = r.dev.last_commit();
    assert_eq!(flags, CommitFlags::FLIP);
    let cp = r.cursor_plane(0);
    assert!(
        req.entries().iter().all(|(o, _, _)| *o == cp),
        "nothing but the cursor plane"
    );
    assert_eq!(
        (req.get(cp, P("CRTC_X")), req.get(cp, P("CRTC_Y"))),
        (Some(100), Some(50))
    );
    assert!(
        !r.host
            .present_cursor(0, 6, 0, CursorUpdate::Move { x: 101.0, y: 50.0 })
    );
    r.dev.flip(r.crtc(0), 2_000_016_000);
    let ev = r.poll(now_ns());
    assert!(
        ev.contains(&HostEvent::Flip {
            output: 0,
            serial: 5,
            ts: 2_000_016_000
        }),
        "reported like a frame's"
    );
    assert!(r.host.present_cursor(0, 7, 0, CursorUpdate::Unchanged));
    assert_eq!(r.dev.last_commit().0.get(cp, P("CRTC_X")), Some(101));
}

#[test]
fn a_laptop_and_monitor_place_the_visible_hotspot_at_the_button_event() {
    let mut r = rig();
    assert_eq!(r.host.slots[0].picture(), (1366, 768));
    assert_eq!(r.host.slots[1].picture(), (1920, 1080));
    for (serial, o, dx, local_x) in [
        (1, 0, 700.75, 700.75),
        (2, 1, 800.0, 134.75),
        (3, 0, -800.0, 700.75),
    ] {
        let delta = [dx, if serial == 1 { 50.25 } else { 0.0 }];
        let pos = [local_x, 50.25];
        r.input.borrow_mut().queue.extend([
            RawInput::Motion {
                delta,
                unaccel: delta,
                t: serial,
            },
            RawInput::Button {
                button: 272,
                pressed: true,
                seat_count: 1,
                t: serial,
            },
            RawInput::Button {
                button: 272,
                pressed: false,
                seat_count: 0,
                t: serial,
            },
        ]);
        let events = r.poll(now_ns());
        assert!(events.contains(&HostEvent::Pointer {
            output: o,
            pos,
            kind: PointerCtl::Press { button: 272 },
            t_dev: serial,
        }));
        let mut image = r.host.fallback_cursor(o).unwrap();
        assert_eq!(image.hotspot, [0, 0]);
        assert_ne!(image.argb[0], 0);
        if serial == 1 {
            image.hotspot = [11, 4];
        }
        let [hx, hy] = image.hotspot;
        assert!(r.host.present_cursor(
            o,
            serial,
            0,
            CursorUpdate::Image {
                width: image.width,
                height: image.height,
                hotspot: image.hotspot,
                argb: image.argb,
                x: pos[0] as f32,
                y: pos[1] as f32,
            }
        ));
        let (req, _) = r.dev.last_commit();
        let cp = r.cursor_plane(o);
        assert_eq!(
            req.get(cp, P("CRTC_X")).unwrap() as i32 + hx,
            pos[0].floor() as i32
        );
        assert_eq!(
            req.get(cp, P("CRTC_Y")).unwrap() as i32 + hy,
            pos[1].floor() as i32
        );
        r.dev.flip(r.crtc(o), now_ns());
        r.poll(now_ns());
    }
}

#[test]
fn a_cursor_image_goes_into_the_idle_buffer_and_a_larger_one_gets_larger_buffers() {
    let mut r = rig();
    let cp = r.cursor_plane(0);
    let fbs = r.host.slots[0].cursor.fbs();
    let argb: std::sync::Arc<[u32]> = vec![0xff00_ff00u32; 32 * 32].into();
    assert!(r.host.present_cursor(
        0,
        1,
        0,
        CursorUpdate::Image {
            width: 32,
            height: 32,
            hotspot: [4, 4],
            argb,
            x: 100.0,
            y: 100.0
        }
    ));
    let (req, _) = r.dev.last_commit();
    assert_eq!(
        req.get(cp, P("FB_ID")),
        Some(u64::from(fbs[1])),
        "written into the image the plane did not show"
    );
    assert_eq!(
        req.get(cp, P("CRTC_X")),
        Some(96),
        "the hot spot sits on the pointer"
    );
    r.dev.flip(r.crtc(0), 2_000_016_000);
    r.poll(now_ns());
    assert!(
        r.host
            .present_cursor(0, 2, 0, CursorUpdate::Move { x: 110.0, y: 100.0 })
    );
    let (req, _) = r.dev.last_commit();
    assert_eq!(
        (req.get(cp, P("FB_ID")), req.get(cp, P("CRTC_X"))),
        (Some(u64::from(fbs[1])), Some(106)),
        "a move keeps the image"
    );
    r.dev.flip(r.crtc(0), 2_000_032_000);
    r.poll(now_ns());
    let big: std::sync::Arc<[u32]> = vec![0xffff_ffffu32; 100 * 100].into();
    assert!(r.host.present_cursor(
        0,
        3,
        0,
        CursorUpdate::Image {
            width: 100,
            height: 100,
            hotspot: [0, 0],
            argb: big,
            x: 10.0,
            y: 10.0
        }
    ));
    let (req, _) = r.dev.last_commit();
    assert_eq!(req.get(cp, P("CRTC_W")), Some(128));
    let removed = r.dev.removed_fbs.lock().expect("lock").clone();
    assert!(
        fbs.iter().all(|f| removed.contains(f)),
        "the smaller images are freed once nothing shows them"
    );
}

#[test]
fn hide_takes_the_cursor_off_its_plane() {
    let mut r = rig();
    assert!(r.host.present_cursor(0, 1, 0, CursorUpdate::Hide));
    let (req, _) = r.dev.last_commit();
    let cp = r.cursor_plane(0);
    assert_eq!(
        (req.get(cp, P("FB_ID")), req.get(cp, P("CRTC_ID"))),
        (Some(0), Some(0))
    );
}

#[test]
fn frames_carry_the_stages_cursor_updates_for_their_own_output_only() {
    let mut r = rig();
    r.frame(1, 1, true, &full(), CursorUpdate::Move { x: 5.0, y: 6.0 });
    let (req, _) = r.dev.last_commit();
    assert_eq!(req.get(r.cursor_plane(1), P("CRTC_X")), Some(5));
    assert_eq!(r.host.slots[0].cursor.want, Some([0, 0]));
}

#[test]
fn leds_vblank_time_and_terminal_switches_reach_their_devices() {
    let mut r = rig();
    r.host.set_leds(true, false, true);
    assert_eq!(r.input.borrow().leds, Some((true, false, true)));
    assert_eq!(
        r.host.vblank_time(0),
        Some(1_000_000_000),
        "the kernel's last vblank, without waiting"
    );
    r.host.switch_session(4);
    assert_eq!(r.session.borrow().switches, vec![4]);
    r.session.borrow_mut().queue.push_back(SessionEvent::Paused);
    r.poll(now_ns());
    assert_eq!(
        r.host.vblank_time(0),
        None,
        "not while the displays belong to another session"
    );
}

fn laptop_argb(blend: bool) -> KmsSnapshot {
    use crate::kms::formats::{ARGB8888, FormatModifiers};
    let mut snap = laptop();
    for p in snap
        .planes
        .iter_mut()
        .filter(|p| p.kind != crate::kms::model::PlaneKind::Cursor)
    {
        let modifiers = p.in_formats[0].modifiers.clone();
        p.formats.push(ARGB8888);
        p.in_formats.push(FormatModifiers {
            fourcc: ARGB8888,
            modifiers,
        });
        if blend && p.kind == crate::kms::model::PlaneKind::Overlay {
            p.props.0.push(prop("pixel blend mode", 0));
        }
    }
    snap
}

const BLEND_NONE: u64 = 2;
const BLEND_PREMULTIPLIED: u64 = 0;

#[test]
fn an_opaque_argb_window_rides_an_overlay_with_its_alpha_ignored_and_a_translucent_one_blends() {
    use crate::kms::formats::{ARGB8888, XRGB8888};
    let mut r = rig_with(laptop_argb(true), DrmConfig::default(), |_| {});
    let (game, glass, video) = (
        dmabuf(640, 360, ARGB8888, I915_Y_TILED),
        dmabuf(320, 240, ARGB8888, I915_Y_TILED),
        dmabuf(320, 240, XRGB8888, I915_Y_TILED),
    );
    fn at(
        buffer: u64,
        d: &lince_stage::surfaces::DmabufDesc,
        x: i32,
        opaque: bool,
    ) -> PlaneCandidate<'_> {
        PlaneCandidate {
            buffer,
            dmabuf: d,
            src: [0, 0, d.width, d.height],
            dst: [x, 100, d.width as i32, d.height as i32],
            opaque,
        }
    }
    assert_eq!(
        r.host.plan_planes(0, &[at(1, &game, 10, true)]).overlays,
        vec![(1, 35)]
    );
    r.frame(0, 1, true, &full(), CursorUpdate::Unchanged);
    let (req, _) = r.dev.last_commit();
    assert_eq!(
        req.get(35, P("pixel blend mode")),
        Some(BLEND_NONE),
        "the opaque region holds whatever its alpha says"
    );
    r.dev.flip(r.crtc(0), 2_000_016_000);
    r.poll(now_ns());
    let tests: Vec<_> = r
        .dev
        .commits
        .lock()
        .expect("lock")
        .iter()
        .filter(|(_, f)| f.test_only)
        .map(|(q, _)| q.get(35, P("pixel blend mode")))
        .collect();
    assert!(tests.contains(&Some(BLEND_NONE)), "{tests:?}");
    let plan = r
        .host
        .plan_planes(0, &[at(2, &glass, 10, false), at(3, &video, 700, true)]);
    assert_eq!(plan.overlays, vec![(2, 35), (3, 36)]);
    r.frame(0, 2, true, &full(), CursorUpdate::Unchanged);
    let (req, _) = r.dev.last_commit();
    assert_eq!(
        (
            req.get(35, P("pixel blend mode")),
            req.get(36, P("pixel blend mode"))
        ),
        (Some(BLEND_PREMULTIPLIED), Some(BLEND_NONE))
    );
}

#[test]
fn an_opaque_argb_window_stays_composed_where_no_plane_can_ignore_its_alpha() {
    use crate::kms::formats::{ARGB8888, XRGB8888};
    let mut r = rig_with(laptop_argb(false), DrmConfig::default(), |_| {});
    let (game, video) = (
        dmabuf(640, 360, ARGB8888, I915_Y_TILED),
        dmabuf(640, 360, XRGB8888, I915_Y_TILED),
    );
    fn at(buffer: u64, d: &lince_stage::surfaces::DmabufDesc) -> PlaneCandidate<'_> {
        PlaneCandidate {
            buffer,
            dmabuf: d,
            src: [0, 0, 640, 360],
            dst: [10, 100, 640, 360],
            opaque: true,
        }
    }
    assert_eq!(
        r.host.plan_planes(0, &[at(1, &game)]).overlays,
        vec![],
        "its alpha would blend: composed"
    );
    assert_eq!(
        r.host.plan_planes(0, &[at(2, &video)]).overlays,
        vec![(2, 35)],
        "no alpha to ignore"
    );
    r.frame(0, 1, true, &full(), CursorUpdate::Unchanged);
    assert_eq!(
        r.dev.last_commit().0.get(35, P("pixel blend mode")),
        None,
        "a plane without the property is not told one"
    );
}

#[test]
fn a_full_screen_opaque_argb_window_is_scanned_out_with_its_alpha_ignored() {
    use crate::kms::formats::ARGB8888;
    let mut r = rig_with(laptop_argb(false), DrmConfig::default(), |_| {});
    let b = dmabuf(1366, 768, ARGB8888, I915_Y_TILED);
    assert_eq!(r.host.plan_planes(0, &[full_screen(7, &b)]).direct, Some(7));
    assert!(r.host.present_direct(0, 1, CursorUpdate::Unchanged));
    let (req, _) = r.dev.last_commit();
    assert_eq!(
        req.get(r.primary(0), P("pixel blend mode")),
        Some(BLEND_NONE)
    );
    assert_eq!(
        r.host
            .plan_planes(
                0,
                &[PlaneCandidate {
                    opaque: false,
                    ..full_screen(8, &b)
                }]
            )
            .direct,
        None,
        "translucent: composed"
    );
}

#[test]
fn the_report_says_whether_the_gpu_floor_holds_on_the_card_it_drives_and_never_writes_it() {
    let Rig { mut host, .. } = rig();
    let (root, card) = crate::floor::fake_sysfs(
        "i915",
        &[
            ("gt_min_freq_mhz", "350"),
            ("gt_RP1_freq_mhz", "350"),
            ("gt_max_freq_mhz", "1300"),
        ],
    );
    host.sys = root.clone();
    let floor = lince_stage::host::Host::stats(&host)["gpu_floor"].clone();
    assert_eq!(
        (
            floor["card"].as_str(),
            floor["min_mhz"].as_u64(),
            floor["efficient_mhz"].as_u64(),
            floor["active"].as_bool()
        ),
        (Some("card1"), Some(350), Some(350), Some(true)),
        "the device node's card (226:1): {floor}"
    );
    std::fs::write(card.join("gt_min_freq_mhz"), "100").expect("the floor put back");
    assert_eq!(
        lince_stage::host::Host::stats(&host)["gpu_floor"]["active"],
        false
    );
    assert_eq!(
        std::fs::read_to_string(card.join("gt_min_freq_mhz")).expect("read"),
        "100",
        "read, never written"
    );
    host.sys = root.join("nowhere");
    assert!(
        lince_stage::host::Host::stats(&host)["gpu_floor"].is_null(),
        "no card: nothing reported"
    );
    let _ = std::fs::remove_dir_all(&root);
}
