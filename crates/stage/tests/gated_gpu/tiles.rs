//! Workspace 018. The pool refines the whole path. The device draws the selected
//! tiles at each settled stop, including the turn and the first edited view.
use super::*;
use lince_world::tileset::payload::VERTEX_BYTES;
use lince_world::tileset::pool::{Limits, Workers};
use lince_world::tileset::scenario::{FAR, MOVE_FRAMES, NEAR, Pace, Scene};
use lince_world::tileset::texture::Format;

/// Compare the submitted ranges with the selected products. Each tile's complete
/// vertex and texture block starts at a three-word boundary. All indices in this
/// fixture fit in 16 bits and the one index buffer is padded to a whole word.
fn check_tiles(scene: &Scene, view: &ScaleView) -> usize {
    assert!(!view.tiles.is_empty());
    let mut submitted = view.tiles.iter();
    let (mut words, mut indices) = (0usize, 0usize);
    for refinement in &scene.views {
        let layer = scene.sources.layer(refinement.layer).unwrap();
        for draw in &refinement.selection().draws {
            let tile = submitted.next().expect("selected tile submitted");
            let product = &refinement.products.get(draw.tile).unwrap().product;
            assert_eq!(
                (tile.layer, tile.tile, tile.revision),
                (product.layer, draw.tile.bits(), product.revision)
            );
            assert!(layer.current(draw.tile, tile.revision));
            assert_eq!(tile.ranges, product.ranges_masked(draw.mask));
            if refinement.layer == scene.ground {
                let formats: Vec<_> = product.textures.iter().map(|t| t.format).collect();
                assert_eq!(formats, [Format::Bc7, Format::Bc5]);
            } else {
                assert!(product.textures.is_empty());
            }
            let g = &tile.geometry;
            assert_eq!(g.vertices as usize, product.vertices.len());
            assert!(g.vertices <= 65536);
            assert_eq!(&*g.indices, product.indices.as_slice());
            let vertices = bytemuck::cast_slice::<_, u8>(&product.vertices)
                .iter()
                .copied();
            let blocks = product
                .textures
                .iter()
                .flat_map(|t| t.blocks.iter().copied());
            assert!(
                g.words
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .eq(vertices.chain(blocks))
            );
            words += g.words.len().next_multiple_of(3);
            indices += g.indices.len();
        }
    }
    assert!(submitted.next().is_none());
    4 * words + 2 * indices.next_multiple_of(2)
}

#[test]
fn zoom_reverse_and_edit_upload_only_selected_tiles_within_the_frame_budget() {
    let Some((mut stage, mut content)) = layers(1) else {
        return;
    };
    let pool = Workers::start(Limits::default());
    let mut scene = Scene::open().expect("grid and displaced sphere");
    let mut serial = 0;
    let mut samples = Vec::new();
    let mut before_edit = None;
    for (name, distance, frames) in [
        ("open", FAR, 1),
        ("zoom", NEAR, MOVE_FRAMES),
        ("reverse", FAR, MOVE_FRAMES),
        ("return", NEAR, MOVE_FRAMES),
        ("edit", NEAR, 0),
    ] {
        let step = if name == "edit" {
            scene.edit(name, Pace::Settled, &pool)
        } else {
            scene.move_to(name, distance, frames, Pace::Settled, &pool)
        };
        assert!(step.settled, "{}", step.line());
        if distance == FAR {
            assert_eq!(step.deepest, [0, 0]);
        } else if name != "edit" {
            assert!(step.deepest[0] >= 3);
        }
        if name == "reverse" {
            assert!(step.became_obsolete > 0);
        }
        let expected = scene.stage_view();
        submit(&mut content, 0, expected.clone());
        let p = submitted_after(&mut stage, 1, serial);
        let (slot, committed, updates, view) = &p.views[0];
        serial = *committed;
        samples.push((name, serial));
        assert_eq!((*slot, *updates), (FIRST, samples.len() as u64));
        assert!(view == expected.as_ref(), "wrong submitted view at {name}");
        let bytes = check_tiles(&scene, view);
        assert_eq!(p.tile_uploads.len(), samples.len());
        assert_eq!(p.tile_uploads.last(), Some(&(serial, bytes)));
        assert!((1..=8 << 20).contains(&bytes));
        if name == "return" {
            before_edit = Some(expected);
        } else if name == "edit" {
            let old = before_edit.take().unwrap();
            assert!(
                view.tiles.iter().any(|tile| old
                    .tiles
                    .iter()
                    .any(|prev| (tile.layer, tile.tile) == (prev.layer, prev.tile)
                        && tile.revision > prev.revision)),
                "ground edit did not reach the selected tiles"
            );
        }
        eprintln!(
            "{} Serial {serial}, {} selected tiles, {bytes} uploaded bytes.",
            step.line(),
            view.tiles.len()
        );
    }
    let sizes = scene.sizes();
    assert!(sizes.vertices > 0);
    const { assert!(VERTEX_BYTES <= 16) };
    assert!(sizes.packed * 2 < sizes.source, "{}", scene.payload_line());
    let stats = pool.stats();
    let limits = pool.limits();
    assert!(stats.pool_decodes > 0 && stats.pool_uploads > 0);
    assert!(stats.peak_running <= limits.workers);
    assert!(stats.peak_decoded_bytes <= limits.decoded_bytes);
    assert!(stats.peak_upload_bytes <= limits.upload_bytes_per_frame);
    eprintln!("{} Pool peaks and counts {stats:?}", scene.payload_line());
    routes::finish_samples(stage, &samples);
}

