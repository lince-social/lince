//! What a spatial frame hands the GPU, checked on the CPU along the whole H2 fly path (the GPU
//! hang of 24 November, about 11.7 s into the path): every world draw stays inside the mesh data
//! the Stage uploads and inside the buffers it sizes for it, every object a draw names exists, and
//! the camera's matrices are finite, at every tier, every 50 ms of the 60 s path.

use lince_world::cull::{self, TIERS};
use lince_world::fixture::{H2Options, h2};
use lince_world::gpu::DrawIndexed;

/// The world buffers' capacities as `spatial.rs` sizes them at first use.
fn cap(n: usize) -> u64 {
    (n as u64 * 3 / 2).max(1024)
}

#[test]
fn every_world_draw_of_the_h2_path_stays_inside_its_buffers() {
    for opts in [
        H2Options::small(),
        H2Options {
            splats: 40_000,
            ..Default::default()
        },
    ] {
        let mut scene = h2(&opts);
        while !scene.meshes.take_uploads(usize::MAX).is_empty() {}
        assert_eq!(scene.meshes.pending_bytes(), 0);
        let (world, meshes, path) = (&scene.world, &scene.meshes, &scene.path);
        let (verts, idx, objs) = (
            meshes.vertices.len(),
            meshes.indices.len(),
            world.objects.len(),
        );
        let (vcap, icap, ocap) = (cap(verts), cap(idx), cap(objs));
        let mut scratch = cull::Scratch::default();
        let mut culled = cull::Culled::default();
        let mut cmds: Vec<DrawIndexed> = Vec::new();
        let mut worst = (0u64, 0.0f32);
        let mut bad: Vec<String> = Vec::new();
        let steps = (path.duration() / 0.05) as u32;
        for s in 0..=steps {
            let t = s as f32 * 0.05;
            let cam = path.camera(t, 1.05, 1920.0 / 1080.0);
            let m = cam.rel_to_clip();
            assert!(
                m.iter().all(|c| c.iter().all(|v| v.is_finite())),
                "t {t}: a non-finite projection"
            );
            cull::cull_view(world, meshes, &cam, 1080.0, &mut scratch, &mut culled);
            for tier in 0..TIERS {
                culled.commands(tier, meshes, &mut cmds);
                let tris: u64 = cmds.iter().map(|c| c.index_count as u64 / 3).sum();
                if tris > worst.0 {
                    worst = (tris, t);
                }
                for c in &cmds {
                    let end = c.first_index as u64 + c.index_count as u64;
                    if end > idx as u64 || end > icap {
                        bad.push(format!(
                            "t {t} tier {tier}: indices {}..{end} past {idx}",
                            c.first_index
                        ));
                        continue;
                    }
                    if c.instance_count != 1
                        || c.first_instance as usize >= objs
                        || c.first_instance as u64 >= ocap
                    {
                        bad.push(format!(
                            "t {t} tier {tier}: instance {} of {} (count {})",
                            c.first_instance, objs, c.instance_count
                        ));
                    }
                    let Some(list) = meshes.indices.get(c.first_index as usize..end as usize)
                    else {
                        bad.push(format!(
                            "t {t} tier {tier}: indices {}..{end} across the arena's chunks",
                            c.first_index
                        ));
                        continue;
                    };
                    let max_index = list.iter().copied().max().unwrap_or(0) as i64;
                    let last_vertex = c.vertex_offset as i64 + max_index;
                    if c.vertex_offset < 0
                        || last_vertex >= verts as i64
                        || last_vertex as u64 >= vcap
                    {
                        bad.push(format!(
                            "t {t} tier {tier}: vertex {last_vertex} (offset {}) past {verts}",
                            c.vertex_offset
                        ));
                    }
                }
                if bad.len() > 20 {
                    break;
                }
            }
        }
        eprintln!(
            "splats {}: {verts} vertices, {idx} indices, {objs} objects; most triangles {} at t {}",
            opts.splats, worst.0, worst.1
        );
        assert!(worst.0 > 0, "the path draws something");
        assert!(
            bad.is_empty(),
            "{} bad draws, first: {:?}",
            bad.len(),
            &bad[..bad.len().min(20)]
        );
        assert_eq!(
            (meshes.vertices.len(), meshes.indices.len()),
            (verts, idx),
            "the meshes do not grow during the path"
        );
    }
}

