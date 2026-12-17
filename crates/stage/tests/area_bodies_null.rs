//! The elements a drawn Area makes bodies (`shell/area_bodies.rs`, DS-130) through the
//! workspace's physics switch, on a Stage with no GPU: the test plays Content (the Area's
//! declaration), the Program (the switch, run on the Stage thread by an extension) and reads what
//! the Stage tells Dynamics. Stage 005a's queued physics toggle: off and on again, the Showoff's
//! pebble is still the Area's body — the switch changes the world's settings and nothing else, so
//! it needs no look at the Area's bodies of its own.

use lince_scene::Pid;
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::Stage;
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::{
    AreaDef, ContentEnds, DrawnArea, DynCmd, DynamicsEnds, Force, ForceKind, ForceLaw, ItemId,
    Reach, RecordSet, Shape, ShellRequest, Txn, WorldSettings,
};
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
    dynamics: DynamicsEnds,
    calls: Arc<Mutex<VecDeque<Call>>>,
    kick: OwnedFd,
    /// The workspace, the Area's element and the pebble.
    ws: u8,
    area: ItemId,
    pebble: ItemId,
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

    /// The Area as the Program declares the Showoff's playground (`interface::areas::def`): a
    /// circle filling its 500 × 500 box that attracts Records 1–3 within the circle.
    fn declare_area(&mut self) {
        let area = AreaDef {
            key: 0,
            rect: [0.0, 0.0, 500.0, 500.0],
            drawn: Some(Box::new(DrawnArea {
                navigation: None,
                shape: Shape::Ellipse {
                    half: [250.0, 250.0],
                },
                reach: Reach::Shape { radius: 0.0 },
                forces: vec![Force {
                    kind: ForceKind::Attract,
                    law: ForceLaw::Simple,
                    strength: 180.0,
                    target: None,
                }],
                scale: 1.0,
                depth: 500.0,
                selector: Some(Arc::new(RecordSet::from_query_order([1, 2, 3]))),
                active: true,
                graph: None,
                binding: None,
                members: Arc::from(Vec::<ItemId>::new()),
                immune: Arc::from(Vec::<ItemId>::new()),
            })),
            ..AreaDef::default()
        };
        self.content.txn_tx.send(Box::new(Txn {
            turn: 1,
            shell: vec![ShellRequest::Areas {
                owner: self.area,
                areas: vec![area],
            }],
            ..Default::default()
        }));
        self.content.txn_tx.flush();
    }

    /// The workspace's physics switch, as `Job::WorkspaceDynamics` carries it.
    fn physics(&mut self, on: bool) {
        let ws = self.ws;
        self.call(move |s| {
            s.configure_dynamics(
                ws,
                WorldSettings {
                    physics: on,
                    ..WorldSettings::default()
                },
            )
        });
        // The call ran in the dispatch step; the Stage looks at its marks in the same turn's
        // mail step, which this second call follows.
        self.call(|_| ());
    }

    /// How many elements the drawn Area holds as bodies.
    fn bodies(&mut self) -> usize {
        self.call(|s| s.area_bodies().0)
    }

    /// The commands the Stage sent to Dynamics since the last look.
    fn commands(&mut self) -> Vec<DynCmd> {
        let mut out = Vec::new();
        while let Some(c) = self.dynamics.cmd_rx.recv() {
            out.push(c);
        }
        out
    }
}

/// The Showoff's playground and one pebble inside its circle (both saved elements), the view on
/// them.
fn start() -> Rig {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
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
    let (stage, _grants, (ws, area, pebble)) =
        spawn_null_with(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let v = s.add_view(0, ws);
            s.set_camera(v, [620.0, 350.0], 1.0);
            s.set_workspace_pid(ws, Pid::generate());
            let area = s
                .add_item(
                    ws,
                    Pose::flat(620.0, 350.0),
                    [250.0, 250.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .expect("area");
            let pebble = s
                .add_item(
                    ws,
                    Pose::flat(690.0, 326.0),
                    [72.0, 48.0, 0.0],
                    0xFF50_78C8,
                    Authority::Authored,
                )
                .expect("pebble");
            s.set_item_pid(area, Pid::generate());
            s.set_item_pid(pebble, Pid::generate());
            ((ws, area, pebble), ext)
        })
        .expect("stage");
    Rig {
        stage,
        content,
        dynamics,
        calls,
        kick,
        ws,
        area,
        pebble,
    }
}

#[test]
fn the_pebble_stays_the_areas_body_through_physics_off_and_on() {
    let mut r = start();
    r.declare_area();
    let deadline = Instant::now() + PATIENCE;
    while r.bodies() != 1 {
        assert!(
            Instant::now() < deadline,
            "the pebble became the Area's body"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let pebble = r.pebble;
    let row = r
        .call(move |s| s.item_row(pebble))
        .expect("the pebble's row");
    let added = r.commands();
    assert!(
        added
            .iter()
            .any(|c| matches!(c, DynCmd::AddBody { row: b, .. } if *b == row)),
        "Dynamics was given the pebble's body: {added:?}"
    );
    r.physics(false);
    assert_eq!(r.bodies(), 1, "physics off: the pebble is still the body");
    r.physics(true);
    assert_eq!(
        r.bodies(),
        1,
        "physics on again: the pebble is still the body"
    );
    let sent = r.commands();
    assert!(
        !sent
            .iter()
            .any(|c| matches!(c, DynCmd::RemoveBody { row: b } if *b == row)),
        "the switch never takes the pebble's body away: {sent:?}"
    );
    assert!(
        sent.iter()
            .any(|c| matches!(c, DynCmd::World { settings, .. } if settings.physics)),
        "Dynamics heard physics come back on: {sent:?}"
    );
    r.stage.stop().expect("clean stop");
}
