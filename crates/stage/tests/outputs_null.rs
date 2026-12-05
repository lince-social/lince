//! The outputs that show a program window and the scale its program should draw at
//! (`SurfaceEvent::WindowOutputs`, DR-48): told when they change, the largest scale of those
//! outputs, the scale kept while the window is on none. Runs the real Stage loop on the null host.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::shell::placements::Pose;
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::surfaces::{SurfaceEvent, TreeSurface};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

/// Two outputs of 800 × 480 at scales 1 and 1.5, both showing workspace 0 (views 0 and 1).
fn start() -> StageHandle {
    let output = |name: &str, scale: f32| HeadlessOutput {
        name: name.into(),
        width: 800,
        height: 480,
        period_ns: 4_166_667,
        scale,
        phase_offset_ns: 0,
    };
    let cfg = NullStageConfig {
        outputs: vec![output("A", 1.0), output("B", 1.5)],
        ..Default::default()
    };
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let (stage, _grants, ()) = spawn_null(cfg, ends, |s| {
        let ws = s.add_workspace();
        for o in 0..2 {
            let v = s.add_view(o, ws);
            s.set_camera(v, [0.0, 0.0], 1.0);
        }
    })
    .expect("stage");
    stage
}

/// The `WindowOutputs` the Stage told, in order.
fn told(stage: &StageHandle) -> Vec<(u32, u32, u32)> {
    stage
        .status
        .surface_events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match *e {
            SurfaceEvent::WindowOutputs {
                window,
                outputs,
                scale_120,
            } => Some((window, outputs, scale_120)),
            _ => None,
        })
        .collect()
}

fn wait_told(stage: &StageHandle, what: &str, want: (u32, u32, u32)) {
    let deadline = Instant::now() + PATIENCE;
    while told(stage).last() != Some(&want) {
        assert!(Instant::now() < deadline, "{what}: told {:?}", told(stage));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_window_is_told_the_outputs_that_show_it_and_their_largest_scale() {
    let mut stage = start();
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size: [400.0, 300.0],
        tree: vec![TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size: [400.0, 300.0],
        }],
        reply: tx,
    }));
    let w = rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    wait_told(&stage, "both outputs", (w, 0b11, 180));
    stage.send(StageCtl::Camera {
        view: 1,
        centre: [50_000.0, 0.0],
        zoom: 1.0,
    });
    wait_told(&stage, "output A alone", (w, 0b01, 120));
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [50_000.0, 0.0],
        zoom: 1.0,
    });
    wait_told(&stage, "no output", (w, 0, 120));
    stage.send(StageCtl::Camera {
        view: 1,
        centre: [0.0, 0.0],
        zoom: 1.0,
    });
    wait_told(&stage, "output B alone", (w, 0b10, 180));
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    let n = told(&stage).len();
    stage.send(StageCtl::Camera {
        view: 1,
        centre: [10.0, 0.0],
        zoom: 1.0,
    });
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "at rest");
    assert_eq!(
        told(&stage).len(),
        n,
        "a pan that keeps it on the same outputs tells nothing: {:?}",
        told(&stage)
    );
    stage.send(StageCtl::Camera {
        view: 1,
        centre: [0.0, 0.0],
        zoom: 2.0,
    });
    wait_told(&stage, "twice the projected pixel density", (w, 0b10, 360));
    stage.stop().expect("clean stop");
}
