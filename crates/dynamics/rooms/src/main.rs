//! The spatial piles bench in the product's room (`dynamics-rooms`): the H2 fixture's World
//! (`lince_world::fixture::h2`: six room proxies, 30 slabs, three models of 300,000 triangles,
//! 25 terrain tiles of hills east of the room) turned into static colliders by the Stage's own
//! sender (`lince_stage::scene::statics::StaticSet`, behind `Stage::set_colliders`), and the
//! cards dropped in layers over the room (5 × 4 a layer, 300 apart) and the hills (8 × 8), from
//! 600 up (the hills rise to about 320).
//!
//! Usage (built with `--features measure`): `dynamics-rooms [--model-triangles N] [--fine-models | --model-error E] [options]`, the
//! options of lince-dynamics' `spatial/piles.rs`; `--model-triangles`: the three models' triangles
//! together (the fixture's 300,000 by default), to see what dense model meshes cost the contacts.
//! By default each model mesh comes at the level its instance's scale asks for
//! (`ModelMesh::collision_for`: the coarsest within 2 world units, DW-16, World's f8f3570d);
//! `--fine-models`: the finest level, as the Stage sends the H2 proof's models (its statics are not
//! seeded) and as every round before 7 measured the room (the fixture's models at 0.02 mesh units
//! were their finest level); `--model-error E`: the coarsest level within E mesh units.

#[path = "../../src/bin/spatial/piles.rs"]
mod piles;

use lince_dynamics::{DynCmd, StaticShape};
use std::sync::Arc;

/// Which level of the models' meshes the room's colliders take.
#[derive(Clone, Copy)]
enum Models {
    /// The finest.
    Fine,
    /// The level the instance's scale asks for (`ModelMesh::collision_for`, DW-16).
    Scaled,
    /// The coarsest level within this many mesh units (`MeshData::collision_arcs`).
    Within(f32),
}

/// The H2 fixture's static colliders, as the Stage sends them, with their ids; the models' meshes
/// at the level `models` says.
fn h2_statics(model_triangles: u32, models: Models) -> Vec<(u64, Arc<StaticShape>)> {
    let h2 = lince_world::fixture::h2(&lince_world::fixture::H2Options {
        splats: 1_000,
        model_triangles,
        ..lince_world::fixture::H2Options::default()
    });
    let mut set = lince_stage::scene::statics::StaticSet::default();
    for (asset, inst) in &h2.models {
        let scale = inst
            .objects
            .first()
            .and_then(|&o| h2.world.get(o))
            .map_or(1.0, |o| o.pose.scale.x);
        for (m, &id) in asset.meshes.iter().zip(&inst.meshes) {
            let arcs = match models {
                Models::Fine => None,
                Models::Scaled => m.collision_for(scale),
                Models::Within(e) => m.data.collision_arcs(e),
            };
            if let Some((vertices, triangles)) = arcs {
                set.seed_mesh(&h2.meshes, id, vertices, triangles);
            }
        }
    }
    let mut shapes = Vec::new();
    set.sync(1, &h2.world, &h2.meshes, &mut |cmd| {
        if let DynCmd::SetStatic {
            id, shape: Some(s), ..
        } = cmd
        {
            shapes.push((id, s));
        }
    });
    shapes
}

/// Where a card is, by the parts of the scene (for `--diag`).
fn region(p: [f64; 3]) -> &'static str {
    let (x, y) = (p[0], p[1]);
    if x.abs() <= 800.0 && y.abs() <= 600.0 {
        if x.abs() < 200.0 && y.abs() < 200.0 {
            "statue"
        } else {
            "room"
        }
    } else if x > 1_000.0 {
        "hills"
    } else {
        "outside"
    }
}

fn main() {
    let model_triangles: u32 = std::env::args()
        .skip_while(|a| a != "--model-triangles")
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap_or(lince_world::fixture::H2Options::default().model_triangles);
    let drop = piles::Drop {
        grids: vec![
            (-600.0, -450.0, 5, 4, 300.0),
            (1_250.0, -900.0, 8, 8, 300.0),
        ],
        z0: 600.0,
    };
    let models = if std::env::args().any(|a| a == "--fine-models") {
        Models::Fine
    } else {
        std::env::args()
            .skip_while(|a| a != "--model-error")
            .nth(1)
            .and_then(|v| v.parse().ok())
            .map_or(Models::Scaled, Models::Within)
    };
    piles::run(piles::Room {
        name: "h2",
        statics: h2_statics(model_triangles, models),
        drop,
        region,
    });
}
