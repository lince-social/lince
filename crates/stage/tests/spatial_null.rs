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
    for opts in [H2Options::small(), H2Options { splats: 40_000, ..Default::default() }] {
        let mut scene = h2(&opts);
        // Everything handed to the GPU, as the Stage's first frames do: meshes become ready.
        while !scene.meshes.take_uploads(usize::MAX).is_empty() {}
        assert_eq!(scene.meshes.pending_bytes(), 0);
        let (world, meshes, path) = (&scene.world, &scene.meshes, &scene.path);
        // Sizes at first use (what the buffers are made with) and now (after the fixture).
        let (verts, idx, objs) = (meshes.vertices.len(), meshes.indices.len(), world.objects.len());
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
            assert!(m.iter().all(|c| c.iter().all(|v| v.is_finite())), "t {t}: a non-finite projection");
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
                        bad.push(format!("t {t} tier {tier}: indices {}..{end} past {idx}", c.first_index));
                        continue;
                    }
                    if c.instance_count != 1 || c.first_instance as usize >= objs || c.first_instance as u64 >= ocap {
                        bad.push(format!("t {t} tier {tier}: instance {} of {} (count {})", c.first_instance, objs, c.instance_count));
                    }
                    let max_index = meshes.indices[c.first_index as usize..end as usize].iter().copied().max().unwrap_or(0) as i64;
                    let last_vertex = c.vertex_offset as i64 + max_index;
                    if c.vertex_offset < 0 || last_vertex >= verts as i64 || last_vertex as u64 >= vcap {
                        bad.push(format!("t {t} tier {tier}: vertex {last_vertex} (offset {}) past {verts}", c.vertex_offset));
                    }
                }
                if bad.len() > 20 {
                    break;
                }
            }
        }
        eprintln!("splats {}: {verts} vertices, {idx} indices, {objs} objects; most triangles {} at t {}", opts.splats, worst.0, worst.1);
        assert!(worst.0 > 0, "the path draws something");
        assert!(bad.is_empty(), "{} bad draws, first: {:?}", bad.len(), &bad[..bad.len().min(20)]);
        assert_eq!((meshes.vertices.len(), meshes.indices.len()), (verts, idx), "the meshes do not grow during the path");
    }
}
