use lince_stage::geom::IRect;
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::shell::workspaces::{WorkspacesCtl, WorkspacesProbe};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::screen::{ScreenPin, Visible};
use lince_wire::{
    ContentEnds, ItemId, ItemUpdate, Lod, PointerKind, PropPatch, ShellRequest, Txn, UiEvent,
    button,
};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

const PREVIEW_VIEW: u32 = 2;

fn start() -> (StageHandle, ContentEnds, ItemId, [ItemId; 3], u8) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (stage, _grants, (overview, cards, b)) =
        spawn_null(NullStageConfig::default(), ends, |s| {
            let a = s.add_workspace();
            let b = s.add_workspace();
            let v = s.add_view(0, a);
            s.set_camera(v, [0.0, 0.0], 1.0);
            let overview = s
                .add_item(
                    a,
                    Pose::flat(0.0, 0.0),
                    [300.0, 200.0, 0.0],
                    0xFF20_2020,
                    Authority::Authored,
                )
                .expect("overview");
            let card = |s: &mut lince_stage::stage::Stage<_>, x: f64, y: f64| {
                s.add_item(
                    b,
                    Pose::flat(x, y),
                    [100.0, 50.0, 0.0],
                    0xFF40_6080,
                    Authority::Authored,
                )
                .expect("card")
            };
            let cards = [
                card(s, -500.0, -200.0),
                card(s, 500.0, 200.0),
                card(s, 0.0, 0.0),
            ];
            (overview, cards, b)
        })
        .expect("stage");
    (stage, content, overview, cards, b)
}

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

