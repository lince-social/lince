//! Program windows as occluders (DR-32; 02a §2.2): a window whose root surface is opaque, by its
//! format or by its opaque region, hides the items wholly behind it; the moment it is not opaque
//! any more (detached, or its region withdrawn) they show again. Observed through Content's frame
//! requests, which are held while an item is occluded (DS-34).
//!
//! Runs the real Stage loop on the null harness (no GPU).

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::surfaces::{Attach, Commit, DmabufDesc, DmabufPlane, TreeSurface, drm_format};
use lince_wire::{ContentEnds, ItemId, ShellRequest, Txn, UiEvent};
use std::os::fd::OwnedFd;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

/// Generous: the machine is loaded; a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);
const SURFACE: u64 = 7;
/// The window: 600 × 400 in the middle of an 800 × 480 view, over the terminal.
const W: u32 = 600;
const H: u32 = 400;

fn start() -> (StageHandle, ContentEnds, ItemId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (stage, _grants, term) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("terminal")
    })
    .expect("stage");
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "idle");
    (stage, content, term)
}

fn eventfd() -> OwnedFd {
    rustix::event::eventfd(
        0,
        rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
    )
    .expect("eventfd")
}

fn import(stage: &mut StageHandle, buffer: u64, fourcc: u32) {
    let (tx, rx) = std::sync::mpsc::channel();
    let desc = DmabufDesc {
        fourcc,
        width: W,
        height: H,
        modifier: drm_format::MOD_LINEAR,
        y_inverted: false,
        planes: vec![DmabufPlane {
            fd: eventfd(),
            offset: 0,
            stride: W * 4,
        }],
    };
    stage.send(StageCtl::Surface(SurfaceCtl::ImportDmabuf {
        buffer,
        desc,
        reply: Some(tx),
    }));
    rx.recv_timeout(PATIENCE).expect("reply").expect("imported");
}

fn map(stage: &mut StageHandle) {
    let (tx, rx) = std::sync::mpsc::channel();
    let size = [W as f32, H as f32];
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size,
        tree: vec![TreeSurface {
            surface: SURFACE,
            offset: [0.0, 0.0],
            size,
        }],
        reply: tx,
    }));
    rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
}

fn commit(stage: &mut StageHandle, serial: u64, attach: Attach) {
    let damage = if matches!(attach, Attach::Unchanged) {
        Vec::new()
    } else {
        vec![[0, 0, W as i32, H as i32]]
    };
    stage.send(StageCtl::Surface(SurfaceCtl::Commit {
        surface: SURFACE,
        commit: Commit {
            serial,
            attach,
            damage,
            ready: None,
            wants_frame: false,
            wants_feedback: false,
            ..Default::default()
        },
    }));
}

/// Asks for a frame for `item` and waits until the Stage has applied the request.
fn ask(stage: &StageHandle, content: &mut ContentEnds, turn: u64, item: ItemId) {
    let before = stage.status.txns.load(Relaxed);
    let mut txn = Box::new(Txn {
        turn,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::FrameRequest { item });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    while stage.status.txns.load(Relaxed) <= before {
        assert!(Instant::now() < deadline, "the request was applied");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Whether a frame answer for `item` arrives within `wait`.
fn answered(content: &mut ContentEnds, item: ItemId, wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    while Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Frame { item: i, .. } = e
                && i == item
            {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

#[test]
fn an_opaque_window_hides_what_lies_behind_it_until_it_is_detached() {
    let (mut stage, mut content, term) = start();
    import(&mut stage, 1, drm_format::XRGB8888);
    map(&mut stage);
    commit(&mut stage, 1, Attach::Buffer(1));
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "idle");
    ask(&stage, &mut content, 2, term);
    assert!(
        !answered(&mut content, term, Duration::from_millis(80)),
        "held while behind an opaque window"
    );
    commit(&mut stage, 2, Attach::Detach);
    assert!(
        answered(&mut content, term, PATIENCE),
        "answered once uncovered"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_window_with_alpha_hides_nothing_until_its_opaque_region_covers_it() {
    let (mut stage, mut content, term) = start();
    import(&mut stage, 1, drm_format::ARGB8888);
    map(&mut stage);
    commit(&mut stage, 1, Attach::Buffer(1));
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "idle");
    ask(&stage, &mut content, 2, term);
    assert!(
        answered(&mut content, term, PATIENCE),
        "seen through a window with alpha"
    );
    stage.send(StageCtl::Surface(SurfaceCtl::OpaqueRegion {
        surface: SURFACE,
        rects: vec![[0, 0, W as i32, H as i32]],
    }));
    commit(&mut stage, 2, Attach::Unchanged);
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "idle");
    ask(&stage, &mut content, 3, term);
    assert!(
        !answered(&mut content, term, Duration::from_millis(80)),
        "held behind the opaque region"
    );
    stage.send(StageCtl::Surface(SurfaceCtl::OpaqueRegion {
        surface: SURFACE,
        rects: Vec::new(),
    }));
    commit(&mut stage, 3, Attach::Unchanged);
    assert!(
        answered(&mut content, term, PATIENCE),
        "answered once the region went"
    );
    stage.stop().expect("clean stop");
}
