//! The Stage's ring to Content when it fills (render's round 11, main's ask after Content's C-118):
//! what does not fit waits in the Stage's spill, retried at each turn, and the Stage does not sleep
//! longer than 1 ms while it holds one, so the rest reaches Content even when nothing else wakes
//! the Stage.

use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_wire::UiEvent;
use std::time::{Duration, Instant};

#[test]
fn what_did_not_fit_in_the_ring_to_content_arrives_with_nothing_else_waking_the_stage() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, item) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(ws, Pose::flat(0.0, 0.0), [100.0, 50.0, 0.0], 0xFF20_2020, Authority::Authored).expect("item")
    })
    .expect("stage");
    // More configures than the ring to Content holds (4,096), Content reading none of them yet.
    let n = 6_000u32;
    for i in 0..n {
        stage.send(StageCtl::Resize { item, size: [100.0 + i as f32 * 0.25, 60.0] });
        if i % 1_000 == 999 {
            // The control ring (4,096) drains before the next thousand.
            stage.probe(0).expect("probe");
        }
    }
    stage.probe(0).expect("probe");
    // The Stage comes to rest, and stays there past any one-shot timer (the settle frame's
    // 150 ms): no frame, no timer, nothing else to wake it.
    assert!(stage.settle(Duration::from_millis(100), Duration::from_secs(30)), "comes to rest");
    std::thread::sleep(Duration::from_secs(1));
    // Content reads now, and every configure arrives, the ones that waited in the spill too, well
    // within a second (the Stage looks again within 1 ms while it holds a spill).
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut got = 0u32;
    while got < n && Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            if matches!(e, UiEvent::Configure { item: i, .. } if i == item) {
                got += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    // The item's first configure (at its making) comes too.
    assert!(got >= n, "every configure, the spilled ones too: {got} of {n}");
    stage.stop().expect("clean stop");
}
