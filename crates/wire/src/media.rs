use crate::sync::Wake;
use crate::time::Ns;
use std::any::Any;
use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

mod feedback;
pub use feedback::{Picture, Presentation, indexed_stream};

pub type MediaNs = i64;

pub const MAX_SIDE: u32 = crate::gpu::slots::MAX_IMAGE_SIDE;

pub const DUE_SLACK_NS: i64 = 1_000_000;

pub const MEMORIES: usize = 3;

pub const REST_NS: Ns = 2_000_000_000;

pub const SIZE_SETTLE_NS: Ns = 300_000_000;

const RING: usize = 16;

const HIDDEN: u8 = 0;
const SHOWN: u8 = 1;
const RESTING: u8 = 2;

#[derive(Debug)]
pub struct MediaClock {
    word: AtomicI64,
}

impl Default for MediaClock {
    fn default() -> Self {
        MediaClock::new()
    }
}

impl MediaClock {
    pub fn new() -> MediaClock {
        MediaClock {
            word: AtomicI64::new(1),
        }
    }

    pub fn play(&self, mono: Ns, media: MediaNs) {
        self.word.store(
            media.wrapping_sub(mono as i64).wrapping_shl(1),
            Ordering::Release,
        );
    }

    pub fn pause(&self, media: MediaNs) {
        self.word
            .store(media.wrapping_shl(1) | 1, Ordering::Release);
    }

    pub fn is_paused(&self) -> bool {
        self.word.load(Ordering::Acquire) & 1 == 1
    }

    pub fn at(&self, mono: Ns) -> MediaNs {
        let w = self.word.load(Ordering::Acquire);
        if w & 1 == 1 {
            w >> 1
        } else {
            (w >> 1).wrapping_add(mono as i64)
        }
    }

    pub fn word(&self) -> i64 {
        self.word.load(Ordering::Acquire)
    }

    pub fn play_if(&self, seen: i64, mono: Ns, media: MediaNs) -> Result<i64, i64> {
        let word = media.wrapping_sub(mono as i64).wrapping_shl(1);
        self.word
            .compare_exchange(seen, word, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| word)
    }

    pub fn pause_if(&self, seen: i64, media: MediaNs) -> Result<i64, i64> {
        let word = media.wrapping_shl(1) | 1;
        self.word
            .compare_exchange(seen, word, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| word)
    }

