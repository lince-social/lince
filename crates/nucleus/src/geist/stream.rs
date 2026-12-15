//! A clocked sample is separate from its storage. Only a small description
//! crosses the control channel. Producers own storage until every reader retires.
pub mod replies;
use super::Fields;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    ops::Range,
    sync::{Arc, Weak},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Pixel { Rgba8, Bgra8, Rgb8, Luma8 }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Sample { F32Le, I16Le }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Format {
    Image { width: u32, height: u32, stride: u32, pixels: Pixel, colour: String, turns: u8 },
    Audio { rate: u32, channels: u8, frames: u32, sample: Sample },
    Clip {
        codec: String,
        bytes: u32,
        #[serde(with = "super::graph::counter")]
        #[schemars(with = "String")]
        duration_ns: u64,
    },
}
impl Format {
    pub fn layout(&self) -> Result<usize, String> {
        let bytes = match self {
            Self::Image { width, height, stride, pixels, colour, turns }
                if (1..=16384).contains(width) && (1..=16384).contains(height)
                    && *turns <= 3 && !colour.is_empty() && colour.len() <= 64 => {
                let pixel = match pixels {
                    Pixel::Luma8 => 1, Pixel::Rgb8 => 3, Pixel::Rgba8 | Pixel::Bgra8 => 4
                };
                if *stride < *width * pixel { return Err("Row is smaller than the image".into()); }
                u64::from(*height) * u64::from(*stride)
            }
            Self::Audio { rate, channels, frames, sample }
                if (1..=384000).contains(rate) && (1..=32).contains(channels) && *frames > 0 =>
                u64::from(*frames) * u64::from(*channels) * if *sample == Sample::F32Le { 4 } else { 2 },
            Self::Clip { codec, bytes, duration_ns }
                if !codec.is_empty() && codec.len() <= 128 && *duration_ns > 0 => u64::from(*bytes),
            _ => return Err("Invalid media layout".into()),
        };
        if !(1..=256 << 20).contains(&bytes) { return Err("Invalid decoded media size".into()); }
        Ok(bytes as usize)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub stream: String,
    #[serde(with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub generation: u64,
    #[serde(with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub sequence: u64,
    pub token: String,
    pub format: Format,
    pub interval: Interval,
    #[serde(with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub calibration: u64,
}
impl Reference {
    pub fn validate(&self) -> Result<(), String> {
        self.format.layout()?;
        self.interval.validate()?;
        if self.generation == 0 || [&self.stream, &self.token].iter().any(|s|
            s.is_empty() || s.len() > 256 || s.contains(char::is_control)) {
            return Err("Invalid media reference".into());
        }
        Ok(())
    }
}

/// All endpoints must have been converted into this clock before joining.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Interval {
    #[serde(with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub epoch: u64,
    #[serde(with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub start_ns: u64,
    #[serde(with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub end_ns: u64,
    #[serde(default, with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub uncertainty_ns: u64,
}
impl Interval {
    pub fn validate(self) -> Result<(), String> {
        if self.start_ns > self.end_ns || self.end_ns.checked_add(self.uncertainty_ns).is_none() {
            return Err("Invalid capture interval".into());
        }
        Ok(())
    }
    pub fn current(self, epoch: u64, now: u64, age: u64, span: u64, whole: bool) -> bool {
        let at = if whole { self.start_ns } else { self.end_ns };
        self.epoch == epoch && self.validate().is_ok() && self.end_ns - self.start_ns <= span
            && self.end_ns + self.uncertainty_ns <= now
            && now.checked_sub(at).and_then(|v| v.checked_add(self.uncertainty_ns))
                .is_some_and(|v| v <= age)
    }
    pub fn aligned(self, other: Self, skew: u64) -> bool {
        self.validate().is_ok() && other.validate().is_ok() && self.epoch == other.epoch
            && self.end_ns.abs_diff(other.end_ns)
            .checked_add(self.uncertainty_ns)
            .and_then(|x| x.checked_add(other.uncertainty_ns)).is_some_and(|v| v <= skew)
    }
}

