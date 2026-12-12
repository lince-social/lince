//! The GPU paths behind `lince_wire::unvalidated` (render's DR-89 to DR-114), each drawn through a
//! headless Stage with the gate open: a gradient, an appearance fade, the shadows, the overlay
//! streams, an item over its effect, a volume effect, an embedded preview, an effect taking its
//! numeric readings, an effect read back, a mesh effect's body, a placement cut by its Sand, the
//! backdrop blur, a clip cut by the scroll viewport around it, and a material's local texture. (`window-unmap` needs the nested host's window: not here.)
//!
//! Each test opens the gate for its process (`LINCE_UNVALIDATED_GPU=1`) before anything reads it.
//! Needs a Vulkan device; without one each test reports that and passes. Lavapipe with validation
//! and GPU-assisted validation first, then the GPU, one test at a time.

#[path = "gated_gpu/scale.rs"]
mod scale;

use lince_scene::{Lighting, Pid};
use lince_stage::host::headless::{HeadlessHost, HeadlessOutput};
use lince_stage::proof::device::{DeviceStage, spawn_headless};
use lince_stage::scene::types::{Kind, Prim, Style, premul_rgba8};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::appearance::AppearanceSettings;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::spatial::{Cadence, EffectStats, WorldCtl};
use lince_stage::stage::{Stage, StageConfig};
use lince_wire::container::{LayoutRules, Overflow};
use lince_wire::gpu::{ArenaRange, NONE, chunk_flags, slots};
use lince_wire::overlay::{OverlayAt, OverlayShape};
use lince_wire::{
    ChunkPatch, ContentEnds, ContentGrants, ItemId, ItemUpdate, PropPatch, Rect, ShellRequest,
    StyleId, Txn,
};
use lince_world::camera::Camera;
use lince_world::math::DVec3;
use lince_world::records::WorkspaceRecords;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const W: u32 = 480;
const H: u32 = 270;
const PATIENCE: Duration = Duration::from_secs(60);

/// Opens the gate for this process before anything reads it.
fn gate() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: set once, before any thread of the test reads the environment.
    ONCE.call_once(|| unsafe { std::env::set_var(lince_wire::unvalidated::ENV, "1") });
    assert!(lince_wire::unvalidated::on(), "the gate opens");
}

fn px(img: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [img[i + 2], img[i + 1], img[i]]
}

