//! The live heap by the thread that allocated it (`--features heap-audit`, the memory audit,
//! P-57): every Rust allocation carries a small header naming its thread's slot, so the bytes it
//! holds are counted against that thread until they are freed, whichever thread frees them. A
//! scope ([`scope`]) counts what one piece of the Program's own code allocates (the fonts) apart
//! from its thread. Allocations made from C (the GPU driver, SQLite, libxkbcommon) do not pass
//! through here: they are the allocator's in-use total less what this counts.
//!
//! An audit build only: the header costs 16 bytes an allocation (more for larger alignments), and
//! [`report`] says how much. Without the feature, [`report`] is empty and [`scope`] runs its body.

/// The live heap by thread name (and by scope), largest first, with the headers' cost; `null`
/// without the feature (the memory audit reads it, `--features measure`).
#[cfg(feature = "measure")]
pub fn report() -> serde_json::Value {
    #[cfg(feature = "heap-audit")]
    {
        counting::report()
    }
    #[cfg(not(feature = "heap-audit"))]
    {
        serde_json::Value::Null
    }
}

/// Rust payload bytes live at the mark and the high water since the preceding
/// mark. The process RSS and C/GPU allocations are accounted for separately.
pub(crate) fn interval() -> Option<(usize, usize)> {
    #[cfg(feature = "heap-audit")]
    {
        Some(counting::interval())
    }
    #[cfg(not(feature = "heap-audit"))]
    {
        None
    }
}

/// Live payload and high-water bytes since the previous mark for just this
/// owner. Looking at one scope never resets the enclosing process peak.
pub(crate) fn scope_interval(name: &'static str) -> Option<(usize, usize)> {
    #[cfg(feature = "heap-audit")]
    {
        counting::scope_interval(name)
    }
    #[cfg(not(feature = "heap-audit"))]
    {
        let _ = name;
        None
    }
}

/// Runs `f` with what it allocates counted under `name` instead of the calling thread's name.
pub fn scope<R>(name: &'static str, f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "heap-audit")]
    {
        counting::scope(name, f)
    }
    #[cfg(not(feature = "heap-audit"))]
    {
        let _ = name;
        f()
    }
}

