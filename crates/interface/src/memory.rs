//! The process's memory by what holds it (the memory audit, P-57), and freed heap memory given
//! back to the system after a burst of releases (P-58).
//!
//! [`audit`] samples from inside the process: the kernel's totals (`/proc/self/status`), resident
//! memory by mapping (`/proc/self/smaps`: the binary, the GPU driver, the other libraries, font
//! files, the allocator's main heap and its thread arenas, thread stacks, GPU buffers mapped,
//! shared memory, other anonymous mappings), the allocator's own count (glibc's `mallinfo2`: what
//! live allocations hold and what it keeps free in its arenas), the GPU memory by owner (the
//! Stage's ledger, render's DR-66) and by DRM client, what Content holds, and with
//! `--features heap-audit` the live heap by the thread that allocated it ([`crate::heap_audit`]).
//!
//! [`Trimmer`] is a thread that sleeps until told that a burst of memory was released (Content let
//! go of a hidden workspace's built items), waits for the burst to end, and asks the allocator to
//! give its free pages back to the system (`malloc_trim`): without it, what Content frees stays
//! resident in the allocator's arenas for reuse (P-56).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use lince_content::world::{ShellEvent, World};

/// One mapping of `/proc/self/smaps`, KiB.
#[derive(Debug, Default)]
struct Mapping {
    start: u64,
    end: u64,
    perms: String,
    path: String,
    rss: u64,
    anon: u64,
    private_dirty: u64,
    swap: u64,
}

/// Parses an smaps text into its mappings.
fn parse_smaps(text: &str) -> Vec<Mapping> {
    let mut out: Vec<Mapping> = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(first) = fields.next() else { continue };
        if let Some((a, b)) = first.split_once('-')
            && let (Ok(start), Ok(end)) = (u64::from_str_radix(a, 16), u64::from_str_radix(b, 16))
        {
            let perms = fields.next().unwrap_or("").to_string();
            let path = line
                .split_whitespace()
                .skip(5)
                .collect::<Vec<_>>()
                .join(" ");
            out.push(Mapping {
                start,
                end,
                perms,
                path,
                ..Mapping::default()
            });
            continue;
        }
        let Some(m) = out.last_mut() else { continue };
        let kib = || {
            fields
                .clone()
                .next()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
        };
        match first {
            "Rss:" => m.rss = kib(),
            "Anonymous:" => m.anon = kib(),
            "Private_Dirty:" => m.private_dirty = kib(),
            "Swap:" => m.swap = kib(),
            _ => {}
        }
    }
    out
}

/// Each thread's stack pointer where the kernel shows it (`/proc/self/task/<tid>/syscall`, which a
/// process may read for its own threads: the stack pointer of a thread blocked in a call, or
/// stopped), with the thread's name. A thread running at that moment shows none.
fn stack_pointers() -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return out;
    };
    for entry in dir.flatten() {
        let read = |f: &str| std::fs::read_to_string(entry.path().join(f)).unwrap_or_default();
        let name = read("comm").trim().to_string();
        let syscall = read("syscall");
        let words: Vec<&str> = syscall.split_whitespace().collect();
        let sp = match words.len() {
            9 => words.get(7),
            3 => words.get(1),
            _ => None,
        };
        if let Some(sp) = sp.and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok())
        {
            out.push((name, sp));
        }
    }
    out
}

/// The size of a glibc thread arena's heap: each starts at an address aligned to it (`HEAP_MAX_SIZE`
/// on 64-bit systems, 64 MiB), the part in use readable and writable, the rest reserved.
const ARENA_HEAP: u64 = 64 << 20;