fn near(a: [u8; 3], b: [u8; 3], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

/// Writes an output's image as a PPM beside the test's other outputs, for a look.
fn dump(name: &str, img: &[u8]) {
    let mut ppm = format!("P6\n{W} {H}\n255\n").into_bytes();
    for px in img.as_chunks::<4>().0 {
        ppm.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    let _ = std::fs::write(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("gated_gpu_{name}.ppm")),
        ppm,
    );
}

/// The output's pixel of the canvas point `(x, y)` (camera at the origin, zoom 1).
fn at(x: f32, y: f32) -> (u32, u32) {
    ((W as f32 / 2.0 + x) as u32, (H as f32 / 2.0 + y) as u32)
}

/// Content, played by the test: chunks written to its block, transactions sent.
struct Content {
    ends: ContentEnds,
    grants: ContentGrants,
    next: u32,
    turn: u64,
}

impl Content {
    /// One Live chunk for `item`, of `prims` in its inner node, its box `size` from its top-left.
    fn chunk(&mut self, item: ItemId, prims: &[Prim], size: [f32; 2], flags: u32) -> ItemUpdate {
        self.grants
            .block
            .write(self.next, prims)
            .expect("room in the block");
        let range = ArenaRange {
            block: self.grants.block_index,
            first: self.next,
            count: prims.len() as u32,
        };
        self.next += prims.len() as u32;
        ItemUpdate {
            item,
            chunks: vec![ChunkPatch::Insert {
                at: 0,
                range,
                bounds: Rect::from_xywh(0.0, 0.0, size[0], size[1]),
                flags,
                glyph_uses: None,
            }],
            props: vec![PropPatch::Add {
                slot: slots::INNER,
                parent: NONE,
                xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                flags: 0,
                opacity: 1.0,
            }],
            size_serial: 1,
            ..Default::default()
        }
    }

    /// A filled rectangle of `item`'s inner node.
    fn rect(xywh: [f32; 4], colour: u32) -> Prim {
        Prim::rect(Kind::Rect, xywh, colour, 0, StyleId(0), slots::INNER, 0)
    }

    fn push(&mut self, items: Vec<ItemUpdate>, shell: Vec<ShellRequest>) {
        self.turn += 1;
        self.ends.txn_tx.send(Box::new(Txn {
            turn: self.turn,
            items,
            shell,
            ..Default::default()
        }));
        self.ends.txn_tx.flush();
    }
}

/// A Stage on the device with the gate open and one output per name; `None` without a device.
fn start<R: Send + 'static>(
    names: &[&str],
    setup: impl FnOnce(&mut Stage<HeadlessHost>) -> R + Send + 'static,
) -> Option<(DeviceStage, Content, R)> {
    gate();
    let (stage_ends, ends, dynamics) = lince_wire::channels().unwrap();
    std::mem::forget(dynamics);
    let outputs = names
        .iter()
        .map(|n| HeadlessOutput {
            name: (*n).into(),
            width: W,
            height: H,
            period_ns: 16_666_667,
            scale: 1.0,
            phase_offset_ns: 0,
        })
        .collect();
    match spawn_headless(outputs, StageConfig::default(), stage_ends, setup) {
        Ok((stage, grants, r)) => Some((
            stage,
            Content {
                ends,
                grants,
                next: 0,
                turn: 0,
            },
            r,
        )),
        Err(e) if e.contains("Vulkan") => {
            eprintln!("skipped: no suitable Vulkan device ({e})");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// A flat workspace shown by output 0's canvas view at the origin, zoom 1: (workspace, view).
fn canvas(s: &mut Stage<HeadlessHost>) -> (u8, u32) {
    let ws = s.add_workspace();
    let view = s.add_view(0, ws);
    s.set_camera(view, [0.0, 0.0], 1.0);
    (ws, view)
}

fn settled(stage: &mut DeviceStage, name: &str) -> Vec<u8> {
    assert!(
        stage.settle(Duration::from_millis(250), PATIENCE),
        "{name}: comes to rest"
    );
    let img = stage
        .snapshot(0)
        .expect("the headless host reads its image back");
    dump(name, &img);
    img
}

fn wait_images(stage: &DeviceStage, stats: &EffectStats, what: &str) {
    assert!(
        stage.wait_until(PATIENCE, |_| stats.images.load(Ordering::Relaxed) >= 1),
        "{what}: the first image (state {}, diagnostics {:?})",
        stats.state.load(Ordering::Relaxed),
        stats.diagnostics.lock().map(|d| d.clone())
    );
}

fn stop(stage: DeviceStage) {
    let report = stage.stop().unwrap();
    assert_eq!(report.counters.frames_skipped, 0);
}

const WHITE: u32 = 0xFFFF_FFFF;
const RED: [u8; 3] = [220, 30, 30];
const BLUE: [u8; 3] = [30, 30, 220];

fn colour(c: [u8; 3]) -> u32 {
    premul_rgba8(c[0], c[1], c[2], 255)
}

/// `gradient` (DR-89): a gradient prim from red at its left fading out to its right, over a blue
/// box.
#[test]
fn a_gradient_goes_from_its_colour_to_its_end_along_its_angle() {
    let Some((mut stage, mut content, item)) = start(&["gradient"], |s| {
        let (ws, _) = canvas(s);
        s.define_style(
            StyleId(60),
            Style {
                params: [0.0, 0.0],
                ..Default::default()
            },
        )
        .unwrap();
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .unwrap()
    }) else {
        return;
    };
    let prims = [
        Content::rect([0.0, 0.0, 200.0, 100.0], colour(BLUE)),
        Prim::rect(
            Kind::Gradient,
            [0.0, 0.0, 200.0, 100.0],
            colour(RED),
            0,
            StyleId(60),
            slots::INNER,
            0,
        ),
    ];
    let upd = content.chunk(item, &prims, [200.0, 100.0], 0);
    content.push(vec![upd], vec![]);
    std::thread::sleep(Duration::from_millis(100));
    let img = settled(&mut stage, "gradient");
    let (l, m, r) = (
        px(&img, at(-98.0, 0.0).0, H / 2),
        px(&img, W / 2, H / 2),
        px(&img, at(98.0, 0.0).0, H / 2),
    );
    assert!(near(l, RED, 12), "red at its left: {l:?}");
    assert!(near(r, BLUE, 12), "blue at its right: {r:?}");
    assert!(
        near(m, [125, 30, 125], 14),
        "half way between in the middle: {m:?}"
    );
    stop(stage);
}

/// `appearance-fade` (DR-91): an item fades in, and fades from 0.85 when it takes the focus; at
/// the end it is opaque.
#[test]
fn an_item_fades_in_and_ends_opaque() {
    let Some((mut stage, mut content, item)) = start(&["fade"], |s| {
        let (ws, _) = canvas(s);
        s.set_appearance(AppearanceSettings {
            shadow_radius: 0.0,
            blur_radius: 0.0,
            fade_ms: 200,
            motion: true,
        })
        .unwrap();
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            colour(BLUE),
            Authority::Authored,
        )
        .unwrap()
    }) else {
        return;
    };
    let upd = content.chunk(
        item,
        &[Content::rect([0.0, 0.0, 200.0, 100.0], colour(RED))],
        [200.0, 100.0],
        0,
    );
    content.push(vec![upd], vec![]);
    std::thread::sleep(Duration::from_millis(30));
    let early = stage.snapshot(0).unwrap();
    dump("fade_early", &early);
    let img = settled(&mut stage, "fade");
    assert!(
        near(px(&img, W / 2, H / 2), RED, 3),
        "opaque at the end: {:?}",
        px(&img, W / 2, H / 2)
    );
    stage.send(StageCtl::Focus { item });
    std::thread::sleep(Duration::from_millis(20));
    let img = settled(&mut stage, "fade_focus");
    assert!(
        near(px(&img, W / 2, H / 2), RED, 3),
        "opaque after the focus fade: {:?}",
        px(&img, W / 2, H / 2)
    );
    stop(stage);
}

/// `shadow` (DR-103): an item drawn at Live casts a shadow on the white item under it.
#[test]
fn an_item_casts_its_shadow_on_what_lies_under_it() {
    let Some((mut stage, mut content, (_under, item))) = start(&["shadow"], |s| {
        let (ws, _) = canvas(s);
        s.set_appearance(AppearanceSettings {
            shadow_radius: 16.0,
            ..AppearanceSettings::default()
        })
        .unwrap();
        let under = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [200.0, 120.0, 0.0],
                WHITE,
                Authority::Authored,
            )
            .unwrap();
        let item = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [60.0, 30.0, 0.0],
                colour(BLUE),
                Authority::Authored,
            )
            .unwrap();
        (under, item)
    }) else {
        return;
    };
    let upd = content.chunk(
        item,
        &[Content::rect([0.0, 0.0, 120.0, 60.0], colour(BLUE))],
        [120.0, 60.0],
        0,
    );
    content.push(vec![upd], vec![]);
    std::thread::sleep(Duration::from_millis(100));
    let img = settled(&mut stage, "shadow");
    let far = px(&img, at(-180.0, -100.0).0, at(-180.0, -100.0).1);
    assert!(
        near(far, [255, 255, 255], 2),
        "white away from the item: {far:?}"
    );
    assert!(
        near(px(&img, W / 2, H / 2), BLUE, 3),
        "the item: {:?}",
        px(&img, W / 2, H / 2)
    );
    let around =
        [at(0.0, 34.0), at(0.0, -34.0), at(64.0, 0.0), at(-64.0, 0.0)].map(|(x, y)| px(&img, x, y));
    assert!(
        around.iter().any(|p| p[0] < 245),
        "a shadow just outside the item: {around:?}"
    );
    stop(stage);
}

