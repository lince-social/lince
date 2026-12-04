//! The headless run: the saved scene from the journal, the backend in process, the adapter on
//! the relation view's query, a stand-in for Content's store on its own thread; edits made
//! through the backend while the query is live; the deltas checked against a fresh snapshot.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use lince_journal::{Journal, Options};
use lince_scene::{Content, Value as SceneValue};

use crate::adapter::{self, Acks, AdapterLink, RingOut};
use crate::backend::Backend;
use crate::bus::{Body, Envelope, Receipt, Request, Row, RowKey, SubId};
use crate::config::{Config, HeadlessOptions};
use crate::fixtures;
use crate::mirror::Mirror;

/// What the stand-in Content thread applied.
#[derive(Debug)]
struct Applied {
    sub: SubId,
    rev: u64,
    snapshot: Option<(Arc<[RowKey]>, Arc<[Row]>)>,
    list_ops: usize,
    patches: usize,
    total: u32,
    #[cfg(feature = "measure")]
    at: Instant,
}

/// The stand-in Content thread: applies every message to a [`Mirror`], acknowledges, reports.
struct ContentStandIn {
    thread: Option<thread::JoinHandle<Mirror>>,
    stop: Arc<AtomicBool>,
    applied: mpsc::Receiver<Applied>,
    /// Receipts of edits: saved locally, then applied.
    journaled: Arc<AtomicU64>,
    receipts: Arc<AtomicU64>,
}

impl ContentStandIn {
    fn start(
        rx: rtrb::Consumer<Envelope>,
        acks: Arc<Acks>,
    ) -> io::Result<(ContentStandIn, thread::Thread)> {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, applied) = mpsc::channel();
        let flag = Arc::clone(&stop);
        let journaled = Arc::new(AtomicU64::new(0));
        let receipts = Arc::new(AtomicU64::new(0));
        let (j, r) = (Arc::clone(&journaled), Arc::clone(&receipts));
        let handle = thread::Builder::new()
            .name("content".into())
            .spawn(move || {
                let mut rx = rx;
                let mut mirror = Mirror::new();
                loop {
                    while let Ok(env) = rx.pop() {
                        match &env.body {
                            Body::Receipt(Receipt::MutationJournaled { .. }) => {
                                j.fetch_add(1, Ordering::Relaxed);
                            }
                            Body::Receipt(Receipt::Mutation { .. }) => {
                                r.fetch_add(1, Ordering::Relaxed);
                            }
                            _ => {}
                        }
                        let (list_ops, patches, total, snapshot) = match &env.body {
                            Body::Delta(d) => (d.list.len(), d.patches.len(), d.total, None),
                            Body::Snapshot(s) => (
                                0,
                                0,
                                s.total,
                                Some((Arc::clone(&s.keys), Arc::clone(&s.rows))),
                            ),
                            _ => (0, 0, 0, None),
                        };
                        if let Some((sub, rev)) = mirror.apply(&env) {
                            acks.set(sub, rev);
                            let _ = tx.send(Applied {
                                sub,
                                rev,
                                snapshot,
                                list_ops,
                                patches,
                                total,
                                #[cfg(feature = "measure")]
                                at: Instant::now(),
                            });
                        }
                    }
                    if flag.load(Ordering::Acquire) {
                        return mirror;
                    }
                    thread::park();
                }
            })?;
        let t = handle.thread().clone();
        Ok((
            ContentStandIn {
                thread: Some(handle),
                stop,
                applied,
                journaled,
                receipts,
            },
            t,
        ))
    }

    fn wait(&self, sub: SubId, after_rev: u64, timeout: Duration) -> io::Result<Applied> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.applied.recv_timeout(left) {
                Ok(a) if a.sub == sub && a.rev > after_rev => return Ok(a),
                Ok(_) => {}
                Err(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("no change of subscription {sub} within {timeout:?}"),
                    ));
                }
            }
        }
    }

    fn stop(mut self, wake: &thread::Thread) -> Mirror {
        self.stop.store(true, Ordering::Release);
        wake.unpark();
        self.thread
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default()
    }
}

/// Percentiles of a sample, in milliseconds.
#[cfg(feature = "measure")]
fn summary(mut ms: Vec<f64>) -> serde_json::Value {
    if ms.is_empty() {
        return serde_json::Value::Null;
    }
    ms.sort_by(f64::total_cmp);
    let at = |q: f64| ms[((ms.len() - 1) as f64 * q).round() as usize];
    serde_json::json!({ "n": ms.len(), "p50": at(0.5), "p95": at(0.95), "max": at(1.0) })
}

