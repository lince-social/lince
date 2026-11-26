//! The spatial piles bench in the product's room (`dynamics-rooms`): the H2 fixture's World
//! (`lince_world::fixture::h2`: six room proxies, 30 slabs, three models of 300,000 triangles,
//! 25 terrain tiles of hills east of the room) turned into static colliders by the Stage's own
//! sender (`lince_stage::scene::statics::StaticSet`, behind `Stage::set_colliders`), and the
//! cards dropped in layers over the room (5 × 4 a layer, 300 apart) and the hills (8 × 8), from
//! 600 up (the hills rise to about 320).
//!
//! Usage: `dynamics-rooms [--model-triangles N] [--fine-models] [options]`, the options of
//! lince-dynamics' `spatial/piles.rs`; `--model-triangles`: the three models' triangles together
//! (the fixture's 300,000 by default), to see what dense model meshes cost the contacts;
//! `--fine-models`: the models' finest level, as the Stage sent them before World's DW-16 (by
//! default each mesh's coarsest level within 2 units, as now).

#[path = "../../src/bin/spatial/piles.rs"]
mod piles;

use lince_dynamics::{DynCmd, StaticShape};
use std::sync::Arc;

/// The H2 fixture's static colliders, as the Stage sends them, with their ids. `fine_models`:
/// the models' finest level, as before World's DW-16; otherwise each mesh's coarsest level within
/// 2 units (`MeshData::collision_arcs`, seeded as the Stage seeds a records World's).
fn h2_statics(model_triangles: u32, fine_models: bool) -> Vec<(u64, Arc<StaticShape>)> {
    // The splat cloud is visual only: a small one keeps the fixture quick to build.
    let h2 = lince_world::fixture::h2(&lince_world::fixture::H2Options { splats: 1_000, model_triangles, ..lince_world::fixture::H2Options::default() });
    let mut set = lince_stage::scene::statics::StaticSet::default();
    if !fine_models {
        for (asset, inst) in &h2.models {
            for (m, &id) in asset.meshes.iter().zip(&inst.meshes) {
                if let Some((vertices, triangles)) = &m.collision {
                    set.seed_mesh(&h2.meshes, id, vertices.clone(), triangles.clone());
                }
            }
        }
    }
    let mut shapes = Vec::new();
    set.sync(1, &h2.world, &h2.meshes, &mut |cmd| {
        if let DynCmd::SetStatic { id, shape: Some(s), .. } = cmd {
            shapes.push((id, s));
        }
    });
    shapes
}

/// Where a card is, by the parts of the scene (for `--diag`).
fn region(p: [f64; 3]) -> &'static str {
    let (x, y) = (p[0], p[1]);
    if x.abs() <= 800.0 && y.abs() <= 600.0 {
        if x.abs() < 200.0 && y.abs() < 200.0 { "statue" } else { "room" }
    } else if x > 1_000.0 {
        "hills"
    } else {
        "outside"
    }
}

fn main() {
    let model_triangles: u32 = std::env::args().skip_while(|a| a != "--model-triangles").nth(1).and_then(|v| v.parse().ok()).unwrap_or(lince_world::fixture::H2Options::default().model_triangles);
    let drop = piles::Drop { grids: vec![(-600.0, -450.0, 5, 4, 300.0), (1_250.0, -900.0, 8, 8, 300.0)], z0: 600.0 };
    let fine_models = std::env::args().any(|a| a == "--fine-models");
    piles::run(piles::Room { name: "h2", statics: h2_statics(model_triangles, fine_models), drop, region });
}