#[cfg(feature = "measure")]
#[test]
#[ignore = "isolated 60 Hz Vulkan playback and tile worker timing"]
fn full_rate_tiles() {
    use lince_stage::proof::procfs;
    use lince_world::tileset::scenario::FRAME;
    use serde_json::json;

    let existing = procfs::tasks();
    let pool = Workers::start(Limits::default());
    let mut scene = Scene::open().expect("grid and displaced sphere");
    let open = scene.move_to("warm", FAR, 1, Pace::Settled, &pool);
    assert!(open.settled && pool.threads() > 0);
    let workers: Vec<_> = procfs::tasks()
        .into_iter()
        .filter(|t| {
            t.name.starts_with("lince-pool-") && !existing.iter().any(|before| before.tid == t.tid)
        })
        .collect();
    let mut player = routes::playback::Playback::warm(scene.stage_view());
    let mut steps = Vec::new();
    // All moves and holds share the Stage grid. Charge the edit to its first
    // frame without shifting the wake-up times of the remaining frames.
    let mut release = player.begin();
    for (name, hold, distance, frames) in [
        ("zoom", "zoom_hold", NEAR, MOVE_FRAMES),
        ("reverse", "reverse_hold", FAR, MOVE_FRAMES),
        ("return", "return_hold", NEAR, MOVE_FRAMES),
        ("edit", "edit", NEAR, 0),
    ] {
        let before = pool.stats();
        let start_busy = pool.busy_ns();
        if name == "edit" {
            scene.raise_ground();
        }
        let mut n = 0;
        let step = scene.fly(
            name,
            distance,
            frames,
            Pace::RealTimeFrom(release),
            &pool,
            &mut |scene, _| {
                player.send(if n < frames { name } else { hold }, || scene.stage_view());
                n += 1;
                true
            },
        );
        release += FRAME * step.frames;
        let after = pool.stats();
        steps.push((
            step,
            pool.busy_ns() - start_busy,
            after.pool_decodes - before.pool_decodes,
            after.pool_uploads - before.pool_uploads,
        ));
    }
    let stats = pool.stats();
    for worker in workers {
        if let Some(end) = procfs::task(worker.tid) {
            eprintln!(
                "tile worker {}",
                json!({
                    "tid": worker.tid, "name": worker.name,
                    "cpu_ns": (worker.run_ns > 0).then(|| end.run_ns.checked_sub(worker.run_ns)).flatten(),
                })
            );
        }
    }
    player.finish("tiles");
    for (step, busy_ns, decodes, uploads) in steps {
        assert_eq!(step.refinement_ns.len(), step.frames as usize);
        eprintln!(
            "tile refinement {}",
            json!({
                "phase": step.name, "frames": step.frames, "settled": step.settled,
                "median_ns": step.work_ns[0], "p95_ns": step.work_ns[1], "max_ns": step.work_ns[2],
                "over_1ms": step.over_budget, "producer_late": step.late, "obsolete": step.became_obsolete,
                "cancelled": step.cancelled, "stale": step.stale, "worker_busy_ns": busy_ns,
                "worker_decodes": decodes, "worker_uploads": uploads, "refinement_ns": step.refinement_ns,
            })
        );
    }
    for view in &scene.views {
        eprintln!("tile layer {:?} {:?}", view.layer, view.stats);
    }
    eprintln!("tile pool including warm-up {stats:?}");
}