/// The relation view's query in the saved scene, or the fixture query.
fn relation_query(scene: &lince_scene::Scene) -> String {
    scene
        .placements
        .values()
        .filter(|p| p.content == Content::Area)
        .find(|p| matches!(scene.settings.get(&(p.pid, "area.layout".into())), Some(SceneValue::Text(t)) if &**t == "relation"))
        .and_then(|p| match scene.settings.get(&(p.pid, "area.protein".into())) {
            Some(SceneValue::Text(q)) => Some(q.to_string()),
            _ => None,
        })
        .unwrap_or_else(fixtures::graph_query)
}

/// Runs the headless program and returns its record.
pub fn run(config: &Config, opts: &HeadlessOptions) -> io::Result<serde_json::Value> {
    #[cfg(feature = "measure")]
    let t0 = Instant::now();
    let (journal, recovered, _senders) = Journal::open(&config.scene_dir(), Options::default())?;
    #[cfg(feature = "measure")]
    let recovery_ms = t0.elapsed().as_secs_f64() * 1e3;
    let scene = &recovered.scene;
    let query = relation_query(scene);

    #[cfg(feature = "measure")]
    let t1 = Instant::now();
    let backend = Backend::open(&config.cell_dir(), config.backend_threads)?;
    #[cfg(feature = "measure")]
    let cell_ms = t1.elapsed().as_secs_f64() * 1e3;

    let (tx, rx) = rtrb::RingBuffer::new(4_096);
    let interner = Arc::new(Mutex::new(adapter::rows::Interner::default()));
    let waker: Arc<OnceLock<thread::Thread>> = Arc::new(OnceLock::new());
    let wake = Arc::clone(&waker);
    let link: AdapterLink = adapter::start(
        &backend.handle(),
        backend.cell().clone(),
        Box::new(RingOut::new(
            tx,
            Box::new(move || {
                if let Some(t) = wake.get() {
                    t.unpark();
                }
            }),
        )),
        Arc::clone(&interner),
    );
    let (content, content_thread) = ContentStandIn::start(rx, Arc::clone(&link.acks))?;
    let _ = waker.set(content_thread.clone());
    content_thread.unpark();
    let send = |req: Request| {
        link.requests
            .send(req)
            .map_err(|_| io::Error::other("the adapter stopped"))
    };
    let state = |e: io::Error| {
        let s = &link.stats;
        let l = |a: &AtomicU64| a.load(Ordering::Relaxed);
        io::Error::new(
            e.kind(),
            format!(
                "{e} (adapter: {} snapshots, {} deltas, {} gaps, {} acknowledgements sent, {} fallbacks; content stand-in: {} receipts)",
                l(&s.snapshots),
                l(&s.deltas),
                l(&s.gaps),
                l(&s.acks_sent),
                l(&s.fallback_snapshots),
                content.receipts.load(Ordering::Relaxed)
            ),
        )
    };

    #[cfg(feature = "measure")]
    let t2 = Instant::now();
    send(Request::Subscribe {
        sub: 1,
        query: Arc::from(query.as_str()),
        demand: crate::bus::everything(),
    })?;
    let first = content.wait(1, 0, Duration::from_secs(120))?;
    #[cfg(feature = "measure")]
    let first_ms = (first.at - t2).as_secs_f64() * 1e3;
    let records = first.total;
    let ground = backend.block_on(fixtures::query_uids(backend.cell(), &query))?;
    if ground.len() as u32 != records {
        return Err(io::Error::other(format!(
            "the snapshot holds {records} rows, the query {}",
            ground.len()
        )));
    }

    let engine = Arc::clone(&backend.cell().engine);
    let mut rev = first.rev;
    #[cfg(feature = "measure")]
    let mut latencies = Vec::new();
    #[cfg(feature = "measure")]
    let mut acts = Vec::new();
    let mut kinds: Vec<String> = Vec::new();
    let mut missed: Vec<String> = Vec::new();
    let (mut ops, mut patches) = (0usize, 0usize);
    let mut created: Vec<String> = Vec::new();
    for i in 0..opts.edits {
        let target = ground[(i * 37) % ground.len()].0.clone();
        let (kind, action) = match (i % 5, created.last().cloned()) {
            (0, _) => (
                "rename",
                engine::actions::Action::EditRecordText {
                    target,
                    head: Some(format!("Renamed card {i}")),
                    body: None,
                },
            ),
            (1, _) => {
                let record = interner
                    .lock()
                    .map_err(|_| io::Error::other("interner poisoned"))?
                    .id(&target);
                #[cfg(feature = "measure")]
                let before = Instant::now();
                send(Request::Mutate {
                    id: i as u64 + 1,
                    record,
                    field: crate::fields::QUANTITY,
                    value: crate::bus::Value::Int(100 + i as i64),
                    base_rev: 0,
                })?;
                #[cfg(feature = "measure")]
                acts.push(before.elapsed().as_secs_f64() * 1e3);
                match content.wait(1, rev, Duration::from_secs(10)) {
                    Ok(applied) => {
                        rev = applied.rev;
                        #[cfg(feature = "measure")]
                        latencies.push(applied.at.duration_since(before).as_secs_f64() * 1e3);
                        ops += applied.list_ops;
                        patches += applied.patches;
                        kinds.push("quantity (journaled)".to_string());
                    }
                    Err(e) => {
                        missed.push(format!("quantity (edit {i}): {}", state(e)));
                        kinds.push("quantity (journaled): no change".to_string());
                    }
                }
                thread::sleep(Duration::from_millis(20));
                continue;
            }
            (3, Some(fresh)) => {
                let other = ground[(i * 53 + 11) % ground.len()].0.clone();
                (
                    "link",
                    engine::actions::Action::AssertRecord {
                        subject: fresh,
                        predicate: fixtures::LINK_KIND.into(),
                        object: Some(other),
                        quantity: None,
                        unit: None,
                    },
                )
            }
            (4, Some(fresh)) => {
                created.pop();
                (
                    "delete",
                    engine::actions::Action::DeleteRecord { target: fresh },
                )
            }
            _ => (
                "create",
                engine::actions::Action::CreateRecord {
                    slug: None,
                    kind: nucleus::RecordKind::Plain,
                    head: format!("New card {i}"),
                    body: format!("{} created by the headless run", fixtures::GRAPH_TAG),
                    quantity: 1.0,
                },
            ),
        };
        #[cfg(feature = "measure")]
        let before = Instant::now();
        let outcome = backend
            .block_on(engine.act(action, None))
            .map_err(io::Error::other)?;
        #[cfg(feature = "measure")]
        acts.push(before.elapsed().as_secs_f64() * 1e3);
        if kind == "create"
            && let Some(uid) = outcome.created
        {
            created.push(uid);
        }
        match content.wait(1, rev, Duration::from_secs(10)) {
            Ok(applied) => {
                rev = applied.rev;
                #[cfg(feature = "measure")]
                latencies.push(applied.at.duration_since(before).as_secs_f64() * 1e3);
                ops += applied.list_ops;
                patches += applied.patches;
                kinds.push(kind.to_string());
            }
            Err(e) => {
                missed.push(format!("{kind} (edit {i}): {}", state(e)));
                kinds.push(format!("{kind}: no change"));
            }
        }
        thread::sleep(Duration::from_millis(20));
    }

    thread::sleep(Duration::from_millis(300));
    send(Request::Subscribe {
        sub: 2,
        query: Arc::from(query.as_str()),
        demand: crate::bus::everything(),
    })?;
    let fresh = content.wait(2, 0, Duration::from_secs(60))?;
    send(Request::Unsubscribe { sub: 1 })?;
    send(Request::Unsubscribe { sub: 2 })?;
    thread::sleep(Duration::from_millis(100));
    let (journaled_receipts, applied_receipts) = (
        content.journaled.load(Ordering::Relaxed),
        content.receipts.load(Ordering::Relaxed),
    );
    let mirror = content.stop(&content_thread);
    let (fresh_keys, fresh_rows) = fresh
        .snapshot
        .ok_or_else(|| io::Error::other("the second subscription did not start with a snapshot"))?;
    let keys_equal = mirror.keys(1) == &*fresh_keys;
    let mut fields_checked = 0usize;
    let mut fields_differing = 0usize;
    let mut differing: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for row in fresh_rows.iter() {
        for (f, v) in &row.values {
            fields_checked += 1;
            if mirror.value(row.record, *f) != Some(v) {
                fields_differing += 1;
                *differing
                    .entry(crate::fields::name(*f).unwrap_or("?"))
                    .or_default() += 1;
            }
        }
    }
    let stats = &link.stats;
    let load = |a: &std::sync::atomic::AtomicU64| a.load(Ordering::Relaxed);
    let record = serde_json::json!({
        "scene": {
            "workspaces": scene.workspaces.len(),
            "placements": scene.placements.len(),
            "snapshot": recovered.snapshot_seq,
            "replayed": recovered.replayed,
            "notices": recovered.notices,
        },
        "query": { "rows": records, "rows_in_snapshot": first.snapshot.as_ref().map_or(0, |s| s.1.len()) },
        "edits": {
            "count": opts.edits,
            "kinds": kinds,
            "list_ops": ops,
            "patches": patches,
            "rows_whole_results_would_send": opts.edits as u64 * u64::from(records),
            "without_a_change": missed,
        },
        "adapter": {
            "snapshots": load(&stats.snapshots),
            "fallback_snapshots": load(&stats.fallback_snapshots),
            "deltas": load(&stats.deltas),
            "gaps": load(&stats.gaps),
            "acks_sent": load(&stats.acks_sent),
            "journaled": load(&stats.journaled),
            "applied": load(&stats.applied),
            "edit_errors": load(&stats.edit_errors),
            "receipts_saved_locally": journaled_receipts,
            "receipts_applied": applied_receipts,
        },
        "check": {
            "keys_equal_fresh_snapshot": keys_equal,
            "fields_checked": fields_checked,
            "fields_differing": fields_differing,
            "differing_by_field": differing,
            "out_of_order_deltas": mirror.out_of_order,
            "closed": mirror.closed.len(),
        },
    });
    #[cfg(feature = "measure")]
    let record = {
        let mut record = record;
        record["scene"]["recovery_ms"] = serde_json::json!(recovery_ms);
        record["backend"] = serde_json::json!({ "cell_open_ms": cell_ms });
        record["query"]["first_snapshot_ms"] = serde_json::json!(first_ms);
        record["edits"]["act_ms"] = summary(acts);
        record["edits"]["edit_start_to_store_ms"] = summary(latencies);
        let a = &mut record["adapter"];
        a["translate_ms_mean"] = serde_json::json!(
            load(&stats.translate_ns_total) as f64
                / (load(&stats.snapshots) + load(&stats.deltas)).max(1) as f64
                / 1e6
        );
        a["translate_ms_max"] = serde_json::json!(load(&stats.translate_ns_max) as f64 / 1e6);
        a["journaled_ms_mean"] = serde_json::json!(
            load(&stats.journal_ns_total) as f64 / load(&stats.journaled).max(1) as f64 / 1e6
        );
        a["journaled_ms_max"] = serde_json::json!(load(&stats.journal_ns_max) as f64 / 1e6);
        a["applied_ms_mean"] = serde_json::json!(
            load(&stats.apply_ns_total) as f64 / load(&stats.applied).max(1) as f64 / 1e6
        );
        a["applied_ms_max"] = serde_json::json!(load(&stats.apply_ns_max) as f64 / 1e6);
        record
    };
    backend.shutdown();
    journal.close();
    if !keys_equal || fields_differing > 0 || mirror.out_of_order > 0 {
        return Err(io::Error::other(format!(
            "the deltas did not reproduce the result:\n{record:#}"
        )));
    }
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_relation_view_names_the_query() {
        let mut scene = lince_scene::Scene::new();
        for batch in fixtures::scene_batches(&[], 1) {
            for op in &batch.ops {
                scene.apply(op).expect("applies");
            }
        }
        assert_eq!(relation_query(&scene), fixtures::graph_query());
        assert_eq!(
            relation_query(&lince_scene::Scene::new()),
            fixtures::graph_query(),
            "the fixture query when nothing is saved"
        );
    }

    #[cfg(feature = "measure")]
    #[test]
    fn percentiles() {
        let s = summary(vec![5.0, 1.0, 3.0, 2.0, 4.0]);
        assert_eq!(s["p50"], 3.0);
        assert_eq!(s["max"], 5.0);
        assert_eq!(summary(Vec::new()), serde_json::Value::Null);
    }
}
