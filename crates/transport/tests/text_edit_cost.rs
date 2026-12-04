//! What one keystroke costs the Cell on a long text: a collaborative delta of
//! one character applied to a Record whose body is about 100 KB.
//!
//! A measurement, built only with `--features measure`:
//! `cargo test -p transport --features measure --test text_edit_cost -- --ignored --nocapture`

#![cfg(feature = "measure")]

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Once},
    time::Instant,
};

use base64::Engine as _;
use engine::{Engine, actions::Action};
use loro::{LoroDoc, VersionVector};
use serde_json::json;

static OBSERVER: Once = Once::new();
static SPANS: Mutex<BTreeMap<&'static str, (u64, u128)>> = Mutex::new(BTreeMap::new());

fn observe() {
    OBSERVER.call_once(|| {
        assert!(nucleus::performance::install(|reading| {
            if let nucleus::performance::Reading::Elapsed(name, elapsed) = reading
                && name.starts_with("record-")
            {
                let mut spans = SPANS.lock().unwrap();
                let entry = spans.entry(name).or_default();
                entry.0 += 1;
                entry.1 += elapsed.as_micros();
            }
        }));
    });
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    sorted[((sorted.len() as f64 - 1.0) * fraction).round() as usize]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "measurement; build with --features measure"]
async fn measure_one_keystroke_on_a_100_kb_text() {
    observe();
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}",
        directory.path().join("cell.sqlite").display()
    );
    let engine = Arc::new(Engine::open(&url).await.unwrap());
    let body: String = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. "
        .repeat(1800)
        .chars()
        .take(100 * 1024)
        .collect();
    let record = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: "A long text".into(),
                body: body.clone(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let (snapshot, _) = engine.collab_state(&record).await.unwrap();
    let client = LoroDoc::new();
    client.set_peer_id(0x5eed).unwrap();
    client
        .import(
            &base64::engine::general_purpose::STANDARD
                .decode(snapshot)
                .unwrap(),
        )
        .unwrap();
    let mut samples = Vec::new();
    let warm_up = 20;
    let keystrokes = 120;
    for index in 0..warm_up + keystrokes {
        if index == warm_up {
            SPANS.lock().unwrap().clear();
        }
        let before: VersionVector = client.oplog_vv();
        let text = client.get_text("body");
        text.insert(text.len_unicode(), if index % 7 == 6 { " " } else { "x" })
            .unwrap();
        client.commit();
        let update = engine::collab::encode_update(&client, &before).unwrap();
        let started = Instant::now();
        engine
            .apply_client_crdt_update(&record, &update)
            .await
            .unwrap();
        if index >= warm_up {
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let (head, saved) = engine.doc_text(&record).await.unwrap();
    assert_eq!(head, "A long text");
    assert_eq!(saved, client.get_text("body").to_string());
    samples.sort_by(f64::total_cmp);
    let spans: BTreeMap<_, _> = SPANS
        .lock()
        .unwrap()
        .iter()
        .map(|(name, (count, micros))| {
            (
                *name,
                json!({"per_keystroke_us": *micros as f64 / keystrokes as f64, "count": count}),
            )
        })
        .collect();
    println!(
        "{}",
        json!({
            "measurement": "keystroke-on-100kb-text", "optimized": !cfg!(debug_assertions),
            "body_bytes": body.len(), "keystrokes": keystrokes,
            "apply_ms": {"p50": percentile(&samples, 0.5), "p95": percentile(&samples, 0.95),
                         "max": samples[samples.len() - 1]},
            "spans": spans
        })
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "measurement; build with --features measure"]
async fn measure_one_cell_text_write_on_a_100_kb_text() {
    observe();
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}",
        directory.path().join("cell.sqlite").display()
    );
    let engine = Arc::new(Engine::open(&url).await.unwrap());
    let mut body: String = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. "
        .repeat(1800)
        .chars()
        .take(100 * 1024)
        .collect();
    let record = engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: nucleus::RecordKind::Plain,
                head: "A long text".into(),
                body: body.clone(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let mut samples = Vec::new();
    let warm_up = 20;
    let keystrokes = 120;
    for index in 0..warm_up + keystrokes {
        if index == warm_up {
            SPANS.lock().unwrap().clear();
        }
        body.push(if index % 7 == 6 { ' ' } else { 'x' });
        let started = Instant::now();
        engine
            .write_record_text(&record, None, Some(&body))
            .await
            .unwrap();
        if index >= warm_up {
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
        }
    }
    assert_eq!(engine.doc_text(&record).await.unwrap().1, body);
    samples.sort_by(f64::total_cmp);
    let spans: BTreeMap<_, _> = SPANS
        .lock()
        .unwrap()
        .iter()
        .map(|(name, (count, micros))| {
            (
                *name,
                json!({"per_keystroke_us": *micros as f64 / keystrokes as f64, "count": count}),
            )
        })
        .collect();
    println!(
        "{}",
        json!({
            "measurement": "cell-text-write-on-100kb-text", "optimized": !cfg!(debug_assertions),
            "body_bytes": body.len(), "keystrokes": keystrokes,
            "write_ms": {"p50": percentile(&samples, 0.5), "p95": percentile(&samples, 0.95),
                         "max": samples[samples.len() - 1]},
            "spans": spans
        })
    );
}
