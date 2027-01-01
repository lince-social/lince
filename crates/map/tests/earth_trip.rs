#![cfg(feature = "software")]

use lince_map::{
    Tile,
    raster::{GroundCache, Palette, SurfaceLayers},
    samples,
};
use std::{collections::HashMap, time::Instant};

#[test]
fn city_round_trips_keep_the_same_ground_detail_after_warmup() {
    let palette = Palette {
        water: [20, 74, 137, 255],
        land: [237, 233, 218, 255],
        roads: [255, 255, 255, 255],
        nature: [115, 168, 90, 255],
        ink: [39, 40, 46, 255],
    };
    let parsed = GroundCache::default();
    let mut times = Vec::new();
    let mut labels = 0;
    let mut triangles = 0;
    let mut unique = 0;
    let mut cached = HashMap::new();
    for pass in 0..4 {
        let start = Instant::now();
        let cold = times.len();
        let mut visits = 0;
        for [x, y] in [
            [8108, 5471],
            [8108, 5472],
            [5861, 9626],
            [5862, 9626],
            [5861, 9627],
            [5864, 9627],
        ] {
            let tile = Tile { z: 14, x, y };
            let bytes = samples::earth("osm", tile).unwrap();
            if pass == 0 {
                unique += bytes.len();
            }
            for detail in [0, 2, 3, 4, 3, 2, 0] {
                for quadrant in [[0, 0], [1 << detail >> 1, 1 << detail >> 1]] {
                    let ground = cached.entry((x, y, detail, quadrant)).or_insert_with(|| {
                        let before = Instant::now();
                        let g = parsed
                            .ground(
                                tile,
                                detail,
                                quadrant,
                                bytes,
                                palette,
                                SurfaceLayers::default(),
                            )
                            .unwrap();
                        times.push(before.elapsed().as_micros());
                        assert_eq!(g.pixels.len(), 256 * 256);
                        assert!(
                            g.mesh
                                .indices
                                .iter()
                                .all(|&i| (i as usize) < g.mesh.vertices.len())
                        );
                        for &(p, _) in &g.mesh.vertices {
                            assert!(p.into_iter().all(|v| (-0.001..=256.001).contains(&v)));
                        }
                        labels += g.labels.len();
                        triangles += g.mesh.indices.len() / 3;
                        g
                    });
                    std::hint::black_box(ground);
                    visits += 1;
                }
            }
        }
        eprintln!(
            "Earth pass {pass} · {visits} visits · {} decodes · {} µs",
            times.len() - cold,
            start.elapsed().as_micros()
        );
        if pass > 0 {
            assert_eq!(cold, times.len());
        }
    }
    times.sort_unstable();
    let percentiles = [50, 95, 99].map(|k| times[((times.len() - 1) * k) / 100]);
    eprintln!(
        "Earth OSM · {unique} source bytes · {triangles} triangles · {labels} labels · CPU decode p50/p95/p99 {percentiles:?} µs"
    );
    assert!(triangles > 0 && labels > 0);
}