/// The group of one mapping.
fn group_of(m: &Mapping, exe: &str, stacks: &[(String, u64)]) -> &'static str {
    let p = m.path.as_str();
    if p.starts_with("[stack") || stacks.iter().any(|(_, sp)| (m.start..m.end).contains(sp)) {
        return "thread stacks";
    }
    if p == "[heap]" {
        return "allocator: main heap";
    }
    if p.is_empty() || p.starts_with("[anon:") {
        if m.perms.starts_with("rw") && m.start.is_multiple_of(ARENA_HEAP) {
            return "allocator: thread arenas";
        }
        return "other anonymous";
    }
    if p.starts_with('[') {
        return "kernel";
    }
    if p.starts_with("/dev/dri") {
        return "GPU buffers mapped";
    }
    if p.starts_with("/memfd:") || p.starts_with("/dev/shm") || p.contains("SYSV") {
        return "memfd and shared memory";
    }
    if p == exe || p.strip_suffix(" (deleted)") == Some(exe) {
        return match m.perms.as_bytes().get(..3) {
            Some(b"r-x") => "binary: code",
            Some(b"rw-") => "binary: data",
            _ => "binary: read-only data",
        };
    }
    let base = p.rsplit('/').next().unwrap_or(p);
    if base.starts_with("libvulkan_") || base.starts_with("libVkLayer") {
        "Vulkan driver"
    } else if [
        "libvulkan.so",
        "libdrm",
        "libgallium",
        "libLLVM",
        "libexpat",
        "libz.so",
        "libzstd",
        "libelf",
        "libsensors",
        "libxcb",
        "libX11",
    ]
    .iter()
    .any(|l| base.starts_with(l))
    {
        "Mesa's loader and libraries"
    } else if ["libc.so", "libm.so", "libgcc_s", "libstdc++", "ld-linux"]
        .iter()
        .any(|l| base.starts_with(l))
    {
        "libc and runtime"
    } else if [".ttf", ".otf", ".ttc"].iter().any(|e| base.ends_with(e)) {
        "font files"
    } else if base.contains(".so") {
        "other libraries"
    } else {
        "other files"
    }
}

/// Resident memory by mapping group (KiB: resident, anonymous, private dirty, swapped), the
/// mappings counted in each, and the largest mappings.
fn mappings() -> serde_json::Value {
    let text = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default();
    let exe = std::fs::read_link("/proc/self/exe")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stacks = stack_pointers();
    let maps = parse_smaps(&text);
    let mut groups: Vec<(&'static str, [u64; 5])> = Vec::new();
    for m in &maps {
        let g = group_of(m, &exe, &stacks);
        let row = match groups.iter_mut().find(|(n, _)| *n == g) {
            Some((_, row)) => row,
            None => {
                groups.push((g, [0; 5]));
                &mut groups.last_mut().expect("just pushed").1
            }
        };
        row[0] += m.rss;
        row[1] += m.anon;
        row[2] += m.private_dirty;
        row[3] += m.swap;
        row[4] += u64::from(m.rss > 0);
    }
    groups.sort_by_key(|(_, r)| std::cmp::Reverse(r[0]));
    let mut largest: Vec<&Mapping> = maps.iter().filter(|m| m.rss > 0).collect();
    largest.sort_by_key(|m| std::cmp::Reverse(m.rss));
    serde_json::json!({
        "groups": groups.iter().map(|(g, r)| (g.to_string(), serde_json::json!({ "rss_kib": r[0], "anon_kib": r[1], "private_dirty_kib": r[2], "swap_kib": r[3], "mappings": r[4] }))).collect::<serde_json::Map<_, _>>(),
        "largest": largest.iter().take(16).map(|m| serde_json::json!({
            "group": group_of(m, &exe, &stacks),
            "path": if m.path.is_empty() { format!("[anon {:x}]", m.start) } else { m.path.rsplit('/').next().unwrap_or(&m.path).to_string() },
            "perms": m.perms,
            "size_kib": (m.end - m.start) / 1024,
            "rss_kib": m.rss,
            "anon_kib": m.anon,
        })).collect::<Vec<_>>(),
        "threads_with_a_stack_seen": stacks.len(),
        "arenas_kib": maps.iter().filter(|m| group_of(m, &exe, &stacks) == "allocator: thread arenas").map(|m| (format!("{:x}", m.start), serde_json::json!(m.rss))).collect::<serde_json::Map<_, _>>(),
    })
}

/// The process's threads by name (`/proc/self/task/*/comm`), how many of each.
fn threads_by_name() -> serde_json::Map<String, serde_json::Value> {
    let mut by: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    if let Ok(dir) = std::fs::read_dir("/proc/self/task") {
        for e in dir.flatten() {
            let name = std::fs::read_to_string(e.path().join("comm"))
                .unwrap_or_default()
                .trim()
                .to_string();
            *by.entry(name).or_default() += 1;
        }
    }
    by.into_iter()
        .map(|(k, v)| (k, serde_json::json!(v)))
        .collect()
}

/// The kernel's totals for the process (`/proc/self/status`, KiB) and its threads.
fn status() -> serde_json::Value {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let num = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
    };
    serde_json::json!({
        "threads_by_name": threads_by_name(),
        "rss_kib": num("VmRSS:"),
        "anon_kib": num("RssAnon:"),
        "file_kib": num("RssFile:"),
        "shmem_kib": num("RssShmem:"),
        "peak_rss_kib": num("VmHWM:"),
        "swap_kib": num("VmSwap:"),
        "threads": num("Threads:"),
    })
}