/// The H2 world's static colliders for Dynamics (DR-43): a box per slab and room proxy (as many
/// as the camera's colliders hold), a mesh per model object, a height grid per terrain tile, every
/// shape valid; a second sync sends nothing.
#[test]
fn the_h2_world_sends_its_static_colliders_once() {
    use lince_stage::scene::statics::{StaticSet, TILE_IDS};
    use lince_wire::{DynCmd, StaticShape};
    use lince_world::world::ObjectKind;
    let scene = h2(&H2Options::small());
    let mut set = StaticSet::default();
    let mut shapes = Vec::new();
    let counts = set.sync(1, &scene.world, &scene.meshes, &mut |c| {
        if let DynCmd::SetStatic {
            id, shape: Some(s), ..
        } = c
        {
            shapes.push((id, s));
        }
    });
    assert_eq!(counts.set as usize, shapes.len());
    assert!(
        shapes.iter().all(|(_, s)| s.is_valid()),
        "every shape can be built"
    );
    let boxes = shapes
        .iter()
        .filter(|(_, s)| matches!(**s, StaticShape::Box { .. }))
        .count();
    assert_eq!(boxes, scene.colliders.boxes.len(), "the camera's boxes");
    let tiles = shapes
        .iter()
        .filter(|(id, s)| matches!(**s, StaticShape::Heights { .. }) && id & TILE_IDS != 0)
        .count();
    let tile_objects = scene
        .world
        .objects()
        .filter(|(_, o)| matches!(o.kind, ObjectKind::Terrain { .. }) && !o.hidden)
        .count();
    assert!(
        tiles > 0 && tiles == tile_objects,
        "{tiles} grids for {tile_objects} tiles"
    );
    let mesh_shapes: Vec<_> = shapes
        .iter()
        .filter_map(|(_, s)| {
            if let StaticShape::Mesh { vertices, .. } = &**s {
                Some(vertices.clone())
            } else {
                None
            }
        })
        .collect();
    let models = scene
        .world
        .objects()
        .filter(|(_, o)| matches!(o.kind, ObjectKind::Model) && !o.hidden)
        .count();
    assert_eq!(mesh_shapes.len(), models);
    let again = set.sync(1, &scene.world, &scene.meshes, &mut |c| {
        panic!("nothing changed, yet {c:?}")
    });
    assert_eq!((again.set, again.removed), (0, 0));
}

/// The H2 proof's install gives its static set the models' colliders at the level their scale asks
/// for (render's round 12; the product's import workers do the same, the 3D workstream's DW-15,
/// DW-16): Dynamics gets each model mesh at its physics level, never the finest unless that is it,
/// and the statics sync builds no arcs on the Stage thread.
#[test]
fn the_h2_proof_sends_its_models_at_their_physics_level() {
    use lince_stage::harness::{NullStageConfig, spawn_null};
    use lince_wire::{DynCmd, StaticShape};
    use std::time::{Duration, Instant};
    let opts = H2Options::small();
    let scene = h2(&opts);
    let mut want = std::collections::HashMap::new();
    let mut coarser = 0;
    for (asset, inst) in &scene.models {
        let scale = inst
            .objects
            .iter()
            .filter_map(|&o| scene.world.get(o))
            .map(|o| o.pose.scale.abs().max_element())
            .fold(0.0f32, f32::max);
        for (m, &obj) in asset.meshes.iter().zip(&inst.objects) {
            let physics = m.collision_for(scale).expect("a physics level").1.len();
            let finest = m.data.level_arcs(0).expect("a finest level").1.len();
            coarser += usize::from(physics < finest);
            want.insert(obj.0 as u64, physics);
        }
    }
    let (ends, content, mut dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(content);
    let (stage, _grants, _) = spawn_null(NullStageConfig::default(), ends, move |s| {
        lince_stage::proof::h2::build(s, 0, &opts)
    })
    .expect("stage");
    let mut got = std::collections::HashMap::new();
    let end = Instant::now() + Duration::from_secs(60);
    while got.len() < want.len() && Instant::now() < end {
        while let Some(cmd) = dynamics.cmd_rx.recv() {
            if let DynCmd::SetStatic {
                id, shape: Some(s), ..
            } = cmd
                && let StaticShape::Mesh { triangles, .. } = &*s
            {
                got.insert(id, triangles.len());
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(stage);
    assert!(
        !want.is_empty() && coarser > 0,
        "the fixture has models whose physics level is coarser than their finest"
    );
    for (id, n) in &want {
        assert_eq!(
            got.get(id),
            Some(n),
            "model object {id}: its physics level's triangles ({got:?})"
        );
    }
}
