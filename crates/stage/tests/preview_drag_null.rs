//! Moving an element onto a workspace's live preview (`ShellRequest::PreviewDrag`, DS-81) on a
//! Stage with no GPU, as Overview's item buttons use it (OV24–OV34): the press ends for Content,
//! the follower shows below and right of the pointer inside the element, Content hears the preview
//! under the pointer and where the pointer is, `Escape` cancels only the drag, a release over a
//! preview of another workspace asks the Program for the move, and the drag is abandoned when what
//! it depends on goes. The test plays Content and the Program.

use lince_scene::Pid;
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::moves::{Moved, MovedPlacement, WorkspaceMove};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::shell::workspaces::{WorkspacesCtl, WorkspacesProbe};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PointerCtl, Stage};
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::screen::{ScreenPin, Visible, command};
use lince_wire::{
    ContentEnds, ItemId, Mods, NodeRef, PointerKind, PreviewAt, ShellRequest, Txn, UiEvent, button,
};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

const ESCAPE: u32 = 0xff1b;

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
    /// What Content heard and the test has not looked at yet.
    heard: VecDeque<UiEvent>,
    overview: ItemId,
    follower: ItemId,
    /// The element carried: a card of B.
    x: ItemId,
    /// Workspaces A (the canvas), B and C, and C's saved id; the card's saved id.
    spaces: [u8; 3],
    c_pid: Pid,
    x_pid: Pid,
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

    /// One transaction of shell requests, returning once the Stage has applied it (a turn reads
    /// its control messages before its transactions, so input sent next comes after it).
    fn send(&mut self, reqs: Vec<ShellRequest>) {
        self.turn += 1;
        self.content.txn_tx.send(Box::new(Txn {
            turn: self.turn,
            shell: reqs,
            ..Default::default()
        }));
        self.content.txn_tx.flush();
        let n = self.turn;
        assert!(
            self.stage.wait_until(PATIENCE, |s| s
                .txns
                .load(std::sync::atomic::Ordering::Relaxed)
                >= n),
            "transaction {n} applied"
        );
    }

    fn pointer(&mut self, pos: [f64; 2], kind: PointerCtl) {
        self.stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind,
        });
    }

    /// The first event Content hears that `f` picks, skipping (and dropping) the others.
    fn hear<T>(&mut self, what: &str, f: impl Fn(&UiEvent) -> Option<T>) -> T {
        let deadline = Instant::now() + PATIENCE;
        loop {
            while let Some(e) = self.heard.pop_front() {
                if let Some(t) = f(&e) {
                    return t;
                }
            }
            while let Some(e) = self.content.ui_rx.recv() {
                self.heard.push_back(e);
            }
            if self.heard.is_empty() {
                assert!(Instant::now() < deadline, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// Everything Content heard up to an ordering barrier: a Program call the Stage ran after the
    /// input sent so far.
    fn drain(&mut self) -> Vec<UiEvent> {
        self.call(|_| ());
        while let Some(e) = self.content.ui_rx.recv() {
            self.heard.push_back(e);
        }
        self.heard.drain(..).collect()
    }

    /// The next `PreviewDrag` report Content hears.
    fn report(&mut self) -> (Option<PreviewAt>, [f32; 2]) {
        self.hear("a report of the drag", |e| match e {
            UiEvent::PreviewDrag { over, at, .. } => Some((*over, *at)),
            _ => None,
        })
    }

    /// The end of the drag Content hears.
    fn ended(&mut self) -> (ItemId, ItemId, Option<PreviewAt>) {
        self.hear("the end of the drag", |e| match e {
            UiEvent::PreviewDragEnded { item, carry, moved } => Some((*item, *carry, *moved)),
            _ => None,
        })
    }

    /// The follower's box (top-left and size, logical px) and whether it shows.
    fn follower_box(&mut self) -> ([f32; 2], [f32; 2], bool) {
        let f = self.follower;
        self.call(move |s| {
            let row = s.item_row(f).expect("follower");
            let pl = &s.shell().placements;
            let b = pl.bounds(row);
            (
                [b.x0 as f32, b.y0 as f32],
                [(b.x1 - b.x0) as f32, (b.y1 - b.y0) as f32],
                !pl.hidden(row),
            )
        })
    }

    /// A press on the overview at `at`, past Content's 5 px at `to`, then the drag asked for:
    /// what Content hears first (the press's node, then its cancel and the first report).
    fn start_drag(&mut self, at: [f64; 2], to: [f64; 2]) -> (Option<PreviewAt>, [f32; 2]) {
        self.pointer(
            at,
            PointerCtl::Press {
                button: button::LEFT,
            },
        );
        let node = self.hear("the press", |e| match e {
            UiEvent::Pointer {
                item,
                node,
                kind: PointerKind::Press { .. },
                ..
            } => Some((*item, *node)),
            _ => None,
        });
        assert_eq!(node.0, self.overview, "the press went to the overview");
        self.pointer(to, PointerCtl::Motion);
        self.hear("the motion", |e| {
            matches!(
                e,
                UiEvent::Pointer {
                    kind: PointerKind::Motion,
                    ..
                }
            )
            .then_some(())
        });
        let (overview, carry, follower) = (self.overview, self.x, self.follower);
        self.send(vec![ShellRequest::PreviewDrag {
            item: overview,
            node: node.1,
            carry,
            follower: Some(follower),
        }]);
        self.hear("the press cancelled", |e| matches!(e, UiEvent::Pointer { item, kind: PointerKind::Cancel, .. } if *item == overview).then_some(()));
        self.report()
    }

    fn take_moves(&mut self) -> Vec<WorkspaceMove> {
        self.call(|s| s.take_workspace_moves())
    }
}

fn ws_probe(stage: &mut StageHandle) -> WorkspacesProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Workspaces(WorkspacesCtl::Probe { reply: tx }));
    rx.recv_timeout(PATIENCE).expect("the Stage answers")
}

/// An 800 × 480 output whose canvas shows workspace A; in A an "overview" element pinned at the
/// top-left, 600 × 400, with live previews of B in its rectangle (50, 50, 200, 100) and of C in
/// (300, 50, 200, 100), and a follower of 220 × 40, hidden; a saved card `x` in B and one in C. B
/// and C are saved workspaces; the order is A, B, C.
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
    let (c_pid, x_pid) = (Pid::generate(), Pid::generate());
    let (stage, _grants, (items, spaces)) =
        spawn_null_with(NullStageConfig::default(), ends, move |s| {
            let spaces = [s.add_workspace(), s.add_workspace(), s.add_workspace()];
            let v = s.add_view(0, spaces[0]);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_workspace_order(&spaces);
            s.set_workspace_pid(spaces[1], Pid::generate());
            s.set_workspace_pid(spaces[2], c_pid);
            let overview = s
                .add_item(
                    spaces[0],
                    Pose::flat(0.0, 0.0),
                    [300.0, 200.0, 0.0],
                    0xFF20_2020,
                    Authority::Authored,
                )
                .expect("overview");
            let follower = s
                .add_item(
                    spaces[0],
                    Pose::flat(2000.0, 2000.0),
                    [110.0, 20.0, 0.0],
                    0xFFFF_FFFF,
                    Authority::Authored,
                )
                .expect("follower");
            let x = s
                .add_item(
                    spaces[1],
                    Pose::flat(0.0, 0.0),
                    [50.0, 25.0, 0.0],
                    0xFF40_6080,
                    Authority::Authored,
                )
                .expect("x");
            s.add_item(
                spaces[2],
                Pose::flat(0.0, 0.0),
                [50.0, 25.0, 0.0],
                0xFF80_6040,
                Authority::Authored,
            )
            .expect("y");
            s.set_item_pid(x, x_pid);
            (([overview, follower, x], spaces), ext)
        })
        .expect("stage");
    let [overview, follower, x] = items;
    let mut r = Rig {
        stage,
        content,
        calls,
        kick,
        turn: 0,
        heard: VecDeque::new(),
        overview,
        follower,
        x,
        spaces,
        c_pid,
        x_pid,
    };
    let (b, c) = (spaces[1], spaces[2]);
    r.send(vec![
        ShellRequest::Pin {
            item: overview,
            pin: Some(ScreenPin {
                anchor: [0.0, 0.0],
                offset: [0.0, 0.0],
                scale: 1.0,
            }),
        },
        ShellRequest::Visible {
            item: follower,
            visible: Visible::Shown(false),
        },
        ShellRequest::Preview {
            item: overview,
            key: 1,
            slot: 0,
            rect: [50.0, 50.0, 200.0, 100.0],
            clip: 0,
            workspace: Some(b),
        },
        ShellRequest::Preview {
            item: overview,
            key: 2,
            slot: 0,
            rect: [300.0, 50.0, 200.0, 100.0],
            clip: 0,
            workspace: Some(c),
        },
    ]);
    let deadline = Instant::now() + PATIENCE;
    loop {
        let p = ws_probe(&mut r.stage);
        let previews = p.outputs[0]
            .iter()
            .filter(|&&v| {
                p.views
                    .get(v as usize)
                    .is_some_and(|w| w.0 == b || w.0 == c)
            })
            .count();
        r.stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        r.stage.send(StageCtl::HitProbe {
            item: overview,
            reply: tx,
        });
        if previews == 2 && rx.recv_timeout(PATIENCE).expect("probe").flipped_turn[0] >= 1 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the previews and the pin on screen: {:?}",
            p.views
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    r.drain();
    r
}

#[test]
fn the_follower_follows_the_preview_under_the_pointer_is_reported_and_escape_cancels_only_the_drag()
{
    let mut r = start();
    let c = r.spaces[2];
    let overview = r.overview;
    assert_eq!(
        r.start_drag([100.0, 300.0], [110.0, 300.0]),
        (None, [110.0, 300.0])
    );
    assert_eq!(r.follower_box(), ([122.0, 312.0], [220.0, 40.0], true));
    r.pointer([350.0, 100.0], PointerCtl::Motion);
    assert_eq!(
        r.report(),
        (
            Some(PreviewAt {
                owner: overview,
                key: 2,
                workspace: c
            }),
            [350.0, 100.0]
        )
    );
    assert_eq!(r.follower_box().0, [362.0, 112.0]);
    r.pointer([590.0, 395.0], PointerCtl::Motion);
    assert_eq!(r.report(), (None, [590.0, 395.0]));
    assert_eq!(r.follower_box().0, [380.0, 360.0]);
    r.pointer([590.0, 395.0], PointerCtl::Motion);
    let quiet = r.drain();
    assert!(
        !quiet
            .iter()
            .any(|e| matches!(e, UiEvent::PreviewDrag { .. })),
        "nothing new to report: {quiet:?}"
    );
    r.stage.send(StageCtl::KeyEvent {
        keysym: ESCAPE,
        code: 1,
        pressed: true,
        repeat: false,
        mods: Mods(0),
        text: None,
        t_dev: lince_wire::now_ns(),
    });
    assert_eq!(r.ended(), (overview, r.x, None));
    assert!(!r.follower_box().2, "the follower hides with the drag");
    r.pointer(
        [590.0, 395.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    let after = r.drain();
    assert!(
        !after.iter().any(|e| matches!(
            e,
            UiEvent::Key {
                keysym: ESCAPE,
                pressed: true,
                ..
            }
        )),
        "Escape stayed with the drag: {after:?}"
    );
    assert!(
        !after.iter().any(|e| matches!(
            e,
            UiEvent::Pointer {
                kind: PointerKind::Release { .. },
                ..
            }
        )),
        "the cancelled press has no release: {after:?}"
    );
    assert!(r.take_moves().is_empty(), "nothing asked of the Program");
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_release_over_another_workspaces_preview_asks_the_program_and_elsewhere_moves_nothing() {
    let mut r = start();
    let (a, b, c) = (r.spaces[0], r.spaces[1], r.spaces[2]);
    let (overview, x) = (r.overview, r.x);
    assert_eq!(
        r.start_drag([100.0, 300.0], [100.0, 100.0]).0,
        Some(PreviewAt {
            owner: overview,
            key: 1,
            workspace: b
        })
    );
    r.pointer(
        [100.0, 100.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    assert_eq!(r.ended(), (overview, x, None));
    assert!(r.take_moves().is_empty(), "already in B");
    r.start_drag([100.0, 300.0], [110.0, 300.0]);
    r.pointer(
        [270.0, 100.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    assert_eq!(r.ended(), (overview, x, None));
    assert!(r.take_moves().is_empty(), "outside every preview");
    r.start_drag([100.0, 300.0], [110.0, 300.0]);
    r.pointer([400.0, 100.0], PointerCtl::Motion);
    r.pointer(
        [400.0, 100.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    let to_c = PreviewAt {
        owner: overview,
        key: 2,
        workspace: c,
    };
    assert_eq!(r.ended(), (overview, x, Some(to_c)));
    let moves = r.take_moves();
    let (c_pid, x_pid) = (r.c_pid, r.x_pid);
    assert_eq!(
        moves,
        vec![WorkspaceMove {
            command: command::PREVIEW_MOVE,
            to: c,
            to_pid: Some(c_pid),
            landing: None,
            placements: vec![MovedPlacement {
                what: Moved::Item(x),
                pid: Some(x_pid)
            }]
        }]
    );
    r.call(|s| {
        s.refuse_command(
            command::PREVIEW_MOVE,
            "Temporary laboratory workspaces cannot receive this move.",
        )
    });
    let reason = r.hear("the refusal", |e| match e {
        UiEvent::CommandRefused { command: k, reason } if *k == command::PREVIEW_MOVE => {
            Some(reason.to_string())
        }
        _ => None,
    });
    assert_eq!(
        reason,
        "Temporary laboratory workspaces cannot receive this move."
    );
    let m = moves[0].clone();
    let (ws, shown) = r.call(move |s| {
        s.carry_out_workspace_move(&m);
        (
            s.shell().placements.workspace[s.item_row(x).expect("x") as usize],
            s.shown_workspace(0),
        )
    });
    assert_eq!((ws, shown), (c, Some(a)));
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_drag_is_refused_without_its_press_and_abandoned_when_what_it_needs_goes() {
    let mut r = start();
    let (b, overview, x, follower) = (r.spaces[1], r.overview, r.x, r.follower);
    r.send(vec![
        ShellRequest::Visible {
            item: follower,
            visible: Visible::Shown(true),
        },
        ShellRequest::PreviewDrag {
            item: overview,
            node: NodeRef(0),
            carry: x,
            follower: Some(follower),
        },
    ]);
    assert_eq!(r.ended(), (overview, x, None));
    assert!(!r.follower_box().2, "hidden again");
    r.start_drag([100.0, 300.0], [110.0, 300.0]);
    r.send(vec![ShellRequest::Modal {
        item: follower,
        on: true,
    }]);
    assert_eq!(r.ended(), (overview, x, None));
    r.pointer(
        [110.0, 300.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    r.send(vec![ShellRequest::Modal {
        item: follower,
        on: false,
    }]);
    r.start_drag([100.0, 300.0], [110.0, 300.0]);
    let a = r.spaces[0];
    r.call(move |s| s.set_view_workspace(0, b));
    assert_eq!(r.ended(), (overview, x, None));
    r.pointer(
        [110.0, 300.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    let f0 = r.stage.status.flips[0].load(std::sync::atomic::Ordering::Relaxed);
    r.call(move |s| s.set_view_workspace(0, a));
    let deadline = Instant::now() + PATIENCE;
    while r.stage.status.flips[0].load(std::sync::atomic::Ordering::Relaxed) < f0 + 2 {
        r.stage.send(StageCtl::Redraw { output: 0 });
        assert!(Instant::now() < deadline, "the switch back to A flipped");
        std::thread::sleep(Duration::from_millis(2));
    }
    r.start_drag([100.0, 300.0], [110.0, 300.0]);
    r.send(vec![ShellRequest::Remove { items: vec![x] }]);
    assert_eq!(r.ended(), (overview, x, None));
    r.pointer(
        [110.0, 300.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    assert!(r.take_moves().is_empty(), "nothing asked of the Program");
    r.stage.stop().expect("clean stop");
}

#[test]
fn previews_moving_under_a_still_pointer_change_the_target() {
    let mut r = start();
    let (b, overview) = (r.spaces[1], r.overview);
    assert_eq!(
        r.start_drag([100.0, 300.0], [100.0, 100.0]).0,
        Some(PreviewAt {
            owner: overview,
            key: 1,
            workspace: b
        })
    );
    r.send(vec![ShellRequest::Pin {
        item: overview,
        pin: Some(ScreenPin {
            anchor: [0.0, 0.0],
            offset: [0.0, 60.0],
            scale: 1.0,
        }),
    }]);
    assert_eq!(r.report(), (None, [100.0, 40.0]));
    r.send(vec![ShellRequest::Pin {
        item: overview,
        pin: Some(ScreenPin {
            anchor: [0.0, 0.0],
            offset: [0.0, 300.0],
            scale: 1.0,
        }),
    }]);
    assert_eq!(r.report(), (None, [100.0, 20.0]));
    assert_eq!(r.follower_box().0, [112.0, 112.0]);
    r.pointer([100.0, 30.0], PointerCtl::Motion);
    assert_eq!(r.report(), (None, [100.0, -50.0]));
    assert_eq!(r.follower_box().0, [112.0, 80.0]);
    r.pointer(
        [100.0, 100.0],
        PointerCtl::Release {
            button: button::LEFT,
        },
    );
    assert_eq!(r.ended(), (overview, r.x, None));
    r.stage.stop().expect("clean stop");
}