/// Resident memory now, KiB (`/proc/self/status`'s `VmRSS`; cheap enough to read around a trim).
pub fn rss_kib() -> u64 {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    text.lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
        .unwrap_or(0)
}

/// The GPU memory: the Stage's allocations by owner (its ledger) and the kernel's count for each
/// DRM client of the process (the driver's own memory is the difference), KiB.
fn gpu() -> serde_json::Value {
    let owners: serde_json::Map<String, serde_json::Value> = lince_stage::gpu::ledger::snapshot()
        .iter()
        .filter(|u| u.bytes > 0)
        .map(|u| {
            (
                serde_json::to_value(u.owner)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| format!("{:?}", u.owner)),
                serde_json::json!(u.bytes / 1024),
            )
        })
        .collect();
    let clients = lince_stage::proof::procfs::drm_clients();
    serde_json::json!({
        "stage_by_owner_kib": owners,
        "stage_kib": lince_stage::gpu::ledger::stage_device_bytes(&lince_stage::gpu::ledger::snapshot()) / 1024,
        "drm_total_kib": clients.iter().map(|c| c.total_kib).sum::<u64>(),
        "drm_resident_kib": clients.iter().map(|c| c.resident_kib).sum::<u64>(),
        "drm_clients": clients.len(),
    })
}

/// What Content holds: items declared, items built, live row nodes (asked on its thread).
fn content(poster: Option<&lince_content::jobs::Poster>) -> Option<serde_json::Value> {
    let (tx, rx) = mpsc::channel();
    poster?.post(move |w: &mut World| {
        let built = w.items.values().filter(|i| i.is_live()).count();
        let nodes = (0..w.rows.item.len() as u32)
            .filter(|&n| w.rows.is_live(n))
            .count();
        let _ = tx.send((w.items.len(), built, nodes, w.stats.items_released));
    });
    let (items, built, nodes, released) = rx.recv_timeout(Duration::from_secs(2)).ok()?;
    Some(
        serde_json::json!({ "items": items, "built": built, "row_nodes": nodes, "items_released": released }),
    )
}

