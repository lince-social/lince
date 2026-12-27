use lince_scene::{
    Arrangement, Batch, BatchSink, HeightSpec, Pid, SceneOp, Tile, TileColumn, TileMode, WidthSpec,
    WorkspaceValue,
};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::Stage;
use lince_stage::stage::proto::StageCtl;
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::screen::command;
use lince_wire::{ContentEnds, ItemId, Mods, ShellRequest, Txn, UiEvent, button};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
const WS: Pid = Pid(0xC00);
const PIDS: [Pid; 3] = [Pid(0xA00), Pid(0xA01), Pid(0xA02)];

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
    ws: u8,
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

    fn item_box(&mut self, item: ItemId) -> Option<Box2> {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE).expect("reply")
    }

    fn wait_box(&mut self, item: ItemId, what: &str, want: Box2) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let b = self.item_box(item);
            if b.is_some_and(|(c, s)| {
                (c[0] - want.0[0]).abs() < 0.01
                    && (c[1] - want.0[1]).abs() < 0.01
                    && (s[0] - want.1[0]).abs() < 0.01
                    && (s[1] - want.1[1]).abs() < 0.01
            }) {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {b:?}, want {want:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_camera(&mut self, what: &str, ok: impl Fn([f64; 2], f64) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            self.stage.send(StageCtl::Redraw { output: 0 });
            if let Some(p) = self.stage.probe(0)
                && ok(p.centre, p.zoom)
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{what}: {:?}",
                self.stage.probe(0).map(|p| (p.centre, p.zoom))
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn barrier(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("the Stage answers");
    }

    fn saved(&mut self) -> Vec<Batch> {
        self.barrier();
        self.batches.try_iter().collect()
    }

    fn arrangements(&mut self) -> Vec<Arrangement> {
        self.saved()
            .into_iter()
            .flat_map(|b| b.ops)
            .filter_map(|op| match op {
                SceneOp::SetWorkspace {
                    pid: WS,
                    value: WorkspaceValue::Arrangement(a),
                } => Some(*a),
                _ => None,
            })
            .collect()
    }

    fn focus(&mut self, item: ItemId) {
        self.stage.send(StageCtl::Focus { item });
        let deadline = Instant::now() + PATIENCE;
        loop {
            let (tx, rx) = mpsc::channel();
            self.stage.send(StageCtl::HitProbe { item, reply: tx });
            if rx.recv_timeout(PATIENCE).expect("probe").focus_item == Some(item) {
                return;
            }
            assert!(Instant::now() < deadline, "the keyboard on {item}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn focused(&mut self) -> Option<ItemId> {
        self.barrier();
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("probe").focus_item
    }
}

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
    let (stage, _grants, (items, ws)) =
        spawn_null_with(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let v = s.add_view(0, ws);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_workspace_pid(ws, WS);
            let mut item = |x: f64, y: f64, h: [f32; 3]| {
                s.add_item(ws, Pose::flat(x, y), h, 0xFF20_2020, Authority::Authored)
                    .expect("item")
            };
            let items = [
                item(-250.0, -100.0, [100.0, 50.0, 0.0]),
                item(0.0, 120.0, [60.0, 40.0, 0.0]),
                item(250.0, 0.0, [150.0, 30.0, 0.0]),
            ];
            for (i, p) in items.iter().zip(PIDS) {
                s.set_item_pid(*i, p);
            }
            s.set_batch_sink(Box::new(ChanSink(tx)));
            ((items, ws), ext)
        })
        .expect("stage");
    let mut r = Rig {
        stage,
        content,
        calls,
        kick,
        batches,
        turn: 0,
        items,
        ws,
    };
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    while r.content.ui_rx.recv().is_some() {}
    r
}

#[test]
fn scrolling_columns_place_every_element_and_free_puts_them_back_with_the_camera() {
    let mut r = start();
    let [a, b, c] = r.items;
    r.command(command::LAYOUT_COLUMNS);
    r.wait_box(a, "A in column 1", ([-200.0, 0.0], [400.0, 480.0]));
    r.wait_box(b, "B in column 2", ([200.0, 0.0], [400.0, 480.0]));
    r.wait_box(c, "C in column 3", ([600.0, 0.0], [400.0, 480.0]));
    r.wait_camera("the strip's camera", |c, z| c == [0.0, 0.0] && z == 1.0);
    let configured: Vec<(ItemId, [f32; 2])> = std::iter::from_fn(|| r.content.ui_rx.recv())
        .filter_map(|e| {
            if let UiEvent::Configure { item, size, .. } = e {
                Some((item, size))
            } else {
                None
            }
        })
        .collect();
    for item in [a, b, c] {
        assert!(
            configured.contains(&(item, [400.0, 480.0])),
            "{item} configured at its slot: {configured:?}"
        );
    }
    let saved = r.arrangements();
    assert_eq!(saved.len(), 1, "one saved action");
    let cols: Vec<Vec<Pid>> = saved[0]
        .columns
        .iter()
        .map(|c| c.tiles.iter().flat_map(|t| t.members.clone()).collect())
        .collect();
    assert_eq!(
        (saved[0].mode, cols),
        (
            TileMode::Columns,
            vec![vec![PIDS[0]], vec![PIDS[1]], vec![PIDS[2]]]
        )
    );
    assert!(
        saved[0].saved_camera.is_some_and(|c| c.zoom == 1.0),
        "the camera to restore"
    );
    r.focus(c);
    r.wait_camera("C's column in view", |c, _| {
        (c[0] - 400.0).abs() < 0.01 && c[1] == 0.0
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 240.0],
        kind: PointerCtl::Wheel { steps: [0.0, -2.0] },
    });
    r.barrier();
    r.wait_camera("still at zoom 1", |_, z| z == 1.0);
    r.command(command::COLUMN_WIDTH_NEXT);
    let w = 800.0f32 * 2.0 / 3.0;
    r.wait_box(
        c,
        "C two thirds wide",
        ([-400.0 + 800.0 + f64::from(w) * 0.5, 0.0], [w, 480.0]),
    );
    r.wait_camera("C's right edge in view", |c, _| {
        (c[0] - f64::from(w)).abs() <= 0.5
    });
    assert_eq!(
        r.arrangements().last().map(|a| a.columns[2].width),
        Some(WidthSpec::TwoThirds)
    );
    r.command(command::LAYOUT_FREE);
    r.wait_box(a, "A back", ([-250.0, -100.0], [200.0, 100.0]));
    r.wait_box(b, "B back", ([0.0, 120.0], [120.0, 80.0]));
    r.wait_box(c, "C back", ([250.0, 0.0], [300.0, 60.0]));
    r.wait_camera("the camera back", |c, z| c == [0.0, 0.0] && z == 1.0);
    let saved = r.arrangements();
    assert_eq!(
        saved.last().map(|a| (a.mode, a.columns.len())),
        Some((TileMode::Off, 3)),
        "the columns kept for next time"
    );
    let own = r
        .saved()
        .into_iter()
        .flat_map(|b| b.ops)
        .filter(|op| matches!(op, SceneOp::SetPlacement { .. }))
        .count();
    assert_eq!(own, 0);
    r.stage.stop().expect("clean stop");
}

#[test]
fn members_follow_the_workspace_and_gestures_reorder_and_size_columns() {
    let mut r = start();
    let [a, b, c] = r.items;
    r.command(command::LAYOUT_COLUMNS);
    r.wait_box(c, "C in column 3", ([600.0, 0.0], [400.0, 480.0]));
    r.focus(a);
    let ws = r.ws;
    let d = r.call(move |s| {
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [50.0, 50.0, 0.0],
            0xFF30_3030,
            Authority::Authored,
        )
        .expect("d")
    });
    r.wait_box(d, "D in column 2", ([200.0, 0.0], [400.0, 480.0]));
    r.wait_box(b, "B pushed to column 3", ([600.0, 0.0], [400.0, 480.0]));
    r.turn += 1;
    r.content.txn_tx.send(Box::new(Txn {
        turn: r.turn,
        shell: vec![ShellRequest::Remove { items: vec![d] }],
        ..Default::default()
    }));
    r.content.txn_tx.flush();
    r.wait_box(b, "B back in column 2", ([200.0, 0.0], [400.0, 480.0]));
    let _ = r.saved();
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [200.0, 240.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [500.0, 240.0],
        kind: PointerCtl::Motion,
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [790.0, 240.0],
        kind: PointerCtl::Motion,
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [790.0, 240.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    r.wait_box(b, "B first", ([-200.0, 0.0], [400.0, 480.0]));
    r.wait_box(a, "A second", ([200.0, 0.0], [400.0, 480.0]));
    r.wait_box(c, "C third", ([600.0, 0.0], [400.0, 480.0]));
    let saved = r.saved();
    assert!(
        !saved.is_empty()
            && saved
                .iter()
                .flat_map(|b| b.ops.iter())
                .all(|op| matches!(op, SceneOp::SetWorkspace { .. })),
        "only the arrangement: {saved:?}"
    );
    r.focus(a);
    r.command(command::FOCUS_RIGHT);
    let deadline = Instant::now() + PATIENCE;
    while r.focused() != Some(c) {
        assert!(Instant::now() < deadline, "focus moved right to C");
        std::thread::sleep(Duration::from_millis(2));
    }
    r.wait_camera("C's column in view", |c, _| (c[0] - 400.0).abs() < 0.01);
    r.command(command::MOVE_LEFT);
    r.wait_box(c, "C second", ([200.0, 0.0], [400.0, 480.0]));
    r.wait_box(a, "A third", ([600.0, 0.0], [400.0, 480.0]));
    r.wait_camera("the camera still at 400", |c, _| {
        (c[0] - 400.0).abs() < 0.01
    });
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    r.stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::SUPER),
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [398.0, 240.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [330.0, 240.0],
        kind: PointerCtl::Motion,
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [298.0, 240.0],
        kind: PointerCtl::Motion,
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [298.0, 240.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    r.stage.send(StageCtl::Modifiers { mods: Mods(0) });
    r.wait_box(c, "C 300 wide", ([150.0, 0.0], [300.0, 480.0]));
    r.wait_box(a, "A after it", ([500.0, 0.0], [400.0, 480.0]));
    let widths = r
        .arrangements()
        .last()
        .map(|a| a.columns.iter().map(|c| c.width).collect::<Vec<_>>());
    assert_eq!(
        widths,
        Some(vec![WidthSpec::Half, WidthSpec::Px(300.0), WidthSpec::Half])
    );
    r.stage.stop().expect("clean stop");
}

#[test]
fn dragging_a_followed_item_twice_keeps_the_free_camera_still() {
    let mut r = start();
    let item = r.items[0];
    r.stage.send(StageCtl::FocusFollow { item });
    r.wait_camera("centred", |c, _| c == [-250.0, -100.0]);
    assert!(r.stage.settle(Duration::from_millis(60), PATIENCE));
    r.stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::SUPER),
    });
    for (from, to) in [(400.0, 520.0), (520.0, 430.0)] {
        for (x, kind) in [
            (from, PointerCtl::Motion),
            (
                from,
                PointerCtl::Press {
                    button: button::LEFT,
                },
            ),
            (to, PointerCtl::Motion),
            (
                to,
                PointerCtl::Release {
                    button: button::LEFT,
                },
            ),
        ] {
            r.stage.send(StageCtl::Pointer {
                output: 0,
                pos: [x, 240.0],
                kind,
            });
        }
        r.wait_box(item, "dragged", ([to - 650.0, -100.0], [200.0, 100.0]));
        assert!(r.stage.settle(Duration::from_millis(60), PATIENCE));
        assert_eq!(r.stage.probe(0).unwrap().centre, [-250.0, -100.0]);
    }
    r.stage.stop().expect("clean stop");
}