/// floor(index * numerator / denominator). Always start at the epoch to
/// avoid a fractional frame's accumulated drift.
pub fn boundary(index: u64, numerator: u64, denominator: u64) -> Option<u64> {
    if numerator == 0 { return None; }
    u64::try_from((u128::from(index) * u128::from(numerator))
        .checked_div(u128::from(denominator))?).ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Delivery { Value, Event, Window, Stream }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Overflow { Latest, Gap, Stop }

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Capacity {
    pub items: u32,
    #[serde(with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub bytes: u64,
    pub overflow: Overflow,
}
impl Capacity {
    pub fn validate(&self, delivery: Delivery) -> Result<(), String> {
        if !(1..=65_536).contains(&self.items) || !(1..=1 << 30).contains(&self.bytes)
            || (delivery == Delivery::Event && self.overflow != Overflow::Stop) {
            return Err("Events require reserved delivery, and queues need finite limits".into());
        }
        Ok(())
    }
}

#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct Counts {
    #[serde(with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub published: u64,
    #[serde(with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub skipped: u64,
    #[serde(with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub gaps: u64,
    #[serde(with = "super::graph::counter")]
    #[schemars(with = "String")]
    pub peak_bytes: u64,
    pub peak_depth: u32,
}

/// Video cadence in frames per second. Derive both clocks from the same index.
/// In particular, never round a video timestamp before finding its audio sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Cadence {
    pub numerator: u32,
    pub denominator: u32,
}

impl Cadence {
    pub fn span(self, index: u64, rate: u32) -> Option<Range<u64>> {
        let units = u64::from(self.denominator) * u64::from(rate);
        let divisor = u64::from(self.numerator);
        let start = boundary(index, units, divisor)?;
        let end = boundary(index.checked_add(1)?, units, divisor)?;
        (end > start).then_some(start..end)
    }

    pub fn interval(self, epoch: u64, index: u64, origin: u64) -> Option<Interval> {
        let times = self.span(index, 1_000_000_000)?;
        Some(Interval {
            epoch,
            start_ns: origin.checked_add(times.start)?,
            end_ns: origin.checked_add(times.end)?,
            uncertainty_ns: 0,
        })
    }
}

/// A calibrated relation between two monotonic clocks. Convert both boundaries
/// outward and round up the uncertainty instead of truncating away a late sample.
#[derive(Clone, Copy, Debug)]
pub struct ClockMap {
    pub source_epoch: u64,
    pub destination_epoch: u64,
    pub source_origin_ns: u64,
    pub destination_origin_ns: u64,
    pub numerator: u32,
    pub denominator: u32,
    pub error_ns: u64,
}