/// `overlay` (DR-101): a line with an arrow between two items, an outline of one, a label and an
/// edge label, drawn in the workspace's overlay streams.
#[test]
fn the_overlay_draws_lines_outlines_and_labels() {
    let Some((mut stage, mut content, (a, b))) = start(&["overlay"], |s| {
        let (ws, _) = canvas(s);
        s.set_appearance(AppearanceSettings {
            shadow_radius: 0.0,
            ..AppearanceSettings::default()
        })
        .unwrap();
        let a = s
            .add_item(
                ws,
                Pose::flat(-120.0, 0.0),
                [40.0, 30.0, 0.0],
                colour(BLUE),
                Authority::Authored,
            )
            .unwrap();
        let b = s
            .add_item(
                ws,
                Pose::flat(120.0, 0.0),
                [40.0, 30.0, 0.0],
                colour(BLUE),
                Authority::Authored,
            )
            .unwrap();
        (a, b)
    }) else {
        return;
    };
    let green = premul_rgba8(0, 255, 0, 255);
    let shapes = vec![
        OverlayShape::Line {
            a: OverlayAt::centre(a),
            b: OverlayAt::centre(b),
            colour: green,
            arrow: true,
        },
        OverlayShape::Outline {
            item: b,
            rect: None,
            colour: premul_rgba8(255, 255, 0, 255),
        },
        OverlayShape::Label {
            at: OverlayAt::centre(a),
            offset: [0.0, 40.0],
            text: "Label".into(),
            colour: WHITE,
        },
        OverlayShape::EdgeLabel {
            a,
            b,
            text: "relation".into(),
            colour: WHITE,
        },
    ];
    content.push(
        vec![],
        vec![ShellRequest::SetOverlay {
            owner: a,
            workspace: None,
            shapes,
        }],
    );
    std::thread::sleep(Duration::from_millis(200));
    let img = settled(&mut stage, "overlay");
    let line = (H / 2 - 2..=H / 2 + 2)
        .map(|y| px(&img, at(-60.0, 0.0).0, y))
        .collect::<Vec<_>>();
    assert!(
        line.iter().any(|p| p[1] > p[0] + 30 && p[1] > p[2] + 30),
        "the line across the gap: {line:?}"
    );
    let edge = (at(78.0, 0.0).0..=at(82.0, 0.0).0)
        .map(|x| px(&img, x, at(0.0, -20.0).1))
        .collect::<Vec<_>>();
    assert!(
        edge.iter().any(|p| p[0] > p[2] + 30 && p[1] > p[2] + 30),
        "b's outline: {edge:?}"
    );
    let mut lit = 0;
    for y in at(0.0, 40.0).1..at(0.0, 60.0).1 {
        for x in at(-130.0, 0.0).0..at(-60.0, 0.0).0 {
            lit += usize::from(px(&img, x, y).iter().all(|&c| c > 150));
        }
    }
    assert!(lit > 4, "the label's glyphs: {lit} light pixels");
    stop(stage);
}

const STILL: &str = "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(uv.x, uv.y, 0.25, 1.0);\n}\n";

/// `over-effect` (DR-92): an item whose every Live chunk is flagged over its effect draws them
/// after the effect's image.
#[test]
fn an_items_chunks_are_drawn_over_its_effect() {
    let Some((mut stage, mut content, (item, stats))) = start(&["over"], |s| {
        let (ws, view) = canvas(s);
        let item = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF80_8080,
                Authority::Authored,
            )
            .unwrap();
        let stats = s
            .show_effect(view, item, STILL, Cadence::EveryFrame, None)
            .expect("shown");
        (item, stats)
    }) else {
        return;
    };
    let upd = content.chunk(
        item,
        &[Content::rect([10.0, 10.0, 40.0, 20.0], colour(RED))],
        [200.0, 100.0],
        chunk_flags::OVER_EFFECT,
    );
    content.push(vec![upd], vec![]);
    wait_images(&stage, &stats, "over-effect");
    let img = settled(&mut stage, "over_effect");
    let chunk = px(&img, at(-70.0, 0.0).0, at(0.0, -30.0).1);
    assert!(near(chunk, RED, 3), "the chunk over the effect: {chunk:?}");
    let effect = px(&img, W / 2, H / 2);
    assert!(
        near(effect, [128, 128, 64], 6),
        "the effect's image elsewhere: {effect:?}"
    );
    stop(stage);
}

