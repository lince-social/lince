//! The sizes the Stage asks of programs, and layout transactions (C2 g; DS-91), on a Stage with no
//! GPU and no Compositor: the test's extension is a stand-in glue that records what the Stage asks
//! (`ProgramEv::Configure`) and plays the programs — a window's new tree at the size the program
//! "commits", then `Stage::window_configured`. Tiled programs asked once and every member taking
//! its slot together; a program that never answers, and one that answers with another size; a
//! window resized by the pointer; fullscreen by its flags; a window that goes while it is waited
//! for. The test also plays Content (commands).

use lince_scene::{Batch, BatchSink, Pid, PlacementValue, SceneOp};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::input::route::Target;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::shell::sizing::WindowStates;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PointerCtl, ProgramEv, ProgramInput, Stage};
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::screen::command;
use lince_wire::{ContentEnds, ItemId, Mods, ShellRequest, Txn, WindowId, button};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
const PIDS: [Pid; 2] = [Pid(0xB00), Pid(0xB01)];

struct ChanSink(mpsc::Sender<Batch>);

impl BatchSink for ChanSink {
    fn push(&mut self, batch: Batch) {
        let _ = self.0.send(batch);
    }
    fn pump(&mut self) -> bool {
        true
    }
}

type Call = Box<dyn FnOnce(&mut Stage<NullHost>) + Send>;

/// One size asked of a window's program.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Asked {
    window: WindowId,
    serial: u32,
    size: [f32; 2],
    states: WindowStates,
}

/// A stand-in glue: runs the test's calls on the Stage thread and keeps the sizes the Stage asks.
struct Glue {
    fd: OwnedFd,
    calls: Arc<Mutex<VecDeque<Call>>>,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl StageExtension<NullHost> for Glue {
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
    fn program_input(&mut self, _stage: &mut Stage<NullHost>, input: &[ProgramInput]) {
        let mut asked = self.asked.lock().expect("asked");
        for i in input {
            if let ProgramEv::Configure {
                serial,
                size,
                states,
                ..
            } = &i.ev
            {
                asked.push(Asked {
                    window: i.window,
                    serial: *serial,
                    size: *size,
                    states: *states,
                });
            }
        }
    }
}

struct Rig {
    stage: StageHandle,
    content: ContentEnds,
    calls: Arc<Mutex<VecDeque<Call>>>,
    asked: Arc<Mutex<Vec<Asked>>>,
    kick: OwnedFd,
    batches: mpsc::Receiver<Batch>,
    turn: u64,
    item: ItemId,
    windows: [WindowId; 2],
}

type Box2 = ([f64; 2], [f32; 2]);

impl Rig {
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

    fn command(&mut self, cmd: u32) {
        self.turn += 1;
        self.content.txn_tx.send(Box::new(Txn {
            turn: self.turn,
            shell: vec![ShellRequest::Command { command: cmd }],
            ..Default::default()
        }));
        self.content.txn_tx.flush();
    }

    fn barrier(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("the Stage answers");
    }

