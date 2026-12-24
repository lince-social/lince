#[path = "../../src/bin/spatial/piles.rs"]
mod piles;

use lince_dynamics::{DynCmd, StaticShape};
use std::sync::Arc;

#[derive(Clone, Copy)]
enum Models {
    Fine,
    Scaled,
    Within(f32),
}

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