/// `volume-effect` (DR-93): a dense white volume marched over an item's box covers its middle.
#[test]
fn a_volume_effect_is_marched_into_its_image() {
    let cloud = "fn shade(p: vec3<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(1.0, 1.0, 1.0, 16.0);\n}\n";
    let Some((mut stage, _content, stats)) = start(&["volume"], move |s| {
        let (ws, view) = canvas(s);
        let item = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 100.0, 0.0],
                colour(BLUE),
                Authority::Authored,
            )
            .unwrap();
        s.show_volume_effect(view, item, cloud, 32, Cadence::Frozen, None)
            .expect("shown")
    }) else {
        return;
    };
    wait_images(&stage, &stats, "volume");
    let img = settled(&mut stage, "volume");
    let centre = px(&img, W / 2, H / 2);
    assert!(
        centre.iter().all(|&c| c > 200),
        "the dense cloud covers the middle: {centre:?}"
    );
    stop(stage);
}

/// `embedded-effect` (DR-94): an effect drawn into one of Content's image slots shows where an
/// `Image` prim names it, over Content's placeholder.
#[test]
fn an_embedded_effect_shows_in_its_image_slot() {
    let Some((mut stage, mut content, item)) = start(&["embedded"], |s| {
        let (ws, _) = canvas(s);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 60.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .unwrap()
    }) else {
        return;
    };
    let slot = slots::SURFACE + 3;
    let prims = [
        Content::rect([0.0, 0.0, 200.0, 120.0], colour(BLUE)),
        Prim::surface(
            Kind::Image,
            [40.0, 20.0, 120.0, 80.0],
            slot,
            0xFFFF_FFFF,
            0,
            slots::INNER,
            0,
        ),
    ];
    let upd = content.chunk(item, &prims, [200.0, 120.0], chunk_flags::HAS_IMAGE);
    let preview = ShellRequest::EffectPreview {
        slot,
        item,
        source: STILL.into(),
        steps: 0,
        size: [120.0, 80.0],
        frozen: true,
        report: None,
    };
    content.push(vec![upd], vec![preview]);
    let deadline = Instant::now() + PATIENCE;
    let img = loop {
        let img = settled(&mut stage, "embedded");
        if !near(px(&img, W / 2, H / 2), BLUE, 3) || Instant::now() > deadline {
            break img;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let centre = px(&img, W / 2, H / 2);
    assert!(
        near(centre, [128, 128, 64], 8),
        "the effect in the slot: {centre:?}"
    );
    let outside = px(&img, at(-90.0, 0.0).0, H / 2);
    assert!(
        near(outside, BLUE, 3),
        "the placeholder around it: {outside:?}"
    );

    // Replace the frozen shader once. The rest of the animation belongs to Stage.
    let preview = ShellRequest::EffectPreview {
        slot,
        item,
        source: "fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(0.5 + 0.5 * sin(t * 2.0), uv.y, 0.25, 1.0);\n}\n".into(),
        steps: 0,
        size: [120.0, 80.0],
        frozen: false,
        report: None,
    };
    content.push(vec![], vec![preview]);
    let counters = || {
        stage
            .status
            .embedded_counters(&content.ends, &content.grants)
    };
    assert!(stage.wait_until(PATIENCE, |_| counters().images >= 10));
    content.ends.wake.arm();
    let before = counters();
    let (mut low, mut high) = (u8::MAX, 0);
    let deadline = Instant::now() + PATIENCE;
    for count in (25..=300).step_by(25) {
        assert!(
            stage.wait_until(deadline.saturating_duration_since(Instant::now()), |s| {
                s.embedded_counters(&content.ends, &content.grants).images >= before.images + count
            }),
            "animation stalled before image {count}"
        );
        let img = stage.snapshot(0).expect("animated frame");
        let [r, g, b] = px(&img, W / 2, H / 2);
        assert!(g.abs_diff(128) <= 8 && b.abs_diff(64) <= 8);
        assert!(near(px(&img, at(-90.0, 0.0).0, H / 2), BLUE, 3));
        low = low.min(r);
        high = high.max(r);
    }
    let after = stage
        .status
        .embedded_counters(&content.ends, &content.grants);
    content.ends.wake.disarm();
    eprintln!("embedded preview red {low}..{high}, counters {before:?} → {after:?}");
    assert!(high - low > 64, "the centre pixel must visibly animate");
    assert!(after.time_pushes > before.time_pushes);
    assert_eq!(after.primitive_bytes, before.primitive_bytes);
    assert_eq!(after.item_table_bytes, before.item_table_bytes);
    assert_eq!(after.content_transactions, before.content_transactions);
    assert_eq!(after.content_requests, before.content_requests);
    assert_eq!(after.content_wakes, before.content_wakes);

    content.push(vec![], vec![ShellRequest::DropImage { slot }]);
    std::thread::sleep(Duration::from_millis(100));
    let img = settled(&mut stage, "embedded_dropped");
    assert!(
        near(px(&img, W / 2, H / 2), BLUE, 3),
        "the placeholder after the drop: {:?}",
        px(&img, W / 2, H / 2)
    );
    stop(stage);
}

/// `effect-inputs` (DR-113): an effect whose `shade` takes the numeric readings gets them from the
/// line its program's text carries.
#[test]
fn an_effect_takes_its_numeric_readings() {
    use lince_wire::effect_inputs::{EffectInputs, marked};
    let source = "fn shade(uv: vec2<f32>, t: f32, numeric0: vec4<f32>, numeric1: vec4<f32>, present0: vec4<u32>, present1: vec4<u32>) -> vec4<f32> {\n    return vec4<f32>(numeric0.y, numeric1.z, f32(present0.w) * 0.5, 1.0);\n}\n";
    let text = marked(
        source,
        &EffectInputs::new(
            [0.0, 0.25, 0.0, 0.0, 0.0, 0.0, 0.75, 0.0],
            [1, 1, 1, 1, 1, 1, 1, 1],
        ),
    );
    let Some((mut stage, _content, stats)) = start(&["inputs"], move |s| {
        let (ws, view) = canvas(s);
        let item = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF80_8080,
                Authority::Authored,
            )
            .unwrap();
        s.show_effect(view, item, &text, Cadence::EveryFrame, None)
            .expect("shown")
    }) else {
        return;
    };
    wait_images(&stage, &stats, "inputs");
    let img = settled(&mut stage, "inputs");
    let centre = px(&img, W / 2, H / 2);
    assert!(
        near(centre, [64, 191, 128], 6),
        "the readings' colour: {centre:?}"
    );
    stop(stage);
}

/// `effect-readback` (DR-114): an effect drawn small for the CPU and read back, flat and as a
/// volume.
#[test]
fn an_effect_is_read_back_for_the_cpu() {
    let Some((mut stage, _content, item)) = start(&["readback"], |s| {
        let (ws, _) = canvas(s);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF80_8080,
            Authority::Authored,
        )
        .unwrap()
    }) else {
        return;
    };
    let read = |stage: &mut DeviceStage, item: ItemId, source: &str, steps: u32, size: [u32; 2]| {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let (tx, rx) = std::sync::mpsc::channel();
            stage.send(StageCtl::World(WorldCtl::Readback {
                item,
                source: source.into(),
                steps,
                size,
                reply: tx,
            }));
            if let Some(p) = rx
                .recv_timeout(PATIENCE)
                .expect("the Stage answers")
                .filter(|p| p.size == size)
            {
                return p;
            }
            assert!(Instant::now() < deadline, "the pixels come back");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let p = read(&mut stage, item, STILL, 0, [64, 32]);
    assert_eq!((p.size, p.rgba.len()), ([64, 32], 64 * 32 * 4));
    let texel = |x: u32, y: u32| -> [u8; 4] {
        let i = ((y * 64 + x) * 4) as usize;
        [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2], p.rgba[i + 3]]
    };
    let [r, g, b, a] = texel(48, 8);
    let (u, v) = (48.5 / 64.0, 8.5 / 32.0);
    let close = |c: u8, want: f32| (f32::from(c) - want * 255.0).abs() <= 3.0;
    assert!(
        close(r, u) && close(g, v) && close(b, 0.25) && a == 255,
        "shade at (48, 8): {:?}",
        [r, g, b, a]
    );
    let cloud = "fn shade(p: vec3<f32>, t: f32) -> vec4<f32> {\n    return vec4<f32>(1.0, 1.0, 1.0, 16.0);\n}\n";
    let q = read(&mut stage, item + 1000, cloud, 16, [32, 32]);
    let middle = ((16 * 32 + 16) * 4) as usize;
    assert!(
        q.rgba[middle + 3] > 200,
        "the dense cube read back: {:?}",
        &q.rgba[middle..middle + 4]
    );
    let p2 = read(&mut stage, item, STILL, 0, [48, 48]);
    assert_eq!(p2.size, [48, 48]);
    stop(stage);
}