/// jemalloc's own count when the Rust heap is on it (`--features jemalloc`, P-58's comparison):
/// allocated, active, resident, retained, mapped and metadata, KiB.
#[cfg(feature = "jemalloc")]
#[allow(
    unsafe_code,
    reason = "jemalloc's mallctl, an FFI call with plain values (07 §3)"
)]
fn jemalloc() -> serde_json::Value {
    let read = |name: &[u8]| -> Option<u64> {
        let mut v: usize = 0;
        let mut len = std::mem::size_of::<usize>();
        // SAFETY: `name` is a NUL-terminated statistic jemalloc keeps as a size_t; `v` and `len`
        // describe a buffer of that size, and nothing is written.
        let r = unsafe {
            tikv_jemalloc_sys::mallctl(
                name.as_ptr().cast(),
                (&raw mut v).cast(),
                &raw mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (r == 0).then_some(v as u64 / 1024)
    };
    let mut epoch: u64 = 1;
    let mut len = std::mem::size_of::<u64>();
    // SAFETY: "epoch" is a uint64_t, read into and written from `epoch` by value.
    let _ = unsafe {
        tikv_jemalloc_sys::mallctl(
            c"epoch".as_ptr(),
            (&raw mut epoch).cast(),
            &raw mut len,
            (&raw mut epoch).cast(),
            std::mem::size_of::<u64>(),
        )
    };
    serde_json::json!({
        "allocated": read(b"stats.allocated\0"),
        "active": read(b"stats.active\0"),
        "resident": read(b"stats.resident\0"),
        "retained": read(b"stats.retained\0"),
        "mapped": read(b"stats.mapped\0"),
        "metadata": read(b"stats.metadata\0"),
    })
}

/// `null` when the Rust heap is glibc's.
#[cfg(not(feature = "jemalloc"))]
fn jemalloc() -> serde_json::Value {
    serde_json::Value::Null
}

/// SQLite's own count of the heap it holds now and at most since the start (the backend's page
/// caches, statements and schemas; part of the allocator's in-use total), KiB; `null` while the
/// workspace builds SQLite with its memory statistics off (`.cargo/config.toml`'s
/// `SQLITE_DEFAULT_MEMSTATUS=0`, for speed), when both read 0.
#[allow(
    unsafe_code,
    reason = "SQLite's memory statistics, FFI calls with no arguments to check (07 §3)"
)]
fn sqlite() -> serde_json::Value {
    // SAFETY: both calls only read SQLite's global statistics under its own mutex; the argument 0
    // leaves the high-water mark as it is.
    let (used, highest) = unsafe {
        (
            libsqlite3_sys::sqlite3_memory_used(),
            libsqlite3_sys::sqlite3_memory_highwater(0),
        )
    };
    if used == 0 && highest == 0 {
        return serde_json::Value::Null;
    }
    serde_json::json!({ "in_use": used / 1024, "highest": highest / 1024 })
}

/// One sample of the process's memory by what holds it (see the module's text).
pub fn audit(poster: Option<&lince_content::jobs::Poster>) -> serde_json::Value {
    let heap = lince_stage::gpu::ledger::heap();
    serde_json::json!({
        "status": status(),
        "mappings": mappings(),
        "heap_kib": {
            "in_use": heap.in_use_kib,
            "free_in_arenas": heap.free_kib,
            "mapped_blocks": heap.mapped_blocks_kib,
        },
        "rust_heap_by_thread": crate::heap_audit::report(),
        "jemalloc_kib": jemalloc(),
        "sqlite_kib": sqlite(),
        "gpu": gpu(),
        "content": content(poster),
    })
}

/// Which pages of the binary's code are resident (`/proc/self/pagemap`'s present bit, which a
/// process may read for itself): runs of resident pages as `[first page, pages]`, counted in pages
/// of the file from its start, so that the code they hold can be named from
/// the binary's symbols. `null` where the map cannot be read.
pub fn code_residency() -> serde_json::Value {
    use std::os::unix::fs::FileExt;
    let exe = std::fs::read_link("/proc/self/exe")
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let Ok(pagemap) = std::fs::File::open("/proc/self/pagemap") else {
        return serde_json::Value::Null;
    };
    const PAGE: u64 = 4096;
    let mut runs: Vec<[u64; 2]> = Vec::new();
    let (mut resident, mut pages) = (0u64, 0u64);
    for line in maps.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 6 || f[1] != "r-xp" || f[5..].join(" ") != exe {
            continue;
        }
        let Some((a, b)) = f[0].split_once('-') else {
            continue;
        };
        let (Ok(start), Ok(end), Ok(offset)) = (
            u64::from_str_radix(a, 16),
            u64::from_str_radix(b, 16),
            u64::from_str_radix(f[2], 16),
        ) else {
            continue;
        };
        let n = (end - start) / PAGE;
        let mut buf = vec![0u8; n as usize * 8];
        if pagemap.read_exact_at(&mut buf, start / PAGE * 8).is_err() {
            return serde_json::Value::Null;
        }
        for (i, e) in buf.chunks_exact(8).enumerate() {
            let entry = u64::from_ne_bytes(e.try_into().unwrap_or_default());
            if entry >> 63 & 1 == 0 {
                continue;
            }
            resident += 1;
            let page = offset / PAGE + i as u64;
            match runs.last_mut() {
                Some(r) if r[0] + r[1] == page => r[1] += 1,
                _ => runs.push([page, 1]),
            }
        }
        pages += n;
    }
    serde_json::json!({ "page": PAGE, "code_pages": pages, "resident_pages": resident, "runs": runs })
}