impl ClockMap {
    pub fn convert(self, time: Interval) -> Option<Interval> {
        if time.epoch != self.source_epoch || self.numerator == 0 || self.denominator == 0 {
            return None;
        }
        time.validate().ok()?;
        let num = i128::from(self.numerator);
        let den = i128::from(self.denominator);
        let convert = |ns: u64, upper: bool| {
            let v = (i128::from(ns) - i128::from(self.source_origin_ns)) * num;
            let rounded = if upper { -(-v).div_euclid(den) } else { v.div_euclid(den) };
            u64::try_from(i128::from(self.destination_origin_ns) + rounded).ok()
        };
        let error = (u128::from(time.uncertainty_ns) * u128::from(self.numerator))
            .div_ceil(u128::from(self.denominator));
        let mapped = Interval {
            epoch: self.destination_epoch,
            start_ns: convert(time.start_ns, false)?,
            end_ns: convert(time.end_ns, true)?,
            uncertainty_ns: self.error_ns.checked_add(u64::try_from(error).ok()?)?,
        };
        mapped.validate().ok()?;
        Some(mapped)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowState {
    Pending,
    Ready,
    Gap,
    Expired,
}

/// Coverage of an ordered, half-open sample range. Keep an incomplete reduction
/// unavailable until every required block has arrived. A gap is terminal.
#[derive(Debug)]
pub struct Window {
    remaining: Range<u64>,
    deadline: u64,
    state: WindowState,
}

impl Window {
    pub fn new(required: Range<u64>, deadline: u64) -> Option<Self> {
        (!required.is_empty() && deadline != 0).then_some(Self {
            remaining: required,
            deadline,
            state: WindowState::Pending,
        })
    }

    pub fn state(&mut self, now: u64) -> WindowState {
        if now >= self.deadline && self.state != WindowState::Gap {
            self.state = WindowState::Expired;
        }
        self.state
    }

    pub fn gap(&mut self) {
        self.state = WindowState::Gap;
    }

    pub fn arrive(&mut self, samples: Range<u64>, now: u64) -> WindowState {
        if self.state(now) != WindowState::Pending {
            return self.state;
        }
        if samples.is_empty() || samples.start != self.remaining.start || samples.end > self.remaining.end {
            self.gap();
        } else {
            self.remaining.start = samples.end;
            if self.remaining.is_empty() {
                self.state = WindowState::Ready;
            }
        }
        self.state
    }
}

struct Storage(Vec<u8>);

/// Owned by the reader and every clone of one queued or checked-out sample.
/// A reader cannot evade its quota by taking a frame before its fence retires.
struct Permit {
    access: Weak<()>,
}

#[derive(Clone)]
pub struct Lease {
    data: Arc<Storage>,
    reference: Arc<Reference>,
    permit: Arc<Permit>,
}

impl Lease {
    pub fn description(&self) -> &Reference {
        &self.reference
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        (self.permit.access.strong_count() != 0).then_some(self.data.0.as_slice())
    }

    /// A returned descriptor is a correlation value. It cannot be used to look
    /// up storage without the original host-issued lease for this consumer.
    pub fn resolve(&self, requested: &Reference, epoch: u64, now: u64, deadline: u64) -> Option<&[u8]> {
        if now >= deadline || requested != self.description()
            || !requested.interval.current(epoch, now, u64::MAX, u64::MAX, true)
        {
            return None;
        }
        self.bytes()
    }

    pub fn shares_storage(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.data, &other.data)
    }
}

struct Pending {
    gap_before: bool,
    lease: Lease,
}

struct Reader {
    pending: VecDeque<Pending>,
    permits: Vec<Arc<Permit>>,
    overflow: Overflow,
    counts: Counts,
    // Dropping this key revokes new accesses, even on outstanding clones.
    _access: Arc<()>,
    gap: bool,
    stopped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Receive {
    Empty,
    Gap,
    End,
    Revoked,
}

/// A pool serves one producer, layout, activation and calibration. All payload
/// allocation and admission precede publication. No overruns grow the pool.
pub struct Pool {
    stream: String,
    format: Format,
    generation: u64,
    calibration: u64,
    sequence: u64,
    previous: Option<Interval>,
    storage: Vec<Arc<Storage>>,
    retiring: Vec<Weak<Storage>>,
    readers: Fields<Reader>,
    retired: Vec<Arc<Permit>>,
    closed: bool,
}

impl Pool {
    pub fn new(
        stream: String,
        format: Format,
        generation: u64,
        calibration: u64,
        slots: usize,
        budget: usize,
    ) -> Result<Self, String> {
        let size = format.layout()?;
        if stream.is_empty() || stream.len() > 256 || stream.contains(char::is_control)
            || generation == 0 || !(2..=1024).contains(&slots)
            || size.checked_mul(slots).is_none_or(|n| n > budget.min(1 << 30))
        {
            return Err("Media pool exceeds the admitted budget".into());
        }
        let storage = (0..slots).map(|_| Arc::new(Storage(vec![0; size]))).collect();
        Ok(Self {
            stream, format, generation, calibration, sequence: 0, previous: None,
            storage, retiring: Vec::with_capacity(slots), readers: Fields::new(),
            retired: Vec::new(), closed: false,
        })
    }

    pub fn attach(&mut self, consumer: String, quota: Capacity) -> Result<(), String> {
        quota.validate(Delivery::Stream)?;
        let size = self.format.layout()? as u64;
        let mut limit = u64::from(quota.items).min(quota.bytes / size) as usize;
        if quota.overflow == Overflow::Latest {
            limit = limit.min(2); // one active and one replaceable preview
        }
        self.retired.retain(|p| Arc::strong_count(p) > 1);
        let reserved = self.readers.values().map(|r| r.permits.len()).sum::<usize>() + self.retired.len();
        if self.closed || consumer.is_empty() || consumer.len() > 256 || consumer.contains(char::is_control)
            || self.readers.contains_key(&consumer) || self.readers.len() >= 256
            || limit == 0 || limit >= self.storage.len() || reserved + limit > self.storage.len()
        {
            return Err("Unavailable stream or consumer capacity".into());
        }
        let access = Arc::new(());
        let permits = (0..limit).map(|_| Arc::new(Permit { access: Arc::downgrade(&access) })).collect();
        self.readers.insert(consumer, Reader {
            pending: VecDeque::with_capacity(limit),
            permits,
            overflow: quota.overflow,
            counts: Counts::default(),
            _access: access,
            gap: false,
            stopped: false,
        });
        Ok(())
    }

