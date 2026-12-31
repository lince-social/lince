#[path = "support/record_scale.rs"]
mod scale;

use protein::execute;
use scale::{request, seed};
use serde_json::to_vec;
use std::{
    env::var,
    hash::{DefaultHasher, Hash, Hasher},
    time::Instant,
};
use store::Store;

#[tokio::test]
#[ignore = "file-backed Protein scale matrix for optimized builds"]
async fn record_scale() {
    let dir = var("LINCE_SCALE_DIR").unwrap();
    for (n, degree) in [(500, 0), (5000, 2), (15000, 0), (15000, 3), (15000, 10)] {
        let store = Store::open(&format!("sqlite://{dir}/{n}-{degree}.db"))
            .await
            .unwrap();
        seed(&store, n, degree).await;
        for mode in ["records", "graph", "count"] {
            for changes in [1, 2, 10, 20] {
                let q = request(mode, changes);
                let mut samples = Vec::new();
                let mut reference = None;
                for _ in 0..6 {
                    let start = Instant::now();
                    let rows = execute(&store, &q).await.unwrap();
                    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
                    assert!(!rows.is_empty());
                    if n >= 5000 && mode != "count" {
                        assert_eq!(rows.len(), 500);
                    }
                    if mode == "graph" && degree > 0 {
                        assert_eq!(
                            rows[0]["links"].as_array().unwrap().len(),
                            degree as usize * 2
                        );
                    }
                    let mut hash = DefaultHasher::new();
                    to_vec(&rows).unwrap().hash(&mut hash);
                    let check = (rows.len(), hash.finish());
                    assert_eq!(*reference.get_or_insert(check), check);
                    samples.push(elapsed);
                }
                let first = samples.remove(0);
                samples.sort_by(f64::total_cmp);
                let (rows, hash) = reference.unwrap();
                println!(
                    "SCALE records={n} links={} mode={mode} changes={changes} rows={rows} hash={hash:016x} first_ms={first:.2} median_ms={:.2} max_ms={:.2}",
                    n * degree,
                    samples[2],
                    samples[4]
                );
            }
        }
        store.pool.close().await;
    }
}