/// A short sample around a switch (P-56): the kernel's totals, the allocator's count and what
/// Content holds.
pub fn brief(poster: Option<&lince_content::jobs::Poster>) -> serde_json::Value {
    let heap = lince_stage::gpu::ledger::heap();
    let status = status();
    let clients = lince_stage::proof::procfs::drm_clients();
    serde_json::json!({
        "rss_kib": status["rss_kib"],
        "anon_kib": status["anon_kib"],
        "file_kib": status["file_kib"],
        "shmem_kib": status["shmem_kib"],
        "heap_in_use_kib": heap.in_use_kib,
        "heap_free_kib": heap.free_kib,
        "gpu_total_kib": clients.iter().map(|c| c.total_kib).sum::<u64>(),
        "gpu_resident_kib": clients.iter().map(|c| c.resident_kib).sum::<u64>(),
        "content": content(poster),
    })
}

#[allow(
    unsafe_code,
    reason = "glibc's allocator, declared for its one call below (07 §3: FFI)"
)]
unsafe extern "C" {
    /// glibc: gives the free memory of every arena back to the system (the top of each heap, and
    /// the whole free pages inside it); 1 if it gave any.
    fn malloc_trim(pad: usize) -> i32;
}

/// One trim: when (ns since the epoch of `lince_wire::now_ns`), how long it took, resident memory
/// before and after (KiB).
#[derive(Clone, Copy, Debug)]
pub struct Trim {
    pub at_ns: u64,
    pub took_us: u64,
    pub rss_before_kib: u64,
    pub rss_after_kib: u64,
}

impl Trim {
    pub fn record(&self, t0_ns: u64) -> serde_json::Value {
        serde_json::json!({
            "at_ms": self.at_ns.saturating_sub(t0_ns) as f64 / 1e6,
            "took_ms": self.took_us as f64 / 1e3,
            "rss_before_kib": self.rss_before_kib,
            "rss_after_kib": self.rss_after_kib,
            "returned_kib": self.rss_before_kib.saturating_sub(self.rss_after_kib),
        })
    }
}

/// Asks the allocator to give its free pages back to the system, on the calling thread.
#[allow(
    unsafe_code,
    reason = "a plain FFI call into glibc's allocator (07 §3: unsafe only in the GPU layer and FFI)"
)]
pub fn trim_now() -> Trim {
    let at_ns = lince_wire::now_ns();
    let rss_before_kib = rss_kib();
    let t = Instant::now();
    // SAFETY: glibc's `malloc_trim` takes a pad size, takes each arena's lock itself while it
    // trims that arena, and touches no memory a live allocation holds.
    let _ = unsafe { malloc_trim(0) };
    let took_us = t.elapsed().as_micros() as u64;
    Trim {
        at_ns,
        took_us,
        rss_before_kib,
        rss_after_kib: rss_kib(),
    }
}

/// How long the pokes must have stopped before the trim runs: a few switches in a row (the user
/// flipping through workspaces) give one trim, which walks every arena once for all of them.
const QUIET: Duration = Duration::from_millis(250);