fn until(
    stage: &mut StageHandle,
    what: &str,
    pred: impl Fn(&WorkspacesProbe) -> bool,
) -> WorkspacesProbe {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let p = ws_probe(stage);
        if pred(&p) {
            return p;
        }
        assert!(
            Instant::now() < deadline,
            "timed out: {what}: views {:?}, outputs {:?}",
            p.views,
            p.outputs
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn shows_at(p: &WorkspacesProbe, b: u8, target: IRect) -> bool {
    p.outputs[0].contains(&PREVIEW_VIEW)
        && p.views
            .get(PREVIEW_VIEW as usize)
            .is_some_and(|v| v.0 == b && v.1 == target)
}

#[test]
fn a_preview_shows_a_workspace_fitted_into_an_elements_rectangle_and_follows_it() {
    let (mut stage, mut content, overview, cards, b) = start();
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Pin {
            item: overview,
            pin: Some(ScreenPin {
                anchor: [0.5, 0.5],
                offset: [0.0, 0.0],
                scale: 1.0,
            }),
        });
        t.shell.push(ShellRequest::Preview {
            item: overview,
            key: 1,
            slot: 0,
            rect: [50.0, 50.0, 400.0, 200.0],
            clip: 0,
            workspace: Some(b),
        });
    });
    until(&mut stage, "the preview shows B in its rectangle", |p| {
        shows_at(p, b, IRect::new(150, 90, 550, 290))
    });
    let deadline = Instant::now() + PATIENCE;
    let probe = loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let p = stage.probe(PREVIEW_VIEW).expect("probe");
        if p.visible.len() == 3 {
            break p;
        }
        assert!(
            Instant::now() < deadline,
            "the preview drew B's cards: {:?}",
            p.visible
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(probe.centre, [0.0, 0.0]);
    assert!((probe.zoom - 0.3).abs() < 1e-9, "{}", probe.zoom);
    assert_eq!(ws_probe(&mut stage).outputs[0], [0, 1, PREVIEW_VIEW, 3]);
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe {
        item: overview,
        reply: tx,
    });
    rx.recv_timeout(PATIENCE).expect("probe");
    let mut heard = Vec::new();
    while let Some(e) = content.ui_rx.recv() {
        heard.push(e);
    }
    assert!(!heard.iter().any(|e| matches!(e, UiEvent::Demand { item, level, .. } if cards.contains(item) && *level != Lod::Hidden)), "no demand for the previewed cards: {heard:?}");
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: overview,
            reply: tx,
        });
        if rx.recv_timeout(PATIENCE).expect("probe").flipped_turn[0] >= 1 {
            break;
        }
        assert!(Instant::now() < deadline, "the pin on screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [350.0, 190.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [350.0, 190.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let deadline = Instant::now() + PATIENCE;
    let mut pressed = None;
    while pressed.is_none() {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Pointer {
                item,
                kind: PointerKind::Press { .. },
                ..
            } = e
            {
                pressed = Some(item);
            }
        }
        assert!(Instant::now() < deadline, "a press reached something");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        pressed,
        Some(overview),
        "the element under the preview took the press"
    );
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Pin {
            item: overview,
            pin: Some(ScreenPin {
                anchor: [0.0, 0.0],
                offset: [0.0, 0.0],
                scale: 1.0,
            }),
        })
    });
    until(&mut stage, "the preview followed its element", |p| {
        shows_at(p, b, IRect::new(50, 50, 450, 250))
    });
    let clip = lince_wire::slots::CLIP;
    send(&mut content, 3, |t| {
        t.items.push(ItemUpdate {
            item: overview,
            props: vec![PropPatch::AddClip {
                slot: clip,
                node: 0,
                rect: [0.0, 0.0, 600.0, 150.0],
                radii: [0.0; 4],
                parent: 0,
            }],
            ..Default::default()
        });
        t.shell.push(ShellRequest::Preview {
            item: overview,
            key: 1,
            slot: 0,
            rect: [50.0, 50.0, 400.0, 200.0],
            clip,
            workspace: Some(b),
        });
    });
    until(&mut stage, "the preview cut by its clip", |p| {
        shows_at(p, b, IRect::new(50, 50, 450, 150))
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        let c = stage.probe(PREVIEW_VIEW).expect("probe").centre;
        if (c[0]).abs() < 1e-6 && (c[1] + 50.0 / 0.3).abs() < 1e-6 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the camera kept its mapping: {c:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    stage.stop().expect("clean stop");
}

#[test]
fn a_preview_goes_with_its_element_and_its_view_serves_the_next() {
    let (mut stage, mut content, overview, _cards, b) = start();
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Pin {
            item: overview,
            pin: Some(ScreenPin {
                anchor: [0.0, 0.0],
                offset: [0.0, 0.0],
                scale: 1.0,
            }),
        });
        t.shell.push(ShellRequest::Preview {
            item: overview,
            key: 1,
            slot: 0,
            rect: [50.0, 50.0, 400.0, 200.0],
            clip: 0,
            workspace: Some(b),
        });
    });
    until(&mut stage, "shown", |p| {
        shows_at(p, b, IRect::new(50, 50, 450, 250))
    });
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Visible {
            item: overview,
            visible: Visible::Shown(false),
        })
    });
    until(&mut stage, "off while its element is hidden", |p| {
        !p.outputs[0].contains(&PREVIEW_VIEW)
    });
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Visible {
            item: overview,
            visible: Visible::Shown(true),
        })
    });
    until(&mut stage, "back on", |p| {
        shows_at(p, b, IRect::new(50, 50, 450, 250))
    });
    send(&mut content, 4, |t| {
        t.shell.push(ShellRequest::Preview {
            item: overview,
            key: 1,
            slot: 0,
            rect: [0.0; 4],
            clip: 0,
            workspace: None,
        })
    });
    let views = until(&mut stage, "taken away", |p| {
        !p.outputs[0].contains(&PREVIEW_VIEW)
    })
    .views
    .len();
    send(&mut content, 5, |t| {
        t.shell.push(ShellRequest::Preview {
            item: overview,
            key: 2,
            slot: 0,
            rect: [0.0, 0.0, 300.0, 120.0],
            clip: 0,
            workspace: Some(b),
        })
    });
    let p = until(&mut stage, "the next preview in the kept view", |p| {
        shows_at(p, b, IRect::new(0, 0, 300, 120))
    });
    assert_eq!(p.views.len(), views, "no view was made for it");
    send(&mut content, 6, |t| {
        t.shell.push(ShellRequest::Remove {
            items: vec![overview],
        })
    });
    until(&mut stage, "gone with its element", |p| {
        !p.outputs[0].contains(&PREVIEW_VIEW)
    });
    send(&mut content, 7, |t| {
        t.shell.push(ShellRequest::Preview {
            item: overview,
            key: 3,
            slot: 0,
            rect: [0.0, 0.0, 10.0, 10.0],
            clip: 0,
            workspace: Some(200),
        })
    });
    let report = stage.stop().expect("clean stop");
    assert!(report.counters.requests_ignored >= 1);
}