#[cfg(feature = "heap-audit")]
#[allow(
    unsafe_code,
    reason = "a global allocator: the audit's header around the system allocator's blocks"
)]
mod counting {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};

    /// Slots for thread names and scopes; the last one takes what does not fit.
    const SLOTS: usize = 128;
    const OTHER: u8 = (SLOTS - 1) as u8;
    /// A thread whose slot is not known yet.
    const UNSET: u8 = u8::MAX;
    /// The header before each block: at least this, and the block's alignment when larger.
    const HEADER: usize = 16;

    /// The 16 bytes of each slot's name (a thread's name is at most 15 bytes), 0 for a free slot.
    static NAMES: [[AtomicU64; 2]; SLOTS] =
        [const { [AtomicU64::new(0), AtomicU64::new(0)] }; SLOTS];
    /// Slots taken so far.
    static TAKEN: AtomicUsize = AtomicUsize::new(0);
    static LIVE: [AtomicI64; SLOTS] = [const { AtomicI64::new(0) }; SLOTS];
    static HIGH: [AtomicI64; SLOTS] = [const { AtomicI64::new(0) }; SLOTS];

    fn change_live(slot: usize, delta: i64) {
        let now = LIVE[slot].fetch_add(delta, Ordering::Relaxed) + delta;
        if delta > 0 {
            HIGH[slot].fetch_max(now, Ordering::Relaxed);
        }
    }

    pub(super) fn scope_interval(name: &'static str) -> Option<(usize, usize)> {
        let slot = slot_of(name16(name));
        if slot == OTHER {
            return None;
        }
        let i = usize::from(slot);
        let live = LIVE[i].load(Ordering::Relaxed);
        let high = HIGH[i].swap(live, Ordering::Relaxed);
        Some((live.try_into().ok()?, high.max(live).try_into().ok()?))
    }

    static BLOCKS: [AtomicI64; SLOTS] = [const { AtomicI64::new(0) }; SLOTS];

    // One total across threads. Adding each thread's separate maximum would
    // count blocks that never coexisted. The allocator path cannot allocate.
    static TOTAL: AtomicUsize = AtomicUsize::new(0);
    static PEAK: AtomicUsize = AtomicUsize::new(0);

    fn resized(old: usize, new: usize) {
        if new > old {
            let growth = new - old;
            let current = TOTAL.fetch_add(growth, Ordering::Relaxed) + growth;
            PEAK.fetch_max(current, Ordering::Relaxed);
        } else if old > new {
            TOTAL.fetch_sub(old - new, Ordering::Relaxed);
        }
    }

    pub(super) fn interval() -> (usize, usize) {
        let current = TOTAL.load(Ordering::Relaxed);
        let peak = PEAK.swap(current, Ordering::Relaxed);
        (current, peak.max(current))
    }

    /// The size of a glibc thread arena's heap: each starts at an address aligned to it.
    const ARENA_HEAP: usize = 64 << 20;
    /// [`heap_of`] for a block of the main arena (`[heap]`) and for a block mapped on its own
    /// (at or above the allocator's mmap threshold, in no arena).
    const MAIN: usize = 0;
    const MAPPED: usize = 1;
    /// Every (glibc heap, slot) pair a Rust block was made in, in the order first seen, with the
    /// live bytes of that pair's blocks (P-57's split of the C heap by thread): a thread's C
    /// allocations come from the same arena as its Rust ones, and an arena a thread left at its
    /// exit is taken by the next new thread, so a heap's pairs name every thread that used it and
    /// the Rust bytes it holds of each. A key is `(heap << 8 | slot) + 1`, 0 while unwritten.
    const PAIRS: usize = 1024;
    const NO_PAIR: u16 = u16::MAX;
    static PAIR_KEY: [AtomicU64; PAIRS] = [const { AtomicU64::new(0) }; PAIRS];
    static PAIR_LIVE: [AtomicI64; PAIRS] = [const { AtomicI64::new(0) }; PAIRS];
    static PAIRS_TAKEN: AtomicUsize = AtomicUsize::new(0);

    thread_local! {
        /// This thread's slot (or its scope's while one runs).
        static SLOT: Cell<u8> = const { Cell::new(UNSET) };
        /// The last pair this thread looked up, with its key.
        static LAST_PAIR: Cell<(u64, u16)> = const { Cell::new((0, NO_PAIR)) };
    }

    /// The glibc heap a block the system allocator just returned lies in: [`MAPPED`], [`MAIN`], or
    /// the start of the thread arena's heap that holds it. glibc keeps each chunk's size word, with
    /// its flag bits (0x2 mapped on its own, 0x4 a thread arena's), in the 8 bytes before the
    /// pointer it hands out.
    fn heap_of(raw: *mut u8) -> usize {
        // SAFETY: `raw` is a block glibc's allocator returned (the System allocator is glibc's
        // here: the jemalloc feature cannot be built with this one), so the chunk's size word is
        // the aligned word just before it, inside the chunk.
        let size = unsafe { raw.cast::<usize>().sub(1).read() };
        if size & 2 != 0 {
            MAPPED
        } else if size & 4 != 0 {
            raw as usize & !(ARENA_HEAP - 1)
        } else {
            MAIN
        }
    }

    /// The pair of `slot` and `heap`: found, or added (pairs are never given back); [`NO_PAIR`]
    /// once the table is full.
    fn pair_of(slot: u8, heap: usize) -> u16 {
        let key = (((heap as u64) << 8) | u64::from(slot)) + 1;
        if let Ok(Some(p)) = LAST_PAIR.try_with(|c| {
            let (k, p) = c.get();
            (k == key).then_some(p)
        }) {
            return p;
        }
        let p = loop {
            let taken = PAIRS_TAKEN.load(Ordering::Acquire).min(PAIRS);
            if let Some(i) = PAIR_KEY
                .iter()
                .take(taken)
                .position(|k| k.load(Ordering::Acquire) == key)
            {
                break i as u16;
            }
            if taken >= PAIRS {
                break NO_PAIR;
            }
            if PAIRS_TAKEN
                .compare_exchange(taken, taken + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                PAIR_KEY[taken].store(key, Ordering::Release);
                break taken as u16;
            }
        };
        let _ = LAST_PAIR.try_with(|c| c.set((key, p)));
        p
    }

    fn pair_add(pair: u16, bytes: i64) {
        if let Some(l) = PAIR_LIVE.get(usize::from(pair)) {
            l.fetch_add(bytes, Ordering::Relaxed);
        }
    }

    /// The slot of a name: found, or taken (slots are never given back).
    fn slot_of(name: [u8; 16]) -> u8 {
        let words = [
            u64::from_ne_bytes(name[..8].try_into().unwrap_or_default()),
            u64::from_ne_bytes(name[8..].try_into().unwrap_or_default()),
        ];
        if words == [0, 0] {
            return OTHER;
        }
        loop {
            let taken = TAKEN.load(Ordering::Acquire);
            for (i, n) in NAMES.iter().enumerate().take(taken.min(OTHER as usize)) {
                if n[0].load(Ordering::Acquire) == words[0]
                    && n[1].load(Ordering::Acquire) == words[1]
                {
                    return i as u8;
                }
            }
            if taken >= OTHER as usize {
                return OTHER;
            }
            if TAKEN
                .compare_exchange(taken, taken + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                NAMES[taken][0].store(words[0], Ordering::Release);
                NAMES[taken][1].store(words[1], Ordering::Release);
                return taken as u8;
            }
        }
    }

    fn name16(s: &str) -> [u8; 16] {
        let mut out = [0u8; 16];
        for (o, b) in out.iter_mut().zip(s.bytes().take(15)) {
            *o = b;
        }
        out
    }

    /// The calling thread's slot, found by its name on its first allocation. Reading the name
    /// allocates: meanwhile the thread counts as OTHER, so the allocator is not entered again.
    fn current() -> u8 {
        SLOT.try_with(|s| {
            let v = s.get();
            if v != UNSET {
                return v;
            }
            s.set(OTHER);
            let name = rustix::thread::name()
                .map(|c| name16(&c.to_string_lossy()))
                .unwrap_or([0; 16]);
            let slot = slot_of(name);
            s.set(slot);
            slot
        })
        .unwrap_or(OTHER)
    }

    pub fn scope<R>(name: &'static str, f: impl FnOnce() -> R) -> R {
        let slot = slot_of(name16(name));
        let saved = current();
        let _ = SLOT.try_with(|s| s.set(slot));
        let r = f();
        let _ = SLOT.try_with(|s| s.set(saved));
        r
    }

    /// The header's size for a block of this alignment.
    fn header(align: usize) -> usize {
        align.max(HEADER)
    }

    pub struct Counting;

    // SAFETY: every block is the system allocator's, `header(align)` bytes larger and with the
    // same alignment; the pointer handed out is that many bytes in, so it keeps the alignment, and
    // the slot byte sits just before it inside the header. `dealloc` and `realloc` get the layout
    // the block was made with, so they find the same header size and the system's own pointer.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let h = header(layout.align());
            let Ok(outer) = Layout::from_size_align(layout.size() + h, layout.align().max(HEADER))
            else {
                return std::ptr::null_mut();
            };
            // SAFETY: `outer` has a non-zero size.
            let raw = unsafe { System.alloc(outer) };
            if raw.is_null() {
                return raw;
            }
            let slot = current();
            let pair = pair_of(slot, heap_of(raw));
            pair_add(pair, layout.size() as i64);
            // SAFETY: `raw` holds `h` header bytes before the block: the slot in the last byte,
            // the pair in the two before it.
            unsafe {
                let p = raw.add(h);
                p.sub(1).write(slot);
                p.sub(3).cast::<[u8; 2]>().write(pair.to_ne_bytes());
                resized(0, layout.size());
                change_live(slot as usize, layout.size() as i64);
                BLOCKS[slot as usize].fetch_add(1, Ordering::Relaxed);
                p
            }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let h = header(layout.align());
            let Ok(outer) = Layout::from_size_align(layout.size() + h, layout.align().max(HEADER))
            else {
                return std::ptr::null_mut();
            };
            // SAFETY: `outer` has a non-zero size.
            let raw = unsafe { System.alloc_zeroed(outer) };
            if raw.is_null() {
                return raw;
            }
            let slot = current();
            let pair = pair_of(slot, heap_of(raw));
            pair_add(pair, layout.size() as i64);
            // SAFETY: as in `alloc`.
            unsafe {
                let p = raw.add(h);
                p.sub(1).write(slot);
                p.sub(3).cast::<[u8; 2]>().write(pair.to_ne_bytes());
                resized(0, layout.size());
                change_live(slot as usize, layout.size() as i64);
                BLOCKS[slot as usize].fetch_add(1, Ordering::Relaxed);
                p
            }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            let h = header(layout.align());
            // SAFETY: `ptr` came from `alloc` with this layout: its header is the `h` bytes before.
            unsafe {
                let slot = ptr.sub(1).read() as usize % SLOTS;
                let pair = u16::from_ne_bytes(ptr.sub(3).cast::<[u8; 2]>().read());
                resized(layout.size(), 0);
                LIVE[slot].fetch_sub(layout.size() as i64, Ordering::Relaxed);
                BLOCKS[slot].fetch_sub(1, Ordering::Relaxed);
                pair_add(pair, -(layout.size() as i64));
                let outer = Layout::from_size_align_unchecked(
                    layout.size() + h,
                    layout.align().max(HEADER),
                );
                System.dealloc(ptr.sub(h), outer);
            }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let h = header(layout.align());
            // SAFETY: `ptr` came from `alloc` with this layout; the system's realloc moves the
            // header with the block, so the slot stays the one that allocated it. The block may
            // land in another heap (grown past the mmap threshold, say): its pair follows it.
            unsafe {
                let slot = ptr.sub(1).read() as usize % SLOTS;
                let old_pair = u16::from_ne_bytes(ptr.sub(3).cast::<[u8; 2]>().read());
                let outer = Layout::from_size_align_unchecked(
                    layout.size() + h,
                    layout.align().max(HEADER),
                );
                let raw = System.realloc(ptr.sub(h), outer, new_size + h);
                if raw.is_null() {
                    return raw;
                }
                resized(layout.size(), new_size);
                change_live(slot, new_size as i64 - layout.size() as i64);
                let pair = pair_of(slot as u8, heap_of(raw));
                pair_add(old_pair, -(layout.size() as i64));
                pair_add(pair, new_size as i64);
                let p = raw.add(h);
                p.sub(3).cast::<[u8; 2]>().write(pair.to_ne_bytes());
                p
            }
        }
    }

    #[global_allocator]
    static ALLOC: Counting = Counting;

    /// The name of slot `i`.
    fn slot_name(i: usize) -> String {
        if i == OTHER as usize {
            return "(other)".to_string();
        }
        let words = [
            NAMES[i][0].load(Ordering::Acquire),
            NAMES[i][1].load(Ordering::Acquire),
        ];
        let mut bytes = [0u8; 16];
        bytes[..8].copy_from_slice(&words[0].to_ne_bytes());
        bytes[8..].copy_from_slice(&words[1].to_ne_bytes());
        String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(16)])
            .into_owned()
    }

    /// A heap as the report names it: `main`, `mapped`, or its start in hex (as the audit's
    /// `arenas_kib` names a thread arena's heap).
    fn heap_name(heap: usize) -> String {
        match heap {
            MAIN => "main".to_string(),
            MAPPED => "mapped".to_string(),
            h => format!("{h:x}"),
        }
    }

    pub fn report() -> serde_json::Value {
        let taken = TAKEN.load(Ordering::Acquire).min(OTHER as usize);
        let mut by: Vec<(String, i64, i64)> = Vec::new();
        let mut add = |name: String, i: usize| {
            let (live, blocks) = (
                LIVE[i].load(Ordering::Relaxed),
                BLOCKS[i].load(Ordering::Relaxed),
            );
            match by.iter_mut().find(|(n, ..)| *n == name) {
                Some(row) => {
                    row.1 += live;
                    row.2 += blocks;
                }
                None => by.push((name, live, blocks)),
            }
        };
        for i in 0..taken {
            add(slot_name(i), i);
        }
        add(slot_name(OTHER as usize), OTHER as usize);
        by.sort_by_key(|(_, live, _)| std::cmp::Reverse(*live));
        let blocks: i64 = by.iter().map(|r| r.2).sum();
        let mut pairs: Vec<(u64, i64)> = Vec::new();
        for i in 0..PAIRS_TAKEN.load(Ordering::Acquire).min(PAIRS) {
            let key = PAIR_KEY[i].load(Ordering::Acquire);
            if key == 0 {
                continue;
            }
            let live = PAIR_LIVE[i].load(Ordering::Relaxed);
            match pairs.iter_mut().find(|(k, _)| *k == key) {
                Some(p) => p.1 += live,
                None => pairs.push((key, live)),
            }
        }
        serde_json::json!({
            "live_kib": by.iter().map(|r| r.1).sum::<i64>() / 1024,
            "blocks": blocks,
            "headers_kib": blocks * HEADER as i64 / 1024,
            "by_thread_kib": by.iter().filter(|r| r.1.abs() >= 1024).map(|(n, live, blocks)| (n.clone(), serde_json::json!({ "live_kib": live / 1024, "blocks": blocks }))).collect::<serde_json::Map<_, _>>(),
            "heaps": pairs.iter().map(|&(key, live)| {
                let key = key - 1;
                serde_json::json!({ "heap": heap_name((key >> 8) as usize), "thread": slot_name((key & 0xff) as usize % SLOTS), "live_bytes": live })
            }).collect::<Vec<_>>(),
            "pairs_full": PAIRS_TAKEN.load(Ordering::Acquire) >= PAIRS,
        })
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn a_scope_keeps_a_released_peak_apart_from_the_live_payload() {
            let mark = || super::scope_interval("scope-payload").unwrap();
            let (initial, _) = mark();
            let mut bytes = super::scope("scope-payload", || vec![0u8; 4096]);
            bytes.resize(16384, 1);
            let capacity = bytes.capacity();
            drop(bytes);
            let (live, peak) = mark();
            assert_eq!(live, initial);
            assert!(peak >= initial + capacity);
            assert_eq!(mark(), (initial, initial));
        }

        #[test]
        fn counts_by_thread_and_scope() {
            let before = |name: &str| {
                super::report()["by_thread_kib"][name]["live_kib"]
                    .as_i64()
                    .unwrap_or(0)
            };
            let t = std::thread::Builder::new()
                .name("audit-test".into())
                .spawn(|| {
                    let v: Vec<u8> = vec![1; 4 << 20];
                    let w = super::scope("audit-scope", || vec![2u8; 2 << 20]);
                    (v, w)
                })
                .expect("thread");
            let (v, w) = t.join().expect("joined");
            let (live, peak) = super::interval();
            assert!(live >= v.capacity() + w.capacity() && peak >= live);
            assert!(
                before("audit-test") >= 4 * 1024,
                "the thread's 4 MiB counted against it"
            );
            assert!(
                before("audit-scope") >= 2 * 1024,
                "the scope's 2 MiB counted against the scope"
            );
            let in_pairs = |name: &str| -> i64 {
                super::report()["heaps"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|p| p["thread"] == name)
                    .map(|p| p["live_bytes"].as_i64().unwrap_or(0))
                    .sum()
            };
            assert!(
                in_pairs("audit-test") >= 4 << 20,
                "the thread's 4 MiB in its pairs"
            );
            drop((v, w));
            assert!(
                before("audit-test") < 4 * 1024 && before("audit-scope") < 2 * 1024,
                "freed on another thread, given back to the allocating slot"
            );
            assert!(in_pairs("audit-test") < 4 << 20, "and out of its pairs");
        }

        /// A small block lies in its thread's arena (neither the main heap nor a block of its
        /// own); grown to 40 MiB (above the most glibc's mmap threshold ever grows to, 32 MiB) it
        /// is mapped on its own and its bytes move to that pair; freed, they leave it.
        #[test]
        fn pairs_follow_a_block_across_heaps() {
            let t = std::thread::Builder::new()
                .name("audit-pairs".into())
                .spawn(|| {
                    let mut v: Vec<u8> = super::scope("audit-pairs-v", || Vec::with_capacity(1000));
                    v.push(1);
                    let small = super::report();
                    v.reserve_exact(40 << 20);
                    let (big, cap) = (super::report(), v.capacity());
                    drop(v);
                    (small, big, cap, super::report())
                })
                .expect("thread");
            let (small, big, cap, freed) = t.join().expect("joined");
            let of = |r: &serde_json::Value, heap: &dyn Fn(&str) -> bool| -> i64 {
                r["heaps"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|p| {
                        p["thread"] == "audit-pairs-v"
                            && heap(p["heap"].as_str().unwrap_or_default())
                    })
                    .map(|p| p["live_bytes"].as_i64().unwrap_or(0))
                    .sum()
            };
            let arena = |h: &str| h != "main" && h != "mapped";
            let all = |_: &str| true;
            assert_eq!(
                of(&small, &arena),
                1000,
                "the small block in its thread's arena: {small}"
            );
            assert_eq!(
                of(&big, &|h| h == "mapped"),
                cap as i64,
                "grown, mapped on its own: {big}"
            );
            assert_eq!(of(&big, &arena), 0, "and gone from the arena's pair");
            assert_eq!(of(&freed, &all), 0, "freed: out of every pair");
        }
    }
}