/// `mesh-effect` (DR-104): a sphere as a card's body in a records World, beside the same card with
/// its box, each on its own output: the two pictures differ.
#[test]
fn a_mesh_effect_is_a_cards_body() {
    let dir = std::env::temp_dir().join(format!("lince-gated-gpu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let Some((mut stage, _content, taken)) = start(&["box", "mesh"], move |s| {
        let camera = Camera::from_yaw_pitch(
            DVec3::new(0.0, -360.0, 320.0),
            std::f32::consts::PI,
            -0.7,
            1.0,
            0.5,
            W as f32 / H as f32,
        );
        let mut taken = false;
        for output in 0..2 {
            let ws = s.add_workspace();
            let view = s.add_view(output, ws);
            let card = s
                .add_item(
                    ws,
                    Pose {
                        pos: [0.0, 0.0, 40.0],
                        rot: [0.0, 0.0, 0.0, 1.0],
                        scale: 1.0,
                    },
                    [120.0, 80.0, 40.0],
                    0xFFC0_4020,
                    Authority::Authored,
                )
                .unwrap();
            s.set_item_pid(card, Pid(1));
            let records = WorkspaceRecords {
                lighting: Lighting::default(),
                materials: vec![],
                records: vec![],
                slab_materials: vec![],
                assets: dir.clone(),
            };
            let world = s.world_install(ws, records);
            s.set_spatial(view, world, camera);
            if output == 1 {
                taken = s.set_effect_mesh(
                    ws,
                    Pid(1),
                    Some(&lince_world::effect::mesh::shape(
                        lince_world::effect::mesh::Shape::Sphere,
                    )),
                );
            }
        }
        taken
    }) else {
        return;
    };
    assert!(taken, "the mesh is taken");
    assert!(
        stage.settle(Duration::from_millis(250), PATIENCE),
        "comes to rest"
    );
    let (plain, mesh) = (stage.snapshot(0).unwrap(), stage.snapshot(1).unwrap());
    dump("mesh_box", &plain);
    dump("mesh_sphere", &mesh);
    let differ = plain
        .as_chunks::<4>()
        .0
        .iter()
        .zip(mesh.as_chunks::<4>().0)
        .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
        .count();
    assert!(
        differ > 100,
        "the sphere's body is drawn where the box was: {differ} pixels differ"
    );
    stop(stage);
}

