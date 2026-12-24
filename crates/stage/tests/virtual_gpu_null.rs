//! The null Stage on a test's virtual clock (shell's DS-79): the simulated GPU's frames complete
//! when the clock reaches their time (render's DR-77), and the Stage moves the clock itself between
//! its turns, from each thing due to the next (`StageCtl::StepClock`, render's DR-78). A test steps
//! the clock a frame period at a time and gets the same frames on any machine at any load.
//!
//! The frames are read from their records: built with `--features measure` only.

#![cfg(feature = "measure")]

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::measure::FrameRec;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_wire::time::test_clock::VirtualClock;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// 60 Hz.
const PERIOD: u64 = 16_666_667;
/// Every frame's simulated GPU time: under half a period, so a frame led by it is on time.
const GPU: u64 = 7_500_000;

/// A Stage on the virtual clock `clock` (installed on its thread before its loop starts), one
/// 800 × 480 output at 60 Hz, one item, every frame taking `GPU` on the simulated GPU.
fn start(clock: &Arc<VirtualClock>) -> StageHandle {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget((content, dynamics));
    let output = HeadlessOutput {
        name: "V".into(),
        width: 800,
        height: 480,
        period_ns: PERIOD,
        scale: 1.0,
        phase_offset_ns: 0,
    };
    let cfg = NullStageConfig {
        outputs: vec![output],
        clock: Some(clock.clone()),
        ..Default::default()
    };
    let (stage, _grants, ()) = spawn_null(cfg, ends, move |s| {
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
        .expect("item");
        s.simulate_gpu_ns(&[], GPU);
    })
    .expect("stage");
    stage
}

fn submitted(stage: &StageHandle) -> u64 {
    stage.status.frames[0].load(Ordering::Relaxed)
}

/// The frame records as a table, for a failure's message.
fn table(recs: &[FrameRec]) -> String {
    let t0 = recs.first().map_or(0, |r| r.t_latch);
    let ms = |t: u64| {
        if t == 0 {
            -1.0
        } else {
            (t as f64 - t0 as f64) * 1e-6
        }
    };
    recs.iter()
        .map(|r| {
            format!(
                "#{} latch {:.3} submitted {:.3} target {:.3} done {:.3} flip {:.3} late {}",
                r.serial,
                ms(r.t_latch),
                ms(r.t_submitted),
                ms(r.target_vblank),
                ms(r.t_gpu_done),
                ms(r.t_flip),
                r.late
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn stepped_a_period_at_a_time_every_frame_completes_and_flips_at_its_time() {
    let clock = VirtualClock::new();
    let mut stage = start(&clock);
    let c0 = clock.now();
    stage.send(StageCtl::Sweep {
        view: 0,
        x0: 0.0,
        x1: 400.0,
        speed: 200.0,
    });
    for _ in 0..60 {
        assert!(stage.step_clock(PERIOD), "the Stage answers");
    }
    stage.send(StageCtl::SweepStop { view: 0 });
    for _ in 0..4 {
        assert!(stage.step_clock(PERIOD), "the Stage answers");
    }
    let report = stage.stop().expect("clean stop");
    let recs = &report.frames[0];
    assert!(
        (59..=62).contains(&recs.len()),
        "a frame each refresh: {}\n{}",
        recs.len(),
        table(recs)
    );
    assert_eq!(
        (recs[0].target_vblank - c0) % PERIOD,
        0,
        "the vblank grid starts with the clock\n{}",
        table(recs)
    );
    for (i, r) in recs.iter().enumerate() {
        assert!(
            r.t_scheduled >= c0 && r.t_scheduled <= r.t_latch && r.t_scheduled <= r.target_vblank,
            "frame {} has an inconsistent scheduled start\n{}",
            r.serial,
            table(recs)
        );
        assert_eq!(
            r.t_gpu_done - r.t_submitted,
            GPU,
            "frame {}\n{}",
            r.serial,
            table(recs)
        );
        if i >= 2 {
            assert!(
                !r.late && r.t_flip == r.target_vblank,
                "frame {} on time\n{}",
                r.serial,
                table(recs)
            );
        }
    }
}

#[test]
fn a_simulated_frame_completes_when_the_clock_reaches_its_time_not_on_real_time() {
    let clock = VirtualClock::new();
    let mut stage = start(&clock);
    stage.send(StageCtl::Sweep {
        view: 0,
        x0: 0.0,
        x1: 400.0,
        speed: 200.0,
    });
    for _ in 0..10 {
        assert!(stage.step_clock(PERIOD), "the Stage answers");
    }
    let n = submitted(&stage);
    while submitted(&stage) == n {
        assert!(stage.step_clock(250_000), "the Stage answers");
    }
    let frozen = clock.now();
    for _ in 0..4 {
        std::thread::sleep(Duration::from_millis(10));
        stage.probe(0).expect("probe");
    }
    clock.advance(20_000_000);
    let jumped = clock.now();
    stage.probe(0).expect("probe");
    stage.send(StageCtl::SweepStop { view: 0 });
    for _ in 0..4 {
        assert!(stage.step_clock(PERIOD), "the Stage answers");
    }
    let report = stage.stop().expect("clean stop");
    let recs = &report.frames[0];
    let held: Vec<_> = recs
        .iter()
        .filter(|r| r.t_submitted <= frozen && r.t_submitted + GPU > frozen)
        .collect();
    assert_eq!(
        held.len(),
        1,
        "one frame in flight at the freeze\n{}",
        table(recs)
    );
    assert_eq!(
        held[0].t_gpu_done,
        jumped,
        "it completes at the jump, not on real time\n{}",
        table(recs)
    );
    for r in recs.iter().filter(|r| r.serial != held[0].serial) {
        assert_eq!(
            r.t_gpu_done - r.t_submitted,
            GPU,
            "frame {}\n{}",
            r.serial,
            table(recs)
        );
    }
}
