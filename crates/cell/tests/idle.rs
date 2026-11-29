//! The Cell at rest, with no interface attached and no peers: wake-ups and CPU by thread, and the
//! statements it runs. The owner's priority (25 November): the least CPU and energy, so a Cell at
//! rest should not wake (target: under 5 wake-ups a second).
//!
//! A measurement (ignored). Run under the measuring lock, networking off, one test at a time:
//!
//! ```text
//! LINCE_DISCOVERY_INTERNET=0 LINCE_IDLE_DATA=~/.local/share/lince-interface/dev/cell \
//!   <idle test binary> --ignored --nocapture --test-threads=1
//! ```
//!
//! `LINCE_IDLE_DATA` names a Cell directory (a development one, never the owner's) whose files are
//! copied to a temporary directory first; without it a new Cell is made. `LINCE_IDLE_SETTLE` (s,
//! default 20) is the wait after the open; `LINCE_IDLE_SECS` (default 20) the measured window.
//! The runtime is the one lince-interface gives the Cell: four workers named `backend`.
//!
//! To tell the peer endpoint's share from the rest (its timers run on the same workers):
//! `LINCE_IDLE_LOCAL=0` turns its local discovery (mDNS) off after the open, and
//! `LINCE_IDLE_WIRE=0` opens the Cell with no endpoint at all (the copy's node key is made
//! unreadable, so the wire is not bound). Both act on the temporary copy only.

#![cfg(test)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Statements run, by their text (shortened), while counting.
static STATEMENTS: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

/// Counts the statements sqlx reports (`sqlx::query`, debug); everything else is off.
struct Statements;

struct Text(Option<String>);

impl tracing::field::Visit for Text {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "db.statement" || (field.name() == "summary" && self.0.is_none()) {
            self.0 = Some(format!("{value:?}"));
        }
    }
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "db.statement" || (field.name() == "summary" && self.0.is_none()) {
            self.0 = Some(value.to_string());
        }
    }
}

