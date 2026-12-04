//! An item added while every output is idle — a Sand the Program places, through the Stage's
//! extension, with nothing else moving — is composed once, so that the views classify it and
//! Content hears its `Demand`: without one Content never draws it, and it stayed invisible until
//! something else (a pan) composed a frame.

use lince_stage::harness::{NullStageConfig, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::Stage;
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::{ItemId, Lod, Ns, UiEvent};
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The ceiling of every wait on a condition: generous, because the machine is loaded; a passing
/// run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// Adds one item to workspace `ws` for each byte that arrives, as the Program's requests do.
struct Adder {
    rx: UnixStream,
    ws: u8,
    added: mpsc::Sender<ItemId>,
}

impl StageExtension<NullHost> for Adder {
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        vec![self.rx.as_fd()]
    }

    fn dispatch(&mut self, stage: &mut Stage<NullHost>, _now: Ns) {
        let mut buf = [0u8; 8];
        while let Ok(n) = self.rx.read(&mut buf) {
            if n == 0 {
                break;
            }
            for _ in 0..n {
                if let Some(item) = stage.add_item(
                    self.ws,
                    Pose::flat(0.0, 0.0),
                    [100.0, 50.0, 0.0],
                    0xFF20_2020,
                    Authority::Authored,
                ) {
                    let _ = self.added.send(item);
                }
            }
        }
    }

    fn surface_events(&mut self, _stage: &mut Stage<NullHost>, _events: &[SurfaceEvent]) {}
}

#[test]
fn an_item_added_at_rest_is_demanded() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut tx, rx) = UnixStream::pair().expect("a socket pair");
    rx.set_nonblocking(true).expect("non-blocking");
    let (added_tx, added) = mpsc::channel();
    let (stage, _grants, ()) = spawn_null_with(NullStageConfig::default(), ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        (
            (),
            Adder {
                rx,
                ws,
                added: added_tx,
            },
        )
    })
    .expect("stage");
    assert!(
        stage.settle(Duration::from_millis(30), PATIENCE),
        "the Stage went idle"
    );
    while content.ui_rx.recv().is_some() {}

    tx.write_all(&[1]).expect("the request is sent");
    let item = added.recv_timeout(PATIENCE).expect("the item was added");
    let deadline = Instant::now() + PATIENCE;
    let demanded = loop {
        match content.ui_rx.recv() {
            Some(UiEvent::Demand { item: i, level, .. }) if i == item => break level,
            Some(_) => {}
            None => {
                assert!(
                    Instant::now() < deadline,
                    "the item added at rest was demanded"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    };
    assert!(demanded >= Lod::Summary, "demanded at {demanded:?}");
    stage.stop().expect("the Stage stopped");
}