    pub fn detach(&mut self, name: &str) -> Option<Counts> {
        let mut reader = self.readers.remove(name)?;
        reader.pending.clear();
        self.retired.retain(|p| Arc::strong_count(p) > 1);
        self.retired.extend(reader.permits.into_iter().filter(|p| Arc::strong_count(p) > 1));
        Some(reader.counts)
    }

    pub fn in_use(&self) -> usize {
        self.storage.iter().filter(|slot| Arc::strong_count(slot) > 1).count()
            + self.retiring.iter().filter(|slot| slot.strong_count() > 0).count()
    }

    pub fn counts(&self, name: &str) -> Option<Counts> {
        self.readers.get(name).map(|r| r.counts)
    }

    pub fn held(&self, name: &str) -> Option<usize> {
        self.readers.get(name).map(Reader::held)
    }

    pub fn demanded(&self) -> bool {
        !self.closed && self.readers.values().any(|r| !r.stopped)
    }

    pub fn end(&mut self) {
        self.closed = true;
    }

    pub fn revoke(&mut self) {
        self.closed = true;
        self.readers.clear();
        self.retired.clear();
        // Hold only weak counters after revocation. Buffers are freed with
        // the last outstanding access even if the retired pool stays alive.
        for slot in self.storage.drain(..) {
            if Arc::strong_count(&slot) > 1 {
                self.retiring.push(Arc::downgrade(&slot));
            }
        }
    }

    pub fn gap(&mut self) {
        if !self.closed {
            for reader in self.readers.values_mut().filter(|r| !r.stopped) {
                reader.missed();
            }
        }
    }

    pub fn publish(
        &mut self,
        interval: Interval,
        fill: impl FnOnce(&mut [u8]) -> Result<(), String>,
    ) -> Result<u64, String> {
        interval.validate()?;
        if !self.demanded() {
            return Err("No current media subscriber".into());
        }
        if self.previous.is_some_and(|old| old.epoch != interval.epoch || old.end_ns > interval.end_ns) {
            return Err("Out-of-order media or changed clock epoch".into());
        }
        let serial = self.sequence.checked_add(1).ok_or("Stream exhausted")?;
        let size = self.storage[0].0.len() as u64;
        if self.in_use() == self.storage.len() {
            // Only unconsumed previews are replaceable. Never drop a queued
            // ordered block or reuse a slot still held by a GPU fence.
            for reader in self.readers.values_mut() {
                reader.replace_preview();
            }
        }
        let Some(slot) = self.storage.iter_mut().find(|s| Arc::strong_count(s) == 1) else {
            self.gap();
            return Err("All stream buffers are leased".into());
        };
        let pixels = &mut Arc::get_mut(slot).ok_or("Outstanding media lease")?.0;
        if let Err(error) = fill(pixels) {
            self.gap();
            return Err(error);
        }
        self.sequence = serial;
        self.previous = Some(interval);
        for reader in self.readers.values_mut().filter(|r| !r.stopped) {
            reader.replace_preview();
            let Some(permit) = reader.permits.iter().find(|p| Arc::strong_count(p) == 1) else {
                reader.missed();
                continue;
            };
            let lease = Lease {
                data: slot.clone(),
                permit: permit.clone(),
                reference: Arc::new(Reference {
                    stream: self.stream.clone(),
                    generation: self.generation,
                    sequence: serial,
                    token: crate::new_uid("lease"),
                    format: self.format.clone(),
                    interval,
                    calibration: self.calibration,
                }),
            };
            reader.pending.push_back(Pending {
                lease,
                gap_before: std::mem::take(&mut reader.gap),
            });
            reader.counts.published = reader.counts.published.saturating_add(1);
            let depth = reader.held() as u32;
            reader.counts.peak_bytes = reader.counts.peak_bytes.max(u64::from(depth) * size);
            reader.counts.peak_depth = reader.counts.peak_depth.max(depth);
        }
        Ok(serial)
    }

