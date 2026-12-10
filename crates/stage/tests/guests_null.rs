//! Remote call guests' grants on a Stage with no GPU (stage 026; R0284, H9): media and input
//! are granted per program window, separately, and never by sharing alone.
//!
//! - with no grant, nothing is published and a guest's events are refused and counted;
//! - a media grant publishes that window's pictures only, from the Stage's own capture, and does
//!   not make the window capturable by capture clients (the local grant stays apart);
//! - an input grant applies one guest's events to that window only, while it holds the host's
//!   focus and the host is not using its own input; they never move the focus;
//! - revoking media stops the pictures at once, revoking input refuses later events, and the
//!   host's own input keeps working;
//! - the session lock withdraws both, and nothing is granted again by itself.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::guests::{
    GUEST_FRAME, GuestCounts, GuestError, GuestEvent, GuestFeed, GuestRefusal, GuestShare,
    HOST_WINS, MAX_RATE_HZ, Withdrawal,
};
use lince_stage::stage::proto::{GuestCtl, StageCtl, SurfaceCtl};
use lince_stage::stage::{PointerCtl, ProgramEv};
use lince_stage::surfaces::{
    Attach, CaptureDst, CaptureEvent, CaptureFailure, CaptureTarget, Commit, ShmDesc, TreeSurface,
    drm_format,
};
use lince_wire::{Mods, WindowId, button};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use xkbcommon::xkb;

/// The ceiling of every wait on a condition; a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);
/// The root surfaces of the two windows.
const ROOT_A: u64 = 4;
const ROOT_B: u64 = 5;
/// Window A: 100 × 100 centred at world (300, 0), device (650, 190)–(750, 290). Window B:
/// 200 × 50 centred at world (-250, 0), device (50, 215)–(250, 265).
const AT_A: [f64; 2] = [700.0, 240.0];
const AT_B: [f64; 2] = [150.0, 240.0];
const KEY_A: u32 = 30;
const GUEST: &str = "organ:person:device-1";
const OTHER: &str = "organ:person-2:device-2";

fn us_keymap() -> String {
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    xkb::Keymap::new_from_names(
        &ctx,
        "evdev",
        "pc105",
        "us",
        "",
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .expect("the us keymap")
    .get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
}

fn map(stage: &mut StageHandle, root: u64, x: f64, size: [f32; 2]) -> WindowId {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(x, 0.0),
        size,
        tree: vec![TreeSurface {
            surface: root,
            offset: [0.0, 0.0],
            size,
        }],
        reply: tx,
    }));
    rx.recv_timeout(PATIENCE).expect("reply").expect("window")
}

/// An item at the origin and the two windows, the US keymap.
fn start() -> (StageHandle, WindowId, WindowId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (mut stage, _grants, ()) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [40.0, 20.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("item");
    })
    .expect("stage");
    let a = map(&mut stage, ROOT_A, 300.0, [100.0, 100.0]);
    let b = map(&mut stage, ROOT_B, -250.0, [200.0, 50.0]);
    stage.send(StageCtl::Keymap { text: us_keymap() });
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    (stage, a, b)
}

fn wait(stage: &mut StageHandle, what: &str, mut pred: impl FnMut(&mut StageHandle) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if pred(stage) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out: {what}");
}

fn probe(stage: &mut StageHandle) -> (Vec<GuestShare>, GuestCounts) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Guest(GuestCtl::Probe { reply: tx }));
    rx.recv_timeout(PATIENCE).expect("probe")
}

fn share(stage: &mut StageHandle, window: WindowId, feed: &GuestFeed) -> Result<u32, GuestError> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Guest(GuestCtl::Media {
        window,
        grant: Some((feed.clone(), 30, 3_600_000_000_000)),
        reply: Some(tx),
    }));
    rx.recv_timeout(PATIENCE).expect("reply")
}

fn unshare(stage: &mut StageHandle, window: WindowId) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Guest(GuestCtl::Media {
        window,
        grant: None,
        reply: Some(tx),
    }));
    rx.recv_timeout(PATIENCE).expect("reply").expect("revoked");
}

fn input(
    stage: &mut StageHandle,
    window: WindowId,
    guest: &str,
    granted: bool,
) -> Result<(), GuestError> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Guest(GuestCtl::Input {
        window,
        guest: guest.into(),
        granted,
        reply: Some(tx),
    }));
    rx.recv_timeout(PATIENCE).expect("reply")
}

