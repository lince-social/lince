//! Elements pinned to program windows (`ShellRequest::PinToWindow`, DS-74) on a Stage with no GPU.
//! The test plays Content (the requests) and the Program (an extension that runs Stage calls on the
//! Stage thread): an element placed against a window as the window shows — following it as the
//! canvas pans and zooms, as it resizes, as the user moves it and as it is pinned to the screen,
//! kept inside the output, hidden with it — and dropped when it unmaps, Content told as for a
//! closed popup; no pass runs for a pin while frames come that move no window.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::stage::{PointerCtl, Stage};
use lince_stage::surfaces::{StageExtension, SurfaceEvent, TreeSurface};
use lince_wire::screen::{ScreenPin, Visible};
use lince_wire::{ContentEnds, ItemId, Mods, ShellRequest, Txn, UiEvent, WindowId, button};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// The notice's row, the other card's and the window's: made in that order.
const NOTICE_ROW: u32 = 0;
const WINDOW_ROW: u32 = 2;
/// The screen layer the first pin makes on the output (the canvas is view 0).
const SCREEN_VIEW: u32 = 1;

type Call = Box<dyn FnOnce(&mut Stage<NullHost>) + Send>;

/// The Program's calls, run on the Stage thread in its dispatch step.
struct CallExt {
    fd: OwnedFd,
    calls: Arc<Mutex<VecDeque<Call>>>,
}

impl StageExtension<NullHost> for CallExt {
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        vec![self.fd.as_fd()]
    }

    fn dispatch(&mut self, stage: &mut Stage<NullHost>, _now: lince_stage::time::Ns) {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.fd, &mut buf);
        while let Some(f) = self.calls.lock().expect("calls").pop_front() {
            f(stage);
        }
    }

    fn surface_events(&mut self, _stage: &mut Stage<NullHost>, _events: &[SurfaceEvent]) {}
}

struct Rig {
    stage: StageHandle,
    content: ContentEnds,
    calls: Arc<Mutex<VecDeque<Call>>>,
    kick: OwnedFd,
    notice: ItemId,
    other: ItemId,
    window: WindowId,
    turn: u64,
    events: Vec<UiEvent>,
}

/// One canvas workspace on the 800 × 480 output, its camera at the origin at zoom 1; a notice of
/// 200 × 40 and another card of 100 × 50 on the canvas; a program window of 300 × 200 centred at
/// (100, 50) — on screen at (350, 190) to (650, 390).
fn start() -> Rig {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let fd = rustix::event::eventfd(
        0,
        rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
    )
    .expect("eventfd");
    let kick = fd.try_clone().expect("dup");
    let calls: Arc<Mutex<VecDeque<Call>>> = Arc::default();
    let ext = CallExt {
        fd,
        calls: calls.clone(),
    };
    let (mut stage, _grants, (notice, other)) =
        spawn_null_with(NullStageConfig::default(), ends, move |s| {
            let canvas = s.add_workspace();
            let v = s.add_view(0, canvas);
            s.set_camera(v, [0.0, 0.0], 1.0);
            let notice = s
                .add_item(
                    canvas,
                    Pose::flat(-300.0, 150.0),
                    [100.0, 20.0, 0.0],
                    0xFF20_2020,
                    Authority::Authored,
                )
                .expect("notice");
            let other = s
                .add_item(
                    canvas,
                    Pose::flat(-300.0, -150.0),
                    [50.0, 25.0, 0.0],
                    0xFF30_3030,
                    Authority::Authored,
                )
                .expect("other");
            ((notice, other), ext)
        })
        .expect("stage");
    let (tx, rx) = mpsc::channel();
    let tree = vec![TreeSurface {
        surface: 1,
        offset: [0.0, 0.0],
        size: [300.0, 200.0],
    }];
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(100.0, 50.0),
        size: [300.0, 200.0],
        tree,
        reply: tx,
    }));
    let window = rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    Rig {
        stage,
        content,
        calls,
        kick,
        notice,
        other,
        window,
        turn: 1,
        events: Vec::new(),
    }
}

impl Rig {
    /// A transaction of Content's.
    fn send(&mut self, f: impl FnOnce(&mut Txn)) {
        self.turn += 1;
        let mut txn = Box::new(Txn {
            turn: self.turn,
            ..Default::default()
        });
        f(&mut txn);
        self.content.txn_tx.send(txn);
        self.content.txn_tx.flush();
    }

    /// Pins the notice to the window, its top edge's centre 20 px above the window's.
    fn pin(&mut self) {
        let (item, window) = (self.notice, self.window);
        self.send(|t| {
            t.shell.push(ShellRequest::PinToWindow {
                item,
                window,
                anchor: [0.5, 0.0],
                offset: [0.0, -20.0],
            })
        });
    }