    pub fn restore_if(&self, seen: i64, word: i64) -> bool {
        self.word
            .compare_exchange(seen, word, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub fn when(&self, media: MediaNs) -> Option<Ns> {
        let w = self.word.load(Ordering::Acquire);
        if w & 1 == 1 {
            return None;
        }
        Some(media.wrapping_sub(w >> 1).max(0) as Ns)
    }
}

pub fn size_step(side: u32) -> u32 {
    let side = side.clamp(64, 0x8000);
    let power = side.next_power_of_two();
    if side <= power / 4 * 3 {
        power / 4 * 3
    } else {
        power
    }
}

pub fn shown_box(drawn: [u32; 2]) -> [u32; 2] {
    let [w, h] = drawn.map(|v| v.clamp(1, 0x8000));
    let (long, step) = (u64::from(w.max(h)), u64::from(size_step(w.max(h))));
    let raise = |v: u32| ((u64::from(v) * step + long / 2) / long).clamp(1, 0x8000) as u32;
    [raise(w), raise(h)]
}

pub fn next_shown_size(sent: Option<[u32; 2]>, drawn: Option<[u32; 2]>) -> Option<[u32; 2]> {
    let drawn = drawn?;
    let want = shown_box(drawn);
    let Some(sent) = sent else {
        return Some(want);
    };
    let more = |a: u32, b: u32| a > b.saturating_add(b / 32);
    let less = |a: u32, b: u32| a.saturating_add(a / 32) < b;
    if more(want[0], sent[0]) || more(want[1], sent[1]) {
        return Some(want);
    }
    let roomy = shown_box(drawn.map(|v| v.saturating_add(v / 8)));
    let smaller = !more(roomy[0], sent[0])
        && !more(roomy[1], sent[1])
        && (less(roomy[0], sent[0]) || less(roomy[1], sent[1]));
    if smaller { Some(want) } else { Some(sent) }
}

pub fn needed_side(full: [u32; 2], shown: [u32; 2]) -> u32 {
    let [fw, fh] = full.map(|v| u64::from(v.max(1)));
    let long = fw.max(fh);
    let need = (u64::from(shown[0]) * long)
        .div_ceil(fw)
        .max((u64::from(shown[1]) * long).div_ceil(fh));
    let need = (need - need / 32).min(0x8000) as u32;
    u64::from(size_step(need)).min(long) as u32
}

fn size_word(size: Option<[u32; 2]>) -> u32 {
    size.map_or(0, |[w, h]| w.clamp(1, 0xFFFF) | h.clamp(1, 0xFFFF) << 16)
}

fn word_size(word: u32) -> Option<[u32; 2]> {
    (word != 0).then_some([word & 0xFFFF, word >> 16])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    Rgbx8 = 0,
    Rgba8 = 1,
    Bgrx8 = 2,
    Bgra8 = 3,
}

impl PixelFormat {
    pub const fn bytes_per_texel(self) -> usize {
        4
    }

    pub const fn opaque(self) -> bool {
        matches!(self, PixelFormat::Rgbx8 | PixelFormat::Bgrx8)
    }

    fn from_bits(bits: u64) -> Option<PixelFormat> {
        [
            PixelFormat::Rgbx8,
            PixelFormat::Rgba8,
            PixelFormat::Bgrx8,
            PixelFormat::Bgra8,
        ]
        .get(bits as usize)
        .copied()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Layout {
    size: [u32; 2],
    format: PixelFormat,
}

impl Layout {
    pub fn new(width: u32, height: u32, format: PixelFormat) -> Option<Layout> {
        ((1..=MAX_SIDE).contains(&width) && (1..=MAX_SIDE).contains(&height)).then_some(Layout {
            size: [width, height],
            format,
        })
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn format(&self) -> PixelFormat {
        self.format
    }

    pub fn row_bytes(&self) -> usize {
        self.size[0] as usize * self.format.bytes_per_texel()
    }

    pub fn bytes(&self) -> usize {
        self.row_bytes() * self.size[1] as usize
    }

    pub fn full(&self) -> [u32; 4] {
        [0, 0, self.size[0], self.size[1]]
    }

    pub fn clip(&self, rect: [u32; 4]) -> Option<[u32; 4]> {
        let [x, y, w, h] = rect;
        let x1 = x.saturating_add(w).min(self.size[0]);
        let y1 = y.saturating_add(h).min(self.size[1]);
        (x < x1 && y < y1).then(|| [x, y, x1 - x, y1 - y])
    }

    fn word(&self, generation: u32) -> u64 {
        u64::from(generation) << 32
            | (self.format as u64) << 28
            | u64::from(self.size[1]) << 14
            | u64::from(self.size[0])
    }

    fn from_word(word: u64) -> Option<(Layout, u32)> {
        let layout = Layout::new(
            (word & 0x3FFF) as u32,
            ((word >> 14) & 0x3FFF) as u32,
            PixelFormat::from_bits((word >> 28) & 0xF)?,
        )?;
        Some((layout, (word >> 32) as u32))
    }
}

pub fn union(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    if a[2] == 0 || a[3] == 0 {
        return b;
    }
    if b[2] == 0 || b[3] == 0 {
        return a;
    }
    let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
    let x1 = a[0].saturating_add(a[2]).max(b[0].saturating_add(b[2]));
    let y1 = a[1].saturating_add(a[3]).max(b[1].saturating_add(b[3]));
    [x0, y0, x1 - x0, y1 - y0]
}

pub trait FrameMemory: Send + 'static {
    fn bytes_mut(&mut self) -> &mut [u8];

    fn len(&self) -> usize;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any + Send>;
}

impl FrameMemory for Vec<u8> {
    fn bytes_mut(&mut self) -> &mut [u8] {
        self
    }

    fn len(&self) -> usize {
        Vec::len(self)
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any + Send> {
        self
    }
}

pub type Memory = Box<dyn FrameMemory>;

pub fn fits(len: usize, need: usize) -> bool {
    len >= need && len <= need.saturating_mul(2).saturating_add(4096)
}

struct Frame {
    mem: Memory,
    pts: MediaNs,
    sequence: u64,
    until_ns: Ns,
    damage: [u32; 4],
    generation: u32,
    epoch: u32,
}

enum Msg {
    Frame(Frame),
    Unused(Memory),
}

pub struct Latched {
    pub picture: Option<Picture>,
    pub mem: Memory,
    pub pts: MediaNs,
    pub damage: [u32; 4],
    pub layout: Layout,
}

impl fmt::Debug for Latched {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Latched")
            .field("pts", &self.pts)
            .field("damage", &self.damage)
            .field("layout", &self.layout)
            .field("bytes", &self.mem.len())
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub published: u64,
    pub latched: u64,
    pub late: u64,
    pub stale: u64,
}

struct Shared {
    clock: Arc<MediaClock>,
    layout: AtomicU64,
    epoch: AtomicU32,
    shown: AtomicU8,
    size: AtomicU32,
    kick: AtomicBool,
    producer_gone: AtomicBool,
    consumer_gone: AtomicBool,
    consumer_wake: OnceLock<Arc<Wake>>,
    producer_wake: Arc<Wake>,
    published: AtomicU64,
    latched: AtomicU64,
    latched_sequence: AtomicU64,
    latched_epoch: AtomicU32,
    late: AtomicU64,
    stale: AtomicU64,
}

impl Shared {
    fn stats(&self) -> Stats {
        Stats {
            published: self.published.load(Ordering::Relaxed),
            latched: self.latched.load(Ordering::Relaxed),
            late: self.late.load(Ordering::Relaxed),
            stale: self.stale.load(Ordering::Relaxed),
        }
    }

    fn wake_consumer(&self) {
        if let Some(w) = self.consumer_wake.get() {
            w.notify();
        }
    }
}

pub fn stream(clock: Arc<MediaClock>, producer_wake: Arc<Wake>) -> (StreamWriter, StreamSource) {
    let shared = Arc::new(Shared {
        clock,
        layout: AtomicU64::new(0),
        epoch: AtomicU32::new(0),
        shown: AtomicU8::new(HIDDEN),
        size: AtomicU32::new(0),
        kick: AtomicBool::new(false),
        producer_gone: AtomicBool::new(false),
        consumer_gone: AtomicBool::new(false),
        consumer_wake: OnceLock::new(),
        producer_wake,
        published: AtomicU64::new(0),
        latched: AtomicU64::new(0),
        latched_sequence: AtomicU64::new(0),
        latched_epoch: AtomicU32::new(0),
        late: AtomicU64::new(0),
        stale: AtomicU64::new(0),
    });
    let (tx, rx) = rtrb::RingBuffer::new(RING);
    let (free_tx, free_rx) = rtrb::RingBuffer::new(RING);
    let writer = StreamWriter {
        reports: None,
        tx,
        free: free_rx,
        shared: shared.clone(),
        layout: None,
        generation: 0,
        epoch: 0,
        fresh: true,
        held: VecDeque::new(),
        spare: Vec::new(),
    };
    let source = StreamSource {
        feedback: None,
        rx,
        free: free_tx,
        free_held: VecDeque::new(),
        shared,
        pending: VecDeque::new(),
        seen: 0,
        layout: None,
        generation: 0,
        before: None,
        latched_gen: None,
        carry: [0; 4],
        epoch_seen: 0,
        shown: HIDDEN,
        size: None,
        gone_seen: false,
    };
    (writer, source)
}

pub struct StreamWriter {
    reports: Option<feedback::Reports>,
    tx: rtrb::Producer<Msg>,
    free: rtrb::Consumer<Memory>,
    shared: Arc<Shared>,
    layout: Option<Layout>,
    generation: u32,
    epoch: u32,
    fresh: bool,
    held: VecDeque<Msg>,
    spare: Vec<Memory>,
}

impl fmt::Debug for StreamWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamWriter")
            .field("layout", &self.layout)
            .field("epoch", &self.epoch)
            .field("stats", &self.shared.stats())
            .finish_non_exhaustive()
    }
}

impl StreamWriter {
    pub fn clock(&self) -> &Arc<MediaClock> {
        &self.shared.clock
    }

    pub fn layout(&self) -> Option<Layout> {
        self.layout
    }

    pub fn configure(&mut self, layout: Layout) {
        if self.layout == Some(layout) {
            return;
        }
        self.layout = Some(layout);
        self.generation = self.generation.wrapping_add(1);
        self.fresh = true;
        self.shared
            .layout
            .store(layout.word(self.generation), Ordering::Release);
        self.shared.wake_consumer();
    }

    pub fn take(&mut self) -> Option<Memory> {
        self.flush();
        let need = self.layout?.bytes();
        while let Some(mem) = self.spare.pop() {
            if fits(mem.len(), need) {
                return Some(mem);
            }
            self.send(Msg::Unused(mem));
        }
        while let Ok(mem) = self.free.pop() {
            if fits(mem.len(), need) {
                return Some(mem);
            }
            self.send(Msg::Unused(mem));
        }
        None
    }

    pub fn has_memory(&self) -> bool {
        !self.spare.is_empty() || !self.free.is_empty()
    }

    pub fn put_back(&mut self, mem: Memory) {
        self.spare.push(mem);
    }

    pub fn surrender(&mut self) {
        let gone = self.consumer_gone();
        if gone {
            self.held.clear();
        }
        while let Some(mem) = self.spare.pop() {
            if !gone {
                self.send(Msg::Unused(mem));
            }
        }
        while let Ok(mem) = self.free.pop() {
            if !gone {
                self.send(Msg::Unused(mem));
            }
        }
        self.shared.wake_consumer();
    }

    pub fn publish(&mut self, mem: Memory, pts: MediaNs, damage: Option<[u32; 4]>) {
        self.publish_frame(mem, pts, damage, 0, Ns::MAX);
    }

    pub fn publish_indexed(&mut self, sequence: u64, pts: MediaNs, pixels: &[u8]) -> bool {
        self.publish_indexed_with(sequence, pts, pixels, |_| {})
    }

    pub fn publish_indexed_with(
        &mut self,
        sequence: u64,
        pts: MediaNs,
        pixels: &[u8],
        decorate: impl FnOnce(&mut [u8]),
    ) -> bool {
        self.publish_indexed_before(sequence, pts, Ns::MAX, pixels, decorate)
    }

    pub fn publish_indexed_before(
        &mut self,
        sequence: u64,
        pts: MediaNs,
        until_ns: Ns,
        pixels: &[u8],
        decorate: impl FnOnce(&mut [u8]),
    ) -> bool {
        if sequence == 0 || until_ns == 0 || self.consumer_gone()
            || self.layout.is_none_or(|layout| layout.bytes() != pixels.len())
        {
            return false;
        }
        let Some(mut mem) = self.take() else {
            return false;
        };
        let dst = &mut mem.bytes_mut()[..pixels.len()];
        dst.copy_from_slice(pixels);
        decorate(dst);
        self.publish_frame(mem, pts, None, sequence, until_ns);
        true
    }

    pub fn latched_sequence(&self) -> Option<u64> {
        let sequence = self.shared.latched_sequence.load(Ordering::Acquire);
        (sequence != 0 && self.shared.latched_epoch.load(Ordering::Acquire) == self.epoch)
            .then_some(sequence)
    }

    fn publish_frame(
        &mut self, mem: Memory, pts: MediaNs, damage: Option<[u32; 4]>, sequence: u64, until_ns: Ns,
    ) {
        let Some(layout) = self.layout else {
            self.spare.push(mem);
            return;
        };
        if self.consumer_gone() {
            return;
        }
        let damage = match damage {
            Some(rect) if !self.fresh => layout.clip(rect).unwrap_or([0; 4]),
            _ => layout.full(),
        };
        self.fresh = false;
        self.shared.published.fetch_add(1, Ordering::Relaxed);
        self.send(Msg::Frame(Frame {
            mem,
            pts,
            sequence,
            until_ns,
            damage,
            generation: self.generation,
            epoch: self.epoch,
        }));
        self.shared.wake_consumer();
    }

    pub fn seek(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.fresh = true;
        self.shared.epoch.store(self.epoch, Ordering::Release);
        self.shared.latched_sequence.store(0, Ordering::Release);
        self.shared.wake_consumer();
    }

    pub fn kick(&self) {
        self.shared.kick.store(true, Ordering::Release);
        self.shared.wake_consumer();
    }

    pub fn shown(&self) -> bool {
        self.shared.shown.load(Ordering::Acquire) == SHOWN
    }

    pub fn resting(&self) -> bool {
        self.shared.shown.load(Ordering::Acquire) == RESTING
    }

    pub fn shown_size(&self) -> Option<[u32; 2]> {
        word_size(self.shared.size.load(Ordering::Acquire))
    }

    pub fn consumer_gone(&self) -> bool {
        self.shared.consumer_gone.load(Ordering::Acquire)
    }

    pub fn stats(&self) -> Stats {
        self.shared.stats()
    }

    fn flush(&mut self) {
        while let Some(msg) = self.held.pop_front() {
            if let Err(rtrb::PushError::Full(msg)) = self.tx.push(msg) {
                self.held.push_front(msg);
                break;
            }
        }
    }

    fn send(&mut self, msg: Msg) {
        self.flush();
        if !self.held.is_empty() {
            self.held.push_back(msg);
        } else if let Err(rtrb::PushError::Full(msg)) = self.tx.push(msg) {
            self.held.push_back(msg);
        }
    }
}

impl Drop for StreamWriter {
    fn drop(&mut self) {
        self.shared.producer_gone.store(true, Ordering::Release);
        self.shared.wake_consumer();
    }
}

pub struct StreamSource {
    feedback: Option<feedback::Feedback>,
    rx: rtrb::Consumer<Msg>,
    free: rtrb::Producer<Memory>,
    free_held: VecDeque<Memory>,
    shared: Arc<Shared>,
    pending: VecDeque<Frame>,
    seen: u64,
    layout: Option<Layout>,
    generation: u32,
    before: Option<(Layout, u32)>,
    latched_gen: Option<u32>,
    carry: [u32; 4],
    epoch_seen: u32,
    shown: u8,
    size: Option<[u32; 2]>,
    gone_seen: bool,
}

impl fmt::Debug for StreamSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamSource")
            .field("layout", &self.layout)
            .field("pending", &self.pending.len())
            .field("stats", &self.shared.stats())
            .finish_non_exhaustive()
    }
}

impl StreamSource {
    pub fn bind(&mut self, wake: Arc<Wake>) {
        let _ = self.shared.consumer_wake.set(wake);
    }