impl tracing::Subscriber for Statements {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target() == "sqlx::query"
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut text = Text(None);
        event.record(&mut text);
        let Some(text) = text.0 else { return };
        let short: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(140).collect();
        if let Ok(mut counts) = STATEMENTS.lock() {
            *counts.entry(short).or_default() += 1;
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// Every thread of this process: (tid, name, CPU ns, voluntary + involuntary switches).
fn threads() -> Vec<(i32, String, u64, u64)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/proc/self/task").into_iter().flatten().flatten() {
        let Some(tid) = entry.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
        let read = |f: &str| std::fs::read_to_string(entry.path().join(f)).unwrap_or_default();
        let name = read("comm").trim().to_string();
        let cpu = read("schedstat").split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let status = read("status");
        let field = |n: &str| status.lines().find_map(|l| l.strip_prefix(n)).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0);
        out.push((tid, name, cpu, field("voluntary_ctxt_switches:") + field("nonvoluntary_ctxt_switches:")));
    }
    out
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let path = entry.path();
        let target = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &target);
        } else if path.is_file() {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

fn knob(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

#[test]
#[ignore = "a measurement: run under the measuring lock"]
fn the_cell_at_rest() {
    assert_eq!(std::env::var("LINCE_DISCOVERY_INTERNET").as_deref(), Ok("0"), "networking off");
    tracing::subscriber::set_global_default(Statements).expect("the only subscriber");
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("cell");
    match std::env::var_os("LINCE_IDLE_DATA") {
        Some(from) => copy_dir(Path::new(&from), &data),
        None => std::fs::create_dir_all(&data).unwrap(),
    }
    if knob("LINCE_IDLE_WIRE", 1) == 0 {
        // A node key that is not 32 bytes: the Cell opens without its peer endpoint.
        std::fs::create_dir_all(data.join("keys")).unwrap();
        std::fs::write(data.join("keys").join("node-ed25519-v1.key"), b"x").unwrap();
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .thread_name("backend")
        .thread_stack_size(32 * 1024 * 1024)
        .enable_all()
        .build()
        .unwrap();
    let opened = Instant::now();
    let cell = runtime
        .block_on(cell::Cell::open(cell::CellOptions { data_dir: Some(data), local_base_url: None, language: None, peer_port: Some(0) }))
        .unwrap();
    let open_ms = opened.elapsed().as_secs_f64() * 1e3;
    let wire = runtime.block_on(async {
        let wire = cell.runtime().wire.read().await.clone();
        if let Some(wire) = &wire
            && knob("LINCE_IDLE_LOCAL", 1) == 0
        {
            wire.set_local_discovery(false).unwrap();
        }
        wire.map(|wire| serde_json::json!({ "reach": format!("{:?}", wire.reach()), "local_discovery": wire.local_discovery() }))
    });
    std::thread::sleep(Duration::from_secs(knob("LINCE_IDLE_SETTLE", 20)));
    let secs = knob("LINCE_IDLE_SECS", 20);
    // The signals every loop that waits on changes wakes for: data changes and committed facts.
    let counting = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let changes = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let facts = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    {
        let engine = cell.runtime().engine.clone();
        let (counting, changes, facts) = (counting.clone(), changes.clone(), facts.clone());
        runtime.spawn(async move {
            let mut watch = engine.watch_general_query_changes();
            let mut bus = engine.subscribe();
            while counting.load(std::sync::atomic::Ordering::Relaxed) {
                tokio::select! {
                    changed = watch.changed() => { if changed.is_err() { break } changes.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
                    received = bus.recv() => { if received.is_ok() { facts.fetch_add(1, std::sync::atomic::Ordering::Relaxed); } }
                }
            }
        });
    }
    STATEMENTS.lock().unwrap().clear();
    let before = threads();
    let started = Instant::now();
    std::thread::sleep(Duration::from_secs(secs));
    let after = threads();
    let window = started.elapsed().as_secs_f64();
    counting.store(false, std::sync::atomic::Ordering::Relaxed);
    let statements = std::mem::take(&mut *STATEMENTS.lock().unwrap());
    let mut by: BTreeMap<String, (u64, f64, f64)> = BTreeMap::new();
    for (tid, name, cpu, switches) in &after {
        if let Some((_, _, cpu0, switches0)) = before.iter().find(|(t, ..)| t == tid) {
            let e = by.entry(name.clone()).or_default();
            e.0 += 1;
            e.1 += cpu.saturating_sub(*cpu0) as f64 / 1e6 / window;
            e.2 += switches.saturating_sub(*switches0) as f64 / window;
        }
    }
    let total: f64 = statements.values().sum::<u64>() as f64 / window;
    let mut ranked: Vec<(&String, &u64)> = statements.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1));
    println!(
        "{:#}",
        serde_json::json!({
            "open_ms": open_ms,
            "wire": wire,
            "window_s": window,
            "cpu_ms_per_s": by.values().map(|v| v.1).sum::<f64>(),
            "wakeups_per_s": by.values().map(|v| v.2).sum::<f64>(),
            "by_thread": by.iter().filter(|(_, v)| v.1 > 0.01 || v.2 > 0.05).map(|(n, v)| (n.clone(), serde_json::json!({ "threads": v.0, "cpu_ms_per_s": v.1, "wakeups_per_s": v.2 }))).collect::<serde_json::Map<_, _>>(),
            "query_changes_per_s": changes.load(std::sync::atomic::Ordering::Relaxed) as f64 / window,
            "facts_per_s": facts.load(std::sync::atomic::Ordering::Relaxed) as f64 / window,
            "statements_per_s": total,
            "statements": ranked.iter().take(40).map(|(s, n)| serde_json::json!({ "per_s": **n as f64 / window, "sql": s })).collect::<Vec<_>>(),
        })
    );
    runtime.block_on(cell.shutdown());
}