    /// Runs `f` on the Stage thread, as the Program's calls run, and returns what it gives.
    fn call<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut Stage<NullHost>) -> R + Send + 'static,
    ) -> R {
        let (tx, rx) = mpsc::channel();
        self.calls
            .lock()
            .expect("calls")
            .push_back(Box::new(move |s| {
                let _ = tx.send(f(s));
            }));
        rustix::io::write(&self.kick, &1u64.to_ne_bytes()).expect("kick");
        rx.recv_timeout(PATIENCE).expect("the Stage ran the call")
    }

    fn item_box(&mut self, item: ItemId) -> Option<([f64; 2], [f32; 2])> {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE).expect("reply")
    }

    /// Waits until the notice's centre is `centre` (screen logical px) at its own size.
    fn wait_notice(&mut self, centre: [f64; 2], what: &str) {
        let deadline = Instant::now() + PATIENCE;
        let mut last = None;
        while Instant::now() < deadline {
            last = self.item_box(self.notice);
            if last == Some((centre, [200.0, 40.0])) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("timed out: {what}: the notice is at {last:?}, not {centre:?}");
    }

    /// The rows the screen layer draws, bottom to top, after a frame composed for this call.
    fn screen_rows(&mut self) -> Vec<u32> {
        let frames = self.frames();
        self.stage.send(StageCtl::Redraw { output: 0 });
        self.wait_frames(frames + 1);
        self.stage
            .probe(SCREEN_VIEW)
            .map(|p| p.visible.iter().map(|v| v.0).collect())
            .unwrap_or_default()
    }

    fn frames(&self) -> u64 {
        self.stage.status.frames[0].load(Ordering::Relaxed)
    }

    fn wait_frames(&self, n: u64) {
        assert!(
            self.stage
                .wait_until(PATIENCE, |s| s.frames[0].load(Ordering::Relaxed) >= n),
            "a frame composed"
        );
    }

    /// Waits until the Stage handled everything sent before (its control ring is handled in
    /// order, and a turn applies the transactions it has).
    fn barrier(&mut self) {
        let applied = |s: &mut Stage<NullHost>| s.counters().txns_applied;
        let want = self.turn;
        let deadline = Instant::now() + PATIENCE;
        while self.call(applied) < want - 1 {
            assert!(Instant::now() < deadline, "the transactions were applied");
            std::thread::sleep(Duration::from_millis(2));
        }
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("the Stage answers");
    }

    /// Passes the Stage made placing the elements pinned to windows.
    fn passes(&mut self) -> u64 {
        self.call(|s| s.counters().window_pin_passes)
    }

    /// Everything Content heard so far, kept.
    fn heard(&mut self) -> &[UiEvent] {
        while let Some(e) = self.content.ui_rx.recv() {
            self.events.push(e);
        }
        &self.events
    }

    fn wait_heard(&mut self, what: &str, f: impl Fn(&UiEvent) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while Instant::now() < deadline {
            if self.heard().iter().any(&f) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("timed out: {what}");
    }

    fn camera(&mut self, centre: [f64; 2], zoom: f64) {
        self.stage.send(StageCtl::Camera {
            view: 0,
            centre,
            zoom,
        });
    }
}

#[test]
fn an_element_pinned_to_a_window_follows_it_on_screen_and_stays_inside_the_output() {
    let mut r = start();
    r.pin();
    r.wait_notice([500.0, 190.0], "pinned");
    assert!(
        r.screen_rows().contains(&NOTICE_ROW),
        "drawn in the screen layer"
    );
    r.camera([100.0, 0.0], 1.0);
    r.wait_notice([400.0, 190.0], "panned");
    r.camera([0.0, 0.0], 2.0);
    r.wait_notice(
        [600.0, 140.0],
        "zoomed: the window from (300, 140), 600 × 400",
    );
    r.camera([0.0, 300.0], 1.0);
    r.wait_notice([500.0, 20.0], "kept below the output's top");
    r.camera([-400.0, 0.0], 1.0);
    r.wait_notice([700.0, 190.0], "kept left of the output's right edge");
    r.camera([0.0, 0.0], 1.0);
    r.wait_notice([500.0, 190.0], "back");
    let tree = vec![TreeSurface {
        surface: 1,
        offset: [0.0, 0.0],
        size: [300.0, 300.0],
    }];
    r.stage.send(StageCtl::Surface(SurfaceCtl::SetWindowTree {
        window: r.window,
        size: [300.0, 300.0],
        tree,
    }));
    r.wait_notice([500.0, 140.0], "resized");
    r.stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::SUPER),
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [500.0, 300.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [530.0, 320.0],
        kind: PointerCtl::Motion,
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [560.0, 340.0],
        kind: PointerCtl::Motion,
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [560.0, 340.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    r.stage.send(StageCtl::Modifiers { mods: Mods(0) });
    r.wait_notice([560.0, 180.0], "the window moved");
    let window = r.window;
    r.call(move |s| s.set_window_pin(window, Some(ScreenPin::at([20.0, 30.0]))));
    r.wait_notice(
        [170.0, 30.0],
        "the window pinned to the screen (the notice kept below the top)",
    );
    let rows = r.screen_rows();
    let at = |row: u32| rows.iter().position(|&x| x == row);
    assert!(
        at(NOTICE_ROW) > at(WINDOW_ROW) && at(WINDOW_ROW).is_some(),
        "the notice above its window in the screen layer: {rows:?}"
    );
    r.call(move |s| s.set_window_pin(window, None));
    r.camera([100.0, 0.0], 1.0);
    r.wait_notice(
        [100.0, 30.0],
        "back on the canvas, panned (kept right of the output's left edge)",
    );
    let report = r.stage.stop().expect("report");
    assert_eq!(report.counters.requests_ignored, 0);
}

#[test]
fn an_element_pinned_to_a_window_hides_with_it_and_goes_when_it_unmaps() {
    let mut r = start();
    r.pin();
    r.wait_notice([500.0, 190.0], "pinned");
    assert!(r.screen_rows().contains(&NOTICE_ROW));
    let window = r.window;
    let set_window = move |shown: bool| {
        move |s: &mut Stage<NullHost>| {
            let row = s.window_row(window).expect("the window's row");
            s.set_row_visible(row, Visible::Shown(shown));
        }
    };
    r.call(set_window(false));
    let deadline = Instant::now() + PATIENCE;
    while r.screen_rows().contains(&NOTICE_ROW) {
        assert!(Instant::now() < deadline, "the notice hid with its window");
    }
    let notice = r.notice;
    r.send(|t| {
        t.shell.push(ShellRequest::Visible {
            item: notice,
            visible: Visible::Shown(true),
        })
    });
    r.barrier();
    assert!(
        !r.screen_rows().contains(&NOTICE_ROW),
        "shown by Content, still hidden with its window"
    );
    r.camera([100.0, 0.0], 1.0);
    r.call(set_window(true));
    r.wait_notice([400.0, 190.0], "shown again, against the panned window");
    let deadline = Instant::now() + PATIENCE;
    while !r.screen_rows().contains(&NOTICE_ROW) {
        assert!(
            Instant::now() < deadline,
            "the notice shows with its window"
        );
    }
    r.stage
        .send(StageCtl::Surface(SurfaceCtl::UnmapWindow { window }));
    r.wait_heard(
        "the notice dismissed",
        |e| matches!(e, UiEvent::PopupDismissed { popup } if *popup == notice),
    );
    assert!(
        !r.screen_rows().contains(&NOTICE_ROW),
        "hidden with its pin gone"
    );
    let before = r.item_box(notice);
    r.camera([0.0, 0.0], 1.0);
    r.barrier();
    let _ = r.screen_rows();
    assert_eq!(r.item_box(notice), before, "no pin moves it");
    r.events.clear();
    r.pin();
    r.wait_heard(
        "a pin to an unmapped window dismissed",
        |e| matches!(e, UiEvent::PopupDismissed { popup } if *popup == notice),
    );
    assert!(!r.screen_rows().contains(&NOTICE_ROW));
}

#[test]
fn no_pass_runs_for_a_pin_whose_window_stays_still() {
    let mut r = start();
    r.pin();
    r.wait_notice([500.0, 190.0], "pinned");
    assert!(
        r.stage.settle(Duration::from_millis(30), PATIENCE),
        "at rest"
    );
    let at_rest = r.passes();
    let (mut frames, other) = (r.frames(), r.other);
    for k in 0..20 {
        r.stage.send(StageCtl::Redraw { output: 0 });
        r.stage.send(StageCtl::Move {
            item: other,
            x: -300.0 + f64::from(k),
            y: -150.0,
        });
        r.wait_frames(frames + 1);
        frames = r.frames();
    }
    r.barrier();
    assert_eq!(
        r.passes(),
        at_rest,
        "no pass for frames that move no pinned window"
    );
    for k in 1..=5 {
        r.camera([20.0 * f64::from(k), 0.0], 1.0);
        r.wait_notice([500.0 - 20.0 * f64::from(k), 190.0], "panned");
    }
    let panned = r.passes();
    assert!(
        panned > at_rest && panned <= at_rest + 5,
        "a pass per pan step at most: {at_rest} then {panned}"
    );
    let report = r.stage.stop().expect("report");
    assert_eq!(report.counters.requests_ignored, 0);
}