/// `placement-clip` (DS-134): a member half outside a Sand that clips shows only inside its box.
#[test]
fn a_member_is_cut_by_the_box_of_its_sand() {
    let Some((mut stage, _content, ())) = start(&["clip"], |s| {
        let (ws, _) = canvas(s);
        s.set_appearance(AppearanceSettings {
            shadow_radius: 0.0,
            ..AppearanceSettings::default()
        })
        .unwrap();
        let sand = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [80.0, 60.0, 0.0],
                colour(BLUE),
                Authority::Authored,
            )
            .unwrap();
        let member = s
            .add_item(
                ws,
                Pose::flat(60.0, 0.0),
                [50.0, 30.0, 0.0],
                colour(RED),
                Authority::Authored,
            )
            .unwrap();
        s.set_layout_rules(
            sand,
            Some(LayoutRules {
                overflow: [Overflow::Clip; 2],
                ..LayoutRules::default()
            }),
        );
        s.set_layout_parent(member, Some(sand)).unwrap();
    }) else {
        return;
    };
    let img = settled(&mut stage, "clip");
    let inside = px(&img, at(40.0, 0.0).0, H / 2);
    let outside = px(&img, at(100.0, 0.0).0, H / 2);
    assert!(
        near(inside, RED, 3),
        "the member inside its Sand: {inside:?}"
    );
    assert!(
        !near(outside, RED, 40),
        "nothing of it past the Sand's box: {outside:?}"
    );
    stop(stage);
}

/// `clip-chain`: a box that clips inside a scroll area (a field), scrolled half out of the area's
/// viewport, draws nothing past the viewport: its clip names the viewport's as its parent.
#[test]
fn a_clip_scrolled_half_out_of_its_viewport_draws_nothing_past_it() {
    let Some((mut stage, mut content, item)) = start(&["clip-chain"], |s| {
        let (ws, _) = canvas(s);
        s.set_appearance(AppearanceSettings {
            shadow_radius: 0.0,
            ..AppearanceSettings::default()
        })
        .unwrap();
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 100.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .unwrap()
    }) else {
        return;
    };
    let (area, viewport, field) = (slots::INNER + 1, slots::CLIP, slots::CLIP + 1);
    let prims = [Prim::rect(
        Kind::Rect,
        [0.0, 130.0, 200.0, 60.0],
        colour(RED),
        0,
        StyleId(0),
        area,
        field,
    )];
    let mut upd = content.chunk(item, &prims, [200.0, 200.0], 0);
    upd.props.extend([
        PropPatch::Add {
            slot: area,
            parent: slots::INNER,
            xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            flags: 0,
            opacity: 1.0,
        },
        PropPatch::Scroll {
            slot: area,
            viewport: [0.0, 0.0, 200.0, 100.0],
            content: [200.0, 400.0],
        },
        PropPatch::AddClip {
            slot: viewport,
            node: slots::INNER,
            rect: [0.0, 0.0, 200.0, 100.0],
            radii: [0.0; 4],
            parent: 0,
        },
        PropPatch::AddClip {
            slot: field,
            node: area,
            rect: [0.0, 130.0, 200.0, 60.0],
            radii: [6.0; 4],
            parent: viewport,
        },
        PropPatch::ScrollTo {
            slot: area,
            rect: [0.0, 60.0, 200.0, 100.0],
        },
    ]);
    content.push(vec![upd], vec![]);
    std::thread::sleep(Duration::from_millis(100));
    let img = settled(&mut stage, "clip_chain");
    let inside = px(&img, W / 2, at(0.0, -15.0).1);
    let past = px(&img, W / 2, at(0.0, 15.0).1);
    assert!(
        near(inside, RED, 3),
        "the field inside the viewport: {inside:?}"
    );
    assert!(
        !near(past, RED, 40),
        "nothing of it past the viewport: {past:?}"
    );
    stop(stage);
}

