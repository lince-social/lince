//! The Stage's summaries of dormant cards on the GPU (render's DR-63): a card Content has built
//! nothing for shows its stored title at the UI label size, light on its dark box, cut at the
//! box's edge — at zoom 1 and at a Summary zoom, where the box shrinks and the label does not. The
//! test plays Content and builds nothing. Needs a Vulkan device; without one it reports that and
//! passes.

use lince_stage::host::headless::HeadlessOutput;
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::StageConfig;
use lince_stage::stage::proto::StageCtl;
use lince_wire::{Arrangement, NO_GROUP, ShellRequest, SpawnMode, SpawnRow, Txn, UiEvent};
use std::time::{Duration, Instant};

const W: u32 = 400;
const H: u32 = 240;
/// The owner's colour (it has no title: its proxy) and the card's.
const OWNER: [u8; 3] = [16, 16, 16];
const CARD: [u8; 3] = [48, 48, 48];

fn px(img: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

/// The image as a PPM in the test's temporary directory, to look at.
fn write_ppm(name: &str, bgra: &[u8]) {
    let mut out = format!("P6\n{W} {H}\n255\n").into_bytes();
    for px in bgra.as_chunks::<4>().0 {
        out.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let _ = std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name),
        out,
    );
}

fn frame(stage: &mut DeviceStage) -> Vec<u8> {
    assert!(
        stage.settle(Duration::from_millis(60), Duration::from_secs(20)),
        "the Stage settles"
    );
    stage.snapshot(0).expect("an image")
}

/// Pixels of `[x0, x1) × [y0, y1)` brighter than anything but the title (any channel above 120).
fn lit(img: &[u8], [x0, y0, x1, y1]: [u32; 4]) -> usize {
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| px(img, x, y).iter().any(|&c| c > 120))
        .count()
}

#[test]
fn a_dormant_cards_title_is_drawn_light_on_its_box_and_cut_at_its_edge() {
    let (stage_ends, mut content, _dynamics) = lince_wire::channels().unwrap();
    let outputs = vec![HeadlessOutput {
        name: "M".into(),
        width: W,
        height: H,
        period_ns: 16_666_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let started = spawn_headless(outputs, StageConfig::default(), stage_ends, |s| {
        let ws = s.add_workspace();
        let view = s.add_view(0, ws);
        s.set_camera(view, [200.0, 120.0], 1.0);
        let owner = s
            .add_item(
                ws,
                Pose::flat(200.0, 120.0),
                [200.0, 120.0, 0.0],
                0xFF10_1010,
                Authority::Authored,
            )
            .unwrap();
        (view, owner)
    });
    let (mut stage, _grants, (view, owner)) = match started {
        Ok(v) => v,
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let title = "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWW";
    let row = SpawnRow {
        key: 1,
        record: 1,
        order: 0,
        group: [NO_GROUP, NO_GROUP],
        size: [200.0, 60.0],
        title: title.into(),
        colour: 0xFF30_3030,
    };
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.shell.push(ShellRequest::Arrange {
        owner,
        arrangement: Arrangement::grid(1, 200.0, 16.0),
    });
    txn.shell.push(ShellRequest::Spawn {
        owner,
        batch: 1,
        rows: vec![row],
        mode: SpawnMode::AtSource,
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut spawned = false;
    while !spawned {
        while let Some(e) = content.ui_rx.recv() {
            spawned |= matches!(e, UiEvent::Spawned { batch: 1, .. });
        }
        assert!(Instant::now() < deadline, "the card was spawned");
        std::thread::sleep(Duration::from_millis(1));
    }

    let img = frame(&mut stage);
    write_ppm("titles-zoom1.ppm", &img);
    assert!(
        near(px(&img, 112, 66), CARD, 4),
        "the card's box below its title: {:?}",
        px(&img, 112, 66)
    );
    assert!(
        near(px(&img, 300, 120), OWNER, 4),
        "the owner beside it: {:?}",
        px(&img, 300, 120)
    );
    let inside = lit(&img, [14, 13, 211, 28]);
    assert!(
        inside > 300,
        "the title is drawn light on the box: {inside} lit px"
    );
    assert_eq!(
        lit(&img, [213, 10, 400, 30]),
        0,
        "nothing of the title past the box's right edge"
    );
    assert_eq!(
        lit(&img, [12, 30, 212, 72]),
        0,
        "one line, nothing below it"
    );

    stage.send(StageCtl::Camera {
        view,
        centre: [200.0 / 0.3, 120.0 / 0.3],
        zoom: 0.3,
    });
    let img = frame(&mut stage);
    write_ppm("titles-zoom03.ppm", &img);
    let inside = lit(&img, [5, 4, 63, 21]);
    assert!(inside > 60, "the title on the small box: {inside} lit px");
    assert_eq!(
        lit(&img, [66, 0, 400, 40]),
        0,
        "cut at the small box's edge"
    );
    stage.stop().unwrap();
}