    pub fn clock(&self) -> &Arc<MediaClock> {
        &self.shared.clock
    }

    pub fn layout(&self) -> Option<Layout> {
        self.layout
    }

    pub fn before(&self) -> Option<Layout> {
        self.before.map(|(layout, _)| layout)
    }

    fn layout_of(&self, generation: u32) -> Option<Layout> {
        if generation == self.generation {
            return self.layout;
        }
        self.before
            .filter(|(_, g)| *g == generation)
            .map(|(layout, _)| layout)
    }

    pub fn has_mail(&self) -> bool {
        !self.rx.is_empty()
            || self.shared.layout.load(Ordering::Acquire) != self.seen
            || self.shared.epoch.load(Ordering::Acquire) != self.epoch_seen
            || self.shared.kick.load(Ordering::Acquire)
            || self.shared.producer_gone.load(Ordering::Acquire) != self.gone_seen
    }

    pub fn poll(&mut self, unused: &mut dyn FnMut(Memory)) -> Option<Layout> {
        self.shared.kick.store(false, Ordering::Release);
        self.gone_seen = self.shared.producer_gone.load(Ordering::Acquire);
        let mut new = self.look_at_layout(unused);
        while let Ok(msg) = self.rx.pop() {
            match msg {
                Msg::Unused(mem) => unused(mem),
                Msg::Frame(frame) => {
                    if frame.generation != self.generation {
                        new = self.look_at_layout(unused).or(new);
                    }
                    if self.layout_of(frame.generation).is_some() && self.shown != RESTING {
                        self.pending.push_back(frame);
                    } else {
                        self.shared.stale.fetch_add(1, Ordering::Relaxed);
                        self.recycle(frame.mem, unused);
                    }
                }
            }
        }
        self.drop_old_epochs(unused);
        new
    }

