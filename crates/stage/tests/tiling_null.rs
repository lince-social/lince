//! Arrangement on the Stage (C2, DS-85) on a Stage with no GPU: scrolling columns and Free, the
//! strip scrolled by focus, widths, tiles moved and resized by gestures, directional focus and
//! move, the other layouts and the Tiled view, membership following the workspace, saving and
//! loading. The test plays Content (commands, input) and the Program (calls on the Stage thread).

use lince_scene::{Arrangement, Batch, BatchSink, HeightSpec, Pid, SceneOp, Tile, TileColumn, TileMode, WidthSpec, WorkspaceValue};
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
    fn call<R: Send + 'static>(&mut self, f: impl FnOnce(&mut Stage<NullHost>) -> R + Send + 'static) -> R {
        let (tx, rx) = mpsc::channel();
        self.calls.lock().expect("calls").push_back(Box::new(move |s| {
            let _ = tx.send(f(s));
        }));
        rustix::io::write(&self.kick, &1u64.to_ne_bytes()).expect("kick");
        rx.recv_timeout(PATIENCE).expect("the Stage ran the call")
    }

    fn command(&mut self, cmd: u32) {
        self.turn += 1;
        self.content.txn_tx.send(Box::new(Txn { turn: self.turn, shell: vec![ShellRequest::Command { command: cmd }], ..Default::default() }));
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
            if b.is_some_and(|(c, s)| (c[0] - want.0[0]).abs() < 0.01 && (c[1] - want.0[1]).abs() < 0.01 && (s[0] - want.1[0]).abs() < 0.01 && (s[1] - want.1[1]).abs() < 0.01) {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {b:?}, want {want:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The canvas camera, once it rests where `ok` says.
    fn wait_camera(&mut self, what: &str, ok: impl Fn([f64; 2], f64) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            self.stage.send(StageCtl::Redraw { output: 0 });
            if let Some(p) = self.stage.probe(0)
                && ok(p.centre, p.zoom)
            {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {:?}", self.stage.probe(0).map(|p| (p.centre, p.zoom)));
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

    /// The arrangements saved since the last look.
    fn arrangements(&mut self) -> Vec<Arrangement> {
        self.saved()
            .into_iter()
            .flat_map(|b| b.ops)
            .filter_map(|op| match op {
                SceneOp::SetWorkspace { pid: WS, value: WorkspaceValue::Arrangement(a) } => Some(*a),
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

/// The canvas (view 0, 800 × 480 at zoom 1 on the origin: device = world + (400, 240)) over
/// workspace `WS`; A, B, C saved: A 200 × 100 at (−250, −100), B 120 × 80 at (0, 120), C 300 × 60 at
/// (250, 0).
fn start() -> Rig {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let fd = rustix::event::eventfd(0, rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK).expect("eventfd");
    let kick = fd.try_clone().expect("dup");
    let calls: Arc<Mutex<VecDeque<Call>>> = Arc::default();
    let ext = CallExt { fd, calls: calls.clone() };
    let (tx, batches) = mpsc::channel();
    let (stage, _grants, (items, ws)) = spawn_null_with(NullStageConfig::default(), ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.set_workspace_pid(ws, WS);
        let mut item = |x: f64, y: f64, h: [f32; 3]| s.add_item(ws, Pose::flat(x, y), h, 0xFF20_2020, Authority::Authored).expect("item");
        let items = [item(-250.0, -100.0, [100.0, 50.0, 0.0]), item(0.0, 120.0, [60.0, 40.0, 0.0]), item(250.0, 0.0, [150.0, 30.0, 0.0])];
        for (i, p) in items.iter().zip(PIDS) {
            s.set_item_pid(*i, p);
        }
        s.set_batch_sink(Box::new(ChanSink(tx)));
        ((items, ws), ext)
    })
    .expect("stage");
    let mut r = Rig { stage, content, calls, kick, batches, turn: 0, items, ws };
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    while r.content.ui_rx.recv().is_some() {}
    r
}

#[test]
fn scrolling_columns_place_every_element_and_free_puts_them_back_with_the_camera() {
    let mut r = start();
    let [a, b, c] = r.items;
    // Columns in the order of the elements' x, each half the width, filled; the strip starts at
    // the work rectangle's top-left under the camera: world (−400, −240).
    r.command(command::LAYOUT_COLUMNS);
    r.wait_box(a, "A in column 1", ([-200.0, 0.0], [400.0, 480.0]));
    r.wait_box(b, "B in column 2", ([200.0, 0.0], [400.0, 480.0]));
    r.wait_box(c, "C in column 3", ([600.0, 0.0], [400.0, 480.0]));
    r.wait_camera("the strip's camera", |c, z| c == [0.0, 0.0] && z == 1.0);
    let configured: Vec<(ItemId, [f32; 2])> = std::iter::from_fn(|| r.content.ui_rx.recv()).filter_map(|e| if let UiEvent::Configure { item, size, .. } = e { Some((item, size)) } else { None }).collect();
    for item in [a, b, c] {
        assert!(configured.contains(&(item, [400.0, 480.0])), "{item} configured at its slot: {configured:?}");
    }
    let saved = r.arrangements();
    assert_eq!(saved.len(), 1, "one saved action");
    let cols: Vec<Vec<Pid>> = saved[0].columns.iter().map(|c| c.tiles.iter().flat_map(|t| t.members.clone()).collect()).collect();
    assert_eq!((saved[0].mode, cols), (TileMode::Columns, vec![vec![PIDS[0]], vec![PIDS[1]], vec![PIDS[2]]]));
    assert!(saved[0].saved_camera.is_some_and(|c| c.zoom == 1.0), "the camera to restore");
    // Focus on C: its column scrolls into view with the least scroll, the camera sliding there.
    r.focus(c);
    r.wait_camera("C's column in view", |c, _| (c[0] - 400.0).abs() < 0.01 && c[1] == 0.0);
    // The wheel keeps the strip's zoom.
    r.stage.send(StageCtl::Pointer { output: 0, pos: [600.0, 240.0], kind: PointerCtl::Wheel { steps: [0.0, -2.0] } });
    r.barrier();
    r.wait_camera("still at zoom 1", |_, z| z == 1.0);
    // C's column takes the next preset: two thirds; the strip scrolls to keep it whole.
    r.command(command::COLUMN_WIDTH_NEXT);
    let w = 800.0f32 * 2.0 / 3.0;
    r.wait_box(c, "C two thirds wide", ([-400.0 + 800.0 + f64::from(w) * 0.5, 0.0], [w, 480.0]));
    // A camera at rest stands on whole device pixels.
    r.wait_camera("C's right edge in view", |c, _| (c[0] - f64::from(w)).abs() <= 0.5);
    assert_eq!(r.arrangements().last().map(|a| a.columns[2].width), Some(WidthSpec::TwoThirds));
    // Free again: every element where and as large as it was, the camera as it was.
    r.command(command::LAYOUT_FREE);
    r.wait_box(a, "A back", ([-250.0, -100.0], [200.0, 100.0]));
    r.wait_box(b, "B back", ([0.0, 120.0], [120.0, 80.0]));
    r.wait_box(c, "C back", ([250.0, 0.0], [300.0, 60.0]));
    r.wait_camera("the camera back", |c, z| c == [0.0, 0.0] && z == 1.0);
    let saved = r.arrangements();
    assert_eq!(saved.last().map(|a| (a.mode, a.columns.len())), Some((TileMode::Off, 3)), "the columns kept for next time");
    // Nothing of the elements' own geometry was saved while tiled.
    let own = r.saved().into_iter().flat_map(|b| b.ops).filter(|op| matches!(op, SceneOp::SetPlacement { .. })).count();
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
    // A new element joins after the focused column; a removed one leaves and the rest close up.
    let ws = r.ws;
    let d = r.call(move |s| s.add_item(ws, Pose::flat(0.0, 0.0), [50.0, 50.0, 0.0], 0xFF30_3030, Authority::Authored).expect("d"));
    r.wait_box(d, "D in column 2", ([200.0, 0.0], [400.0, 480.0]));
    r.wait_box(b, "B pushed to column 3", ([600.0, 0.0], [400.0, 480.0]));
    r.turn += 1;
    r.content.txn_tx.send(Box::new(Txn { turn: r.turn, shell: vec![ShellRequest::Remove { items: vec![d] }], ..Default::default() }));
    r.content.txn_tx.flush();
    r.wait_box(b, "B back in column 2", ([200.0, 0.0], [400.0, 480.0]));
    let _ = r.saved();
    // A dragged with the right button over B's right half goes after B; its own position is not
    // saved.
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    r.stage.send(StageCtl::Pointer { output: 0, pos: [200.0, 240.0], kind: PointerCtl::Press { button: button::RIGHT } });
    r.stage.send(StageCtl::Pointer { output: 0, pos: [500.0, 240.0], kind: PointerCtl::Motion });
    r.stage.send(StageCtl::Pointer { output: 0, pos: [790.0, 240.0], kind: PointerCtl::Motion });
    r.stage.send(StageCtl::Pointer { output: 0, pos: [790.0, 240.0], kind: PointerCtl::Release { button: button::RIGHT } });
    r.wait_box(b, "B first", ([-200.0, 0.0], [400.0, 480.0]));
    r.wait_box(a, "A second", ([200.0, 0.0], [400.0, 480.0]));
    r.wait_box(c, "C third", ([600.0, 0.0], [400.0, 480.0]));
    let saved = r.saved();
    assert!(!saved.is_empty() && saved.iter().flat_map(|b| b.ops.iter()).all(|op| matches!(op, SceneOp::SetWorkspace { .. })), "only the arrangement: {saved:?}");
    // Directional focus: from A right to C, whose column scrolls into view.
    r.focus(a);
    r.command(command::FOCUS_RIGHT);
    let deadline = Instant::now() + PATIENCE;
    while r.focused() != Some(c) {
        assert!(Instant::now() < deadline, "focus moved right to C");
        std::thread::sleep(Duration::from_millis(2));
    }
    r.wait_camera("C's column in view", |c, _| (c[0] - 400.0).abs() < 0.01);
    // Directional move: C trades places with A.
    r.command(command::MOVE_LEFT);
    r.wait_box(c, "C second", ([200.0, 0.0], [400.0, 480.0]));
    r.wait_box(a, "A third", ([600.0, 0.0], [400.0, 480.0]));
    // Mod + right drag of C's right edge (device 400, the camera at 400) sizes its column.
    r.wait_camera("the camera still at 400", |c, _| (c[0] - 400.0).abs() < 0.01);
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    r.stage.send(StageCtl::Modifiers { mods: Mods(Mods::SUPER) });
    r.stage.send(StageCtl::Pointer { output: 0, pos: [398.0, 240.0], kind: PointerCtl::Press { button: button::RIGHT } });
    r.stage.send(StageCtl::Pointer { output: 0, pos: [330.0, 240.0], kind: PointerCtl::Motion });
    r.stage.send(StageCtl::Pointer { output: 0, pos: [298.0, 240.0], kind: PointerCtl::Motion });
    r.stage.send(StageCtl::Pointer { output: 0, pos: [298.0, 240.0], kind: PointerCtl::Release { button: button::RIGHT } });
    r.stage.send(StageCtl::Modifiers { mods: Mods(0) });
    r.wait_box(c, "C 300 wide", ([150.0, 0.0], [300.0, 480.0]));
    r.wait_box(a, "A after it", ([500.0, 0.0], [400.0, 480.0]));
    let widths = r.arrangements().last().map(|a| a.columns.iter().map(|c| c.width).collect::<Vec<_>>());
    assert_eq!(widths, Some(vec![WidthSpec::Half, WidthSpec::Px(300.0), WidthSpec::Half]));
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_row_a_column_a_grid_and_the_tiled_view() {
    let mut r = start();
    let [a, b, c] = r.items;
    r.command(command::LAYOUT_ROW);
    r.wait_box(c, "C last of a row of three", ([-400.0 + 800.0 * 5.0 / 6.0, 0.0], [800.0 / 3.0, 480.0]));
    r.command(command::LAYOUT_COLUMN);
    r.wait_box(b, "B second of a column of three", ([0.0, 0.0], [800.0, 160.0]));
    r.command(command::LAYOUT_GRID);
    // Three in a 2 × 2 grid.
    r.wait_box(a, "A top left", ([-200.0, -120.0], [400.0, 240.0]));
    r.wait_box(c, "C bottom left", ([-200.0, 120.0], [400.0, 240.0]));
    // Back to scrolling columns, then the Tiled view: the strip at half zoom from its left edge.
    r.command(command::LAYOUT_COLUMNS);
    r.wait_box(c, "C in column 3", ([600.0, 0.0], [400.0, 480.0]));
    r.command(command::TILED_VIEW);
    r.wait_camera("half zoom", |c, z| z == 0.5 && (c[0] - 400.0).abs() < 0.01 && c[1] == 0.0);
    r.command(command::TILED_VIEW);
    r.wait_camera("full size", |c, z| z == 1.0 && c == [0.0, 0.0]);
    // Toggled off and on: the tiled layout used last.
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
    // At load: C alone in a third, A over B in a full-width column (A 100 px high).
    let tile = |p: Pid, height: HeightSpec| Tile { members: vec![p], active: 0, height };
    let arrangement = Arrangement {
        mode: TileMode::Columns,
        columns: vec![TileColumn { width: WidthSpec::Third, tiles: vec![tile(PIDS[2], HeightSpec::Auto(1.0))] }, TileColumn { width: WidthSpec::Full, tiles: vec![tile(PIDS[0], HeightSpec::Px(100.0)), tile(PIDS[1], HeightSpec::Auto(1.0))] }],
        ..Arrangement::default()
    };
    let ws = r.ws;
    let loaded = arrangement.clone();
    r.call(move |s| s.set_arrangement(ws, &loaded));
    let third = 800.0f32 / 3.0;
    r.wait_box(c, "C in a third", ([-400.0 + f64::from(third) * 0.5, 0.0], [third, 480.0]));
    r.wait_box(a, "A on top of the full column", ([-400.0 + f64::from(third) + 400.0, -190.0], [800.0, 100.0]));
    r.wait_box(b, "B under it", ([-400.0 + f64::from(third) + 400.0, 50.0], [800.0, 380.0]));
    assert!(r.saved().is_empty(), "loading saves nothing");
    // An undo that turns it off: replayed, everything back.
    let off = Arrangement { mode: TileMode::Off, ..arrangement };
    let replayed = r.call(move |s| s.replay(&[SceneOp::SetWorkspace { pid: WS, value: WorkspaceValue::Arrangement(Box::new(off)) }]));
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
    // The Program gives each placement's whole flags at load.
    r.call(move |s| {
        for i in [a, b, c] {
            s.set_item_flags(i, F(0));
        }
    });
    let flags_saved = |r: &mut Rig| -> Vec<(Pid, u32)> {
        r.saved().into_iter().flat_map(|b| b.ops).filter_map(|op| match op {
            SceneOp::SetPlacement { pid, value: PlacementValue::Flags(f) } => Some((pid, f.0)),
            _ => None,
        }).collect()
    };
    r.command(command::LAYOUT_COLUMNS);
    r.wait_box(c, "C in column 3", ([600.0, 0.0], [400.0, 480.0]));
    // B floats: its own box again, out of the strip; C closes up. Floating again: back at the end.
    r.focus(b);
    r.command(command::TOGGLE_FLOATING);
    r.wait_box(b, "B floating where it was", ([0.0, 120.0], [120.0, 80.0]));
    r.wait_box(c, "C in column 2", ([200.0, 0.0], [400.0, 480.0]));
    assert_eq!(flags_saved(&mut r), vec![(PIDS[1], F::FLOATING)]);
    r.command(command::TOGGLE_FLOATING);
    r.wait_box(b, "B tiled again, last", ([600.0, 0.0], [400.0, 480.0]));
    assert_eq!(flags_saved(&mut r), vec![(PIDS[1], 0)]);
    // A maximised in scrolling columns: its column takes the whole width; and back.
    r.focus(a);
    r.command(command::TOGGLE_MAXIMISED);
    r.wait_box(a, "A's column full width", ([0.0, 0.0], [800.0, 480.0]));
    r.wait_box(c, "C after it", ([600.0, 0.0], [400.0, 480.0]));
    r.command(command::TOGGLE_MAXIMISED);
    r.wait_box(a, "A half again", ([-200.0, 0.0], [400.0, 480.0]));
    // A fullscreen: it fills the output above everything, its slot kept; and back to it.
    r.command(command::TOGGLE_FULLSCREEN);
    r.wait_box(a, "A filling the output", ([400.0, 240.0], [800.0, 480.0]));
    r.wait_box(c, "C kept in column 2", ([200.0, 0.0], [400.0, 480.0]));
    r.command(command::TOGGLE_FULLSCREEN);
    r.wait_box(a, "A back in its slot", ([-200.0, 0.0], [400.0, 480.0]));
    assert_eq!(flags_saved(&mut r), vec![(PIDS[0], F::MAXIMISED), (PIDS[0], 0), (PIDS[0], F::FULLSCREEN), (PIDS[0], 0)]);
    // C minimised: hidden and out of the strip, B closing up; the Program's flags show it again.
    r.focus(c);
    r.command(command::MINIMISE);
    r.wait_box(b, "B in column 2", ([200.0, 0.0], [400.0, 480.0]));
    assert_eq!(flags_saved(&mut r), vec![(PIDS[2], F::MINIMISED)]);
    r.call(move |s| s.set_item_flags(c, F(0)));
    r.wait_box(c, "C shown and tiled again", ([600.0, 0.0], [400.0, 480.0]));
    // On a free canvas, maximised fills the work rectangle and gives the element back; an undo's
    // replayed flags do the same.
    r.command(command::LAYOUT_FREE);
    r.wait_box(b, "B back", ([0.0, 120.0], [120.0, 80.0]));
    r.focus(b);
    r.command(command::TOGGLE_MAXIMISED);
    r.wait_box(b, "B filling the work rectangle", ([400.0, 240.0], [800.0, 480.0]));
    r.command(command::TOGGLE_MAXIMISED);
    r.wait_box(b, "B where it was", ([0.0, 120.0], [120.0, 80.0]));
    let _ = r.saved();
    let flags = |f: u32| vec![SceneOp::SetPlacement { pid: PIDS[1], value: PlacementValue::Flags(F(f)) }];
    assert_eq!(r.call(move |s| s.replay(&flags(F::FULLSCREEN))).applied, vec![0]);
    r.wait_box(b, "B fullscreen", ([400.0, 240.0], [800.0, 480.0]));
    assert_eq!(r.call(move |s| s.replay(&flags(0))).applied, vec![0]);
    r.wait_box(b, "B back again", ([0.0, 120.0], [120.0, 80.0]));
    assert!(flags_saved(&mut r).is_empty(), "a replay saves nothing");
    r.stage.stop().expect("clean stop");
}
