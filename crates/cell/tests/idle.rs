//! The Cell at rest, with no interface attached and no peers: wake-ups and CPU by thread, and the
//! statements it runs. The owner's priority (25 November): the least CPU and energy, so a Cell at
//! rest should not wake (target: under 5 wake-ups a second).
//!
//! A measurement (ignored), built only with `--features measure`. Run it with networking off, one
//! test at a time:
//!
//! ```text
//! LINCE_DISCOVERY_INTERNET=0 LINCE_IDLE_DATA=~/.local/share/lince-interface/dev/cell \
//!   <idle test binary> --ignored --nocapture --test-threads=1
//! ```
//!
//! `LINCE_IDLE_DATA` names a Cell directory (a development one, never the owner's) whose files are
//! copied to a temporary directory first; without it a new Cell is made. `LINCE_IDLE_SETTLE` (s,
//! default 20) is the wait after the open; `LINCE_IDLE_SECS` (default 20) the measured window.
//! Set `LINCE_IDLE_FOLDER=1` to measure an explicitly configured folder at its default interval.
//! The runtime is the one lince-interface gives the Cell: four workers named `backend`.
//!
//! To tell the peer endpoint's share from the rest (its timers run on the same workers):
//! `LINCE_IDLE_LOCAL=0` turns its local discovery (mDNS) off after the open, and
//! `LINCE_IDLE_WIRE=0` opens the Cell with no endpoint at all (the copy's node key is made
//! unreadable, so the wire is not bound). Both act on the temporary copy only.

#![cfg(feature = "measure")]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Statements run, by their text (shortened), while counting.
static STATEMENTS: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