/// When Content's releases are checked after the canvas shows another workspace: once the items
/// it hid have outlived Content's grace (`RELEASE_GRACE_NS`) and been released.
const CHECK_AFTER_NS: u64 = lince_content::content::RELEASE_GRACE_NS + 300_000_000;

/// Items Content released since the last trim that make a burst worth a trim: a hidden
/// workspace's built items go by the dozen, while scrolling releases one card at a time.
pub const RELEASE_BURST: u64 = 16;

/// The trim thread: it sleeps until poked, waits until the pokes have stopped for [`QUIET`], then
/// trims once (P-58).
#[derive(Clone)]
pub struct Trimmer {
    tx: mpsc::Sender<()>,
    log: Arc<Mutex<Vec<Trim>>>,
    pokes: Arc<AtomicU64>,
}

impl Trimmer {
    /// Starts the thread; `lower` runs first on it (file and background work never compete with
    /// the frontend, `05n` §7).
    pub fn spawn(lower: Box<dyn FnOnce() + Send>) -> std::io::Result<Trimmer> {
        let (tx, rx) = mpsc::channel::<()>();
        let log: Arc<Mutex<Vec<Trim>>> = Arc::default();
        let kept = Arc::clone(&log);
        std::thread::Builder::new()
            .name("trim".into())
            .spawn(move || {
                lower();
                while rx.recv().is_ok() {
                    loop {
                        match rx.recv_timeout(QUIET) {
                            Ok(()) => continue,
                            Err(mpsc::RecvTimeoutError::Timeout) => break,
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    let t = trim_now();
                    if let Ok(mut log) = kept.lock() {
                        log.push(t);
                    }
                }
            })?;
        Ok(Trimmer {
            tx,
            log,
            pokes: Arc::default(),
        })
    }

    /// A burst of memory was released: trim once it has ended.
    pub fn poke(&self) {
        self.pokes.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(());
    }

    /// The trims so far.
    pub fn log(&self) -> Vec<Trim> {
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// How many times it was poked.
    pub fn pokes(&self) -> u64 {
        self.pokes.load(Ordering::Relaxed)
    }
}

/// When the start-up's own garbage is given back: once the saved scene is shown, the Cell has
/// answered and the layout has settled (about 3 s on the development scene), with room to spare.
const START_TRIM_NS: u64 = 8_000_000_000;

/// Pokes `trimmer` once after the start-up ([`START_TRIM_NS`]) and whenever [`RELEASE_BURST`]
/// items or more were released since the last poke (a hidden workspace's built items, P-56). The
/// releases are checked [`CHECK_AFTER_NS`] after the canvas shows another workspace (Content's
/// release turn may run no component code, so no turn-end hook sees it) and after a turn of component code
/// that released items (items removed) — always later, never in the turn itself: a trim during the
/// rebuild that follows a switch back made a frame late (P-58).
pub fn watch_releases(w: &mut World, trimmer: Trimmer) {
    let started = trimmer.clone();
    w.after(START_TRIM_NS, move |_: &mut World| started.poke());
    let seen = Rc::new(Cell::new(w.stats.items_released));
    let pending: Rc<Cell<Option<lince_content::world::TimerId>>> = Rc::new(Cell::new(None));
    let check = {
        let (seen, pending) = (Rc::clone(&seen), Rc::clone(&pending));
        Rc::new(move |w: &mut World| {
            pending.set(None);
            let n = w.stats.items_released;
            if n >= seen.get() + RELEASE_BURST {
                seen.set(n);
                trimmer.poke();
            }
        })
    };
    let schedule = {
        let pending = Rc::clone(&pending);
        Rc::new(move |w: &mut World| {
            if let Some(id) = pending.take() {
                w.cancel_timer(id);
            }
            let check = Rc::clone(&check);
            pending.set(Some(w.after(CHECK_AFTER_NS, move |w: &mut World| check(w))));
        })
    };
    let at_turn_end = Rc::clone(&schedule);
    w.on_turn_end(Rc::new(move |w: &mut World| {
        if w.stats.items_released >= seen.get() + RELEASE_BURST && pending.get().is_none() {
            at_turn_end(w);
        }
    }));
    w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| {
        if let ShellEvent::WorkspaceShown { .. } = ev {
            schedule(w);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_mappings_by_what_they_hold() {
        let text = "55d0c0000000-55d0c0100000 r-xp 00000000 00:1f 123 /bin/lince-interface\nSize: 1024 kB\nRss: 800 kB\nAnonymous: 0 kB\n\
                    55d0c0100000-55d0c0200000 rw-p 00000000 00:1f 123 /bin/lince-interface\nRss: 40 kB\nAnonymous: 40 kB\nPrivate_Dirty: 40 kB\n\
                    7f0004000000-7f0008000000 rw-p 00000000 00:00 0 \nRss: 300 kB\nAnonymous: 300 kB\n\
                    7f0008001000-7f0008201000 rw-p 00000000 00:00 0 \nRss: 64 kB\nAnonymous: 64 kB\n\
                    7f0009000000-7f0009100000 rw-p 00000000 00:00 0 \nRss: 8 kB\nAnonymous: 8 kB\nSwap: 4 kB\n\
                    7f20-7f30 r-xp 00000000 00:1f 9 /nix/store/x-mesa/lib/libvulkan_intel.so\nRss: 400 kB\n\
                    7f40-7f50 r--p 00000000 00:1f 9 /share/fonts/Lato-Regular.ttf\nRss: 70 kB\n\
                    5600-5700 rw-p 00000000 00:00 0 [heap]\nRss: 900 kB\nAnonymous: 900 kB\n\
                    7f60-7f70 rw-s 00000000 00:01 7 /memfd:wayland-shm (deleted)\nRss: 12 kB\n";
        let maps = parse_smaps(text);
        assert_eq!(maps.len(), 9);
        assert_eq!((maps[4].rss, maps[4].swap), (8, 4));
        let stacks = vec![("stage".to_string(), 0x7f0008100000)];
        let groups: Vec<&str> = maps
            .iter()
            .map(|m| group_of(m, "/bin/lince-interface", &stacks))
            .collect();
        assert_eq!(
            groups,
            [
                "binary: code",
                "binary: data",
                "allocator: thread arenas",
                "thread stacks",
                "other anonymous",
                "Vulkan driver",
                "font files",
                "allocator: main heap",
                "memfd and shared memory"
            ]
        );
    }

    #[test]
    fn samples_this_process() {
        let a = audit(None);
        assert!(a["status"]["rss_kib"].as_u64().is_some_and(|k| k > 0));
        assert!(
            a["mappings"]["groups"]
                .as_object()
                .is_some_and(|g| !g.is_empty())
        );
        assert!(rss_kib() > 0);
        let t = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(300)));
        std::thread::sleep(Duration::from_millis(50));
        assert!(stack_pointers().iter().any(|(n, _)| !n.is_empty()));
        let _ = t.join();
        let code = code_residency();
        assert!(
            code["resident_pages"].as_u64().is_some_and(|n| n > 0)
                && code["code_pages"].as_u64() >= code["resident_pages"].as_u64()
        );
    }

    #[test]
    fn a_trim_runs_and_reports() {
        let blocks: Vec<Vec<u8>> = (0..256).map(|i| vec![i as u8; 16 << 10]).collect();
        drop(blocks);
        let t = trim_now();
        assert!(t.rss_before_kib > 0 && t.rss_after_kib > 0);
        assert!(t.at_ns > 0);
    }

    #[test]
    fn the_trimmer_waits_for_the_burst_to_end_and_trims_once() {
        let trimmer = Trimmer::spawn(Box::new(|| {})).expect("thread");
        for _ in 0..5 {
            trimmer.poke();
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(
            trimmer.log().is_empty(),
            "no trim while the pokes keep coming"
        );
        std::thread::sleep(QUIET + Duration::from_millis(600));
        assert_eq!(trimmer.log().len(), 1, "one trim for the whole burst");
        assert_eq!(trimmer.pokes(), 5);
    }
}
