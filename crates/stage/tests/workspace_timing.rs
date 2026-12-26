#![cfg(feature = "measure")]

use lince_scene::{Pid, VecSink};
use lince_stage::{
    harness::{NullStageConfig, spawn_null},
    shell::placements::{Authority, Pose},
    stage::{PointerCtl, proto::StageCtl},
};
use lince_wire::{CursorShape, HitMap, HitRegion, ItemUpdate, NodeRef, Txn, button, hit_flags};
use std::{
    sync::{Arc, atomic::Ordering, mpsc},
    time::Duration,
};

fn percentile(values: &mut [u64], p: usize) -> u64 {
    values.sort_unstable();
    values[(values.len() * p).div_ceil(100) - 1]
}

#[test]
#[ignore = "paired optimized Stage measurement on a dedicated runner"]
fn workspace_drag() {
    for count in [10, 100, 1000, 10000] {
        let (ends, mut content, _dynamics) = lince_wire::channels().unwrap();
        let (mut stage, _grants, item) = spawn_null(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let view = s.add_view(0, ws);
            s.set_camera(view, [0., 0.], 1.);
            s.set_batch_sink(Box::new(VecSink(vec![])));
            s.set_workspace_pid(ws, Pid(10));
            for i in 1..count {
                s.add_item(
                    ws,
                    Pose::flat(
                        f64::from(i % 100) * 180. - 8500.,
                        f64::from(i / 100) * 80. + 140.,
                    ),
                    [80., 30., 0.],
                    0xFF202020,
                    Authority::Authored,
                )
                .unwrap();
            }
            let item = s
                .add_item(
                    ws,
                    Pose::flat(0., 0.),
                    [80., 30., 0.],
                    0xFF202020,
                    Authority::Authored,
                )
                .unwrap();
            s.set_item_pid(item, Pid(11));
            item
        })
        .unwrap();
        content.txn_tx.send(Box::new(Txn {
            turn: 1,
            items: vec![ItemUpdate {
                item,
                hit: Some(Arc::new(HitMap::new(vec![HitRegion::rect(
                    [0., 0., 160., 60.],
                    NodeRef(10),
                    1,
                    hit_flags::DRAG,
                    CursorShape::Default,
                )]))),
                ..Default::default()
            }],
            ..Default::default()
        }));
        content.txn_tx.flush();
        let timeout = Duration::from_secs(20);
        assert!(stage.wait_until(timeout, |s| s.txns.load(Ordering::Acquire) >= 1));
        assert!(stage.settle(Duration::from_millis(20), timeout));
        stage.send(StageCtl::EditMode { on: true });
        let pointer = |x, kind| StageCtl::Pointer {
            output: 0,
            pos: [x, 240.],
            kind,
        };
        stage.send(pointer(400., PointerCtl::Motion));
        stage.send(pointer(
            400.,
            PointerCtl::Press {
                button: button::LEFT,
            },
        ));
        let mut x = 400.;
        for i in 0..720 {
            x = 400. + f64::from((i % 120) - 60).abs() * 2.;
            stage.send(pointer(x, PointerCtl::Motion));
            while content.ui_rx.recv().is_some() {}
            std::thread::sleep(Duration::from_micros(2000));
        }
        stage.send(pointer(
            x,
            PointerCtl::Release {
                button: button::LEFT,
            },
        ));
        assert!(stage.settle(Duration::from_millis(30), timeout));
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::FrameEvidence { reply: tx });
        let evidence = rx.recv_timeout(timeout).unwrap().unwrap();
        let flips = evidence
            .frames
            .iter()
            .filter(|r| r.t_flip != 0)
            .map(|r| r.t_flip)
            .collect::<Vec<_>>();
        let mut durations = flips
            .windows(2)
            .skip(8)
            .map(|w| w[1] - w[0])
            .collect::<Vec<_>>();
        let mut feedback = evidence
            .traces
            .iter()
            .filter(|(trace, _)| trace.stage_only)
            .filter_map(|(trace, timing)| {
                let first = evidence
                    .frames
                    .iter()
                    .find(|f| f.t_latch >= trace.t_routed && f.t_flip != 0)?;
                Some(timing.as_ref()?.frame.checked_sub(first.serial)? + 1)
            })
            .collect::<Vec<_>>();
        assert!(
            durations.len() >= 100 && feedback.len() >= 100,
            "{count} placements, {} frame intervals, {} traces",
            durations.len(),
            feedback.len()
        );
        println!(
            "WORKSPACE frame {count} {} {}",
            percentile(&mut durations, 95),
            percentile(&mut durations, 99)
        );
        println!(
            "WORKSPACE feedback {count} {} {}",
            percentile(&mut feedback, 95),
            percentile(&mut feedback, 99)
        );
        assert_eq!(percentile(&mut feedback, 95), 1);
        stage.stop().unwrap();
    }
}
