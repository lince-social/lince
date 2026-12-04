//! Undo and redo, the Stage's side (DS-84), on a Stage with no GPU: the request queued only after
//! a move in progress has saved its batch, the replay of an undo's operations by persistent id,
//! and removals that save nothing. The test plays Content (input, transactions) and the Program
//! (an extension that takes the requests and replays operations on the Stage thread).

use lince_scene::{
    Batch, BatchSink, Content, NewPlacement, Pid, Pin, Placement, PlacementFlags, PlacementValue,
    SceneOp, Visibility, WorldPos, ZAt,
};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::shell::undo::{ReplaySkip, Replayed, UndoRequest};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::Stage;
use lince_stage::stage::proto::StageCtl;
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::screen::command;
use lince_wire::{
    Arrangement, ContentEnds, ItemId, NO_GROUP, ShellRequest, SpawnMode, SpawnRow, Txn, UiEvent,
    button,
};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

const WS: Pid = Pid(0xC00);
const WS2: Pid = Pid(0xC01);
const PA: Pid = Pid(0xA00);
const PB: Pid = Pid(0xB00);
const PO: Pid = Pid(0xD00);

/// evdev codes, through the Stage's keymap.
const KEY_LEFTCTRL: u32 = 29;
const KEY_LEFTSHIFT: u32 = 42;
const KEY_Z: u32 = 44;
const KEY_Y: u32 = 21;

/// A sink the test reads: batches cross back on a channel.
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
    batches: mpsc::Receiver<Batch>,
    turn: u64,
    items: [ItemId; 3],
    spaces: [u8; 2],
}

impl Rig {
    /// Runs `f` on the Stage thread, as the Program's extension does, and returns its answer.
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

    fn replay(&mut self, ops: Vec<SceneOp>) -> Replayed {
        self.call(move |s| s.replay(&ops))
    }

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