fn event(
    stage: &mut StageHandle,
    window: WindowId,
    guest: &str,
    ev: GuestEvent,
) -> Result<(), GuestRefusal> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Guest(GuestCtl::Event {
        window,
        guest: guest.into(),
        ev,
        reply: Some(tx),
    }));
    rx.recv_timeout(PATIENCE).expect("reply")
}

fn key(keysym: u32, mods: u32, pressed: bool) -> GuestEvent {
    GuestEvent::Key {
        keysym,
        mods: Mods(mods),
        pressed,
    }
}

/// The program input window `window` got, then forgotten.
fn take_input(stage: &StageHandle, window: WindowId) -> Vec<ProgramEv> {
    let mut p = stage.status.program_input.lock().expect("input");
    let got = p
        .iter()
        .filter(|i| i.window == window)
        .map(|i| i.ev.clone())
        .collect();
    p.retain(|i| i.window != window);
    got
}

/// The program input window `window` got, once `done` holds for it.
fn input_when(
    stage: &StageHandle,
    window: WindowId,
    done: impl Fn(&[ProgramEv]) -> bool,
) -> Vec<ProgramEv> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let got: Vec<ProgramEv> = stage
            .status
            .program_input
            .lock()
            .expect("input")
            .iter()
            .filter(|i| i.window == window)
            .map(|i| i.ev.clone())
            .collect();
        if done(&got) {
            return got;
        }
        assert!(Instant::now() < deadline, "timed out with {got:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn click(stage: &mut StageHandle, pos: [f64; 2]) {
    for kind in [
        PointerCtl::Press {
            button: button::LEFT,
        },
        PointerCtl::Release {
            button: button::LEFT,
        },
    ] {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind,
        });
    }
}

/// The host clicks window `window` at `pos`, which takes the keyboard focus; then the host's
/// own input is older than [`HOST_WINS`].
fn focus(stage: &mut StageHandle, window: WindowId, pos: [f64; 2]) {
    take_input(stage, window);
    click(stage, pos);
    input_when(stage, window, |evs| {
        evs.iter()
            .any(|e| matches!(e, ProgramEv::Focus { gained: true, .. }))
    });
    std::thread::sleep(Duration::from_nanos(HOST_WINS) + Duration::from_millis(150));
    take_input(stage, window);
}

/// Commits a fresh buffer to `root` (a change of its window), as large as window A.
fn commit(stage: &mut StageHandle, root: u64, buffer: u64, serial: u32) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::ImportShm {
        buffer,
        desc: ShmDesc {
            width: 100,
            height: 100,
            stride: 400,
            fourcc: drm_format::ARGB8888,
            bytes_per_pixel: 4,
            copy: Arc::new(|_, _, _| true),
        },
        reply: Some(tx),
    }));
    rx.recv_timeout(PATIENCE).expect("reply").expect("imported");
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: root,
        commit: Commit {
            serial,
            attach: Attach::Buffer(buffer),
            ..Default::default()
        },
    }));
}

fn capture_events(stage: &StageHandle) -> Vec<CaptureEvent> {
    stage.status.capture_events.lock().expect("events").clone()
}

