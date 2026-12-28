use lince_scene::Pid;
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::moves::{Moved, MovedPlacement, WorkspaceMove};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::shell::workspaces::WorkspacesCtl;
use lince_stage::stage::Stage;
use lince_stage::stage::proto::StageCtl;
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::screen::{ScreenPin, command};
use lince_wire::{ContentEnds, ItemId, ShellRequest, Txn, UiEvent};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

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
    turn: u64,
}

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

    fn command(&mut self, cmd: u32) {
        self.turn += 1;
        let txn = Box::new(Txn {
            turn: self.turn,
            shell: vec![ShellRequest::Command { command: cmd }],
            ..Default::default()
        });
        self.content.txn_tx.send(txn);
        self.content.txn_tx.flush();
    }

    fn send(&mut self, req: ShellRequest) {
        self.turn += 1;
        self.content.txn_tx.send(Box::new(Txn {
            turn: self.turn,
            shell: vec![req],
            ..Default::default()
        }));
        self.content.txn_tx.flush();
    }

    fn take_move(&mut self) -> WorkspaceMove {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(m) = self.call(|s| s.take_workspace_moves()).pop() {
                return m;
            }
            assert!(Instant::now() < deadline, "a move was queued");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn refused(&mut self, cmd: u32) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            while let Some(e) = self.content.ui_rx.recv() {
                if let UiEvent::CommandRefused { command, reason } = e {
                    assert_eq!(command, cmd, "unexpected notice: {reason}");
                    return reason.to_string();
                }
            }
            assert!(Instant::now() < deadline, "the refusal of {cmd:#x}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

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

fn start() -> (Rig, [ItemId; 3], [u8; 3], [Pid; 3]) {
    start_with(NullStageConfig::default())
}

fn start_with(config: NullStageConfig) -> (Rig, [ItemId; 3], [u8; 3], [Pid; 3]) {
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
    let pids = [Pid::generate(), Pid::generate(), Pid::generate()];
    let ws_pids = [Pid::generate(), Pid::generate(), Pid::generate()];
    let (stage, _grants, (items, spaces)) =
        spawn_null_with(config, ends, move |s| {
            let spaces = [s.add_workspace(), s.add_workspace(), s.add_workspace()];
            let v = s.add_view(0, spaces[0]);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_workspace_order(&spaces);
            for (k, &w) in spaces.iter().enumerate() {
                s.set_workspace_pid(w, ws_pids[k]);
            }
            let item = |s: &mut Stage<NullHost>, x: f64| {
                s.add_item(
                    spaces[0],
                    Pose::flat(x, 0.0),
                    [60.0, 30.0, 0.0],
                    0xFF20_2020,
                    Authority::Authored,
                )
                .expect("item")
            };
            let items = [item(s, -200.0), item(s, 0.0), item(s, 200.0)];
            s.set_item_pid(items[0], pids[0]);
            s.set_item_pid(items[2], pids[2]);
            ((items, spaces), ext)
        })
        .expect("stage");
    (
        Rig {
            stage,
            content,
            calls,
            kick,
            turn: 0,
        },
        items,
        spaces,
        [ws_pids[1], pids[0], pids[2]],
    )
}

#[test]
fn selection_follows_a_sand_between_visible_workspaces_and_clears_when_hidden() {
    let mut config = NullStageConfig::default();
    let mut second = config.outputs[0].clone();
    second.name = "External".into();
    config.outputs.push(second);
    let (mut r, [item, _, _], [a, b, _], _) = start_with(config);
    r.call(move |s| s.add_view(1, b));
    r.send(ShellRequest::Select { items: vec![item] });
    for destination in [1, 2] {
        r.command(command::move_to_workspace(destination));
        let movement = r.take_move();
        r.call(move |s| s.carry_out_workspace_move(&movement));
    }
    let deadline = Instant::now() + PATIENCE;
    let mut seen = Vec::new();
    while seen.len() < 3 {
        while let Some(event) = r.content.ui_rx.recv() {
            if let UiEvent::Selection {
                items, workspace, ..
            } = event
            {
                seen.push((items, workspace));
            }
        }
        assert!(Instant::now() < deadline, "selection receipts {seen:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        seen,
        [(vec![item], Some(a)), (vec![item], Some(b)), (vec![], None)]
    );
    r.stage.stop().expect("clean stop");
}

#[test]
fn monitor_and_numbered_moves_keep_the_focused_or_selected_group_together() {
    use lince_scene::{SceneOp, ZAt};
    use lince_stage::shell::LayoutEdit;

    let mut cfg = NullStageConfig::default();
    let mut external = cfg.outputs[0].clone();
    external.name = "External".into();
    cfg.outputs.push(external);
    let (mut r, [area, other, sand], [a, b, _], [b_pid, area_pid, sand_pid]) = start_with(cfg);
    let group = Pid::generate();
    let (tx, rx) = mpsc::channel();
    r.call(move |s| {
        s.add_view(1, b);
        s.restore_item_group(area, group);
        s.restore_item_group(sand, group);
        s.set_hidden(s.item_row(area).unwrap(), true);
        s.set_gesture_sink(move |g| tx.send(g.edit).unwrap());
    });
    r.focus(sand);
    r.command(command::ITEM_MONITOR_RIGHT);
    let movement = r.take_move();
    let expected = [
        MovedPlacement {
            what: Moved::Item(area),
            pid: Some(area_pid),
        },
        MovedPlacement {
            what: Moved::Item(sand),
            pid: Some(sand_pid),
        },
    ];
    assert_eq!(movement.placements, expected);
    r.call(move |s| assert!(s.submit_workspace_move(&movement)));
    let LayoutEdit::Transfer { source, movement } = rx.recv_timeout(PATIENCE).unwrap() else {
        panic!("expected one group transfer")
    };
    assert_eq!(source.len(), 2);
    let from = source[0].1;
    assert_eq!(source, [(area_pid, from), (sand_pid, from)]);
    assert_eq!(movement.to_pid, Some(b_pid));
    r.call(move |s| {
        assert_eq!(s.workspace_of_pid(from), Some(a));
        let ops = [area_pid, sand_pid].map(|pid| SceneOp::Stack {
            pid,
            workspace: b_pid,
            at: ZAt::Top,
        });
        assert!(s.replay(&ops).skipped.is_empty());
        assert_eq!(s.active_workspace(), Some(b));
        assert_eq!(s.item_workspace(area), Some(b));
        assert_eq!(s.item_workspace(sand), Some(b));
        assert_eq!(s.item_workspace(other), Some(a));
        s.set_hidden(s.item_row(area).unwrap(), false);
    });
    r.send(ShellRequest::Select {
        items: vec![sand, area],
    });
    r.command(command::move_to_workspace(0));
    let movement = r.take_move();
    assert_eq!(movement.placements, expected);
    r.call(move |s| {
        s.carry_out_workspace_move(&movement);
        assert_eq!(s.active_workspace(), Some(a));
        assert_eq!(s.item_workspace(area), Some(a));
        assert_eq!(s.item_workspace(sand), Some(a));
        assert_eq!(s.selection(), [sand, area]);
    });
    r.stage.stop().expect("clean stop");
}

#[test]
fn moving_a_mounted_window_updates_its_room_before_the_next_key() {
    use lince_world::{camera::Camera, math::DVec3, mesh::Meshes, world::World};

    let (mut r, _, [a, b, _], _) = start();
    let window = r.call(move |s| {
        let world = s.add_world(World::new(), Meshes::default());
        let camera = Camera::from_yaw_pitch(DVec3::new(0., 150., 150.), 0., 0., 1.05, 0.5, 1.5);
        s.set_workspace_spatial(a, Some((world, camera)));
        let window = s
            .map_window(b, Pose::flat(0., 0.), [448., 336.], &[])
            .expect("program");
        let transfer = |s: &mut Stage<NullHost>, to| {
            assert!(s.ask_window_move(command::move_to_workspace(0), window, to));
            let request = s.take_workspace_moves().pop().expect("queued move");
            s.carry_out_workspace_move(&request);
        };
        transfer(s, a);
        s.mount_window(window, Some(3));
        transfer(s, b);
        transfer(s, a);
        s.unmap_window(window);
        window
    });
    let mut rooms = Vec::new();
    let deadline = Instant::now() + PATIENCE;
    loop {
        while let Some(event) = r.content.ui_rx.recv() {
            if let UiEvent::MountedWindow {
                window: id,
                workspace,
            } = event
                && id == window
            {
                rooms.push(workspace);
            }
        }
        if rooms.last() == Some(&None) {
            break;
        }
        assert!(Instant::now() < deadline, "mount receipts {rooms:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(rooms, [Some(a), Some(b), Some(a), None]);
    r.stage.stop().expect("clean stop");
}

#[test]
fn blocked_commands_are_silent_but_a_failed_move_reports_why() {
    let (mut r, [e1, e2, e3], [a, b, c], [b_pid, e1_pid, e3_pid]) = start();
    let to_b = command::move_to_workspace(1);
    r.call(move |s| {
        for cmd in [
            to_b,
            command::FOCUS_MONITOR_UP,
            command::ITEM_WIDTH_GROW,
            command::TAB_GROUP,
            command::PIN_TOGGLE,
            command::BRING_TO_FRONT,
        ] {
            assert_eq!(s.asked_command(cmd), Some(true));
        }
        assert!(s.take_workspace_moves().is_empty());
    });
    r.focus(e1);
    r.call(|s| {
        for cmd in [command::move_to_workspace(5), command::move_to_workspace(0)] {
            assert_eq!(s.asked_command(cmd), Some(true));
        }
        assert!(s.take_workspace_moves().is_empty());
    });
    r.command(to_b);
    let m = r.take_move();
    assert_eq!(
        m,
        WorkspaceMove {
            command: to_b,
            to: b,
            to_pid: Some(b_pid),
            landing: None,
            placements: vec![MovedPlacement {
                what: Moved::Item(e1),
                pid: Some(e1_pid)
            }]
        }
    );
    let reason = "a room's member stays in the room's workspace";
    r.call(move |s| s.refuse_command(to_b, reason));
    assert_eq!(r.refused(to_b), reason);
    r.wait_shown(0, "E1 still in A", |rows| rows.contains(&0));
    r.call(move |s| s.carry_out_workspace_move(&m));
    r.wait_shown(0, "E1 left A", |rows| {
        !rows.contains(&0) && rows.contains(&1)
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        let (tx, rx) = mpsc::channel();
        r.stage.send(StageCtl::HitProbe {
            item: e1,
            reply: tx,
        });
        if rx
            .recv_timeout(PATIENCE)
            .expect("probe")
            .focus_item
            .is_none()
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the keyboard let go of what left the view"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    r.stage.send(StageCtl::Workspaces(WorkspacesCtl::Show {
        view: 0,
        workspace: b,
    }));
    r.wait_shown(0, "E1 in B", |rows| rows == [0]);
    r.stage.send(StageCtl::Workspaces(WorkspacesCtl::Show {
        view: 0,
        workspace: a,
    }));
    r.wait_shown(0, "back in A", |rows| rows.contains(&1));
    r.focus(e2);
    r.command(to_b);
    let m = r.take_move();
    assert_eq!(
        m.placements,
        vec![MovedPlacement {
            what: Moved::Item(e2),
            pid: None
        }]
    );
    r.send(ShellRequest::Remove { items: vec![e2] });
    r.wait_shown(0, "E2 removed", |rows| !rows.contains(&1));
    r.call(move |s| s.carry_out_workspace_move(&m));
    r.send(ShellRequest::Pin {
        item: e3,
        pin: Some(ScreenPin::at([20.0, 30.0])),
    });
    let box_of = |r: &mut Rig| {
        let (tx, rx) = mpsc::channel();
        r.stage.send(StageCtl::ItemBox {
            item: e3,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE).expect("reply")
    };
    let deadline = Instant::now() + PATIENCE;
    while box_of(&mut r) != Some(([80.0, 60.0], [120.0, 60.0])) {
        assert!(Instant::now() < deadline, "pinned at (20, 30)");
        std::thread::sleep(Duration::from_millis(2));
    }
    r.focus(e3);
    let to_c = command::move_to_workspace(2);
    r.command(to_c);
    let m = r.take_move();
    assert_eq!(
        (m.to, m.placements.clone()),
        (
            c,
            vec![MovedPlacement {
                what: Moved::Item(e3),
                pid: Some(e3_pid)
            }]
        )
    );
    r.call(move |s| s.carry_out_workspace_move(&m));
    r.wait_shown(1, "A's screen layer let it go", |rows| !rows.contains(&2));
    r.stage.send(StageCtl::Workspaces(WorkspacesCtl::Show {
        view: 0,
        workspace: c,
    }));
    r.wait_shown(1, "C's screen layer shows it", |rows| rows == [2]);
    assert_eq!(
        box_of(&mut r),
        Some(([80.0, 60.0], [120.0, 60.0])),
        "at its pin"
    );
    let report = r.stage.stop().expect("clean stop");
    assert_eq!(report.counters.requests_ignored, 0);
}