    fn look_at_layout(&mut self, unused: &mut dyn FnMut(Memory)) -> Option<Layout> {
        let word = self.shared.layout.load(Ordering::Acquire);
        if word == self.seen {
            return None;
        }
        self.seen = word;
        let (layout, generation) = Layout::from_word(word)?;
        let replaced = self.generation;
        self.before = self.layout.map(|l| (l, replaced));
        self.layout = Some(layout);
        self.generation = generation;
        for _ in 0..self.pending.len() {
            let Some(frame) = self.pending.pop_front() else {
                break;
            };
            if frame.generation == replaced {
                self.pending.push_back(frame);
            } else {
                self.shared.stale.fetch_add(1, Ordering::Relaxed);
                self.recycle(frame.mem, unused);
            }
        }
        Some(layout)
    }

    pub fn grant(&mut self, mem: Memory) {
        self.push_free(mem);
        self.shared.producer_wake.notify();
    }

    pub fn give_back(&mut self, mem: Memory) -> Result<(), Memory> {
        let need = self.layout.map_or(usize::MAX, |l| l.bytes());
        if self.shown == RESTING || !fits(mem.len(), need) {
            return Err(mem);
        }
        self.push_free(mem);
        self.shared.producer_wake.notify();
        Ok(())
    }

    pub fn latch(&mut self, t_present: Ns, unused: &mut dyn FnMut(Memory)) -> Option<Latched> {
        self.drop_old_epochs(unused);
        let now = self.shared.clock.at(t_present).saturating_add(DUE_SLACK_NS);
        let mut taken: Option<Frame> = None;
        while self.pending.front().is_some_and(|f| f.pts <= now) {
            let Some(frame) = self.pending.pop_front() else {
                break;
            };
            if frame.until_ns != Ns::MAX && frame.until_ns <= t_present {
                self.shared.stale.fetch_add(1, Ordering::Relaxed);
                self.recycle(frame.mem, unused);
                continue;
            }
            if let Some(older) = taken.replace(frame) {
                if Some(older.generation) == self.latched_gen {
                    self.carry = union(self.carry, older.damage);
                }
                self.shared.late.fetch_add(1, Ordering::Relaxed);
                self.recycle(older.mem, unused);
            }
        }
        let frame = taken?;
        let Some(layout) = self.layout_of(frame.generation) else {
            self.shared.stale.fetch_add(1, Ordering::Relaxed);
            self.recycle(frame.mem, unused);
            return None;
        };
        self.shared.latched.fetch_add(1, Ordering::Relaxed);
        if frame.sequence != 0 || self.shared.latched_sequence.load(Ordering::Relaxed) != 0 {
            self.shared.latched_epoch.store(frame.epoch, Ordering::Release);
            self.shared.latched_sequence.store(frame.sequence, Ordering::Release);
            self.shared.producer_wake.notify();
        }
        let carried = std::mem::take(&mut self.carry);
        let damage = if self.latched_gen == Some(frame.generation) {
            union(carried, frame.damage)
        } else {
            layout.full()
        };
        self.latched_gen = Some(frame.generation);
        if frame.generation == self.generation {
            self.before = None;
        }
        Some(Latched {
            picture: (frame.sequence != 0).then_some(Picture { sequence: frame.sequence, epoch: frame.epoch }),
            mem: frame.mem,
            pts: frame.pts,
            damage,
            layout,
        })
    }

    pub fn carry_damage(&mut self, damage: [u32; 4]) {
        self.carry = union(self.carry, damage);
    }

    pub fn next_due(&mut self, unused: &mut dyn FnMut(Memory)) -> Option<Ns> {
        self.drop_old_epochs(unused);
        let pts = self.pending.front()?.pts;
        match self.shared.clock.when(pts) {
            Some(t) => Some(t),
            None => (pts <= self.shared.clock.at(0).saturating_add(DUE_SLACK_NS)).then_some(0),
        }
    }

    pub fn queued(&self) -> usize {
        self.pending.len()
    }

    pub fn set_shown(&mut self, shown: bool, size: Option<[u32; 2]>) {
        let word = match (shown, self.shown) {
            (true, _) => SHOWN,
            (false, RESTING) => RESTING,
            (false, _) => HIDDEN,
        };
        if word == self.shown && size == self.size {
            return;
        }
        (self.shown, self.size) = (word, size);
        self.shared.size.store(size_word(size), Ordering::Release);
        self.shared.shown.store(word, Ordering::Release);
        self.shared.producer_wake.notify();
    }

    pub fn shown_size(&self) -> Option<[u32; 2]> {
        self.size
    }

    pub fn rest(&mut self, unused: &mut dyn FnMut(Memory)) {
        if self.shown == RESTING {
            return;
        }
        self.shown = RESTING;
        self.shared.shown.store(RESTING, Ordering::Release);
        while let Some(frame) = self.pending.pop_front() {
            self.shared.stale.fetch_add(1, Ordering::Relaxed);
            unused(frame.mem);
        }
        (self.before, self.latched_gen, self.carry) = (None, None, [0; 4]);
        self.shared.producer_wake.notify();
    }

    pub fn resting(&self) -> bool {
        self.shown == RESTING
    }

    pub fn producer_gone(&self) -> bool {
        self.shared.producer_gone.load(Ordering::Acquire)
    }