    /// The sizes asked since the last look, once there are at least `n`.
    fn asked(&mut self, what: &str, n: usize) -> Vec<Asked> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            {
                let mut a = self.asked.lock().expect("asked");
                if a.len() >= n {
                    return std::mem::take(&mut *a);
                }
            }
            assert!(
                Instant::now() < deadline,
                "{what}: {:?}",
                self.asked.lock().expect("asked")
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The sizes asked since the last look, once the newest satisfies `ok`.
    fn asked_until(&mut self, what: &str, ok: impl Fn(&Asked) -> bool) -> Vec<Asked> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            {
                let mut a = self.asked.lock().expect("asked");
                if a.last().is_some_and(&ok) {
                    return std::mem::take(&mut *a);
                }
            }
            assert!(
                Instant::now() < deadline,
                "{what}: {:?}",
                self.asked.lock().expect("asked")
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Nothing more was asked (after everything sent so far was handled).
    fn nothing_asked(&mut self, what: &str) {
        self.barrier();
        self.barrier();
        let a = self.asked.lock().expect("asked");
        assert!(a.is_empty(), "{what}: {a:?}");
    }

    fn item_box(&mut self, item: ItemId) -> Box2 {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE)
            .expect("reply")
            .expect("the item's box")
    }

    fn window_box(&mut self, window: WindowId) -> Box2 {
        self.call(move |s| {
            let row = s.window_row(window).expect("the window's row") as usize;
            let pl = &s.shell().placements;
            (
                [pl.resolved[row].pos[0], pl.resolved[row].pos[1]],
                [2.0 * pl.half_ext[row][0], 2.0 * pl.half_ext[row][1]],
            )
        })
    }

    fn wait_window(&mut self, window: WindowId, what: &str, want: Box2) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let b = self.window_box(window);
            if (b.0[0] - want.0[0]).abs() < 0.01
                && (b.0[1] - want.0[1]).abs() < 0.01
                && (b.1[0] - want.1[0]).abs() < 0.01
                && (b.1[1] - want.1[1]).abs() < 0.01
            {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {b:?}, want {want:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_item(&mut self, what: &str, want: Box2) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let b = self.item_box(self.item);
            if (b.0[0] - want.0[0]).abs() < 0.01
                && (b.0[1] - want.0[1]).abs() < 0.01
                && (b.1[0] - want.1[0]).abs() < 0.01
                && (b.1[1] - want.1[1]).abs() < 0.01
            {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {b:?}, want {want:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The program of `window` commits at `size` and the glue reports it answered ask `serial`.
    fn answer(&mut self, window: WindowId, serial: u32, size: [f32; 2]) {
        self.call(move |s| {
            s.set_window_tree(window, size, &[]);
            s.window_configured(window, serial);
        });
    }

    fn saved(&mut self) -> Vec<SceneOp> {
        self.barrier();
        self.batches.try_iter().flat_map(|b| b.ops).collect()
    }
}

/// The canvas (view 0, 800 × 480 at zoom 1 on the origin: device = world + (400, 240)): an element
/// N, 200 × 100 at (−300, 0), and two program windows, 300 × 200 each, W1 at (0, 0) and W2 at
/// (300, 0) — their programs "committed" those sizes. In scrolling columns each takes half the
/// width, in the order of their x: N at (−200, 0), W1 at (200, 0), W2 at (600, 0), 400 × 480 each.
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
    let asked: Arc<Mutex<Vec<Asked>>> = Arc::default();
    let glue = Glue {
        fd,
        calls: calls.clone(),
        asked: asked.clone(),
    };
    let (tx, batches) = mpsc::channel();
    let (stage, _grants, (item, windows)) =
        spawn_null_with(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let v = s.add_view(0, ws);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_workspace_pid(ws, Pid(0xC00));
            let item = s
                .add_item(
                    ws,
                    Pose::flat(-300.0, 0.0),
                    [100.0, 50.0, 0.0],
                    0xFF20_2020,
                    Authority::Authored,
                )
                .expect("item");
            let w1 = s
                .map_window(ws, Pose::flat(0.0, 0.0), [300.0, 200.0], &[])
                .expect("w1");
            let w2 = s
                .map_window(ws, Pose::flat(300.0, 0.0), [300.0, 200.0], &[])
                .expect("w2");
            for (w, p) in [w1, w2].into_iter().zip(PIDS) {
                s.set_window_pid(w, p);
            }
            s.set_batch_sink(Box::new(ChanSink(tx)));
            ((item, [w1, w2]), glue)
        })
        .expect("stage");
    let mut r = Rig {
        stage,
        content,
        calls,
        asked,
        kick,
        batches,
        turn: 0,
        item,
        windows,
    };
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    while r.content.ui_rx.recv().is_some() {}
    r
}

const SLOT: [f32; 2] = [400.0, 480.0];
const TILED: WindowStates = WindowStates {
    tiled: true,
    maximised: false,
    fullscreen: false,
    resizing: false,
};

#[test]
fn tiled_programs_are_asked_once_and_every_member_takes_its_slot_together() {
    let mut r = start();
    let [w1, w2] = r.windows;
    r.command(command::LAYOUT_COLUMNS);
    let asked = r.asked("both programs are asked", 2);
    assert_eq!(
        asked
            .iter()
            .map(|a| (a.window, a.size, a.states))
            .collect::<Vec<_>>(),
        vec![(w1, SLOT, TILED), (w2, SLOT, TILED)]
    );
    r.nothing_asked("asked once");
    assert_eq!(r.item_box(r.item), ([-300.0, 0.0], [200.0, 100.0]));
    assert_eq!(
        (r.window_box(w1), r.window_box(w2)),
        (([0.0, 0.0], [300.0, 200.0]), ([300.0, 0.0], [300.0, 200.0]))
    );
    r.answer(w1, asked[0].serial, SLOT);
    assert_eq!(
        r.window_box(w1),
        ([0.0, 0.0], [300.0, 200.0]),
        "as it was, until every member takes its slot"
    );
    assert_eq!(
        r.item_box(r.item),
        ([-300.0, 0.0], [200.0, 100.0]),
        "the element waits for W2's program too"
    );
    r.answer(w2, asked[1].serial, SLOT);
    assert_eq!(
        (r.item_box(r.item), r.window_box(w1), r.window_box(w2)),
        (
            ([-200.0, 0.0], SLOT),
            ([200.0, 0.0], SLOT),
            ([600.0, 0.0], SLOT)
        )
    );
    assert_eq!(
        r.call(|s| s.layout_transactions()),
        [1, 0],
        "one transaction, ended by its programs"
    );
    r.call(move |s| s.set_focus(Target::Program(w1), false));
    r.command(command::MOVE_LEFT);
    r.wait_window(w1, "W1 first", ([-200.0, 0.0], SLOT));
    r.wait_item("the element second", ([200.0, 0.0], SLOT));
    r.command(command::MOVE_RIGHT);
    r.wait_window(w1, "W1 second again", ([200.0, 0.0], SLOT));
    r.wait_item("the element first again", ([-200.0, 0.0], SLOT));
    r.nothing_asked("the same sizes are not asked twice");
    assert_eq!(
        r.call(|s| s.layout_transactions()),
        [1, 0],
        "and no transaction was needed"
    );
    r.command(command::COLUMN_WIDTH_NEXT);
    let asked = r.asked("W1's program is asked for the wider slot", 1);
    assert_eq!(
        (asked.len(), asked[0].window, asked[0].size, asked[0].states),
        (1, w1, [533.0, 480.0], TILED)
    );
    assert_eq!(
        r.window_box(w2),
        ([600.0, 0.0], SLOT),
        "W2 waits where it is"
    );
    r.answer(w1, asked[0].serial, [533.0, 480.0]);
    let w = 800.0f64 * 2.0 / 3.0;
    assert_eq!(
        r.window_box(w1),
        ([0.0 + 533.0 * 0.5, 0.0], [533.0, 480.0]),
        "from its slot's corner"
    );
    r.wait_window(w2, "W2 after the wider column", ([w + 200.0, 0.0], SLOT));
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_program_that_never_answers_holds_nobody_long_and_one_that_chooses_another_size_keeps_it() {
    let mut r = start();
    let [w1, w2] = r.windows;
    let t = Instant::now();
    r.command(command::LAYOUT_COLUMNS);
    let asked = r.asked("both programs are asked", 2);
    r.answer(w2, asked[1].serial, [396.0, 476.0]);
    assert_eq!(
        r.item_box(r.item),
        ([-300.0, 0.0], [200.0, 100.0]),
        "W1 is still awaited"
    );
    r.wait_item("the element in its slot", ([-200.0, 0.0], SLOT));
    assert!(
        t.elapsed() >= Duration::from_millis(140),
        "not before the programs' time was up: {:?}",
        t.elapsed()
    );
    assert_eq!(
        r.window_box(w1),
        ([0.0 + 150.0, -240.0 + 100.0], [300.0, 200.0])
    );
    assert_eq!(
        r.window_box(w2),
        ([400.0 + 198.0, -240.0 + 238.0], [396.0, 476.0])
    );
    assert_eq!(
        r.call(|s| s.layout_transactions()),
        [1, 1],
        "ended by its deadline"
    );
    r.answer(w1, asked[0].serial, SLOT);
    assert_eq!(r.window_box(w1), ([200.0, 0.0], SLOT));
    r.command(command::LAYOUT_ROW);
    let asked = r.asked("three in a row: both programs are asked", 2);
    let third = [(800.0f32 / 3.0).round(), 480.0];
    assert_eq!(
        asked.iter().map(|a| (a.window, a.size)).collect::<Vec<_>>(),
        vec![(w1, third), (w2, third)]
    );
    r.answer(w2, asked[1].serial, third);
    assert_eq!(r.item_box(r.item), ([-200.0, 0.0], SLOT), "W1 is awaited");
    r.call(move |s| s.unmap_window(w1));
    r.wait_item(
        "the element in its third of the row",
        ([-400.0 + 400.0 / 3.0, 0.0], [800.0 / 3.0, 480.0]),
    );
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_window_the_pointer_resizes_keeps_its_size_until_its_program_answers() {
    let mut r = start();
    let [w1, _] = r.windows;
    r.stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::SUPER),
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [548.0, 240.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 240.0],
        kind: PointerCtl::Motion,
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [648.0, 240.0],
        kind: PointerCtl::Motion,
    });
    let asked = r.asked_until("the program is asked while the edge moves", |a| {
        a.size == [400.0, 200.0]
    });
    assert!(asked.len() <= 2, "at most once a frame period: {asked:?}");
    let last = asked.last().expect("an ask");
    assert_eq!(
        (last.window, last.states),
        (
            w1,
            WindowStates {
                resizing: true,
                ..WindowStates::default()
            }
        )
    );
    assert_eq!(
        r.window_box(w1),
        ([0.0, 0.0], [300.0, 200.0]),
        "its committed size"
    );
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [648.0, 240.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    r.stage.send(StageCtl::Modifiers { mods: Mods(0) });
    let asked = r.asked_until("the program is asked at the release", |a| {
        !a.states.resizing
    });
    let last = *asked.last().expect("an ask");
    assert_eq!(
        (asked.len(), last.window, last.size, last.states),
        (1, w1, [400.0, 200.0], WindowStates::default())
    );
    let saved: Vec<(Pid, PlacementValue)> = r
        .saved()
        .into_iter()
        .filter_map(|op| {
            if let SceneOp::SetPlacement { pid, value } = op {
                Some((pid, value))
            } else {
                None
            }
        })
        .collect();
    assert!(
        saved.contains(&(PIDS[0], PlacementValue::Natural([400.0, 200.0]))),
        "{saved:?}"
    );
    assert!(saved.iter().any(|(p, v)| *p == PIDS[0] && matches!(v, PlacementValue::Pos(at) if at.to_units()[0] == 50.0 && at.to_units()[1] == 0.0)), "the centre it will have: {saved:?}");
    r.answer(w1, last.serial, [400.0, 200.0]);
    assert_eq!(r.window_box(w1), ([50.0, 0.0], [400.0, 200.0]));
    r.nothing_asked("nothing more to ask");
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_fullscreen_window_is_asked_for_the_output_and_told_so() {
    let mut r = start();
    let [w1, _] = r.windows;
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    r.barrier();
    r.command(command::TOGGLE_FULLSCREEN);
    let asked = r.asked("the program is asked for the output's size", 1);
    assert_eq!(
        (asked[0].window, asked[0].size, asked[0].states),
        (
            w1,
            [800.0, 480.0],
            WindowStates {
                fullscreen: true,
                ..WindowStates::default()
            }
        )
    );
    r.answer(w1, asked[0].serial, [800.0, 480.0]);
    assert_eq!(
        r.window_box(w1),
        ([400.0, 240.0], [800.0, 480.0]),
        "it fills the output"
    );
    r.command(command::TOGGLE_FULLSCREEN);
    let asked = r.asked("the program is asked for its own size", 1);
    assert_eq!(
        (asked[0].window, asked[0].size, asked[0].states),
        (w1, [300.0, 200.0], WindowStates::default())
    );
    r.answer(w1, asked[0].serial, [300.0, 200.0]);
    assert_eq!(
        r.window_box(w1),
        ([0.0, 0.0], [300.0, 200.0]),
        "where and as large as it was"
    );
    r.stage.stop().expect("clean stop");
}