#[test]
fn without_grants_nothing_is_published_and_guest_input_is_refused() {
    let (mut stage, a, b) = start();
    let feed = GuestFeed::new();
    let at = GuestEvent::Motion { at: [0.5, 0.5] };
    assert_eq!(
        event(&mut stage, a, GUEST, at),
        Err(GuestRefusal::NotShared)
    );
    assert_eq!(
        input(&mut stage, a, GUEST, true),
        Err(GuestError::NotShared),
        "input needs the window's media grant"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(feed.frames(), 0);
    assert!(!feed.live());
    assert_eq!(
        share(&mut stage, a, &feed),
        Ok(MAX_RATE_HZ),
        "the admitted rate"
    );
    assert_eq!(
        event(&mut stage, a, GUEST, at),
        Err(GuestRefusal::NotGranted),
        "sharing pictures grants no input"
    );
    assert_eq!(
        event(&mut stage, b, GUEST, at),
        Err(GuestRefusal::NotShared)
    );
    let (shares, counts) = probe(&mut stage);
    assert_eq!(shares.len(), 1);
    assert_eq!(counts.not_shared, 2);
    assert_eq!(counts.not_granted, 1);
    assert_eq!(counts.applied, 0);
    assert!(take_input(&stage, a).is_empty() && take_input(&stage, b).is_empty());
    assert_eq!(
        share(&mut stage, 999, &GuestFeed::new()),
        Err(GuestError::NoWindow)
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_media_grant_publishes_that_window_only_and_never_to_capture_clients() {
    let (mut stage, a, _b) = start();
    let feed = GuestFeed::new();
    share(&mut stage, a, &feed).expect("shared");
    wait(&mut stage, "the first picture", |_| feed.frames() >= 1);
    commit(&mut stage, ROOT_A, 50, 1);
    wait(&mut stage, "a picture after the window changed", |_| {
        feed.frames() >= 2
    });
    let (shares, counts) = probe(&mut stage);
    assert_eq!(shares.len(), 1);
    assert_eq!(shares[0].window, a);
    assert_eq!(
        shares[0].size,
        [100, 100],
        "window A's picture, not B's 200 × 50"
    );
    assert!(shares[0].guests.is_empty());
    assert!(counts.frames >= 2);
    assert!(
        capture_events(&stage).iter().all(|e| {
            let (CaptureEvent::Done { frame, .. } | CaptureEvent::Failed { frame, .. }) = e;
            frame & GUEST_FRAME == 0
        }),
        "the guests' frames are the Stage's own, never the glue's"
    );
    let frame = 7;
    stage.send(StageCtl::Surface(SurfaceCtl::Capture {
        frame,
        session: 70,
        target: CaptureTarget::Window { root: ROOT_A },
        dst: CaptureDst::Shm {
            width: 100,
            height: 100,
            stride: 400,
            fourcc: drm_format::XRGB8888,
            write: Arc::new(|_, _, _| true),
        },
        damage: Vec::new(),
        immediate: true,
    }));
    wait(&mut stage, "the capture client's answer", |s| {
        capture_events(s).contains(&CaptureEvent::Failed {
            frame,
            reason: CaptureFailure::Stopped,
        })
    });
    stage.send(StageCtl::Surface(SurfaceCtl::AllowWindowCapture {
        window: a,
        allowed: true,
    }));
    stage.send(StageCtl::Surface(SurfaceCtl::AllowWindowCapture {
        window: a,
        allowed: false,
    }));
    let before = feed.frames();
    commit(&mut stage, ROOT_A, 51, 2);
    wait(
        &mut stage,
        "pictures go on after the local grant changed",
        |_| feed.frames() > before,
    );
    commit(&mut stage, ROOT_B, 52, 1);
    let (shares, _) = probe(&mut stage);
    assert_eq!(
        shares.iter().map(|s| s.window).collect::<Vec<_>>(),
        vec![a],
        "B is never published"
    );
    assert!(feed.live());
    stage.stop().expect("clean stop");
}

#[test]
fn an_input_grant_applies_a_guests_events_to_that_window_only() {
    let (mut stage, a, b) = start();
    let feed = GuestFeed::new();
    share(&mut stage, a, &feed).expect("shared");
    input(&mut stage, a, GUEST, true).expect("granted");
    focus(&mut stage, a, AT_A);
    let point = [0.25, 0.75];
    assert_eq!(
        event(&mut stage, a, GUEST, GuestEvent::Motion { at: point }),
        Ok(())
    );
    for pressed in [true, false] {
        assert_eq!(
            event(
                &mut stage,
                a,
                GUEST,
                GuestEvent::Button {
                    at: point,
                    button: button::LEFT,
                    pressed,
                },
            ),
            Ok(())
        );
    }
    assert_eq!(event(&mut stage, a, GUEST, key(0x61, 0, true)), Ok(()));
    assert_eq!(event(&mut stage, a, GUEST, key(0x61, 0, false)), Ok(()));
    assert_eq!(event(&mut stage, a, GUEST, key(0x41, 0, true)), Ok(()));
    assert_eq!(
        event(&mut stage, a, OTHER, GuestEvent::Motion { at: point }),
        Err(GuestRefusal::NotGranted),
        "a grant is for one guest"
    );
    assert_eq!(
        event(&mut stage, b, GUEST, GuestEvent::Motion { at: point }),
        Err(GuestRefusal::NotShared)
    );
    assert_eq!(
        event(&mut stage, a, GUEST, GuestEvent::Motion { at: [1.5, 0.0] }),
        Err(GuestRefusal::Invalid)
    );
    let got = input_when(&stage, a, |evs| {
        evs.iter()
            .filter(|e| matches!(e, ProgramEv::Key { .. }))
            .count()
            >= 3
    });
    assert!(
        got.iter()
            .any(|e| matches!(e, ProgramEv::Motion { local, .. } if *local == [25.0, 75.0])),
        "a fraction of the picture is a point of the window: {got:?}"
    );
    let buttons: Vec<bool> = got
        .iter()
        .filter_map(|e| match e {
            ProgramEv::Button {
                button: button::LEFT,
                pressed,
                local,
                ..
            } if *local == [25.0, 75.0] => Some(*pressed),
            _ => None,
        })
        .collect();
    assert_eq!(buttons, vec![true, false]);
    let keys: Vec<(u32, bool, u32)> = got
        .iter()
        .filter_map(|e| match e {
            ProgramEv::Key {
                code,
                pressed,
                masks,
                ..
            } => Some((*code, *pressed, masks[0])),
            _ => None,
        })
        .collect();
    assert_eq!(keys.len(), 3, "{keys:?}");
    assert_eq!((keys[0].0, keys[0].1, keys[0].2), (KEY_A, true, 0));
    assert_eq!((keys[1].0, keys[1].1), (KEY_A, false));
    assert_eq!((keys[2].0, keys[2].1), (KEY_A, true));
    assert_ne!(keys[2].2, 0, "an upper case letter comes with Shift");
    assert!(
        !got.iter().any(|e| matches!(e, ProgramEv::Focus { .. })),
        "a guest never moves the focus"
    );
    assert!(take_input(&stage, b).iter().all(|e| !matches!(
        e,
        ProgramEv::Motion { .. } | ProgramEv::Button { .. } | ProgramEv::Key { .. }
    )));
    focus(&mut stage, b, AT_B);
    assert_eq!(
        event(&mut stage, a, GUEST, GuestEvent::Motion { at: point }),
        Err(GuestRefusal::NotFocused),
        "only while the window holds the host's focus"
    );
    let (_, counts) = probe(&mut stage);
    assert_eq!(counts.applied, 6);
    assert_eq!(counts.not_focused, 1);
    assert!(
        !take_input(&stage, a)
            .iter()
            .any(|e| matches!(e, ProgramEv::Focus { gained: true, .. })),
        "the focus stays where the host put it"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn the_hosts_own_input_wins_over_a_guests_for_a_moment() {
    let (mut stage, a, _b) = start();
    share(&mut stage, a, &GuestFeed::new()).expect("shared");
    input(&mut stage, a, GUEST, true).expect("granted");
    focus(&mut stage, a, AT_A);
    stage.send(StageCtl::RawKey {
        code: KEY_A,
        pressed: true,
        t_dev: lince_wire::now_ns(),
    });
    stage.send(StageCtl::RawKey {
        code: KEY_A,
        pressed: false,
        t_dev: lince_wire::now_ns(),
    });
    let at = GuestEvent::Motion { at: [0.5, 0.5] };
    assert_eq!(
        event(&mut stage, a, GUEST, at),
        Err(GuestRefusal::HostActive)
    );
    std::thread::sleep(Duration::from_nanos(HOST_WINS) + Duration::from_millis(150));
    assert_eq!(event(&mut stage, a, GUEST, at), Ok(()));
    stage.stop().expect("clean stop");
}

#[test]
fn revoking_media_stops_pictures_and_revoking_input_refuses_later_events_while_the_host_works() {
    let (mut stage, a, _b) = start();
    let feed = GuestFeed::new();
    share(&mut stage, a, &feed).expect("shared");
    input(&mut stage, a, GUEST, true).expect("granted");
    wait(&mut stage, "the first picture", |_| feed.frames() >= 1);
    focus(&mut stage, a, AT_A);
    assert_eq!(event(&mut stage, a, GUEST, key(0x61, 0, true)), Ok(()));
    input_when(&stage, a, |evs| {
        evs.iter()
            .any(|e| matches!(e, ProgramEv::Key { pressed: true, .. }))
    });
    input(&mut stage, a, GUEST, false).expect("revoked");
    let got = input_when(&stage, a, |evs| {
        evs.iter().any(|e| {
            matches!(
                e,
                ProgramEv::Key {
                    code: KEY_A,
                    pressed: false,
                    ..
                }
            )
        })
    });
    assert!(!got.is_empty(), "what the guest held is released");
    take_input(&stage, a);
    assert_eq!(
        event(&mut stage, a, GUEST, key(0x62, 0, true)),
        Err(GuestRefusal::NotGranted)
    );
    stage.send(StageCtl::RawKey {
        code: KEY_A,
        pressed: true,
        t_dev: lince_wire::now_ns(),
    });
    stage.send(StageCtl::RawKey {
        code: KEY_A,
        pressed: false,
        t_dev: lince_wire::now_ns(),
    });
    input_when(&stage, a, |evs| {
        evs.iter()
            .filter(|e| matches!(e, ProgramEv::Key { code: KEY_A, .. }))
            .count()
            == 2
    });
    assert!(feed.live(), "revoking input leaves the pictures");
    unshare(&mut stage, a);
    assert!(!feed.live(), "the feed stops before the revoke answers");
    assert_eq!(feed.take(), None);
    let frames = feed.frames();
    commit(&mut stage, ROOT_A, 60, 1);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(feed.frames(), frames, "no picture after the revoke");
    assert_eq!(
        event(&mut stage, a, GUEST, key(0x62, 0, true)),
        Err(GuestRefusal::NotShared)
    );
    let (shares, counts) = probe(&mut stage);
    assert!(shares.is_empty());
    assert_eq!(counts.last_withdrawal, Some(Withdrawal::Revoked));
    take_input(&stage, a);
    click(&mut stage, AT_A);
    stage.send(StageCtl::RawKey {
        code: KEY_A,
        pressed: true,
        t_dev: lince_wire::now_ns(),
    });
    input_when(&stage, a, |evs| {
        evs.iter().any(|e| matches!(e, ProgramEv::Button { .. }))
            && evs.iter().any(|e| {
                matches!(
                    e,
                    ProgramEv::Key {
                        code: KEY_A,
                        pressed: true,
                        ..
                    }
                )
            })
    });
    stage.stop().expect("clean stop");
}

#[test]
fn the_session_lock_withdraws_both_grants_and_nothing_comes_back_by_itself() {
    let (mut stage, a, _b) = start();
    let feed = GuestFeed::new();
    share(&mut stage, a, &feed).expect("shared");
    input(&mut stage, a, GUEST, true).expect("granted");
    wait(&mut stage, "the first picture", |_| feed.frames() >= 1);
    stage.send(StageCtl::Guest(GuestCtl::Withdraw {
        why: Withdrawal::SessionLocked,
    }));
    let (shares, counts) = probe(&mut stage);
    assert!(shares.is_empty());
    assert!(!feed.live());
    assert_eq!(counts.last_withdrawal, Some(Withdrawal::SessionLocked));
    assert_eq!(
        event(&mut stage, a, GUEST, GuestEvent::Motion { at: [0.5, 0.5] }),
        Err(GuestRefusal::NotShared)
    );
    let frames = feed.frames();
    commit(&mut stage, ROOT_A, 70, 1);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(feed.frames(), frames);
    assert!(probe(&mut stage).0.is_empty(), "nothing granted again");
    assert_eq!(
        input(&mut stage, a, GUEST, true),
        Err(GuestError::NotShared),
        "input needs a new media grant"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_window_that_unmaps_ends_its_grants() {
    let (mut stage, a, _b) = start();
    let feed = GuestFeed::new();
    share(&mut stage, a, &feed).expect("shared");
    input(&mut stage, a, GUEST, true).expect("granted");
    assert_eq!(
        input(&mut stage, a, "", true),
        Err(GuestError::InvalidGuest)
    );
    stage.send(StageCtl::Surface(SurfaceCtl::UnmapWindow { window: a }));
    let (shares, counts) = probe(&mut stage);
    assert!(shares.is_empty());
    assert!(!feed.live());
    assert_eq!(counts.last_withdrawal, Some(Withdrawal::WindowGone));
    stage.stop().expect("clean stop");
}