#[test]
fn what_is_stacked_above_the_previews_element_is_drawn_above_its_previews() {
    use lince_wire::screen::layer;
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (list, buttons, tip, dialog, b)) =
        spawn_null(NullStageConfig::default(), ends, |s| {
            let a = s.add_workspace();
            let b = s.add_workspace();
            let v = s.add_view(0, a);
            s.set_camera(v, [0.0, 0.0], 1.0);
            let el = |s: &mut lince_stage::stage::Stage<_>, h: [f32; 2]| {
                s.add_item(
                    a,
                    Pose::flat(0.0, 0.0),
                    [h[0], h[1], 0.0],
                    0xFF20_2020,
                    Authority::Authored,
                )
                .expect("element")
            };
            let (list, buttons, tip, dialog) = (
                el(s, [300.0, 200.0]),
                el(s, [200.0, 100.0]),
                el(s, [40.0, 12.0]),
                el(s, [120.0, 60.0]),
            );
            for (x, y) in [(-500.0, -200.0), (500.0, 200.0), (0.0, 0.0)] {
                s.add_item(
                    b,
                    Pose::flat(x, y),
                    [100.0, 50.0, 0.0],
                    0xFF40_6080,
                    Authority::Authored,
                )
                .expect("card");
            }
            (list, buttons, tip, dialog, b)
        })
        .expect("stage");
    let centred = |offset: [f32; 2]| {
        Some(ScreenPin {
            anchor: [0.5, 0.5],
            offset,
            scale: 1.0,
        })
    };
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Pin {
            item: list,
            pin: centred([0.0, 0.0]),
        });
        t.shell.push(ShellRequest::Layer {
            item: list,
            layer: layer::PANEL,
        });
        t.shell.push(ShellRequest::Pin {
            item: buttons,
            pin: centred([0.0, 0.0]),
        });
        t.shell.push(ShellRequest::Layer {
            item: buttons,
            layer: layer::PANEL,
        });
        t.shell.push(ShellRequest::Pin {
            item: tip,
            pin: centred([0.0, -20.0]),
        });
        t.shell.push(ShellRequest::Layer {
            item: tip,
            layer: layer::TOOLTIP,
        });
        t.shell.push(ShellRequest::Pin {
            item: dialog,
            pin: centred([60.0, 40.0]),
        });
        t.shell.push(ShellRequest::Layer {
            item: dialog,
            layer: layer::TUTORIAL,
        });
        t.shell.push(ShellRequest::Modal {
            item: dialog,
            on: true,
        });
    });
    let screen_rows = |stage: &mut StageHandle, view: u32| -> Vec<u32> {
        stage.send(StageCtl::Redraw { output: 0 });
        stage
            .probe(view)
            .map(|p| p.visible.iter().map(|v| v.0).collect())
            .unwrap_or_default()
    };
    let rows: Vec<u32> = [list, buttons, tip, dialog]
        .iter()
        .map(|&i| i - list)
        .collect();
    let (list_row, buttons_row, tip_row, dialog_row) = (rows[0], rows[1], rows[2], rows[3]);
    let deadline = Instant::now() + PATIENCE;
    while screen_rows(&mut stage, 1) != [list_row, buttons_row, tip_row, dialog_row] {
        assert!(
            Instant::now() < deadline,
            "the screen layer: {:?}",
            screen_rows(&mut stage, 1)
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        ws_probe(&mut stage).outputs[0],
        [0, 1],
        "no split while no preview shows"
    );
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Preview {
            item: list,
            key: 1,
            slot: 0,
            rect: [100.0, 100.0, 400.0, 200.0],
            clip: 0,
            workspace: Some(b),
        })
    });
    until(
        &mut stage,
        "split: screen layer, preview, the rows above the list",
        |p| p.outputs[0] == [0, 1, PREVIEW_VIEW, 3] && p.views[PREVIEW_VIEW as usize].0 == b,
    );
    let deadline = Instant::now() + PATIENCE;
    loop {
        let (lower, upper) = (screen_rows(&mut stage, 1), screen_rows(&mut stage, 3));
        if lower == [list_row] && upper == [buttons_row, tip_row, dialog_row] {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the halves: below {lower:?}, above {upper:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    stage.send(StageCtl::Focus { item: buttons });
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe {
        item: buttons,
        reply: tx,
    });
    assert_eq!(
        rx.recv_timeout(PATIENCE).expect("probe").focus_item,
        Some(buttons)
    );
    assert_eq!(
        screen_rows(&mut stage, 3),
        [buttons_row, tip_row, dialog_row]
    );
    let press = |stage: &mut StageHandle, content: &mut ContentEnds, pos: [f64; 2]| -> ItemId {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind: PointerCtl::Press {
                button: button::LEFT,
            },
        });
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind: PointerCtl::Release {
                button: button::LEFT,
            },
        });
        let deadline = Instant::now() + PATIENCE;
        loop {
            while let Some(e) = content.ui_rx.recv() {
                if let UiEvent::Pointer {
                    item,
                    kind: PointerKind::Press { .. },
                    ..
                } = e
                {
                    return item;
                }
            }
            assert!(Instant::now() < deadline, "a press reached something");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: list,
            reply: tx,
        });
        if rx.recv_timeout(PATIENCE).expect("probe").flipped_turn[0] >= 2 {
            break;
        }
        assert!(Instant::now() < deadline, "the split on screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        press(&mut stage, &mut content, [500.0, 320.0]),
        dialog,
        "the dialog over the preview takes the press"
    );
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Modal {
            item: dialog,
            on: false,
        })
    });
    send(&mut content, 4, |t| {
        t.shell.push(ShellRequest::Preview {
            item: list,
            key: 1,
            slot: 0,
            rect: [0.0; 4],
            clip: 0,
            workspace: None,
        })
    });
    until(&mut stage, "whole again", |p| p.outputs[0] == [0, 1]);
    let deadline = Instant::now() + PATIENCE;
    while screen_rows(&mut stage, 1) != [list_row, buttons_row, tip_row, dialog_row] {
        assert!(
            Instant::now() < deadline,
            "the screen layer whole: {:?}",
            screen_rows(&mut stage, 1)
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    stage.stop().expect("clean stop");
}

fn demand_until(
    stage: &mut StageHandle,
    content: &mut ContentEnds,
    card: ItemId,
    level: Lod,
) -> Vec<(ItemId, Lod)> {
    let deadline = Instant::now() + PATIENCE;
    let mut heard = Vec::new();
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Demand { item, level: l, .. } = e {
                heard.push((item, l));
                if item == card && l == level {
                    return heard;
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "card {card} asked for {level:?}: heard {heard:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_parts_preview_shows_one_item_fitted_and_builds_only_it() {
    scoped_part(false)
}

#[test]
fn a_local_portal_forwards_pointer_input_only_inside_the_opening() {
    scoped_part(true)
}

fn scoped_part(interactive: bool) {
    let (mut stage, mut content, overview, cards, b) = start();
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Pin {
            item: overview,
            pin: Some(ScreenPin {
                anchor: [0.5, 0.5],
                offset: [0.0, 0.0],
                scale: 1.0,
            }),
        });
        t.shell.push(ShellRequest::Preview {
            item: overview,
            key: 1,
            slot: 0,
            rect: [50.0, 50.0, 68.0, 60.0],
            clip: 0,
            workspace: Some(b),
        });
        t.shell.push(ShellRequest::PreviewPart {
            interactive,
            item: overview,
            key: 1,
            part: [-100.0, -50.0, 200.0, 100.0],
        });
    });
    until(&mut stage, "the preview shows its rectangle", |p| {
        shows_at(p, b, IRect::new(150, 90, 218, 150))
    });
    let deadline = Instant::now() + PATIENCE;
    let probe = loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let p = stage.probe(PREVIEW_VIEW).expect("probe");
        if (p.zoom - 0.34).abs() < 1e-9 {
            break p;
        }
        assert!(
            Instant::now() < deadline,
            "fitted to the part: zoom {}",
            p.zoom
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(probe.centre, [0.0, 0.0]);
    let heard = demand_until(&mut stage, &mut content, cards[2], Lod::Live);
    assert!(
        !heard
            .iter()
            .any(|&(i, l)| i != cards[2] && cards.contains(&i) && l != Lod::Hidden),
        "only the card shown is asked for: {heard:?}"
    );
    if interactive {
        for (pos, expected) in [([184., 120.], cards[2]), ([275., 140.], overview)] {
            let deadline = Instant::now() + PATIENCE;
            loop {
                let (tx, rx) = mpsc::channel();
                stage.send(StageCtl::Redraw { output: 0 });
                stage.send(StageCtl::HitProbe {
                    item: overview,
                    reply: tx,
                });
                if rx.recv_timeout(PATIENCE).expect("probe").flipped_turn[0] >= 1 {
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(2));
            }
            for kind in [
                PointerCtl::Press {
                    button: button::LEFT,
                },
                PointerCtl::Release {
                    button: button::LEFT,
                },
            ] {
                stage.send(StageCtl::Pointer {
                    output: 0,
                    pos,
                    kind,
                });
            }
            loop {
                if let Some(UiEvent::Pointer {
                    item,
                    kind: PointerKind::Press { .. },
                    ..
                }) = content.ui_rx.recv()
                {
                    assert_eq!(item, expected);
                    break;
                }
                assert!(Instant::now() < deadline, "no press at {pos:?}");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Preview {
            item: overview,
            key: 1,
            slot: 0,
            rect: [0.0; 4],
            clip: 0,
            workspace: None,
        })
    });
    demand_until(&mut stage, &mut content, cards[2], Lod::Hidden);
    stage.stop().expect("clean stop");
}
