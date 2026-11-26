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
/// without the feature.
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
#[allow(unsafe_code, reason = "a global allocator: the audit's header around the system allocator's blocks")]
mod counting {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};

    /// Slots for thread names and scopes; the last one takes what does not fit.
    const SLOTS: usize = 64;
    const OTHER: u8 = (SLOTS - 1) as u8;
    /// A thread whose slot is not known yet.
    const UNSET: u8 = u8::MAX;
    /// The header before each block: at least this, and the block's alignment when larger.
    const HEADER: usize = 16;

    /// The 16 bytes of each slot's name (a thread's name is at most 15 bytes), 0 for a free slot.
    static NAMES: [[AtomicU64; 2]; SLOTS] = [const { [AtomicU64::new(0), AtomicU64::new(0)] }; SLOTS];
    /// Slots taken so far.
    static TAKEN: AtomicUsize = AtomicUsize::new(0);
    static LIVE: [AtomicI64; SLOTS] = [const { AtomicI64::new(0) }; SLOTS];
    static BLOCKS: [AtomicI64; SLOTS] = [const { AtomicI64::new(0) }; SLOTS];
    /// The glibc arena heap each slot's latest block came from (the block's address rounded down
    /// to the 64 MiB a thread arena's heap is aligned to; the main arena's `[heap]` otherwise): a
    /// thread's C allocations come from the same arena, so the audit can name what holds an
    /// arena's resident memory beyond the Rust blocks counted here.
    static ARENA: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
    const ARENA_HEAP: usize = 64 << 20;

    thread_local! {
        /// This thread's slot (or its scope's while one runs).
        static SLOT: Cell<u8> = const { Cell::new(UNSET) };
    }

    /// The slot of a name: found, or taken (slots are never given back).
    fn slot_of(name: [u8; 16]) -> u8 {
        let words = [u64::from_ne_bytes(name[..8].try_into().unwrap_or_default()), u64::from_ne_bytes(name[8..].try_into().unwrap_or_default())];
        if words == [0, 0] {
            return OTHER;
        }
        loop {
            let taken = TAKEN.load(Ordering::Acquire);
            for (i, n) in NAMES.iter().enumerate().take(taken.min(OTHER as usize)) {
                if n[0].load(Ordering::Acquire) == words[0] && n[1].load(Ordering::Acquire) == words[1] {
                    return i as u8;
                }
            }
            if taken >= OTHER as usize {
                return OTHER;
            }
            // Take the next slot: write its name first, then publish it. Two threads racing for
            // the same new name may each take one; the report adds slots of the same name.
            if TAKEN.compare_exchange(taken, taken + 1, Ordering::AcqRel, Ordering::Acquire).is_ok() {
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
            let name = rustix::thread::name().map(|c| name16(&c.to_string_lossy())).unwrap_or([0; 16]);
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
            let Ok(outer) = Layout::from_size_align(layout.size() + h, layout.align().max(HEADER)) else {
                return std::ptr::null_mut();
            };
            // SAFETY: `outer` has a non-zero size.
            let raw = unsafe { System.alloc(outer) };
            if raw.is_null() {
                return raw;
            }
            let slot = current();
            ARENA[slot as usize].store(raw as usize & !(ARENA_HEAP - 1), Ordering::Relaxed);
            // SAFETY: `raw` holds `h` header bytes before the block.
            unsafe {
                let p = raw.add(h);
                p.sub(1).write(slot);
                LIVE[slot as usize].fetch_add(layout.size() as i64, Ordering::Relaxed);
                BLOCKS[slot as usize].fetch_add(1, Ordering::Relaxed);
                p
            }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let h = header(layout.align());
            let Ok(outer) = Layout::from_size_align(layout.size() + h, layout.align().max(HEADER)) else {
                return std::ptr::null_mut();
            };
            // SAFETY: `outer` has a non-zero size.
            let raw = unsafe { System.alloc_zeroed(outer) };
            if raw.is_null() {
                return raw;
            }
            let slot = current();
            ARENA[slot as usize].store(raw as usize & !(ARENA_HEAP - 1), Ordering::Relaxed);
            // SAFETY: as in `alloc`.
            unsafe {
                let p = raw.add(h);
                p.sub(1).write(slot);
                LIVE[slot as usize].fetch_add(layout.size() as i64, Ordering::Relaxed);
                BLOCKS[slot as usize].fetch_add(1, Ordering::Relaxed);
                p
            }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            let h = header(layout.align());
            // SAFETY: `ptr` came from `alloc` with this layout: its header is the `h` bytes before.
            unsafe {
                let slot = ptr.sub(1).read() as usize % SLOTS;
                LIVE[slot].fetch_sub(layout.size() as i64, Ordering::Relaxed);
                BLOCKS[slot].fetch_sub(1, Ordering::Relaxed);
                let outer = Layout::from_size_align_unchecked(layout.size() + h, layout.align().max(HEADER));
                System.dealloc(ptr.sub(h), outer);
            }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let h = header(layout.align());
            // SAFETY: `ptr` came from `alloc` with this layout; the system's realloc moves the
            // header with the block, so the slot stays the one that allocated it.
            unsafe {
                let slot = ptr.sub(1).read() as usize % SLOTS;
                let outer = Layout::from_size_align_unchecked(layout.size() + h, layout.align().max(HEADER));
                let raw = System.realloc(ptr.sub(h), outer, new_size + h);
                if raw.is_null() {
                    return raw;
                }
                LIVE[slot].fetch_add(new_size as i64 - layout.size() as i64, Ordering::Relaxed);
                raw.add(h)
            }
        }
    }

    #[global_allocator]
    static ALLOC: Counting = Counting;

    pub fn report() -> serde_json::Value {
        let taken = TAKEN.load(Ordering::Acquire).min(OTHER as usize);
        let mut by: Vec<(String, i64, i64, usize)> = Vec::new();
        let mut add = |name: String, i: usize| {
            let (live, blocks, arena) = (LIVE[i].load(Ordering::Relaxed), BLOCKS[i].load(Ordering::Relaxed), ARENA[i].load(Ordering::Relaxed));
            match by.iter_mut().find(|(n, ..)| *n == name) {
                Some(row) => {
                    row.1 += live;
                    row.2 += blocks;
                }
                None => by.push((name, live, blocks, arena)),
            }
        };
        for i in 0..taken {
            let words = [NAMES[i][0].load(Ordering::Acquire), NAMES[i][1].load(Ordering::Acquire)];
            let mut bytes = [0u8; 16];
            bytes[..8].copy_from_slice(&words[0].to_ne_bytes());
            bytes[8..].copy_from_slice(&words[1].to_ne_bytes());
            let name = String::from_utf8_lossy(&bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(16)]).into_owned();
            add(name, i);
        }
        add("(other)".to_string(), OTHER as usize);
        by.sort_by_key(|(_, live, _)| std::cmp::Reverse(*live));
        let blocks: i64 = by.iter().map(|r| r.2).sum();
        serde_json::json!({
            "live_kib": by.iter().map(|r| r.1).sum::<i64>() / 1024,
            "blocks": blocks,
            "headers_kib": blocks * HEADER as i64 / 1024,
            "by_thread_kib": by.iter().filter(|r| r.1.abs() >= 1024).map(|(n, live, blocks, arena)| (n.clone(), serde_json::json!({ "live_kib": live / 1024, "blocks": blocks, "arena": format!("{arena:x}") }))).collect::<serde_json::Map<_, _>>(),
        })
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn counts_by_thread_and_scope() {
            let before = |name: &str| super::report()["by_thread_kib"][name]["live_kib"].as_i64().unwrap_or(0);
            let t = std::thread::Builder::new()
                .name("audit-test".into())
                .spawn(|| {
                    let v: Vec<u8> = vec![1; 4 << 20];
                    let w = super::scope("audit-scope", || vec![2u8; 2 << 20]);
                    (v, w)
                })
                .expect("thread");
            let (v, w) = t.join().expect("joined");
            assert!(before("audit-test") >= 4 * 1024, "the thread's 4 MiB counted against it");
            assert!(before("audit-scope") >= 2 * 1024, "the scope's 2 MiB counted against the scope");
            drop((v, w));
            assert!(before("audit-test") < 4 * 1024 && before("audit-scope") < 2 * 1024, "freed on another thread, given back to the allocating slot");
        }
    }
}