    pub fn take(&mut self, name: &str) -> Result<Lease, Receive> {
        let reader = self.readers.get_mut(name).ok_or(Receive::Revoked)?;
        if reader.overflow == Overflow::Latest && reader.held() > reader.pending.len() {
            return Err(if self.closed && reader.pending.is_empty() { Receive::End } else { Receive::Empty });
        }
        if let Some(pending) = reader.pending.front_mut() {
            if std::mem::take(&mut pending.gap_before) {
                return Err(Receive::Gap);
            }
            if let Some(frame) = reader.pending.pop_front() {
                return Ok(frame.lease);
            }
        }
        if std::mem::take(&mut reader.gap) {
            return Err(Receive::Gap);
        }
        Err(if self.closed || reader.stopped { Receive::End } else { Receive::Empty })
    }
}

impl Reader {
    fn held(&self) -> usize {
        self.permits.iter().filter(|p| Arc::strong_count(p) > 1).count()
    }

    fn replace_preview(&mut self) {
        if self.overflow == Overflow::Latest && self.pending.pop_front().is_some() {
            self.counts.skipped = self.counts.skipped.saturating_add(1);
        }
    }

    fn missed(&mut self) {
        if self.overflow == Overflow::Latest {
            self.counts.skipped = self.counts.skipped.saturating_add(1);
        } else {
            // Deliver the accepted prefix first, the gap next and any later
            // blocks last. Coalesce successive lost blocks into one boundary.
            self.counts.gaps = self.counts.gaps.saturating_add(1);
            self.gap = true;
            self.stopped = self.overflow == Overflow::Stop;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video() -> Pool {
        Pool::new("image".into(), Format::Image {
            width: 2, height: 1, stride: 8, pixels: Pixel::Rgba8, colour: "sRGB".into(), turns: 0,
        }, 3, 9, 3, 24).unwrap()
    }

    fn time(n: u64) -> Interval {
        Interval { epoch: 4, start_ns: n, end_ns: n + 1, uncertainty_ns: 0 }
    }

    fn quota(items: u32, overflow: Overflow) -> Capacity {
        Capacity { items, bytes: 8 * u64::from(items), overflow }
    }

    #[test]
    fn slow_preview_cannot_pin_the_ordered_reserve() {
        let mut pool = video();
        pool.attach("display".into(), quota(2, Overflow::Latest)).unwrap();
        pool.attach("pulse".into(), quota(1, Overflow::Stop)).unwrap();
        pool.publish(time(0), |data| { data.fill(7); Ok(()) }).unwrap();
        let preview = pool.take("display").unwrap();
        let pulse = pool.take("pulse").unwrap();
        assert!(preview.shares_storage(&pulse));
        assert_ne!(pulse.description().token, preview.description().token);
        assert!(preview.resolve(pulse.description(), 4, 1, 2).is_none());
        let fence = preview.clone();
        drop(preview);
        drop(pulse);
        for k in 1..600 {
            pool.publish(time(k), |bytes| { bytes.fill(k as u8); Ok(()) }).unwrap();
            assert_eq!(pool.take("pulse").unwrap().description().sequence, k + 1);
            assert!(matches!(pool.take("display"), Err(Receive::Empty)));
            assert_eq!(pool.held("display"), Some(2));
        }
        assert_eq!(fence.bytes(), Some([7; 8].as_slice()));
        drop(fence);
        let final_image = pool.take("display").unwrap();
        assert_eq!(final_image.description().sequence, 600);
        let counts = pool.detach("display").unwrap();
        assert_eq!((counts.skipped, counts.peak_depth, counts.peak_bytes), (598, 2, 16));
        assert!(final_image.bytes().is_none());
        assert!(pool.attach("display".into(), quota(2, Overflow::Latest)).is_err());
        drop(final_image);
        pool.attach("display".into(), quota(2, Overflow::Latest)).unwrap();
        assert_eq!(pool.counts("pulse").unwrap().gaps, 0);
        assert_eq!(pool.in_use(), 0);
    }

    #[test]
    fn gap_and_stop_preserve_the_accepted_prefix_and_charge_clones() {
        for policy in [Overflow::Gap, Overflow::Stop] {
            let mut pool = video();
            pool.attach("ordered".into(), quota(2, policy)).unwrap();
            pool.publish(time(0), |_| Ok(())).unwrap();
            let outstanding = pool.take("ordered").unwrap();
            pool.publish(time(1), |_| Ok(())).unwrap();
            pool.publish(time(2), |_| Ok(())).unwrap();
            drop(outstanding);
            if policy == Overflow::Gap {
                pool.publish(time(3), |_| Ok(())).unwrap();
            }
            assert_eq!(pool.take("ordered").unwrap().description().sequence, 2);
            assert!(matches!(pool.take("ordered"), Err(Receive::Gap)));
            if policy == Overflow::Gap {
                assert_eq!(pool.take("ordered").unwrap().description().sequence, 4);
            }
            pool.end();
            assert!(matches!(pool.take("ordered"), Err(Receive::End)));
            pool.revoke();
            assert!(matches!(pool.take("ordered"), Err(Receive::Revoked)));
            assert!(!pool.demanded());
        }
    }

    #[test]
    fn fractional_clocks_and_uncertain_windows_use_integer_bounds() {
        let cadence = Cadence { numerator: 60_000, denominator: 1001 };
        assert_eq!(cadence.span(0, 48_000), Some(0..800));
        assert_eq!(cadence.span(1, 48_000), Some(800..1601));
        assert_eq!(cadence.span(59_999, 48_000).unwrap().end, 48_048_000);
        assert_eq!(cadence.interval(8, 59_999, 0).unwrap().end_ns, 1_001_000_000_000);
        assert!(cadence.span(u64::MAX, 48_000).is_none());
        let mapping = ClockMap {
            source_epoch: 4, destination_epoch: 8, source_origin_ns: 100,
            destination_origin_ns: 200, numerator: 3, denominator: 2, error_ns: 3,
        };
        let mapped = mapping.convert(time(99)).unwrap();
        assert_eq!((mapped.start_ns, mapped.end_ns), (198, 200));
        assert!(!mapped.current(8, 202, 5, 2, true));
        assert!(mapped.current(8, 203, 8, 2, true));
        assert!(!mapped.current(8, 203, 7, 2, true));
        assert!(mapped.current(8, 203, 6, 2, false));
        assert!(!mapped.aligned(mapped, 5));
        assert!(mapped.aligned(mapped, 6));
        assert!(!time(199).aligned(mapped, 10));
        let mut audio = Window::new(800..1601, 500).unwrap();
        assert_eq!(audio.arrive(800..1000, 300), WindowState::Pending);
        assert_eq!(audio.arrive(1001..1601, 301), WindowState::Gap);
        assert_eq!(audio.arrive(1000..1601, 302), WindowState::Gap);
        let mut audio = Window::new(0..800, 500).unwrap();
        assert_eq!(audio.arrive(0..800, 499), WindowState::Ready);
        assert_eq!(audio.state(500), WindowState::Expired);
    }

    #[test]
    fn counters_are_canonical_and_tickets_expire_without_escaping_their_owner() {
        let mut pool = video();
        pool.attach("viewer".into(), quota(1, Overflow::Latest)).unwrap();
        pool.publish(time(0), |_| Ok(())).unwrap();
        let lease = pool.take("viewer").unwrap();
        let reference = lease.description();
        assert!(lease.resolve(reference, 4, 1, 2).is_some());
        assert!(lease.resolve(reference, 4, 2, 2).is_none());
        assert!(lease.resolve(reference, 5, 1, 2).is_none());
        let mut value = serde_json::to_value(reference).unwrap();
        assert_eq!(value["generation"], "3");
        assert_eq!(value["interval"]["end_ns"], "1");
        value["sequence"] = serde_json::json!("01");
        assert!(serde_json::from_value::<Reference>(value).is_err());
        pool.revoke();
        assert!(lease.bytes().is_none());
        assert_eq!(pool.in_use(), 1);
        drop(lease);
        assert_eq!(pool.in_use(), 0);
    }
}
