//! "Move item to workspace N" (`command::move_to_workspace`, DS-78) on a Stage with no GPU. The
//! test plays Content (the command) and the Program (an extension that takes the moves and either
//! refuses them, as `Scene::can_move` would, or has the Stage carry them out).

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

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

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

    /// Keyboard focus to `item`, once the Stage holds it: a command in a transaction must not be
    /// applied before it (a turn reads its transactions after its control messages, but a
    /// transaction can land in the turn before the one that reads the focus).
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

    /// Runs `cmd` as a button would (`ShellRequest::Command`).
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

    /// The Program's poll, until it finds a move.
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

    /// Waits for Content to hear a refusal of `cmd`, and returns its reason.
    fn refused(&mut self, cmd: u32) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            while let Some(e) = self.content.ui_rx.recv() {
                if let UiEvent::CommandRefused { command, reason } = e
                    && command == cmd
                {
                    return reason.to_string();
                }
            }
            assert!(Instant::now() < deadline, "the refusal of {cmd:#x}");
            std::thread::sleep(Duration::from_millis(2));
        }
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

/// Workspaces A, B and C in that order, the canvas (view 0) showing A, each with a saved id; in A,
/// a saved element (row 0), one made on demand with no id (row 1) and one pinned to the screen (row
/// 2, saved).
fn start() -> (Rig, [ItemId; 3], [u8; 3], [Pid; 3]) {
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
        spawn_null_with(NullStageConfig::default(), ends, move |s| {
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
        // The initial flat move must not make the window available as an
        // obstacle. Only the explicit mount and subsequent moves are heard.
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
fn the_selection_moves_to_workspace_n_once_the_program_saved_it_or_hears_why_not() {
    let (mut r, [e1, e2, e3], [a, b, c], [b_pid, e1_pid, e3_pid]) = start();
    let to_b = command::move_to_workspace(1);
    r.command(to_b);
    assert_eq!(
        r.refused(to_b),
        "Select an item to move it to another workspace."
    );
    r.focus(e1);
    let past = command::move_to_workspace(5);
    r.command(past);
    assert_eq!(r.refused(past), "There is no workspace 6 to move to.");
    let to_a = command::move_to_workspace(0);
    r.command(to_a);
    assert_eq!(r.refused(to_a), "Already in workspace 1.");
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