/// `backdrop-blur` (DR-111, DR-112): a translucent item of a screen layer over the canvas shows
/// the canvas blurred under it.
#[test]
fn a_translucent_screen_item_shows_the_canvas_blurred() {
    let Some((mut stage, mut content, panel)) = start(&["blur"], |s| {
        let (ws, _) = canvas(s);
        s.set_appearance(AppearanceSettings {
            shadow_radius: 0.0,
            blur_radius: 12.0,
            ..AppearanceSettings::default()
        })
        .unwrap();
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [60.0, 40.0, 0.0],
            colour(RED),
            Authority::Authored,
        )
        .unwrap();
        let screen = s.add_workspace();
        s.add_overlay_view(0, screen);
        s.add_item(
            screen,
            Pose::flat(240.0, 135.0),
            [80.0, 50.0, 0.0],
            0,
            Authority::Authored,
        )
        .unwrap()
    }) else {
        return;
    };
    let upd = content.chunk(
        panel,
        &[Content::rect(
            [0.0, 0.0, 160.0, 100.0],
            premul_rgba8(255, 255, 255, 64),
        )],
        [160.0, 100.0],
        0,
    );
    content.push(vec![upd], vec![]);
    std::thread::sleep(Duration::from_millis(200));
    let img = settled(&mut stage, "blur");
    stage.send(StageCtl::Redraw { output: 0 });
    let full = settled(&mut stage, "blur_full");
    assert!(img == full, "a partial redraw equals a full one");
    let red_under = px(&img, at(40.0, 0.0).0, H / 2);
    let off_red = px(&img, at(160.0, 0.0).0, H / 2);
    let past_edge = px(&img, at(62.0, 0.0).0, H / 2);
    println!(
        "blur: under the panel on the box {red_under:?}, past its edge {past_edge:?}, away {off_red:?}"
    );
    assert!(
        red_under[0] > 150 && red_under[0] > red_under[1] + 60,
        "the red box under the panel: {red_under:?}"
    );
    assert!(
        off_red[0] < off_red[1] + 40,
        "no red away from the box: {off_red:?}"
    );
    stop(stage);
}

