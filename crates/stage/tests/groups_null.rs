//! Compact groups as tabs, scratch items and the most-recently-used switcher (C2 d; DS-87, DS-88,
//! DS-89) on a Stage with no GPU. The test plays Content (commands, requests, the ordered ring)
//! and the Program (calls on the Stage thread).

use lince_scene::{Arrangement, Batch, BatchSink, Pid, PlacementFlags as F, PlacementValue, SceneOp, WorkspaceValue};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PointerCtl, Stage};
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::screen::command;
use lince_wire::{ContentEnds, ItemId, Mods, Placed, ShellRequest, SwitchEntry, SwitcherEvent, Txn, UiEvent, button};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
const WS: Pid = Pid(0xC00);
const PIDS: [Pid; 3] = [Pid(0xA00), Pid(0xA01), Pid(0xA02)];
const TAB: u32 = 0xff09;
const SUPER_L: u32 = 0xffeb;
const ESCAPE: u32 = 0xff1b;
const RETURN: u32 = 0xff0d;
const UP: u32 = 0xff52;
const DOWN: u32 = 0xff54;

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

/// A saved column: its tiles, each its members and the one shown.
type Column = Vec<(Vec<Pid>, u16)>;

impl Rig {
    fn call<R: Send + 'static>(&mut self, f: impl FnOnce(&mut Stage<NullHost>) -> R + Send + 'static) -> R {
        let (tx, rx) = mpsc::channel();
        self.calls.lock().expect("calls").push_back(Box::new(move |s| {
            let _ = tx.send(f(s));
        }));
        rustix::io::write(&self.kick, &1u64.to_ne_bytes()).expect("kick");
        rx.recv_timeout(PATIENCE).expect("the Stage ran the call")
    }

    fn request(&mut self, req: ShellRequest) {
        self.turn += 1;
        self.content.txn_tx.send(Box::new(Txn { turn: self.turn, shell: vec![req], ..Default::default() }));
        self.content.txn_tx.flush();
    }

    fn command(&mut self, cmd: u32) {
        self.request(ShellRequest::Command { command: cmd });
    }

    fn key(&mut self, keysym: u32, pressed: bool, mods: u32) {
        self.stage.send(StageCtl::KeyEvent { keysym, code: 0, pressed, repeat: false, mods: Mods(mods), text: None, t_dev: lince_wire::now_ns() });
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

    /// Whether `item` is hidden, and the workspace it is in.
    fn state(&mut self, item: ItemId) -> (bool, u8) {
        self.call(move |s| {
            let row = s.item_row(item).expect("row");
            (s.shell().placements.hidden(row), s.shell().placements.workspace[row as usize])
        })
    }

    fn wait_hidden(&mut self, item: ItemId, what: &str, hidden: bool) {
        let deadline = Instant::now() + PATIENCE;
        while self.state(item).0 != hidden {
            assert!(Instant::now() < deadline, "{what}");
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

    /// The arrangements saved since the last look: each column's tiles as (members, the one shown).
    fn arrangements(&mut self) -> Vec<Vec<Column>> {
        let shape = |a: Arrangement| a.columns.iter().map(|c| c.tiles.iter().map(|t| (t.members.clone(), t.active)).collect()).collect();
        self.saved()
            .into_iter()
            .flat_map(|b| b.ops)
            .filter_map(|op| match op {
                SceneOp::SetWorkspace { pid: WS, value: WorkspaceValue::Arrangement(a) } => Some(shape(*a)),
                _ => None,
            })
            .collect()
    }

    /// The flags saved since the last look.
    fn flags_saved(&mut self) -> Vec<(Pid, u32)> {
        self.saved()
            .into_iter()
            .flat_map(|b| b.ops)
            .filter_map(|op| match op {
                SceneOp::SetPlacement { pid, value: PlacementValue::Flags(f) } => Some((pid, f.0)),
                _ => None,
            })
            .collect()
    }

    fn focus(&mut self, item: ItemId) {
        self.stage.send(StageCtl::Focus { item });
        self.wait_focus(Some(item), "the keyboard on the item");
    }

    fn focused(&mut self) -> Option<ItemId> {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("probe").focus_item
    }

    fn wait_focus(&mut self, item: Option<ItemId>, what: &str) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let f = self.focused();
            if f == item {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: the keyboard is on {f:?}, want {item:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The next event of the ordered ring that `pick` takes.
    fn event<T>(&mut self, what: &str, pick: impl Fn(&UiEvent) -> Option<T>) -> T {
        let deadline = Instant::now() + PATIENCE;
        loop {
            while let Some(e) = self.content.ui_rx.recv() {
                if let Some(t) = pick(&e) {
                    return t;
                }
            }
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The next compact group Content hears of: its name, its members and the one shown.
    fn group(&mut self, what: &str) -> (u32, Vec<Placed>, u32) {
        let ws = self.ws;
        self.event(what, |e| match e {
            UiEvent::TileGroup { workspace, group, members, active } if *workspace == ws => Some((*group, members.clone(), *active)),
            _ => None,
        })
    }

    fn switcher(&mut self, what: &str) -> SwitcherEvent {
        self.event(what, |e| match e {
            UiEvent::Switcher(s) => Some(s.clone()),
            _ => None,
        })
    }
}

/// The canvas (view 0, 800 × 480 at zoom 1 on the origin: device = world + (400, 240)) over
/// workspace `WS`; A, B, C saved: A 200 × 100 at (−250, −100), B 120 × 80 at (0, 120), C 300 × 60 at
/// (250, 0). In scrolling columns each takes half the width: A at (−200, 0), B at (200, 0), C at
/// (600, 0), 400 × 480 each.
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
            s.set_item_flags(*i, F(0));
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

const SLOT: [f32; 2] = [400.0, 480.0];

#[test]
fn members_of_a_compact_group_share_a_tile_and_one_shows() {
    let mut r = start();
    let [a, b, c] = r.items;
    let tabs = |items: &[ItemId]| items.iter().map(|&i| Placed::Item(i)).collect::<Vec<_>>();
    r.command(command::LAYOUT_COLUMNS);
    r.wait_box(c, "C in column 3", ([600.0, 0.0], SLOT));
    let _ = r.saved();
    // B joins A's tile as the member shown: A waits hidden, C closes up, Content hears the group.
    r.focus(b);
    r.command(command::TAB_JOIN_LEFT);
    r.wait_box(b, "B in A's tile", ([-200.0, 0.0], SLOT));
    r.wait_box(c, "C in column 2", ([200.0, 0.0], SLOT));
    r.wait_hidden(a, "A waits hidden", true);
    let (g, members, active) = r.group("the group formed");
    assert_eq!((members, active), (tabs(&[a, b]), 1));
    assert_eq!(r.arrangements(), vec![vec![vec![(vec![PIDS[0], PIDS[1]], 1)], vec![(vec![PIDS[2]], 0)]]], "one saved action");
    assert_eq!(r.focused(), Some(b), "B keeps the keyboard");
    // The next member shows and takes the keyboard, round the tile; nothing is saved by that.
    r.command(command::TAB_NEXT);
    r.wait_hidden(b, "B waits", true);
    r.wait_hidden(a, "A shows", false);
    r.wait_box(a, "A in the tile", ([-200.0, 0.0], SLOT));
    r.wait_focus(Some(a), "A takes the keyboard");
    assert_eq!(r.group("the shown member changed"), (g, tabs(&[a, b]), 0));
    r.command(command::TAB_PREVIOUS);
    r.wait_hidden(a, "A waits again", true);
    r.wait_focus(Some(b), "B takes the keyboard");
    assert_eq!(r.group("round the tile"), (g, tabs(&[a, b]), 1));
    assert!(r.arrangements().is_empty(), "which member shows is not a saved action");
    // The keyboard coming to a waiting member shows it.
    r.focus(a);
    r.wait_hidden(a, "A shows with the keyboard", false);
    r.wait_hidden(b, "B waits", true);
    assert_eq!(r.group("shown by focus"), (g, tabs(&[a, b]), 0));
    // A moves later among the members and stays the one shown.
    r.command(command::TAB_MOVE_LATER);
    assert_eq!(r.group("the order changed"), (g, tabs(&[b, a]), 1));
    assert_eq!(r.arrangements(), vec![vec![vec![(vec![PIDS[1], PIDS[0]], 1)], vec![(vec![PIDS[2]], 0)]]]);
    // A leaves the group for a column of its own after it: B shows again, the group ends.
    r.command(command::TAB_DETACH);
    r.wait_box(a, "A in column 2", ([200.0, 0.0], SLOT));
    r.wait_box(c, "C in column 3", ([600.0, 0.0], SLOT));
    r.wait_hidden(b, "B shows again", false);
    assert_eq!(r.group("the group ended"), (g, Vec::new(), 0));
    assert_eq!(r.focused(), Some(a));
    // All three in one tile, then the group dissolved: a column each, in the members' order.
    r.focus(c);
    r.command(command::TAB_JOIN_LEFT);
    r.command(command::TAB_JOIN_LEFT);
    r.wait_box(c, "C in B's tile", ([-200.0, 0.0], SLOT));
    r.focus(a);
    r.command(command::TAB_JOIN_LEFT);
    r.wait_box(a, "A in the one tile", ([-200.0, 0.0], SLOT));
    r.wait_hidden(b, "B waits", true);
    r.wait_hidden(c, "C waits", true);
    let _ = r.arrangements();
    r.command(command::TAB_DISSOLVE);
    r.wait_box(b, "B first", ([-200.0, 0.0], SLOT));
    r.wait_box(c, "C second", ([200.0, 0.0], SLOT));
    r.wait_box(a, "A third", ([600.0, 0.0], SLOT));
    for i in [a, b, c] {
        r.wait_hidden(i, "every member shows", false);
    }
    assert_eq!(r.arrangements().last(), Some(&vec![vec![(vec![PIDS[1]], 0)], vec![(vec![PIDS[2]], 0)], vec![(vec![PIDS[0]], 0)]]));
    // On a free canvas every member shows at its own place; tiled again, the group is back.
    r.focus(b);
    r.command(command::TAB_JOIN_RIGHT);
    r.wait_hidden(c, "C waits behind B", true);
    while r.content.ui_rx.recv().is_some() {}
    r.command(command::LAYOUT_FREE);
    r.wait_box(c, "C back where it was", ([250.0, 0.0], [300.0, 60.0]));
    r.wait_hidden(c, "C shows on the free canvas", false);
    r.wait_box(b, "B back where it was", ([0.0, 120.0], [120.0, 80.0]));
    let (old, members, _) = r.group("the group ended with tiling");
    assert!(members.is_empty());
    r.command(command::TOGGLE_TILING);
    r.wait_box(b, "B in its tile again", ([-200.0, 0.0], SLOT));
    r.wait_hidden(c, "C waits again", true);
    let (new, members, active) = r.group("the group is back");
    assert_eq!((members, active), (tabs(&[c, b]), 1));
    assert_ne!(new, old, "under a new name");
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_tab_strip_is_an_element_kept_in_a_band_above_its_groups_tile() {
    let mut r = start();
    let [a, b, c] = r.items;
    let ws = r.ws;
    r.command(command::LAYOUT_COLUMNS);
    r.wait_box(c, "C in column 3", ([600.0, 0.0], SLOT));
    r.focus(b);
    r.command(command::TAB_JOIN_LEFT);
    let (g, ..) = r.group("the group formed");
    // Content's tab strip: an element declared and given the band in one transaction — it never
    // takes a tile of its own. 28 px at the top of the tile, the shown member the rest.
    let strip = r.call(move |s| {
        let strip = s.add_item(ws, Pose::flat(0.0, -400.0), [50.0, 10.0, 0.0], 0xFF40_4040, Authority::Authored).expect("the strip");
        s.set_tab_strip(strip, g, 28.0);
        strip
    });
    let band = |x: f64, w: f32| ([x, -226.0], [w, 28.0]);
    let rest = |x: f64, w: f32| ([x, 14.0], [w, 452.0]);
    r.wait_box(strip, "the strip in its band", band(-200.0, 400.0));
    r.wait_box(b, "B below it", rest(-200.0, 400.0));
    r.wait_box(c, "C keeps its whole tile", ([200.0, 0.0], SLOT));
    // The pointer never moves the strip: a right-button drag — which moves any other element —
    // on its row (output (200, 14)) leaves it in its band.
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    r.stage.send(StageCtl::Pointer { output: 0, pos: [200.0, 14.0], kind: PointerCtl::Press { button: button::RIGHT } });
    r.stage.send(StageCtl::Pointer { output: 0, pos: [260.0, 60.0], kind: PointerCtl::Motion });
    r.stage.send(StageCtl::Pointer { output: 0, pos: [300.0, 90.0], kind: PointerCtl::Motion });
    r.barrier();
    assert_eq!(r.item_box(strip), Some(band(-200.0, 400.0)), "not dragged along");
    r.stage.send(StageCtl::Pointer { output: 0, pos: [300.0, 90.0], kind: PointerCtl::Release { button: button::RIGHT } });
    r.barrier();
    assert_eq!(r.item_box(strip), Some(band(-200.0, 400.0)));
    // Another member shown takes the same rest; the strip stays.
    r.command(command::TAB_NEXT);
    r.wait_box(a, "A below the strip", rest(-200.0, 400.0));
    assert_eq!(r.item_box(strip), Some(band(-200.0, 400.0)));
    // The column widens: the strip and the member follow the tile.
    r.command(command::COLUMN_WIDTH_NEXT);
    let w = 800.0f32 * 2.0 / 3.0;
    let x = -400.0 + f64::from(w) * 0.5;
    r.wait_box(strip, "the strip as wide as the tile", band(x, w));
    r.wait_box(a, "A as wide as the tile", rest(x, w));
    // The shown member fills the output: the strip waits hidden, and comes back with the tile.
    r.command(command::TOGGLE_FULLSCREEN);
    r.wait_box(a, "A fills the output", ([400.0, 240.0], [800.0, 480.0]));
    r.wait_hidden(strip, "the strip waits", true);
    r.command(command::TOGGLE_FULLSCREEN);
    r.wait_box(a, "A back below the strip", rest(x, w));
    r.wait_hidden(strip, "the strip is back", false);
    // The group ends: the strip is hidden and dismissed, the member has the whole tile.
    while r.content.ui_rx.recv().is_some() {}
    r.command(command::TAB_DETACH);
    r.wait_box(b, "B has its whole tile", ([x, 0.0], [w, 480.0]));
    r.wait_hidden(strip, "the strip is hidden", true);
    let dismissed = r.event("the strip is dismissed", |e| match e {
        UiEvent::PopupDismissed { popup } => Some(*popup),
        _ => None,
    });
    assert_eq!(dismissed, strip);
    // A strip for a group that is not there is ignored.
    let ignored = r.call(move |s| {
        let before = s.counters().requests_ignored;
        s.set_tab_strip(strip, g, 28.0);
        s.counters().requests_ignored - before
    });
    assert_eq!(ignored, 1);
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_scratch_item_is_parked_until_called() {
    let mut r = start();
    let [a, b, c] = r.items;
    let ws = r.ws;
    // A becomes a scratch item: parked at once (hidden), the keyboard gone from it; saved as its
    // flags.
    r.focus(a);
    r.command(command::TOGGLE_SCRATCH);
    r.wait_hidden(a, "A is parked", true);
    r.wait_focus(None, "the keyboard left it");
    assert_eq!(r.flags_saved(), vec![(PIDS[0], F::SCRATCH)]);
    // Called: shown at the centre of the view, at its own size, with the keyboard; nothing saved.
    r.command(command::SCRATCH_CALL);
    r.wait_box(a, "A at the centre of the view", ([0.0, 0.0], [200.0, 100.0]));
    r.wait_hidden(a, "A shows", false);
    r.wait_focus(Some(a), "A has the keyboard");
    // Called again with the keyboard on it: parked, back where it was.
    r.command(command::SCRATCH_CALL);
    r.wait_hidden(a, "A is parked again", true);
    r.wait_box(a, "A where it was", ([-250.0, -100.0], [200.0, 100.0]));
    assert!(r.saved().is_empty(), "a call saves nothing");
    // Two scratch items are called in turn, the one parked longest ago first.
    r.focus(c);
    r.command(command::TOGGLE_SCRATCH);
    r.wait_hidden(c, "C is parked", true);
    r.command(command::SCRATCH_CALL);
    r.wait_hidden(a, "A is called first", false);
    r.command(command::SCRATCH_CALL);
    r.wait_hidden(a, "A is parked", true);
    r.command(command::SCRATCH_CALL);
    r.wait_hidden(c, "then C", false);
    r.wait_box(c, "C at the centre", ([0.0, 0.0], [300.0, 60.0]));
    assert!(r.state(a).0, "A stays parked");
    // C stops being a scratch item while called: an ordinary element again, where it was.
    let _ = r.saved();
    r.command(command::TOGGLE_SCRATCH);
    r.wait_box(c, "C back at its own place", ([250.0, 0.0], [300.0, 60.0]));
    assert!(!r.state(c).0, "C shows");
    assert_eq!(r.flags_saved(), vec![(PIDS[2], 0)]);
    // Tiled: a parked scratch item takes no tile; called, it shows above the tiles at its own
    // size.
    r.command(command::LAYOUT_COLUMNS);
    r.wait_box(b, "B in column 1", ([-200.0, 0.0], SLOT));
    r.wait_box(c, "C in column 2", ([200.0, 0.0], SLOT));
    r.command(command::SCRATCH_CALL);
    r.wait_box(a, "A above the tiles", ([0.0, 0.0], [200.0, 100.0]));
    r.wait_hidden(a, "A shows", false);
    assert_eq!(r.item_box(b), Some(([-200.0, 0.0], SLOT)), "the tiles stay");
    r.command(command::SCRATCH_CALL);
    r.wait_hidden(a, "A is parked", true);
    // Called from another workspace it comes there, and goes back when parked.
    let w2 = r.call(move |s| {
        let w2 = s.add_workspace();
        s.set_workspace_order(&[ws, w2]);
        w2
    });
    r.command(command::WORKSPACE_NEXT);
    r.command(command::SCRATCH_CALL);
    r.wait_hidden(a, "A shows on the other workspace", false);
    assert_eq!(r.state(a).1, w2);
    r.wait_box(a, "A at the centre of that view", ([0.0, 0.0], [200.0, 100.0]));
    r.command(command::SCRATCH_CALL);
    r.wait_hidden(a, "A is parked", true);
    assert_eq!(r.state(a).1, ws, "back in its own workspace");
    r.wait_box(a, "and at its own place", ([-250.0, -100.0], [200.0, 100.0]));
    r.stage.stop().expect("clean stop");
}

#[test]
fn the_switcher_steps_through_what_was_used_last_and_shows_the_one_chosen() {
    let mut r = start();
    let [a, b, c] = r.items;
    let ws = r.ws;
    let entries = |items: &[ItemId], ws: u8| items.iter().map(|&i| SwitchEntry { target: Placed::Item(i), workspace: ws }).collect::<Vec<_>>();
    for i in [a, b, c] {
        r.focus(i);
    }
    while r.content.ui_rx.recv().is_some() {}
    // The logo key held with Tab opens a session on the one used before this one; Tab again
    // steps on; letting the logo key go shows the one chosen.
    r.key(TAB, true, Mods::SUPER);
    assert_eq!(r.switcher("a session opens"), SwitcherEvent::Opened { entries: entries(&[c, b, a], ws), selected: 1, output: 0 });
    r.key(TAB, false, Mods::SUPER);
    r.key(TAB, true, Mods::SUPER);
    assert_eq!(r.switcher("Tab steps on"), SwitcherEvent::Moved { selected: 2 });
    r.key(TAB, false, Mods::SUPER);
    assert_eq!(r.focused(), Some(c), "nothing changes while the session is open");
    r.key(SUPER_L, false, 0);
    assert_eq!(r.switcher("the session ends"), SwitcherEvent::Closed { chosen: Some(SwitchEntry { target: Placed::Item(a), workspace: ws }) });
    r.wait_focus(Some(a), "A is shown and has the keyboard");
    // Pressed once and let go: the one used before (now C). Shift steps back.
    r.key(TAB, true, Mods::SUPER);
    assert_eq!(r.switcher("opens"), SwitcherEvent::Opened { entries: entries(&[a, c, b], ws), selected: 1, output: 0 });
    r.key(0xfe20, true, Mods::SUPER | Mods::SHIFT);
    assert_eq!(r.switcher("Shift+Tab steps back"), SwitcherEvent::Moved { selected: 0 });
    r.key(DOWN, true, Mods::SUPER);
    assert_eq!(r.switcher("an arrow steps on"), SwitcherEvent::Moved { selected: 1 });
    r.key(DOWN, true, Mods::SUPER);
    r.key(UP, true, Mods::SUPER);
    assert_eq!((r.switcher("down"), r.switcher("and up")), (SwitcherEvent::Moved { selected: 2 }, SwitcherEvent::Moved { selected: 1 }));
    r.key(RETURN, true, Mods::SUPER);
    assert_eq!(r.switcher("Return chooses"), SwitcherEvent::Closed { chosen: Some(SwitchEntry { target: Placed::Item(c), workspace: ws }) });
    r.wait_focus(Some(c), "C has the keyboard");
    r.key(SUPER_L, false, 0);
    // Escape ends a session with nothing changed.
    r.key(TAB, true, Mods::SUPER);
    assert!(matches!(r.switcher("opens"), SwitcherEvent::Opened { selected: 1, .. }));
    r.key(ESCAPE, true, Mods::SUPER);
    assert_eq!(r.switcher("Escape abandons it"), SwitcherEvent::Closed { chosen: None });
    r.key(SUPER_L, false, 0);
    r.barrier();
    assert_eq!(r.focused(), Some(c));
    // Run with no modifier held (a button), the command switches at once: to the one before, A.
    r.command(command::SWITCH_RECENT);
    r.wait_focus(Some(a), "a button switches at once");
    // A minimised element is listed, and choosing it shows it again; saved as its flags.
    r.focus(b);
    r.command(command::MINIMISE);
    r.wait_hidden(b, "B is minimised", true);
    r.wait_focus(Some(a), "the keyboard goes back to what had it");
    let _ = r.saved();
    r.request(ShellRequest::Activate { target: Placed::Item(b) });
    r.wait_hidden(b, "B shows again", false);
    r.wait_focus(Some(b), "and has the keyboard");
    assert_eq!(r.flags_saved(), vec![(PIDS[1], 0)]);
    // An element of a workspace no output shows: its workspace is shown, then it has the keyboard.
    let (w2, d) = r.call(move |s| {
        let w2 = s.add_workspace();
        (w2, s.add_item(w2, Pose::flat(0.0, 0.0), [50.0, 50.0, 0.0], 0xFF30_3030, Authority::Authored).expect("d"))
    });
    while r.content.ui_rx.recv().is_some() {}
    r.key(TAB, true, Mods::SUPER);
    let SwitcherEvent::Opened { entries: listed, .. } = r.switcher("opens") else { panic!("a session") };
    assert_eq!(listed.last(), Some(&SwitchEntry { target: Placed::Item(d), workspace: w2 }), "never used: after the others");
    r.key(TAB, true, Mods::SUPER | Mods::SHIFT);
    r.key(TAB, true, Mods::SUPER | Mods::SHIFT);
    r.key(SUPER_L, false, 0);
    let shown = r.event("its workspace is shown", |e| match e {
        UiEvent::WorkspaceShown { workspace, .. } => Some(*workspace),
        _ => None,
    });
    assert_eq!(shown, w2);
    r.wait_focus(Some(d), "D has the keyboard");
    r.stage.stop().expect("clean stop");
}

#[test]
fn tiles_join_into_one_group_by_a_request_as_one_saved_action() {
    let mut r = start();
    let [a, b, c] = r.items;
    r.command(command::LAYOUT_COLUMNS);
    r.wait_box(c, "C in column 3", ([600.0, 0.0], SLOT));
    let _ = r.saved();
    while r.content.ui_rx.recv().is_some() {}
    // B and C join A's tile, in the order given; A, named among the members too, is skipped. The
    // tile keeps showing A.
    r.request(ShellRequest::JoinTile { members: vec![Placed::Item(b), Placed::Item(a), Placed::Item(c)], into: Placed::Item(a) });
    let (_, members, active) = r.group("the group formed");
    assert_eq!((members, active), (vec![Placed::Item(a), Placed::Item(b), Placed::Item(c)], 0));
    r.wait_hidden(b, "B waits behind A", true);
    r.wait_hidden(c, "C waits behind A", true);
    r.wait_box(a, "A keeps its tile", ([-200.0, 0.0], SLOT));
    assert_eq!(r.arrangements(), vec![vec![vec![(vec![PIDS[0], PIDS[1], PIDS[2]], 0)]]], "one saved action");
    // Asked again, nothing moves: nothing is saved and nothing is said.
    r.request(ShellRequest::JoinTile { members: vec![Placed::Item(b), Placed::Item(c)], into: Placed::Item(a) });
    assert!(r.arrangements().is_empty());
    // What is no tile is skipped: C detached and floating does not join back.
    r.request(ShellRequest::Activate { target: Placed::Item(c) });
    r.wait_focus(Some(c), "C shown, with the keyboard");
    r.command(command::TAB_DETACH);
    r.wait_box(c, "C in a column of its own", ([200.0, 0.0], SLOT));
    r.command(command::TOGGLE_FLOATING);
    r.barrier();
    let _ = r.saved();
    r.request(ShellRequest::JoinTile { members: vec![Placed::Item(c)], into: Placed::Item(a) });
    assert!(r.arrangements().is_empty(), "a floating element is no tile");
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_session_whose_entry_goes_tells_its_list_again_and_ends_when_none_is_left() {
    let mut r = start();
    let [a, b, c] = r.items;
    let ws = r.ws;
    let entries = |items: &[ItemId], ws: u8| items.iter().map(|&i| SwitchEntry { target: Placed::Item(i), workspace: ws }).collect::<Vec<_>>();
    for i in [a, b, c] {
        r.focus(i);
    }
    while r.content.ui_rx.recv().is_some() {}
    r.key(TAB, true, Mods::SUPER);
    assert_eq!(r.switcher("a session opens"), SwitcherEvent::Opened { entries: entries(&[c, b, a], ws), selected: 1, output: 0 });
    // An entry that is not the chosen one goes: the list again, the choice still on B.
    r.request(ShellRequest::Remove { items: vec![a] });
    assert_eq!(r.switcher("the list without A"), SwitcherEvent::Opened { entries: entries(&[c, b], ws), selected: 1, output: 0 });
    // The chosen one goes: the list again, the choice on what is left.
    r.request(ShellRequest::Remove { items: vec![b] });
    assert_eq!(r.switcher("the list without B"), SwitcherEvent::Opened { entries: entries(&[c], ws), selected: 0, output: 0 });
    // The last one goes: the session ends with nothing chosen.
    r.request(ShellRequest::Remove { items: vec![c] });
    assert_eq!(r.switcher("no entry left"), SwitcherEvent::Closed { chosen: None });
    r.key(SUPER_L, false, 0);
    r.stage.stop().expect("clean stop");
}