    pub fn stats(&self) -> Stats {
        self.shared.stats()
    }

    fn drop_old_epochs(&mut self, unused: &mut dyn FnMut(Memory)) {
        let epoch = self.shared.epoch.load(Ordering::Acquire);
        self.epoch_seen = epoch;
        while self.pending.front().is_some_and(|f| f.epoch != epoch) {
            if let Some(frame) = self.pending.pop_front() {
                self.shared.stale.fetch_add(1, Ordering::Relaxed);
                self.recycle(frame.mem, unused);
            }
        }
    }

    fn recycle(&mut self, mem: Memory, unused: &mut dyn FnMut(Memory)) {
        if let Err(mem) = self.give_back(mem) {
            unused(mem);
        }
    }

    fn push_free(&mut self, mem: Memory) {
        while let Some(held) = self.free_held.pop_front() {
            if let Err(rtrb::PushError::Full(held)) = self.free.push(held) {
                self.free_held.push_front(held);
                break;
            }
        }
        if !self.free_held.is_empty() {
            self.free_held.push_back(mem);
        } else if let Err(rtrb::PushError::Full(mem)) = self.free.push(mem) {
            self.free_held.push_back(mem);
        }
    }
}

impl Drop for StreamSource {
    fn drop(&mut self) {
        self.shared.consumer_gone.store(true, Ordering::Release);
        self.shared.shown.store(HIDDEN, Ordering::Release);
        while self.rx.pop().is_ok() {}
        self.shared.producer_wake.notify_always();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 1_000_000;

    fn layout(w: u32, h: u32) -> Layout {
        Layout::new(w, h, PixelFormat::Rgbx8).expect("a layout")
    }

    fn plain(len: usize) -> Memory {
        Box::new(vec![0u8; len])
    }

    fn started(l: Layout) -> (StreamWriter, StreamSource) {
        let (mut w, mut s) = stream(Arc::new(MediaClock::new()), Wake::parked());
        w.configure(l);
        assert_eq!(s.poll(&mut |_| panic!("nothing to release yet")), Some(l));
        for _ in 0..MEMORIES {
            s.grant(plain(l.bytes()));
        }
        (w, s)
    }

    fn publish(w: &mut StreamWriter, pts: MediaNs, fill: u8, damage: Option<[u32; 4]>) {
        let mut mem = w.take().expect("a memory");
        mem.bytes_mut().fill(fill);
        w.publish(mem, pts, damage);
    }

    #[test]
    fn the_clock_runs_from_where_it_was_set_and_stands_while_paused() {
        let c = MediaClock::new();
        assert!(c.is_paused());
        assert_eq!((c.at(0), c.at(u64::MAX / 4), c.when(5)), (0, 0, None));
        c.play(3_000 * MS as u64, 10_000 * MS);
        assert!(!c.is_paused());
        assert_eq!(c.at(3_000 * MS as u64), 10_000 * MS);
        assert_eq!(c.at(3_250 * MS as u64), 10_250 * MS);
        assert_eq!(c.when(10_500 * MS), Some(3_500 * MS as u64));
        assert_eq!(c.when(0), Some(0));
        c.pause(12_500 * MS);
        assert_eq!(
            (c.at(0), c.at(9_999 * MS as u64)),
            (12_500 * MS, 12_500 * MS)
        );
        assert_eq!(c.when(13_000 * MS), None);
        c.play(86_400_000 * MS as u64 * 365, -2_000 * MS);
        assert_eq!(
            c.at(86_400_000 * MS as u64 * 365 + 500 * MS as u64),
            -1_500 * MS
        );
    }

    #[test]
    fn a_guarded_store_never_replaces_one_made_after_the_clock_was_read() {
        let c = MediaClock::new();
        c.pause(5_000);
        let seen = c.word();
        let stored = c
            .play_if(seen, 1_000, 5_000)
            .expect("nothing wrote in between");
        assert_eq!((c.at(1_500), c.word()), (5_500, stored));
        let seen = c.word();
        c.pause(9_000);
        assert!(c.play_if(seen, 2_000, 6_000).is_err());
        assert!(c.pause_if(seen, 6_000).is_err());
        assert_eq!((c.is_paused(), c.at(0)), (true, 9_000));
        let seen = c.word();
        let stored = c.pause_if(seen, 7_000).expect("nothing wrote in between");
        assert!(c.restore_if(stored, seen));
        assert_eq!(c.at(0), 9_000);
        let stored = c
            .play_if(c.word(), 0, 100)
            .expect("nothing wrote in between");
        c.pause(1);
        assert!(!c.restore_if(stored, seen));
        assert_eq!(c.at(0), 1);
    }

    #[test]
    fn a_layout_holds_to_its_limits_and_survives_its_word() {
        assert!(Layout::new(0, 10, PixelFormat::Rgbx8).is_none());
        assert!(Layout::new(MAX_SIDE + 1, 10, PixelFormat::Rgbx8).is_none());
        let l = Layout::new(MAX_SIDE, MAX_SIDE, PixelFormat::Bgra8).expect("the largest");
        assert_eq!(l.bytes(), 8192 * 8192 * 4);
        assert_eq!(
            Layout::from_word(l.word(0xFFFF_FFFF)),
            Some((l, 0xFFFF_FFFF))
        );
        let l = layout(1920, 1080);
        assert_eq!(Layout::from_word(l.word(7)), Some((l, 7)));
        assert_eq!(
            (l.row_bytes(), l.bytes(), l.full()),
            (7680, 8_294_400, [0, 0, 1920, 1080])
        );
        assert_eq!(l.clip([1900, 1070, 100, 100]), Some([1900, 1070, 20, 10]));
        assert_eq!(l.clip([1920, 0, 5, 5]), None);
        assert_eq!(l.clip([u32::MAX, u32::MAX, u32::MAX, u32::MAX]), None);
        assert_eq!(Layout::from_word(0), None);
    }

    #[test]
    fn rectangles_join_and_an_empty_one_counts_for_nothing() {
        assert_eq!(union([0; 4], [3, 4, 5, 6]), [3, 4, 5, 6]);
        assert_eq!(union([3, 4, 5, 6], [0; 4]), [3, 4, 5, 6]);
        assert_eq!(union([0, 0, 2, 2], [10, 20, 5, 5]), [0, 0, 15, 25]);
        assert_eq!(union([10, 20, 5, 5], [12, 0, 1, 100]), [10, 0, 5, 100]);
    }

    #[test]
    fn the_latch_takes_the_newest_frame_whose_time_has_come() {
        let l = layout(8, 4);
        let (mut w, mut s) = started(l);
        w.clock().play(1_000 * MS as u64, 0);
        publish(&mut w, 0, 1, None);
        publish(&mut w, 40 * MS, 2, Some([0, 0, 2, 2]));
        publish(&mut w, 80 * MS, 3, Some([4, 2, 4, 2]));
        assert!(w.take().is_none(), "every memory is queued");
        assert!(s.has_mail());
        assert_eq!(s.poll(&mut |_| panic!()), None);
        assert!(!s.has_mail());
        assert_eq!(s.queued(), 3);

        let mut latched = s
            .latch(1_050 * MS as u64, &mut |_| panic!())
            .expect("a frame is due");
        assert_eq!((latched.pts, latched.mem.bytes_mut()[0]), (40 * MS, 2));
        assert_eq!(
            latched.damage,
            l.full(),
            "the first frame's whole picture is carried over"
        );
        assert!(w.take().is_some(), "the passed-over frame's memory is home");
        assert!(s.latch(1_060 * MS as u64, &mut |_| panic!()).is_none());
        assert_eq!(s.next_due(&mut |_| panic!()), Some(1_080 * MS as u64));
        assert!(
            s.latch((1_080 * MS - DUE_SLACK_NS - 1) as u64, &mut |_| panic!())
                .is_none()
        );
        let third = s
            .latch((1_080 * MS - DUE_SLACK_NS) as u64, &mut |_| panic!())
            .expect("due within the slack");
        assert_eq!((third.pts, third.damage), (80 * MS, [4, 2, 4, 2]));
        assert_eq!(s.next_due(&mut |_| panic!()), None, "nothing queued");
        assert_eq!(
            s.stats(),
            Stats {
                published: 3,
                latched: 2,
                late: 1,
                stale: 0
            }
        );
        s.give_back(latched.mem).ok().expect("it serves the layout");
        s.give_back(third.mem).ok().expect("it serves the layout");
    }

    #[test]
    fn a_paused_clock_holds_the_picture_and_a_kick_asks_for_another_look() {
        let l = layout(4, 4);
        let (mut w, mut s) = started(l);
        w.clock().pause(1_000 * MS);
        publish(&mut w, 1_000 * MS, 1, None);
        publish(&mut w, 1_040 * MS, 2, None);
        s.poll(&mut |_| panic!());
        assert_eq!(
            s.next_due(&mut |_| panic!()),
            Some(0),
            "the frame at the position it stands at is due now"
        );
        assert_eq!(
            s.latch(5_000 * MS as u64, &mut |_| panic!()).map(|f| f.pts),
            Some(1_000 * MS)
        );
        assert!(s.latch(9_000 * MS as u64, &mut |_| panic!()).is_none());
        assert_eq!(
            s.next_due(&mut |_| panic!()),
            None,
            "paused before the next frame: nothing to arm"
        );
        assert!(!s.has_mail());
        w.clock().play(20_000 * MS as u64, 1_000 * MS);
        w.kick();
        assert!(s.has_mail());
        s.poll(&mut |_| panic!());
        assert!(!s.has_mail());
        assert_eq!(s.next_due(&mut |_| panic!()), Some(20_040 * MS as u64));
    }

    #[test]
    fn a_seek_drops_what_was_queued_and_the_next_frame_is_whole() {
        let l = layout(4, 4);
        let (mut w, mut s) = started(l);
        w.clock().play(0, 0);
        publish(&mut w, 0, 1, None);
        s.poll(&mut |_| panic!());
        let first = s.latch(0, &mut |_| panic!()).expect("the first frame");
        s.give_back(first.mem).ok().expect("fits");
        publish(&mut w, 40 * MS, 2, Some([0, 0, 1, 1]));
        publish(&mut w, 80 * MS, 3, Some([0, 0, 1, 1]));
        w.seek();
        w.clock().play(100 * MS as u64, 60_000 * MS);
        assert!(s.has_mail());
        s.poll(&mut |_| panic!());
        assert_eq!(
            s.next_due(&mut |_| panic!()),
            None,
            "the old frames are gone"
        );
        assert!(s.latch(200 * MS as u64, &mut |_| panic!()).is_none());
        publish(&mut w, 60_000 * MS, 9, Some([1, 1, 1, 1]));
        s.poll(&mut |_| panic!());
        let f = s
            .latch(200 * MS as u64, &mut |_| panic!())
            .expect("the frame at the new position");
        assert_eq!((f.pts, f.damage), (60_000 * MS, l.full()));
        assert_eq!(
            s.stats(),
            Stats {
                published: 4,
                latched: 2,
                late: 0,
                stale: 2
            }
        );
    }

    #[test]
    fn frames_queued_before_a_new_layout_are_shown_at_their_times_with_their_layout() {
        let small = layout(4, 4);
        let (mut w, mut s) = started(small);
        w.clock().play(0, 0);
        publish(&mut w, 0, 1, None);
        publish(&mut w, 40 * MS, 2, Some([0, 0, 1, 1]));
        let big = layout(64, 64);
        w.configure(big);
        let mut released = Vec::new();
        assert_eq!(s.poll(&mut |m| released.push(m.len())), Some(big));
        assert!(released.is_empty(), "the queued frames keep their memory");
        assert_eq!(
            (s.layout(), s.before(), s.queued()),
            (Some(big), Some(small), 2)
        );
        let f = s
            .latch(0, &mut |_| panic!())
            .expect("the first frame of the old layout");
        assert_eq!((f.pts, f.layout, f.damage), (0, small, small.full()));
        assert!(
            s.give_back(f.mem).is_err(),
            "its memory does not serve the new layout: the consumer releases it"
        );
        for _ in 0..MEMORIES {
            s.grant(plain(big.bytes()));
        }
        publish(&mut w, 80 * MS, 3, Some([0, 0, 1, 1]));
        assert_eq!(s.poll(&mut |m| released.push(m.len())), None);
        assert_eq!(released, vec![small.bytes()]);
        let f = s
            .latch(40 * MS as u64, &mut |_| panic!())
            .expect("the second frame of the old layout");
        assert_eq!((f.pts, f.layout, f.damage), (40 * MS, small, [0, 0, 1, 1]));
        let f = s
            .latch(80 * MS as u64, &mut |_| panic!())
            .expect("the first frame of the new layout");
        assert_eq!(
            (f.pts, f.layout, f.damage, f.mem.len()),
            (80 * MS, big, big.full(), big.bytes())
        );
        assert_eq!(s.before(), None);
        assert_eq!(
            s.stats(),
            Stats {
                published: 3,
                latched: 3,
                late: 0,
                stale: 0
            }
        );
        let less = layout(48, 48);
        w.configure(less);
        assert_eq!(s.poll(&mut |_| panic!()), Some(less));
        s.give_back(f.mem)
            .ok()
            .expect("it serves the smaller layout");
        publish(&mut w, 120 * MS, 4, Some([0, 0, 1, 1]));
        s.poll(&mut |_| panic!());
        assert_eq!(
            s.latch(120 * MS as u64, &mut |_| panic!())
                .map(|f| (f.layout, f.damage)),
            Some((less, less.full()))
        );
    }

    #[test]
    fn frames_passed_over_across_a_change_leave_nothing_owed_and_two_changes_back_are_dropped() {
        let a = layout(4, 4);
        let (mut w, mut s) = started(a);
        w.clock().play(0, 0);
        publish(&mut w, 0, 1, None);
        s.poll(&mut |_| panic!());
        let first = s.latch(0, &mut |_| panic!()).expect("a frame");
        s.give_back(first.mem).ok().expect("fits");
        publish(&mut w, 40 * MS, 2, Some([0, 0, 1, 1]));
        let (b, c) = (layout(8, 8), layout(16, 16));
        w.configure(b);
        assert_eq!(s.poll(&mut |_| panic!()), Some(b));
        for _ in 0..MEMORIES {
            s.grant(plain(b.bytes()));
        }
        publish(&mut w, 80 * MS, 3, None);
        w.configure(c);
        let mut released = Vec::new();
        assert_eq!(s.poll(&mut |m| released.push(m.len())), Some(c));
        assert_eq!((s.before(), s.queued(), s.stats().stale), (Some(b), 1, 1));
        assert_eq!(
            released,
            vec![a.bytes(); 3],
            "A's memories are the consumer's to release"
        );
        for _ in 0..MEMORIES {
            s.grant(plain(c.bytes()));
        }
        publish(&mut w, 120 * MS, 4, Some([0, 0, 1, 1]));
        s.poll(&mut |m| released.push(m.len()));
        let f = s
            .latch(200 * MS as u64, &mut |m| released.push(m.len()))
            .expect("the newest");
        assert_eq!((f.pts, f.layout, f.damage), (120 * MS, c, c.full()));
        assert_eq!((s.stats().late, s.before()), (1, None));
    }

    #[test]
    fn the_displayed_size_is_sent_in_steps_and_does_not_go_back_and_forth() {
        assert_eq!(
            [
                1, 64, 65, 96, 97, 128, 129, 192, 300, 385, 700, 769, 1500, 1920
            ]
            .map(size_step),
            [
                64, 64, 96, 96, 128, 128, 192, 192, 384, 512, 768, 1024, 1536, 2048
            ]
        );
        assert_eq!(shown_box([640, 360]), [768, 432]);
        let sent = Some([768, 432]);
        assert_eq!(next_shown_size(None, Some([640, 360])), sent);
        for drawn in [[700, 394], [500, 281], [640, 361]] {
            assert_eq!(next_shown_size(sent, Some(drawn)), sent, "{drawn:?}");
        }
        assert_eq!(next_shown_size(sent, Some([769, 433])), Some([1024, 577]));
        assert_eq!(next_shown_size(sent, Some([450, 253])), Some([512, 288]));
        assert_eq!(next_shown_size(sent, Some([640, 480])), Some([768, 576]));
        assert_eq!(next_shown_size(sent, None), None);
        assert_eq!(needed_side([1920, 1080], [768, 432]), 768);
        assert_eq!(needed_side([1920, 1080], [2048, 1152]), 1920);
        assert_eq!(needed_side([1920, 1080], [512, 512]), 1024);
        assert_eq!(needed_side([640, 360], [16, 9]), 64);
    }

    #[test]
    fn a_frame_published_right_after_its_layout_is_seen_with_it() {
        let big = layout(8, 8);
        let (mut w, mut s) = started(big);
        w.clock().play(0, 0);
        let less = layout(8, 6);
        w.configure(less);
        publish(&mut w, 0, 5, None);
        assert_eq!(s.poll(&mut |_| panic!()), Some(less));
        assert_eq!(s.queued(), 1);
        assert_eq!(s.stats().stale, 0);
    }

    #[test]
    fn damage_of_a_frame_given_up_is_copied_with_the_next() {
        let l = layout(16, 16);
        let (mut w, mut s) = started(l);
        w.clock().play(0, 0);
        publish(&mut w, 0, 1, None);
        s.poll(&mut |_| panic!());
        let first = s.latch(0, &mut |_| panic!()).expect("first");
        s.give_back(first.mem).ok().expect("fits");
        publish(&mut w, 10 * MS, 2, Some([0, 0, 4, 4]));
        s.poll(&mut |_| panic!());
        let second = s.latch(10 * MS as u64, &mut |_| panic!()).expect("second");
        s.carry_damage(second.damage);
        s.give_back(second.mem).ok().expect("fits");
        publish(&mut w, 20 * MS, 3, Some([8, 8, 4, 4]));
        s.poll(&mut |_| panic!());
        assert_eq!(
            s.latch(20 * MS as u64, &mut |_| panic!()).map(|f| f.damage),
            Some([0, 0, 12, 12])
        );
    }

    #[test]
    fn each_side_wakes_the_other_only_when_there_is_something_for_it() {
        let consumer = Wake::eventfd().expect("an eventfd");
        let producer = Wake::eventfd().expect("an eventfd");
        let (mut w, mut s) = stream(Arc::new(MediaClock::new()), producer.clone());
        s.bind(consumer.clone());
        let l = layout(4, 4);
        for step in 0..4 {
            consumer.arm();
            assert!(!s.has_mail());
            let before = consumer.wakes_sent();
            match step {
                0 => w.configure(l),
                1 => {
                    s.grant(plain(l.bytes()));
                    publish(&mut w, 0, 1, None);
                }
                2 => w.seek(),
                _ => w.kick(),
            }
            assert_eq!(consumer.wakes_sent(), before + 1, "step {step}");
            consumer.drain();
            s.poll(&mut |_| panic!());
        }
        let before = consumer.wakes_sent();
        w.kick();
        assert_eq!(consumer.wakes_sent(), before);
        producer.arm();
        let before = producer.wakes_sent();
        s.set_shown(true, Some([768, 432]));
        assert_eq!(producer.wakes_sent(), before + 1);
        assert!(w.shown());
        assert_eq!(
            (w.shown_size(), s.shown_size()),
            (Some([768, 432]), Some([768, 432]))
        );
        producer.arm();
        s.set_shown(true, Some([768, 432]));
        assert_eq!(producer.wakes_sent(), before + 1, "nothing changed");
        s.set_shown(true, Some([1024, 576]));
        assert_eq!(
            (producer.wakes_sent(), w.shown_size()),
            (before + 2, Some([1024, 576]))
        );
        producer.arm();
        s.grant(plain(l.bytes()));
        assert_eq!(producer.wakes_sent(), before + 3);
    }

    #[test]
    fn a_resting_producer_surrenders_its_memory() {
        let l = layout(4, 4);
        let (mut w, mut s) = started(l);
        let taken = w.take().expect("a memory");
        w.put_back(taken);
        assert!(w.has_memory());
        w.surrender();
        assert!(!w.has_memory());
        assert!(s.has_mail());
        let mut released = 0;
        assert_eq!(
            s.poll(&mut |m| released += usize::from(m.len() == l.bytes())),
            None
        );
        assert_eq!(
            released, MEMORIES,
            "every memory is back with the consumer, to release"
        );
        s.grant(plain(l.bytes()));
        assert!(w.take().is_some());
    }

    #[test]
    fn a_stream_put_to_rest_gives_everything_back_and_starts_whole_when_shown() {
        let l = layout(4, 4);
        let (mut w, mut s) = started(l);
        s.set_shown(true, None);
        w.clock().play(0, 0);
        publish(&mut w, 0, 1, None);
        publish(&mut w, 40 * MS, 2, Some([0, 0, 1, 1]));
        s.poll(&mut |_| panic!());
        let shown = s.latch(0, &mut |_| panic!()).expect("the first frame");
        s.set_shown(false, None);
        assert!(!w.shown() && !w.resting());
        let mut released = 0;
        s.rest(&mut |_| released += 1);
        assert_eq!(released, 1, "the queued frame");
        assert!(w.resting() && s.resting());
        assert!(
            s.give_back(shown.mem).is_err(),
            "at rest nothing goes back to the producer"
        );
        w.surrender();
        s.poll(&mut |_| released += 1);
        assert_eq!(released, 2);
        assert!(w.take().is_none());
        s.set_shown(false, None);
        assert!(w.resting());
        s.set_shown(true, None);
        assert!(w.shown() && !w.resting() && !s.resting());
        s.grant(plain(l.bytes()));
        publish(&mut w, 80 * MS, 3, Some([1, 1, 1, 1]));
        s.poll(&mut |_| panic!());
        assert_eq!(
            s.latch(80 * MS as u64, &mut |_| panic!()).map(|f| f.damage),
            Some(l.full())
        );
    }

    #[test]
    fn each_side_learns_that_the_other_is_gone() {
        let (w, s) = stream(Arc::new(MediaClock::new()), Wake::parked());
        assert!(!w.consumer_gone() && !s.producer_gone());
        drop(s);
        assert!(w.consumer_gone());
        assert!(!w.shown(), "nothing shows a stream nobody holds");
        struct Counted {
            _alive: Arc<()>,
        }
        impl FrameMemory for Counted {
            fn bytes_mut(&mut self) -> &mut [u8] {
                &mut []
            }
            fn len(&self) -> usize {
                64
            }
            fn into_any(self: Box<Self>) -> Box<dyn Any + Send> {
                self
            }
        }
        let alive = Arc::new(());
        let l = layout(4, 4);
        let (mut w, mut s) = stream(Arc::new(MediaClock::new()), Wake::parked());
        w.configure(l);
        s.poll(&mut |_| panic!());
        for _ in 0..MEMORIES {
            s.grant(Box::new(Counted {
                _alive: alive.clone(),
            }));
        }
        let first = w.take().expect("a memory");
        w.publish(first, 0, None);
        s.poll(&mut |_| panic!());
        let second = w.take().expect("a memory");
        w.publish(second, 40 * MS, None);
        assert_eq!(Arc::strong_count(&alive), 1 + MEMORIES);
        drop(s);
        assert_eq!(
            Arc::strong_count(&alive),
            2,
            "the queued frame and the one in the ring went with the consumer"
        );
        let third = w.take().expect("the one at home");
        w.publish(third, 80 * MS, None);
        assert_eq!(
            Arc::strong_count(&alive),
            1,
            "a frame published to nobody is let go"
        );
        w.surrender();
        assert!(!w.has_memory());
        let (w, mut s) = stream(Arc::new(MediaClock::new()), Wake::parked());
        assert!(!s.has_mail());
        drop(w);
        assert!(s.producer_gone());
        assert!(s.has_mail());
        s.poll(&mut |_| panic!());
        assert!(!s.has_mail());
    }

    #[test]
    fn two_threads_exchange_frames_in_order_and_lose_no_memory() {
        const FRAMES: i64 = 20_000;
        let l = layout(4, 2);
        let (mut w, mut s) = started(l);
        w.clock().play(0, 0);
        let producer = std::thread::spawn(move || {
            let mut next = 0i64;
            while next < FRAMES {
                match w.take() {
                    Some(mut mem) => {
                        mem.bytes_mut().fill((next % 251) as u8);
                        w.publish(mem, next * MS, Some([0, 0, 1, 1]));
                        next += 1;
                    }
                    None => std::thread::yield_now(),
                }
            }
            w
        });
        let mut last = -1i64;
        let mut t = 0u64;
        let mut seen = 0u64;
        while last < (FRAMES - 1) * MS {
            s.poll(&mut |_| panic!("no memory is ever released"));
            if let Some(mut f) = s.latch(t, &mut |_| panic!()) {
                assert!(f.pts > last, "in order: {} after {last}", f.pts);
                assert!(f.pts <= t as i64 + DUE_SLACK_NS, "never ahead of the clock");
                assert_eq!(
                    i64::from(f.mem.bytes_mut()[0]),
                    (f.pts / MS) % 251,
                    "the frame's own pixels"
                );
                last = f.pts;
                seen += 1;
                s.give_back(f.mem).ok().expect("fits");
            }
            t += MS as u64 / 3;
        }
        let mut w = producer.join().expect("the producer");
        let stats = s.stats();
        assert_eq!(stats.published, FRAMES as u64);
        assert_eq!(stats.latched, seen);
        assert_eq!(stats.latched + stats.late, FRAMES as u64);
        let mut home = 0;
        while w.take().is_some() {
            home += 1;
        }
        assert_eq!(home, MEMORIES, "every memory is back with the producer");
    }
}