/// `material-texture`: a card whose material names a local picture (solid green) beside the same
/// card in a plain white material, each on its own output: the textured face is green once the
/// picture lands (decoded and written whole on the imports worker, named by a world texture slot).
#[test]
fn a_materials_local_texture_colours_a_cards_face() {
    const PICTURE: &str = "0123456789abcdef0123456789abcdef";
    let dir = std::env::temp_dir().join(format!("lince-gated-gpu-texture-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(PICTURE)).unwrap();
    image::RgbaImage::from_pixel(64, 64, image::Rgba([0, 200, 0, 255]))
        .save(dir.join(PICTURE).join("source.png"))
        .unwrap();
    let assets = dir.clone();
    let Some((mut stage, _content, ())) = start(&["plain", "textured"], move |s| {
        let camera = Camera::from_yaw_pitch(
            DVec3::new(0.0, -360.0, 320.0),
            std::f32::consts::PI,
            -0.7,
            1.0,
            0.5,
            W as f32 / H as f32,
        );
        for output in 0..2 {
            let ws = s.add_workspace();
            let view = s.add_view(output, ws);
            let card = s
                .add_item(
                    ws,
                    Pose {
                        pos: [0.0, 0.0, 40.0],
                        rot: [0.0, 0.0, 0.0, 1.0],
                        scale: 1.0,
                    },
                    [120.0, 80.0, 40.0],
                    WHITE,
                    Authority::Authored,
                )
                .unwrap();
            s.set_item_pid(card, Pid(1));
            let mut m = lince_scene::MaterialSpec::new(Pid(10), Pid(2));
            m.colour = [1.0; 4];
            if output == 1 {
                m.texture = lince_scene::Texture::Asset(PICTURE.into());
            }
            let records = WorkspaceRecords {
                lighting: Lighting::default(),
                materials: vec![m],
                records: vec![],
                slab_materials: vec![(Pid(1), Pid(10))],
                assets: assets.clone(),
            };
            let world = s.world_install(ws, records);
            s.set_spatial(view, world, camera);
        }
    }) else {
        return;
    };
    let green = |img: &[u8]| {
        img.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[1] > p[2].saturating_add(60) && p[1] > p[0].saturating_add(60))
            .count()
    };
    let mut found = (0, 0);
    for _ in 0..40 {
        assert!(
            stage.settle(Duration::from_millis(250), PATIENCE),
            "comes to rest"
        );
        let (plain, textured) = (stage.snapshot(0).unwrap(), stage.snapshot(1).unwrap());
        found = (green(&plain), green(&textured));
        if found.1 > 100 {
            dump("texture_plain", &plain);
            dump("texture_green", &textured);
            break;
        }
    }
    println!(
        "material-texture: green pixels plain {}, textured {}",
        found.0, found.1
    );
    assert!(
        found.1 > 100 && found.0 < 10,
        "the textured face is green, the plain one is not: {found:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    stop(stage);
}

/// Keep the whole output trace, including any frames before Content's first
/// turn. Write it only after Stage stops so logging cannot move a deadline.
/// Headless uses the time Stage observed the fence. The submit-to-fence
/// interval minus device execution includes queueing and wakeup delay, and
/// can be negative when execution overlaps the return from submit.
#[cfg(feature = "measure")]
fn trace_ring_frames(report: &lince_stage::stage::StageReport) {
    let frames = &report.frames[0];
    let c = &report.counters;
    eprintln!(
        "timed ring output records={}/{} skipped={} queue_priority={} sync_files={} eventfds={} fence_wakes={} timer_wakes={} host_wakes={}",
        frames.len(),
        report.frame_totals[0],
        c.frames_skipped,
        report.queue_priority,
        c.fence_sync_files,
        c.fence_eventfds,
        c.woken_by_fence,
        c.woken_by_timer,
        c.woken_by_host,
    );
    eprintln!(
        "ring_ns,serial,turn,class,target,latch,lead,prev_flip_to_latch,prev_fence_to_latch,build,record,submit,commit,wall,cpu,gpu,submit_to_fence,submit_to_fence_minus_gpu,fence_slack,flip,presented,latch_to_present,interval,late,why,req_mhz,act_mhz,throttled"
    );
    // Keep the sign on slack and leave missing timestamps blank.
    let delta = |end: u64, start: u64| {
        if end == 0 || start == 0 {
            String::new()
        } else {
            (i128::from(end) - i128::from(start)).to_string()
        }
    };
    let (mut flip, mut fence, mut presented) = (0, 0, 0);
    for f in frames {
        let residual = if f.gpu_total_ns == 0 || f.t_gpu_done == 0 || f.t_submitted == 0 {
            String::new()
        } else {
            (i128::from(f.t_gpu_done) - i128::from(f.t_submitted) - i128::from(f.gpu_total_ns))
                .to_string()
        };
        eprintln!(
            "ring_ns,{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{residual},{},{},{},{},{},{},{:?},{},{},{}",
            f.serial,
            f.covers_turn,
            f.class,
            f.target_vblank,
            f.t_latch,
            delta(f.target_vblank, f.t_latch),
            delta(f.t_latch, flip),
            delta(f.t_latch, fence),
            delta(f.t_built, f.t_latch),
            delta(f.t_recorded, f.t_built),
            delta(f.t_submitted, f.t_recorded),
            delta(f.t_committed, f.t_submitted),
            delta(f.t_committed, f.t_latch),
            f.cpu_ns,
            f.gpu_total_ns,
            delta(f.t_gpu_done, f.t_submitted),
            delta(f.target_vblank, f.t_gpu_done),
            f.t_flip,
            f.t_presented,
            delta(f.t_presented, f.t_latch),
            delta(f.t_presented, presented),
            f.late,
            f.why,
            f.gpu_req_mhz,
            f.gpu_act_mhz,
            f.gpu_throttled,
        );
        (flip, fence, presented) = (f.t_flip, f.t_gpu_done, f.t_presented);
    }
}

#[test]
fn a_timed_scale_layer_draws_the_full_ring_until_the_last_presentation() {
    use lince_wire::scale::{ScaleDeadline, ScaleInstance, ScaleMesh, ScaleRun, ScaleView};
    use std::sync::Arc;
    let Some((stage, mut content, item)) = start(&["rings"], |s| {
        let (ws, _) = canvas(s);
        s.add_item(
            ws,
            Pose::flat(0., 0.),
            [100., 60., 0.],
            0xFF20_2020,
            Authority::Authored,
        )
        .unwrap()
    }) else {
        return;
    };
    let slot = slots::SURFACE + 4;
    let prim = Prim::surface(
        Kind::Image,
        [0., 0., 200., 120.],
        slot,
        WHITE,
        0,
        slots::INNER,
        0,
    );
    let chunk = content.chunk(item, &[prim], [200., 120.], chunk_flags::HAS_IMAGE);
    let cube = lince_world::mesh::unit_box();
    let mesh = Arc::new(ScaleMesh {
        vertices: cube.vertices.into(),
        indices: cube.indices.into(),
    });
    let camera = Camera::from_yaw_pitch(DVec3::new(0., 50., 0.), 0., 0., 0.52, 0.02, 200. / 120.);
    let (cell, off) = camera.split();
    let view = Arc::new(ScaleView {
        root: 1,
        metres_per_unit: 1.,
        cell,
        off,
        projection: camera.rel_to_clip(),
        near: camera.near,
        size: [200, 120],
        atoms: None,
        tiles: Default::default(),
        instances: (0..640)
            .map(|index| {
                let mut pose = lince_world::world::Pose::IDENTITY;
                pose.pos = DVec3::new(
                    (f64::from(index % 64) - 31.5) * 0.6,
                    0.,
                    f64::from(index / 64) - 4.5,
                );
                pose.scale *= 0.4;
                let (model, cell) = pose.model();
                ScaleInstance {
                    frame: 1,
                    index,
                    cell,
                    model,
                    tint: WHITE,
                    mesh: mesh.clone(),
                }
            })
            .collect::<Vec<_>>()
            .into(),
    });
    let run = Arc::new(ScaleRun {
        frames: 120,
        budget_ns: 16_666_667,
        ..Default::default()
    });
    let timing = Some(Arc::new(ScaleDeadline {
        run: Some(run.clone()),
        deadline: Instant::now() + PATIENCE,
        on_time: Default::default(),
        counted: Default::default(),
    }));
    content.push(
        vec![chunk],
        vec![ShellRequest::ScaleView { slot, view, timing }],
    );
    let finished = stage.wait_until(PATIENCE, |_| run.presented.load(Ordering::Acquire) == 120);
    let report = stage.stop().unwrap();
    eprintln!("timed ring replay {run:?}");
    #[cfg(feature = "measure")]
    trace_ring_frames(&report);
    assert!(finished);
    assert_eq!(run.submitted.load(Ordering::Acquire), 120);
    assert_eq!(run.drawn_instances.load(Ordering::Acquire), 76_800);
    assert_eq!(run.incomplete_draws.load(Ordering::Acquire), 0);
    assert_eq!(report.counters.frames_skipped, 0);
}