static QUERY_READS: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());
thread_local! {
    static PREVIOUS: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn attribute_reads(statement: &str) {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ENABLED.get_or_init(|| knob("LINCE_IDLE_ATTRIBUTION", 0) == 1) {
        return;
    }
    let Ok(io) = std::fs::read_to_string("/proc/thread-self/io") else {
        return;
    };
    let Some(count) = io
        .lines()
        .find_map(|line| line.strip_prefix("syscr: "))
        .and_then(|value| value.trim().parse::<u64>().ok())
    else {
        return;
    };
    if let Some(before) = PREVIOUS.with(|previous| previous.replace(Some(count))) {
        let reads = count.saturating_sub(before).saturating_sub(2);
        if reads > 0
            && let Ok(mut totals) = QUERY_READS.lock()
        {
            *totals.entry(statement.into()).or_default() += reads;
        }
    }
}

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
        let short: String = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(140)
            .collect();
        attribute_reads(&short);
        if let Ok(mut counts) = STATEMENTS.lock() {
            *counts.entry(short).or_default() += 1;
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// Logical read syscalls from SQLite's worker threads, including page-cache hits.
fn sqlite_reads() -> BTreeMap<String, u64> {
    let mut reads = BTreeMap::new();
    for entry in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
        let path = entry.path();
        if std::fs::read_to_string(path.join("comm"))
            .unwrap_or_default()
            .starts_with("sqlx-sqlite")
        {
            if let Ok(io) = std::fs::read_to_string(path.join("io"))
                && let Some(count) = io.lines().find_map(|line| line.strip_prefix("syscr: "))
                && let Ok(count) = count.trim().parse()
            {
                reads.insert(entry.file_name().to_string_lossy().into_owned(), count);
            }
        }
    }
    reads
}

/// Every thread of this process: (tid, name, CPU ns, voluntary + involuntary switches).
fn threads() -> Vec<(i32, String, u64, u64)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
    {
        let Some(tid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<i32>().ok())
        else {
            continue;
        };
        let read = |f: &str| std::fs::read_to_string(entry.path().join(f)).unwrap_or_default();
        let name = read("comm").trim().to_string();
        let cpu = read("schedstat")
            .split_whitespace()
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        let status = read("status");
        let field = |n: &str| {
            status
                .lines()
                .find_map(|l| l.strip_prefix(n))
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(0)
        };
        out.push((
            tid,
            name,
            cpu,
            field("voluntary_ctxt_switches:") + field("nonvoluntary_ctxt_switches:"),
        ));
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
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[test]
#[ignore = "a measurement: build with --features measure"]
fn the_cell_at_rest() {
    assert_eq!(
        std::env::var("LINCE_DISCOVERY_INTERNET").as_deref(),
        Ok("0"),
        "networking off"
    );
    tracing::subscriber::set_global_default(Statements).expect("the only subscriber");
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("cell");
    match std::env::var_os("LINCE_IDLE_DATA") {
        Some(from) => copy_dir(Path::new(&from), &data),
        None => std::fs::create_dir_all(&data).unwrap(),
    }
    if knob("LINCE_IDLE_WIRE", 1) == 0 {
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
        .block_on(cell::Cell::open(cell::CellOptions {
            data_dir: Some(data),
            local_base_url: None,
            language: None,
            peer_port: Some(0),
        }))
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
    let mut sample = None;
    if knob("LINCE_IDLE_FOLDER", 0) == 1 {
        let folder = directory.path().join("notes");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("Notes.lingua");
        let mut original = String::new();
        let mut first = String::new();
        let size = knob("LINCE_IDLE_RECORDS", 32).max(1);
        for i in 0..size {
            let uid = nucleus::new_uid("r");
            if i == 0 {
                first = uid.clone();
            }
            original.push_str(&format!(
                "Note {i} (@note-{i}: 0) {{ {uid}\nOriginal body {i}.\n}} {uid}\n\n"
            ));
        }
        std::fs::write(&path, &original).unwrap();
        let engine = cell.runtime().engine.clone();
        runtime.block_on(async {
            engine.act(engine::actions::Action::DirectorySync {
                request: engine::file_sync::Request::Save {
                    settings: serde_json::from_value(serde_json::json!({
                        "uid": "notes", "name": "Notes", "path": folder, "protein": null,
                        "format": "lingua", "enabled": true
                    })).unwrap(),
                    create: true,
                },
            }, None).await.unwrap();
            tokio::time::timeout(Duration::from_secs(120), async {
                loop {
                    let rows: i64 = store::sqlx::query_scalar("SELECT count(*) FROM record WHERE file_origin='notes' AND deleted_at IS NULL")
                        .fetch_one(&engine.store.pool).await.unwrap();
                    if rows as u64 == size && engine.sync_service.active().is_empty() { break; }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }).await.expect("the fixture directory was imported");
        });
        sample = Some((first, path, original));
    }
    std::thread::sleep(Duration::from_secs(knob("LINCE_IDLE_SETTLE", 20)));
    let secs = knob("LINCE_IDLE_SECS", 20);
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
    QUERY_READS.lock().unwrap().clear();
    let before = threads();
    let started = Instant::now();
    let mut previous_reads = sqlite_reads();
    let mut sqlite_read_calls = Vec::new();
    for second in 0..secs {
        if second == 3 && knob("LINCE_IDLE_EDIT", 0) == 1 {
            let (_, path, original) = sample.as_ref().expect("configured folder");
            for edit in 1..=4 {
                std::fs::write(
                    path,
                    original.replace("Original body 0.", &format!("Edited body {edit}.")),
                )
                .unwrap();
            }
        }
        std::thread::sleep(Duration::from_secs(1));
        let next = sqlite_reads();
        sqlite_read_calls.push(
            next.iter()
                .map(|(tid, count)| {
                    count.saturating_sub(previous_reads.get(tid).copied().unwrap_or(0))
                })
                .sum::<u64>(),
        );
        previous_reads = next;
    }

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
    let mut query_reads: Vec<_> = std::mem::take(&mut *QUERY_READS.lock().unwrap())
        .into_iter()
        .collect();
    query_reads.sort_by(|a, b| b.1.cmp(&a.1));
    let total: f64 = statements.values().sum::<u64>() as f64 / window;
    let mut ranked: Vec<(&String, &u64)> = statements.iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(a.1));
    println!(
        "{:#}",
        serde_json::json!({
            "open_ms": open_ms,
            "sqlite_workers": previous_reads.len(),
            "sqlite_read_calls_per_second": sqlite_read_calls,
            "peak_sqlite_read_calls_per_second": sqlite_read_calls.iter().max(),
            "wire": wire,
            "window_s": window,
            "cpu_ms_per_s": by.values().map(|v| v.1).sum::<f64>(),
            "wakeups_per_s": by.values().map(|v| v.2).sum::<f64>(),
            "by_thread": by.iter().filter(|(_, v)| v.1 > 0.01 || v.2 > 0.05).map(|(n, v)| (n.clone(), serde_json::json!({ "threads": v.0, "cpu_ms_per_s": v.1, "wakeups_per_s": v.2 }))).collect::<serde_json::Map<_, _>>(),
            "query_changes_per_s": changes.load(std::sync::atomic::Ordering::Relaxed) as f64 / window,
            "facts_per_s": facts.load(std::sync::atomic::Ordering::Relaxed) as f64 / window,
            "statements_per_s": total,
            "probe_reads_by_query": query_reads.iter().take(16).collect::<Vec<_>>(),
            "statements": ranked.iter().take(40).map(|(s, n)| serde_json::json!({ "per_s": **n as f64 / window, "sql": s })).collect::<Vec<_>>(),
        })
    );
    if std::env::var_os("LINCE_IDLE_DATA").is_none()
        && knob("LINCE_IDLE_WIRE", 1) == 0
        && knob("LINCE_IDLE_RECORDS", 32) <= 32
        && cfg!(target_os = "linux")
    {
        assert!(
            !previous_reads.is_empty(),
            "the probe found no SQLite worker threads"
        );
        assert!(
            sqlite_read_calls.iter().all(|reads| *reads < 10_000),
            "excessive SQLite reads in one second on the small sync fixture: {sqlite_read_calls:?}"
        );
        let folder_checks: u64 = statements
            .iter()
            .filter(|(sql, _)| sql.contains("FROM projection_file_sync_revision"))
            .map(|(_, count)| *count)
            .sum();
        let maximum = if sample.is_some() {
            (window / 5.0).ceil() as u64 + 1
        } else {
            0
        };
        assert!(
            folder_checks <= maximum,
            "observed {folder_checks} folder checks in {window} seconds"
        );
    }
    if knob("LINCE_IDLE_EDIT", 0) == 1 {
        let (uid, _, _) = sample.unwrap();
        let row = runtime
            .block_on(store::records::get(&cell.runtime().engine.store.pool, &uid))
            .unwrap()
            .unwrap();
        assert_eq!(row.body.trim(), "Edited body 4.");
    }
    runtime.block_on(cell.shutdown());
}
