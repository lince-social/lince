//! Overview's live previews as the Program asks for them (`ShellRequest::Preview`, DS-76/77), on a
//! Stage with no GPU: the backdrop filling the output on the panel layer, Overview above it, one
//! preview per workspace card — the workspace the canvas shows among them, with an item far larger
//! than the output. Each preview's view stays in its card's rectangle, and Overview, stacked above
//! the backdrop, stays drawn above the previews. The test plays Content.

use lince_stage::geom::IRect;
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::shell::workspaces::{WorkspacesCtl, WorkspacesProbe};
use lince_stage::stage::proto::StageCtl;
use lince_wire::screen::{CoverRect, layer};
use lince_wire::{ContentEnds, ShellRequest, Txn};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

fn send(content: &mut ContentEnds, turn: u64, f: impl FnOnce(&mut Txn)) {
    let mut txn = Box::new(Txn {
        turn,
        ..Default::default()
    });
    f(&mut txn);
    content.txn_tx.send(txn);
    content.txn_tx.flush();
}

fn ws_probe(stage: &mut StageHandle) -> WorkspacesProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Workspaces(WorkspacesCtl::Probe { reply: tx }));
    rx.recv_timeout(PATIENCE).expect("the Stage answers")
}

#[test]
fn overviews_previews_stay_in_their_cards_and_overview_stays_above_them() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (backdrop, overview, a, b)) =
        spawn_null(NullStageConfig::default(), ends, |s| {
            let a = s.add_workspace();
            let b = s.add_workspace();
            let v = s.add_view(0, a);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.add_item(
                a,
                Pose::flat(0.0, 0.0),
                [10_000.0, 10_000.0, 0.0],
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("huge");
            let backdrop = s
                .add_item(
                    a,
                    Pose::flat(0.0, 0.0),
                    [400.0, 240.0, 0.0],
                    0xFF20_2020,
                    Authority::Authored,
                )
                .expect("backdrop");
            let overview = s
                .add_item(
                    a,
                    Pose::flat(0.0, 0.0),
                    [400.0, 240.0, 0.0],
                    0xFF10_1010,
                    Authority::Authored,
                )
                .expect("overview");
            s.add_item(
                b,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF40_6080,
                Authority::Authored,
            )
            .expect("card");
            (backdrop, overview, a, b)
        })
        .expect("stage");
    send(&mut content, 1, |t| {
        for item in [backdrop, overview] {
            t.shell.push(ShellRequest::Fill {
                item,
                fill: Some(CoverRect::Output),
            });
            t.shell.push(ShellRequest::Layer {
                item,
                layer: layer::PANEL,
            });
        }
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let n = stage.probe(1).map(|p| p.visible.len()).unwrap_or(0);
        if n == 2 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "both elements on the screen layer: {:?}",
            stage.probe(1).map(|p| p.visible)
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Preview {
            item: backdrop,
            key: 0,
            slot: 0,
            rect: [100.0, 50.0, 600.0, 100.0],
            clip: 0,
            workspace: Some(a),
        });
        t.shell.push(ShellRequest::Preview {
            item: backdrop,
            key: 1,
            slot: 0,
            rect: [100.0, 200.0, 600.0, 100.0],
            clip: 0,
            workspace: Some(b),
        });
    });
    let cards = [
        IRect::new(100, 50, 700, 150),
        IRect::new(100, 200, 700, 300),
    ];
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let p = ws_probe(&mut stage);
        let out = &p.outputs[0];
        let previews: Vec<(u8, IRect)> = out
            .iter()
            .filter(|&&v| v >= 2)
            .map(|&v| p.views[v as usize])
            .filter(|v| v.1 != IRect::from_size(800, 480))
            .map(|v| (v.0, v.1))
            .collect();
        let whole: Vec<u32> = out
            .iter()
            .copied()
            .filter(|&v| v >= 2 && p.views[v as usize].1 == IRect::from_size(800, 480))
            .collect();
        let in_cards = previews.len() == 2
            && previews.contains(&(a, cards[0]))
            && previews.contains(&(b, cards[1]));
        let upper_last = whole.last().is_some_and(|&u| out.last() == Some(&u));
        let rows = |stage: &mut StageHandle, v: u32| -> Vec<u32> {
            stage
                .probe(v)
                .map(|p| p.visible.iter().map(|v| v.0).collect())
                .unwrap_or_default()
        };
        let (lower, upper) = (
            rows(&mut stage, 1),
            out.last().map(|&u| rows(&mut stage, u)).unwrap_or_default(),
        );
        if in_cards && upper_last && lower == [backdrop] && upper == [overview] {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the previews in their cards, Overview above: outputs {:?}, views {:?}, lower {lower:?}, upper {upper:?}",
            p.outputs,
            p.views
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    stage.stop().expect("clean stop");
}