    fn pointer(&mut self, pos: [f64; 2], kind: PointerCtl) {
        self.stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind,
        });
    }

    fn raw_key(&mut self, code: u32, pressed: bool) {
        self.stage.send(StageCtl::RawKey {
            code,
            pressed,
            t_dev: lince_wire::now_ns(),
        });
    }

    /// A chord through the keymap: the modifiers held, the key pressed and released.
    fn chord(&mut self, mods: &[u32], key: u32) {
        for &m in mods {
            self.raw_key(m, true);
        }
        self.raw_key(key, true);
        self.raw_key(key, false);
        for &m in mods.iter().rev() {
            self.raw_key(m, false);
        }
    }

    /// Box of `item` (centre, size), world units.
    fn item_box(&mut self, item: ItemId) -> Option<([f64; 2], [f32; 2])> {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE).expect("reply")
    }

    fn wait_box(&mut self, item: ItemId, what: &str, ok: impl Fn(([f64; 2], [f32; 2])) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let b = self.item_box(item);
            if b.is_some_and(&ok) {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {b:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Once the Stage answers a probe sent now, everything sent before it was handled.
    fn barrier(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("the Stage answers");
    }

    /// The Program's poll, until it finds requests.
    fn take_requests(&mut self) -> Vec<UndoRequest> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let r = self.call(|s| s.take_undo_requests());
            if !r.is_empty() {
                return r;
            }
            assert!(Instant::now() < deadline, "an undo request was queued");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The batches saved so far.
    fn saved(&mut self) -> Vec<Batch> {
        self.barrier();
        self.batches.try_iter().collect()
    }

    fn drain(&mut self) -> Vec<UiEvent> {
        let mut out = Vec::new();
        while let Some(e) = self.content.ui_rx.recv() {
            out.push(e);
        }
        out
    }

    /// The rows view `view` shows, after a frame composed for this call.
    fn shown(&mut self, view: u32) -> Vec<u32> {
        self.stage.send(StageCtl::Redraw { output: 0 });
        self.stage
            .probe(view)
            .map(|p| p.visible.iter().map(|v| v.0).collect())
            .unwrap_or_default()
    }

    fn wait_shown(&mut self, view: u32, what: &str, ok: impl Fn(&[u32]) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let rows = self.shown(view);
            if ok(&rows) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{what}: view {view} shows {rows:?}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// Canvas view 0 on the origin at zoom 1 (device = world + (400, 240)) over workspace 0 (saved as
/// `WS`); workspace 1 (`WS2`) shown by no view. A (row 0, `PA`) is 200 × 100 centred at world
/// (−150, 0), device 150–350 × 190–290; B (row 1, `PB`) the same at (150, 0); O (row 2, `PO`) an
/// owner of 400 × 60 centred at (0, 150), its cards below it. Items without hit maps are their
/// bodies, so an edit-mode press moves them.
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
    let (tx, batches) = mpsc::channel();
    let (stage, _grants, (items, spaces)) =
        spawn_null_with(NullStageConfig::default(), ends, move |s| {
            let spaces = [s.add_workspace(), s.add_workspace()];
            let v = s.add_view(0, spaces[0]);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_workspace_order(&spaces);
            s.set_workspace_pid(spaces[0], WS);
            s.set_workspace_pid(spaces[1], WS2);
            let item = |s: &mut Stage<NullHost>, x: f64, y: f64, h: [f32; 3]| {
                s.add_item(
                    spaces[0],
                    Pose::flat(x, y),
                    h,
                    0xFF20_2020,
                    Authority::Authored,
                )
                .expect("item")
            };
            let items = [
                item(s, -150.0, 0.0, [100.0, 50.0, 0.0]),
                item(s, 150.0, 0.0, [100.0, 50.0, 0.0]),
                item(s, 0.0, 150.0, [200.0, 30.0, 0.0]),
            ];
            for (item, pid) in items.iter().zip([PA, PB, PO]) {
                s.set_item_pid(*item, pid);
            }
            s.set_batch_sink(Box::new(ChanSink(tx)));
            ((items, spaces), ext)
        })
        .expect("stage");
    let mut rig = Rig {
        stage,
        content,
        calls,
        kick,
        batches,
        turn: 0,
        items,
        spaces,
    };
    rig.wait_shown(0, "the three placements", |rows| rows.len() == 3);
    assert!(rig.stage.settle(Duration::from_millis(20), PATIENCE));
    rig.drain();
    rig
}

fn at(x: f64, y: f64) -> SceneOp {
    SceneOp::SetPlacement {
        pid: PA,
        value: PlacementValue::Pos(WorldPos::from_units([x, y, 0.0])),
    }
}

#[test]
fn an_undo_follows_the_move_it_ends_and_the_replay_saves_nothing() {
    let mut r = start();
    let a = r.items[0];
    r.stage.send(StageCtl::EditMode { on: true });
    r.pointer(
        [250.0, 240.0],
        PointerCtl::Press {
            button: button::LEFT,
        },
    );
    r.pointer([300.0, 260.0], PointerCtl::Motion);
    r.wait_box(a, "A follows the pointer", |(c, _)| c == [-100.0, 20.0]);
    assert!(r.saved().is_empty(), "nothing saved mid-move");
    r.chord(&[KEY_LEFTCTRL], KEY_Z);
    assert_eq!(r.take_requests(), vec![UndoRequest { redo: false }]);
    let saved = r.saved();
    assert_eq!(
        saved.len(),
        1,
        "the move's batch, before the request: {saved:?}"
    );
    assert_eq!(saved[0].ops, vec![at(-100.0, 20.0)]);
    assert_ne!(saved[0].group, 0, "a user action");
    r.pointer([360.0, 300.0], PointerCtl::Motion);
    r.pointer(
        [360.0, 300.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    r.barrier();
    assert_eq!(r.item_box(a).map(|b| b.0), Some([-100.0, 20.0]));
    let replayed = r.replay(vec![at(-150.0, 0.0)]);
    assert_eq!(
        replayed,
        Replayed {
            applied: vec![0],
            skipped: vec![],
            shown: true,
            workspaces: vec![r.spaces[0]]
        }
    );
    r.wait_box(a, "A back", |(c, _)| c == [-150.0, 0.0]);
    assert!(r.saved().is_empty(), "a replay saves nothing");
    r.chord(&[KEY_LEFTCTRL, KEY_LEFTSHIFT], KEY_Z);
    assert_eq!(r.take_requests(), vec![UndoRequest { redo: true }]);
    r.chord(&[KEY_LEFTCTRL], KEY_Y);
    assert_eq!(r.take_requests(), vec![UndoRequest { redo: true }]);
    r.send(|t| {
        t.shell.push(ShellRequest::Command {
            command: command::UNDO,
        })
    });
    assert_eq!(r.take_requests(), vec![UndoRequest { redo: false }]);
    assert!(r.saved().is_empty(), "no gesture, no batch");
    let report = r.stage.stop().expect("clean stop");
    assert_eq!(report.counters.requests_ignored, 0);
}

#[test]
fn the_replay_applies_the_stages_share_by_persistent_id() {
    let mut r = start();
    let [a, b, _] = r.items;
    let ops = vec![
        at(-140.0, 10.0),
        SceneOp::SetPlacement {
            pid: PA,
            value: PlacementValue::Natural([120.0, 60.0]),
        },
    ];
    assert_eq!(r.replay(ops).applied, vec![0, 1]);
    r.wait_box(a, "A at (−140, 10), 120 × 60", |b| {
        b == ([-140.0, 10.0], [120.0, 60.0])
    });
    let configured = r.drain().iter().any(|e| matches!(e, UiEvent::Configure { item, size, .. } if *item == a && *size == [120.0, 60.0]));
    assert!(configured, "Content hears A's new size");
    let pin = Pin {
        anchor: [0.0, 0.0],
        offset: [20.0, 30.0],
        scale: 1.0,
    };
    let replayed = r.replay(vec![SceneOp::SetPlacement {
        pid: PA,
        value: PlacementValue::Pin(Some(pin)),
    }]);
    assert_eq!(
        (replayed.applied, replayed.workspaces),
        (vec![0], vec![r.spaces[0]]),
        "a pinned element counts as its canvas workspace"
    );
    r.wait_box(a, "A pinned at (20, 30)", |b| {
        b == ([80.0, 60.0], [120.0, 60.0])
    });
    r.wait_shown(0, "A left the canvas", |rows| !rows.contains(&0));
    assert_eq!(
        r.replay(vec![SceneOp::SetPlacement {
            pid: PA,
            value: PlacementValue::Pin(None)
        }])
        .applied,
        vec![0]
    );
    r.wait_shown(0, "A back on the canvas", |rows| rows.contains(&0));
    assert_eq!(
        r.replay(vec![
            at(-150.0, 0.0),
            SceneOp::SetPlacement {
                pid: PA,
                value: PlacementValue::Natural([200.0, 100.0])
            }
        ])
        .applied,
        vec![0, 1]
    );
    r.wait_box(a, "A as it started", |b| {
        b == ([-150.0, 0.0], [200.0, 100.0])
    });
    let vis = |v: Visibility| SceneOp::SetPlacement {
        pid: PA,
        value: PlacementValue::Visibility(v),
    };
    assert_eq!(r.replay(vec![vis(Visibility::EditMode)]).applied, vec![0]);
    r.wait_shown(0, "A hidden outside edit mode", |rows| !rows.contains(&0));
    assert_eq!(r.replay(vec![vis(Visibility::Always)]).applied, vec![0]);
    r.wait_shown(0, "A shown again", |rows| rows.contains(&0));
    let unknown = Pid(0xEEE);
    let replayed = r.replay(vec![
        vis(Visibility::Reveal {
            trigger: unknown,
            hide_ms: 500,
        }),
        vis(Visibility::Reveal {
            trigger: PB,
            hide_ms: 500,
        }),
    ]);
    assert_eq!(
        (replayed.applied, replayed.skipped),
        (vec![1], vec![(0, ReplaySkip::UnknownPid(unknown))])
    );
    r.wait_shown(0, "A hidden until the pointer is over B", |rows| {
        !rows.contains(&0)
    });
    assert_eq!(r.replay(vec![vis(Visibility::Always)]).applied, vec![0]);
    let rank = |r: &mut Rig, item: ItemId| {
        r.call(move |s| {
            s.item_row(item)
                .map(|row| s.shell().placements.z_rank[row as usize])
        })
    };
    assert_eq!(
        r.replay(vec![SceneOp::Stack {
            pid: PA,
            workspace: WS,
            at: ZAt::Bottom
        }])
        .applied,
        vec![0]
    );
    assert!(rank(&mut r, a) < rank(&mut r, b), "at the bottom");
    assert_eq!(
        r.replay(vec![SceneOp::SetPlacement {
            pid: PA,
            value: PlacementValue::Layer(3)
        }])
        .applied,
        vec![0]
    );
    assert!(rank(&mut r, a) > rank(&mut r, b));
    assert_eq!(
        r.replay(vec![
            SceneOp::SetPlacement {
                pid: PA,
                value: PlacementValue::Layer(0)
            },
            SceneOp::Stack {
                pid: PA,
                workspace: WS,
                at: ZAt::Bottom
            }
        ])
        .applied,
        vec![0, 1]
    );
    assert!(
        rank(&mut r, a) < rank(&mut r, b),
        "at the bottom of its layer"
    );
    assert_eq!(
        r.replay(vec![SceneOp::Stack {
            pid: PA,
            workspace: WS,
            at: ZAt::Above(PB)
        }])
        .applied,
        vec![0]
    );
    assert_eq!(
        rank(&mut r, a),
        rank(&mut r, b).map(|k| k + 1),
        "directly above B"
    );
    let group = Pid(0x6000);
    let grouped = |pid: Pid, g: Option<Pid>| SceneOp::SetPlacement {
        pid,
        value: PlacementValue::Group(g),
    };
    let ops = vec![
        SceneOp::AddGroup {
            group: Box::new(lince_scene::Group {
                pid: group,
                parent: None,
                name: None,
                orientation: None,
            }),
            settings: vec![],
        },
        grouped(PB, Some(group)),
        grouped(PA, Some(group)),
    ];
    assert_eq!(r.replay(ops).applied, vec![0, 1, 2]);
    r.stage.send(StageCtl::EditMode { on: true });
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    let selection = |r: &mut Rig| -> Vec<ItemId> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            for e in r.drain() {
                if let UiEvent::Selection { items, .. } = e {
                    return items;
                }
            }
            assert!(Instant::now() < deadline, "a selection");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    r.pointer(
        [250.0, 240.0],
        PointerCtl::Press {
            button: button::LEFT,
        },
    );
    r.pointer(
        [250.0, 240.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    let mut sel = selection(&mut r);
    sel.sort_unstable();
    assert_eq!(sel, vec![a, b], "the group is selected whole");
    r.pointer(
        [20.0, 20.0],
        PointerCtl::Press {
            button: button::LEFT,
        },
    );
    r.pointer(
        [20.0, 20.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    assert!(selection(&mut r).is_empty());
    assert_eq!(
        r.replay(vec![
            grouped(PA, None),
            grouped(PB, None),
            SceneOp::RemoveGroup(group)
        ])
        .applied,
        vec![0, 1, 2]
    );
    r.pointer(
        [250.0, 240.0],
        PointerCtl::Press {
            button: button::LEFT,
        },
    );
    r.pointer(
        [250.0, 240.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    assert_eq!(selection(&mut r), vec![a], "ungrouped");
    r.stage.send(StageCtl::EditMode { on: false });
    let replayed = r.replay(vec![SceneOp::Stack {
        pid: PA,
        workspace: WS2,
        at: ZAt::Top,
    }]);
    assert_eq!(
        replayed,
        Replayed {
            applied: vec![0],
            skipped: vec![],
            shown: true,
            workspaces: vec![r.spaces[0], r.spaces[1]]
        }
    );
    r.wait_shown(0, "A left the canvas's workspace", |rows| {
        !rows.contains(&0)
    });
    let replayed = r.replay(vec![at(-120.0, 0.0)]);
    assert_eq!(
        replayed,
        Replayed {
            applied: vec![0],
            skipped: vec![],
            shown: false,
            workspaces: vec![r.spaces[1]]
        },
        "no view shows workspace 1"
    );
    assert_eq!(
        r.replay(vec![SceneOp::Stack {
            pid: PA,
            workspace: WS,
            at: ZAt::Above(PB)
        }])
        .applied,
        vec![0]
    );
    r.wait_shown(0, "A back", |rows| rows.contains(&0));
    let native = Placement::new(
        Pid(0x7000),
        WS,
        Content::Native {
            kind: "todo".into(),
        },
        WorldPos::ORIGIN,
        [100.0, 100.0],
    );
    let again = Placement::new(
        PA,
        WS,
        Content::Native {
            kind: "todo".into(),
        },
        WorldPos::ORIGIN,
        [100.0, 100.0],
    );
    let add = |p: Placement| {
        SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: p,
            at: ZAt::Top,
            area: None,
            settings: vec![],
        }))
    };
    let ops = vec![
        SceneOp::Setting {
            pid: PA,
            key: "k".into(),
            value: None,
        },
        add(native),
        SceneOp::RemovePlacement(PB),
        SceneOp::SetPlacement {
            pid: Pid(0xEEF),
            value: PlacementValue::Layer(1),
        },
        add(again),
        SceneOp::SetPlacement {
            pid: PA,
            value: PlacementValue::Natural([0.0, 10.0]),
        },
        SceneOp::SetPlacement {
            pid: PA,
            value: PlacementValue::Flags(PlacementFlags(0)),
        },
    ];
    let replayed = r.replay(ops);
    assert_eq!(replayed.applied, vec![6]);
    assert_eq!(
        replayed.skipped,
        vec![
            (0, ReplaySkip::NotOnStage),
            (1, ReplaySkip::NotOnStage),
            (2, ReplaySkip::NotOnStage),
            (3, ReplaySkip::UnknownPid(Pid(0xEEF))),
            (4, ReplaySkip::Refused("already placed")),
            (
                5,
                ReplaySkip::Refused("a size that is not positive and finite")
            ),
        ]
    );
    assert!(r.saved().is_empty(), "no replay saved anything");
    let report = r.stage.stop().expect("clean stop");
    assert_eq!(report.counters.requests_ignored, 0);
}

#[test]
fn an_addition_undone_goes_and_saves_nothing_and_a_member_card_goes_back_to_its_owner() {
    let mut r = start();
    let [a, _, owner] = r.items;
    let row = |key: u64, order: u32| SpawnRow {
        key,
        record: key,
        order,
        group: [NO_GROUP, NO_GROUP],
        size: [180.0, 60.0],
        title: "card".into(),
        colour: 0xFF30_3030,
    };
    r.send(|t| {
        t.shell.push(ShellRequest::Arrange {
            owner,
            arrangement: Arrangement::grid(2, 180.0, 16.0),
        });
        t.shell.push(ShellRequest::Spawn {
            owner,
            batch: 5,
            rows: vec![row(10, 0), row(11, 1)],
            mode: SpawnMode::AtSource,
        });
    });
    let deadline = Instant::now() + PATIENCE;
    let cards = loop {
        if let Some(items) = r.drain().into_iter().find_map(|e| match e {
            UiEvent::Spawned {
                batch: 5, items, ..
            } => Some(items),
            _ => None,
        }) {
            break items;
        }
        assert!(Instant::now() < deadline, "the cards spawned");
        std::thread::sleep(Duration::from_millis(1));
    };
    let card = cards
        .iter()
        .find(|(k, _)| *k == 10)
        .map(|c| c.1)
        .expect("card 10");
    let deadline = Instant::now() + PATIENCE;
    let home = loop {
        if let Some((c, s)) = r.item_box(card)
            && s == [180.0, 60.0]
        {
            break c;
        }
        assert!(Instant::now() < deadline, "card 10 placed");
        std::thread::sleep(Duration::from_millis(2));
    };
    r.wait_shown(0, "the cards shown", |rows| rows.len() == 5);
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    r.stage.send(StageCtl::EditMode { on: true });
    let dev = [home[0] + 400.0, home[1] + 240.0];
    r.pointer(
        dev,
        PointerCtl::Press {
            button: button::LEFT,
        },
    );
    r.pointer([dev[0] + 30.0, dev[1] + 20.0], PointerCtl::Motion);
    r.pointer(
        [dev[0] + 30.0, dev[1] + 20.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    let moved = [home[0] + 30.0, home[1] + 20.0];
    r.wait_box(card, "the card moved", |(c, _)| c == moved);
    let saved = r.saved();
    let Some(SceneOp::AddPlacement(np)) = saved.iter().flat_map(|b| b.ops.iter()).next().cloned()
    else {
        panic!("a member placement saved: {saved:?}");
    };
    assert!(matches!(
        np.placement.content,
        Content::Member {
            owner: PO,
            key: 10,
            ..
        }
    ));
    let member = np.placement.pid;
    r.stage.send(StageCtl::EditMode { on: false });
    assert!(
        r.call(move |s| s.remove_unsaved(&[member])).is_empty(),
        "a card is never removed"
    );
    r.wait_box(card, "the card back in its slot", |(c, _)| c == home);
    assert_eq!(r.call(move |s| s.item_pid(card)), None);
    r.wait_shown(0, "still five", |rows| rows.len() == 5);
    let replayed = r.replay(vec![SceneOp::AddPlacement(np.clone())]);
    assert_eq!((replayed.applied, replayed.shown), (vec![0], true));
    r.wait_box(card, "the card moved again", |(c, _)| c == moved);
    assert_eq!(r.call(move |s| s.item_pid(card)), Some(member));
    assert_eq!(
        r.replay(vec![SceneOp::AddPlacement(np)]).skipped,
        vec![(0, ReplaySkip::Refused("already placed"))]
    );
    assert_eq!(r.call(|s| s.remove_unsaved(&[PA, Pid(0xEEE)])), vec![a]);
    r.wait_shown(0, "A went", |rows| !rows.contains(&0));
    r.send(|t| t.shell.push(ShellRequest::Remove { items: vec![a] }));
    assert!(r.saved().is_empty(), "no removal saved: {:?}", r.saved());
    assert_eq!(
        r.replay(vec![at(0.0, 0.0)]).skipped,
        vec![(0, ReplaySkip::UnknownPid(PA))],
        "its id is forgotten"
    );
    let report = r.stage.stop().expect("clean stop");
    assert_eq!(report.counters.requests_ignored, 0);
}