#[test]
fn explicit_zoom_changes_the_focused_strip_and_free_keeps_its_own_camera() {
    use lince_wire::screen::CameraOp;
    let mut r = start();
    let [a, b, _] = r.items;
    r.focus(a);
    r.command(command::TOGGLE_TILING);
    r.wait_box(a, "first tile", ([-200.0, 0.0], [400.0, 480.0]));
    r.call(|s| s.camera_op(0, CameraOp::Zoom(1.0 / 1.2)));
    r.wait_camera("zoom out", |_, z| (z - 1.0 / 1.2).abs() < 1e-6);
    r.focus(b);
    r.call(|s| s.camera_op(0, CameraOp::Zoom(1.2)));
    r.wait_camera("zoom back in", |_, z| (z - 1.0).abs() < 1e-6);
    r.call(|s| s.camera_op(0, CameraOp::Zoom(1.2)));
    r.wait_camera("zoom past 100%", |_, z| (z - 1.2).abs() < 1e-6);
    assert_eq!(r.arrangements().last().unwrap().zoom, 1.2);
    r.command(command::TOGGLE_TILING);
    r.wait_camera("free camera", |_, z| z == 1.0);
    r.command(command::TOGGLE_TILING);
    r.wait_camera("tiled zoom retained", |_, z| (z - 1.2).abs() < 1e-6);
    r.call(|s| s.camera_op(0, CameraOp::ResetZoom));
    r.wait_camera("reset zoom", |_, z| z == 1.0);
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_row_a_column_a_grid_and_the_tiled_view() {
    let mut r = start();
    let [a, b, c] = r.items;
    r.command(command::LAYOUT_ROW);
    r.wait_box(
        c,
        "C last of a row of three",
        ([-400.0 + 800.0 * 5.0 / 6.0, 0.0], [800.0 / 3.0, 480.0]),
    );
    r.command(command::LAYOUT_COLUMN);
    r.wait_box(
        b,
        "B second of a column of three",
        ([0.0, 0.0], [800.0, 160.0]),
    );
    r.command(command::LAYOUT_GRID);
    r.wait_box(a, "A top left", ([-200.0, -120.0], [400.0, 240.0]));
    r.wait_box(c, "C bottom left", ([-200.0, 120.0], [400.0, 240.0]));
    r.command(command::LAYOUT_COLUMNS);
    r.wait_box(c, "C in column 3", ([600.0, 0.0], [400.0, 480.0]));
    r.command(command::TILED_VIEW);
    r.wait_camera("half zoom", |c, z| {
        z == 0.5 && (c[0] - 400.0).abs() < 0.01 && c[1] == 0.0
    });
    r.command(command::TILED_VIEW);
    r.wait_camera("full size", |c, z| z == 1.0 && c == [0.0, 0.0]);
    r.command(command::TOGGLE_TILING);
    r.wait_box(a, "A back", ([-250.0, -100.0], [200.0, 100.0]));
    r.command(command::TOGGLE_TILING);
    r.wait_box(a, "A in column 1", ([-200.0, 0.0], [400.0, 480.0]));
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_saved_arrangement_loads_and_an_undo_of_it_replays() {
    let mut r = start();
    let [a, b, c] = r.items;
    let tile = |p: Pid, height: HeightSpec| Tile {
        members: vec![p],
        active: 0,
        height,
    };
    let arrangement = Arrangement {
        mode: TileMode::Columns,
        columns: vec![
            TileColumn {
                width: WidthSpec::Third,
                tiles: vec![tile(PIDS[2], HeightSpec::Auto(1.0))],
            },
            TileColumn {
                width: WidthSpec::Full,
                tiles: vec![
                    tile(PIDS[0], HeightSpec::Px(100.0)),
                    tile(PIDS[1], HeightSpec::Auto(1.0)),
                ],
            },
        ],
        ..Arrangement::default()
    };
    let ws = r.ws;
    let loaded = arrangement.clone();
    r.call(move |s| s.set_arrangement(ws, &loaded));
    let third = 800.0f32 / 3.0;
    r.wait_box(
        c,
        "C in a third",
        ([-400.0 + f64::from(third) * 0.5, 0.0], [third, 480.0]),
    );
    r.wait_box(
        a,
        "A on top of the full column",
        ([-400.0 + f64::from(third) + 400.0, -190.0], [800.0, 100.0]),
    );
    r.wait_box(
        b,
        "B under it",
        ([-400.0 + f64::from(third) + 400.0, 50.0], [800.0, 380.0]),
    );
    assert!(r.saved().is_empty(), "loading saves nothing");
    let off = Arrangement {
        mode: TileMode::Off,
        ..arrangement
    };
    let replayed = r.call(move |s| {
        s.replay(&[SceneOp::SetWorkspace {
            pid: WS,
            value: WorkspaceValue::Arrangement(Box::new(off)),
        }])
    });
    assert_eq!((replayed.applied, replayed.shown), (vec![0], true));
    r.wait_box(a, "A back", ([-250.0, -100.0], [200.0, 100.0]));
    r.wait_box(c, "C back", ([250.0, 0.0], [300.0, 60.0]));
    assert!(r.saved().is_empty(), "a replay saves nothing");
    r.stage.stop().expect("clean stop");
}

#[test]
fn per_item_states_follow_their_flags_and_are_saved() {
    use lince_scene::{PlacementFlags as F, PlacementValue};
    let mut r = start();
    let [a, b, c] = r.items;
    r.call(move |s| {
        for i in [a, b, c] {
            s.set_item_flags(i, F(0));
        }
    });
    let flags_saved = |r: &mut Rig| -> Vec<(Pid, u32)> {
        r.saved()
            .into_iter()
            .flat_map(|b| b.ops)
            .filter_map(|op| match op {
                SceneOp::SetPlacement {
                    pid,
                    value: PlacementValue::Flags(f),
                } => Some((pid, f.0)),
                _ => None,
            })
            .collect()
    };
    r.command(command::LAYOUT_COLUMNS);
    r.wait_box(c, "C in column 3", ([600.0, 0.0], [400.0, 480.0]));
    r.focus(b);
    r.command(command::TOGGLE_FLOATING);
    r.wait_box(b, "B floating where it was", ([0.0, 120.0], [120.0, 80.0]));
    r.wait_box(c, "C in column 2", ([200.0, 0.0], [400.0, 480.0]));
    assert_eq!(flags_saved(&mut r), vec![(PIDS[1], F::FLOATING)]);
    r.command(command::TOGGLE_FLOATING);
    r.wait_box(b, "B tiled again, last", ([600.0, 0.0], [400.0, 480.0]));
    assert_eq!(flags_saved(&mut r), vec![(PIDS[1], 0)]);
    r.focus(a);
    r.command(command::TOGGLE_MAXIMISED);
    r.wait_box(a, "A's column full width", ([0.0, 0.0], [800.0, 480.0]));
    r.wait_box(c, "C after it", ([600.0, 0.0], [400.0, 480.0]));
    r.command(command::TOGGLE_MAXIMISED);
    r.wait_box(a, "A half again", ([-200.0, 0.0], [400.0, 480.0]));
    r.command(command::TOGGLE_FULLSCREEN);
    r.wait_box(a, "A filling the output", ([400.0, 240.0], [800.0, 480.0]));
    r.wait_box(c, "C kept in column 2", ([200.0, 0.0], [400.0, 480.0]));
    r.command(command::TOGGLE_FULLSCREEN);
    r.wait_box(a, "A back in its slot", ([-200.0, 0.0], [400.0, 480.0]));
    assert_eq!(
        flags_saved(&mut r),
        vec![
            (PIDS[0], F::MAXIMISED),
            (PIDS[0], 0),
            (PIDS[0], F::FULLSCREEN),
            (PIDS[0], 0)
        ]
    );
    r.focus(c);
    r.command(command::MINIMISE);
    r.wait_box(b, "B in column 2", ([200.0, 0.0], [400.0, 480.0]));
    assert_eq!(flags_saved(&mut r), vec![(PIDS[2], F::MINIMISED)]);
    let (tx, rx) = mpsc::channel();
    r.stage.send(StageCtl::HitProbe { item: a, reply: tx });
    assert_eq!(
        rx.recv_timeout(PATIENCE).expect("probe").focus_item,
        Some(a),
        "the keyboard went back to A"
    );
    r.call(move |s| s.set_item_flags(c, F(0)));
    r.wait_box(
        c,
        "C shown and tiled again, after A",
        ([200.0, 0.0], [400.0, 480.0]),
    );
    r.wait_box(b, "B after it", ([600.0, 0.0], [400.0, 480.0]));
    r.command(command::LAYOUT_FREE);
    r.wait_box(b, "B back", ([0.0, 120.0], [120.0, 80.0]));
    r.focus(b);
    r.command(command::TOGGLE_MAXIMISED);
    r.wait_box(
        b,
        "B filling the work rectangle",
        ([400.0, 240.0], [800.0, 480.0]),
    );
    r.command(command::TOGGLE_MAXIMISED);
    r.wait_box(b, "B where it was", ([0.0, 120.0], [120.0, 80.0]));
    let _ = r.saved();
    let flags = |f: u32| {
        vec![SceneOp::SetPlacement {
            pid: PIDS[1],
            value: PlacementValue::Flags(F(f)),
        }]
    };
    assert_eq!(
        r.call(move |s| s.replay(&flags(F::FULLSCREEN))).applied,
        vec![0]
    );
    r.wait_box(b, "B fullscreen", ([400.0, 240.0], [800.0, 480.0]));
    assert_eq!(r.call(move |s| s.replay(&flags(0))).applied, vec![0]);
    r.wait_box(b, "B back again", ([0.0, 120.0], [120.0, 80.0]));
    assert!(flags_saved(&mut r).is_empty(), "a replay saves nothing");
    r.stage.stop().expect("clean stop");
}

#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_a_tiling_switch_a_column_scroll_and_a_resize_of_many() {
    use lince_stage::host::headless::HeadlessOutput;
    for n in [30usize, 300] {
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
        let cfg = NullStageConfig {
            outputs: vec![HeadlessOutput {
                name: "M".into(),
                width: 1920,
                height: 1080,
                period_ns: 16_666_667,
                scale: 1.0,
                phase_offset_ns: 0,
            }],
            ..NullStageConfig::default()
        };
        let (stage, _g, (items, ws)) = spawn_null_with(cfg, ends, move |s| {
            let ws = s.add_workspace();
            let v = s.add_view(0, ws);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_workspace_pid(ws, WS);
            let items: Vec<ItemId> = (0..n)
                .map(|k| {
                    s.add_item(
                        ws,
                        Pose::flat(
                            (k % 20) as f64 * 220.0 - 2000.0,
                            (k / 20) as f64 * 120.0 - 500.0,
                        ),
                        [100.0, 50.0, 0.0],
                        0xFF20_2020,
                        Authority::Authored,
                    )
                    .expect("item")
                })
                .collect();
            ((items, ws), ext)
        })
        .expect("stage");
        let (tx, batches) = mpsc::channel::<Batch>();
        drop(tx);
        let mut r = Rig {
            stage,
            content,
            calls,
            kick,
            batches,
            turn: 0,
            items: [items[0], items[1], items[2]],
            ws,
        };
        let drain = |r: &mut Rig| while r.content.ui_rx.recv().is_some() {};
        let arrangement = |mode| Arrangement {
            mode,
            ..Arrangement::default()
        };
        let mut on = Vec::new();
        let mut off = Vec::new();
        let mut grid = Vec::new();
        let mut scroll_frames = Vec::new();
        let mut scroll_cpu: Vec<u64> = Vec::new();
        let mut gaps = 0;
        let mut late_run = 0;
        let mut at_rest = 0;
        for _ in 0..3 {
            let a = arrangement(TileMode::Columns);
            on.push(r.call(move |s| {
                let t = Instant::now();
                s.set_arrangement(ws, &a);
                t.elapsed().as_secs_f64() * 1e6
            }));
            assert!(r.stage.settle(Duration::from_millis(50), PATIENCE));
            drain(&mut r);
            let before = r.call(|s| s.frame_records(0).len());
            let last = items[n - 1];
            r.focus(last);
            assert!(r.stage.settle(Duration::from_millis(100), PATIENCE));
            let recs = r.call(move |s| s.frame_records(0));
            let new: Vec<_> = recs.iter().skip(before).collect();
            scroll_frames.push(new.len());
            scroll_cpu.extend(new.iter().map(|f| f.t_submitted.saturating_sub(f.t_latch)));
            let late: Vec<bool> = new
                .iter()
                .map(|f| f.t_flip > f.target_vblank + 500_000)
                .collect();
            gaps += late.iter().filter(|&&l| l).count();
            let mut run = 0;
            for &l in &late {
                run = if l { run + 1 } else { 0 };
                late_run = late_run.max(run);
            }
            let quiet = r.call(|s| s.frame_records(0).len());
            std::thread::sleep(Duration::from_millis(500));
            at_rest += r.call(|s| s.frame_records(0).len()) - quiet;
            let g = arrangement(TileMode::Grid);
            grid.push(r.call(move |s| {
                let t = Instant::now();
                s.set_arrangement(ws, &g);
                t.elapsed().as_secs_f64() * 1e6
            }));
            assert!(r.stage.settle(Duration::from_millis(50), PATIENCE));
            drain(&mut r);
            let f = arrangement(TileMode::Off);
            off.push(r.call(move |s| {
                let t = Instant::now();
                s.set_arrangement(ws, &f);
                t.elapsed().as_secs_f64() * 1e6
            }));
            assert!(r.stage.settle(Duration::from_millis(50), PATIENCE));
            drain(&mut r);
            r.stage.send(StageCtl::Focus { item: 0 });
        }
        let med = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            (v[v.len() / 2], v[0], v[v.len() - 1])
        };
        scroll_cpu.sort_unstable();
        let p = |q: f64| {
            scroll_cpu
                .get(((scroll_cpu.len() as f64 - 1.0) * q) as usize)
                .copied()
                .unwrap_or(0) as f64
                / 1e3
        };
        println!(
            "n={n}: tiling on {:?} µs, to a grid (every member resized) {:?} µs, off {:?} µs (median, min, max); column scroll {:?} frames, Stage time per frame median {:.1} µs p95 {:.1} µs max {:.1} µs, late frames {gaps} (longest run {late_run}); frames at rest in 3 × 0.5 s: {at_rest}",
            med(&mut on),
            med(&mut grid),
            med(&mut off),
            scroll_frames,
            p(0.5),
            p(0.95),
            p(1.0)
        );
        r.stage.stop().expect("clean stop");
    }
}
