use crate::rows::NodeIdx;
use lince_wire::slots;
use rustc_hash::FxHashMap;
use std::sync::{Arc, Mutex, mpsc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImageKey(pub u64);

pub const PENDING: u32 = crate::theme::colour(crate::theme::slot::SURFACE);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ImageFit {
    #[default]
    Contain,
    Fill,
}

#[derive(Clone, Debug)]
pub struct Decoded {
    pub natural: [u32; 2],
    pub size: [u32; 2],
    pub pixels: Arc<[u8]>,
    pub average: u32,
}

pub const THUMB_LIVE_SCALE: f32 = 0.45;
pub const THUMB_MAX_SIDE: u32 = 128;

pub const DOWN_AFTER_NS: u64 = 5_000_000_000;
const MASK_SAMPLES: u32 = 4;
const MASK_RASTER_LIMIT: u32 = 128;

pub fn thumb_size(natural: [u32; 2], target: [u32; 2]) -> [u32; 2] {
    let (nw, nh) = (natural[0].max(1) as f64, natural[1].max(1) as f64);
    let k = (target[0].max(1) as f64 / nw)
        .min(target[1].max(1) as f64 / nh)
        .min(1.0)
        .min(THUMB_MAX_SIDE as f64 / nw.max(nh));
    [
        ((nw * k).round() as u32).max(1),
        ((nh * k).round() as u32).max(1),
    ]
}

pub fn decode(bytes: &[u8], target: [u32; 2]) -> Result<Decoded, Arc<str>> {
    decode_as(bytes, target, false)
}

pub fn decode_thumb(bytes: &[u8], target: [u32; 2]) -> Result<Decoded, Arc<str>> {
    decode_as(bytes, target, true)
}

pub fn thumb_from(live: &Decoded, target: [u32; 2]) -> Option<Decoded> {
    let size = thumb_size(live.natural, target);
    if size[0] > live.size[0] || size[1] > live.size[1] {
        return None;
    }
    let pixels: Arc<[u8]> = if size == live.size {
        live.pixels.clone()
    } else {
        let img = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
            live.size[0],
            live.size[1],
            &live.pixels[..],
        )?;
        Arc::from(
            image::imageops::resize(
                &img,
                size[0],
                size[1],
                image::imageops::FilterType::Triangle,
            )
            .into_raw(),
        )
    };
    Some(Decoded {
        natural: live.natural,
        size,
        pixels,
        average: live.average,
    })
}

fn decode_as(bytes: &[u8], target: [u32; 2], thumb: bool) -> Result<Decoded, Arc<str>> {
    let (img, natural) = match decode_jpeg_scaled(bytes, target, thumb) {
        Some(scaled) => scaled,
        None => {
            use image::ImageDecoder;
            let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|e| Arc::<str>::from(e.to_string()))?;
            let mut dec = reader
                .into_decoder()
                .map_err(|e| Arc::<str>::from(format!("not a picture Lince reads: {e}")))?;
            let orientation = dec
                .orientation()
                .unwrap_or(image::metadata::Orientation::NoTransforms);
            let mut img = image::DynamicImage::from_decoder(dec)
                .map_err(|e| Arc::<str>::from(e.to_string()))?;
            img.apply_orientation(orientation);
            let natural = [img.width().max(1), img.height().max(1)];
            (img, natural)
        }
    };
    let size = if thumb {
        thumb_size(natural, target)
    } else {
        fit_size(natural, target)
    };
    let rgba = if size == [img.width(), img.height()] {
        img.into_rgba8()
    } else {
        img.resize_exact(size[0], size[1], image::imageops::FilterType::Triangle)
            .into_rgba8()
    };
    let mut px = rgba.into_raw();
    let mut sum = [0u64; 4];
    for p in px.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
        for (s, v) in sum.iter_mut().zip(p.iter()) {
            *s += *v as u64;
        }
    }
    let n = (px.len() / 4).max(1) as u64;
    let average = (sum[0] / n) as u32
        | ((sum[1] / n) as u32) << 8
        | ((sum[2] / n) as u32) << 16
        | ((sum[3] / n) as u32) << 24;
    Ok(Decoded {
        natural,
        size,
        pixels: Arc::from(px),
        average,
    })
}

fn decode_jpeg_scaled(
    bytes: &[u8],
    target: [u32; 2],
    thumb: bool,
) -> Option<(image::DynamicImage, [u32; 2])> {
    use image::metadata::Orientation;
    if !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return None;
    }
    let mut dec = jpeg_decoder::Decoder::new(std::io::Cursor::new(bytes));
    dec.read_info().ok()?;
    let info = dec.info()?;
    let orientation = dec
        .exif_data()
        .and_then(Orientation::from_exif_chunk)
        .unwrap_or(Orientation::NoTransforms);
    let swap = matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let (w, h) = (u32::from(info.width).max(1), u32::from(info.height).max(1));
    let natural = if swap { [h, w] } else { [w, h] };
    let size = if thumb {
        thumb_size(natural, target)
    } else {
        fit_size(natural, target)
    };
    if size[0].saturating_mul(2) > natural[0] || size[1].saturating_mul(2) > natural[1] {
        return None;
    }
    let want = if swap { [size[1], size[0]] } else { size };
    let (sw, sh) = dec
        .scale(
            want[0].min(u32::from(u16::MAX)) as u16,
            want[1].min(u32::from(u16::MAX)) as u16,
        )
        .ok()?;
    let pixels = dec.decode().ok()?;
    let mut img = match dec.info()?.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => image::DynamicImage::ImageRgb8(
            image::RgbImage::from_raw(u32::from(sw), u32::from(sh), pixels)?,
        ),
        jpeg_decoder::PixelFormat::L8 => image::DynamicImage::ImageLuma8(
            image::GrayImage::from_raw(u32::from(sw), u32::from(sh), pixels)?,
        ),
        jpeg_decoder::PixelFormat::L16 | jpeg_decoder::PixelFormat::CMYK32 => return None,
    };
    img.apply_orientation(orientation);
    Some((img, natural))
}

pub fn fit_size(natural: [u32; 2], target: [u32; 2]) -> [u32; 2] {
    let (nw, nh) = (natural[0].max(1) as f64, natural[1].max(1) as f64);
    let long_target = (target[0].max(target[1]).max(1) as f64).min(slots::MAX_IMAGE_SIDE as f64);
    let long_natural = nw.max(nh);
    let long = (long_target.ceil() as u32)
        .next_power_of_two()
        .min(long_natural as u32)
        .min(slots::MAX_IMAGE_SIDE) as f64;
    let k = long / long_natural;
    [
        ((nw * k).round() as u32).max(1),
        ((nh * k).round() as u32).max(1),
    ]
}

#[derive(Debug, Default)]
pub struct Entry {
    pub bytes: Option<Arc<[u8]>>,
    pub canvas: bool,
    pub natural: Option<[u32; 2]>,
    pub average: u32,
    pub slot: Option<u32>,
    pub sent: Option<[u32; 2]>,
    pub smaller_since: Option<u64>,
    pub want: [u32; 2],
    pub pending: Option<[u32; 2]>,
    pub users: u32,
    pub error: Option<Arc<str>>,
    pub refused: Option<[u32; 2]>,
    pub source: Option<Arc<str>>,
    pub fetch: Option<crate::bus::FetchId>,
    pub max_bytes: u64,
    pub thumb: Option<(u32, [u32; 2])>,
    pub thumb_want: [u32; 2],
    pub thumb_pending: Option<[u32; 2]>,
    pub thumb_users: u32,
    pub thumb_ready: Option<Decoded>,
}

#[derive(Clone, Copy, Debug)]
pub struct ImageNode {
    pub key: ImageKey,
    pub fit: ImageFit,
    pub tint: Option<u32>,
}

struct Job {
    key: ImageKey,
    bytes: Arc<[u8]>,
    target: [u32; 2],
    thumb: bool,
    also: Option<[u32; 2]>,
}

pub(crate) struct Done {
    pub key: ImageKey,
    pub target: [u32; 2],
    pub thumb: bool,
    pub result: Result<Decoded, Arc<str>>,
    pub also: Option<Decoded>,
}

impl Job {
    fn run(&self) -> Done {
        let result = decode_as(&self.bytes, self.target, self.thumb);
        let also = self
            .also
            .and_then(|t| result.as_ref().ok().and_then(|d| thumb_from(d, t)));
        Done {
            key: self.key,
            target: self.target,
            thumb: self.thumb,
            result,
            also,
        }
    }
}

enum Decoder {
    Inline { done: Vec<Done> },
    Workers {
        jobs: mpsc::Sender<Job>,
        done: Vec<lince_wire::Receiver<Done>>,
    },
}

pub struct Images {
    pub entries: FxHashMap<ImageKey, Entry>,
    pub nodes: FxHashMap<NodeIdx, ImageNode>,
    pub sources: FxHashMap<Arc<str>, ImageKey>,
    pub summaries: FxHashMap<lince_wire::ItemId, (ImageKey, ImageFit)>,
    fetching: FxHashMap<crate::bus::FetchId, ImageKey>,
    pub stats: ImageStats,
    pub(crate) ask: bool,
    next: u64,
    free_slots: Vec<u32>,
    next_slot: u32,
    decoder: Decoder,
    inline_left: Vec<Done>,
    pub resident: u64,
    pub down_at: Option<u64>,
    pub budget: u64,
    sized: FxHashMap<NodeIdx, crate::reactive::Signal<Option<[u32; 2]>>>,
    errors: FxHashMap<NodeIdx, crate::reactive::Signal<Option<Arc<str>>>>,
}

impl std::fmt::Debug for Images {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Images")
            .field("entries", &self.entries.len())
            .field("nodes", &self.nodes.len())
            .field("resident", &self.resident)
            .finish_non_exhaustive()
    }
}

impl Default for Images {
    fn default() -> Self {
        Images {
            entries: FxHashMap::default(),
            nodes: FxHashMap::default(),
            sources: FxHashMap::default(),
            summaries: FxHashMap::default(),
            fetching: FxHashMap::default(),
            stats: ImageStats::default(),
            ask: false,
            next: 1,
            free_slots: Vec::new(),
            next_slot: slots::SURFACE,
            decoder: Decoder::Inline { done: Vec::new() },
            inline_left: Vec::new(),
            resident: 0,
            down_at: None,
            budget: 256 << 20,
            sized: FxHashMap::default(),
            errors: FxHashMap::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageStats {
    pub fetches: u64,
    pub landed: u64,
    pub cancelled: u64,
    pub forgotten: u64,
    pub thumbs_decoded: u64,
    pub thumbs_from_live: u64,
}

pub fn resident_bytes(size: [u32; 2]) -> u64 {
    size[0] as u64 * size[1] as u64 * 4 * 4 / 3
}

impl Images {
    pub fn add_bytes(&mut self, bytes: Arc<[u8]>) -> ImageKey {
        let key = ImageKey(self.next);
        self.next += 1;
        self.entries.insert(
            key,
            Entry {
                bytes: Some(bytes),
                ..Default::default()
            },
        );
        key
    }

    pub fn start_workers(&mut self, wake: &Arc<lince_wire::Wake>) {
        if matches!(self.decoder, Decoder::Workers { .. }) {
            return;
        }
        let (jobs, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        let mut done = Vec::new();
        for k in 0..2 {
            let (mut tx, drx) = lince_wire::mailbox::<Done>(64, Some(wake.clone()));
            let rx = rx.clone();
            let _ = std::thread::Builder::new()
                .name(format!("content-decode-{k}"))
                .spawn(move || {
                    loop {
                        let Ok(job) = crate::jobs::next_work(&rx, &mut tx) else {
                            return;
                        };
                        let Some(job) = job else { continue };
                        tx.send(job.run());
                    }
                });
            done.push(drx);
        }
        if let Decoder::Inline { done: old } =
            std::mem::replace(&mut self.decoder, Decoder::Workers { jobs, done })
        {
            self.inline_left.extend(old);
        }
    }

    pub(crate) fn request(&mut self, key: ImageKey, target: [u32; 2], also: Option<[u32; 2]>) {
        let Some(e) = self.entries.get_mut(&key) else {
            return;
        };
        let Some(bytes) = e.bytes.clone() else {
            return;
        };
        let target = match e.refused {
            Some(r) => [
                target[0].min(r[0] / 2).max(1),
                target[1].min(r[1] / 2).max(1),
            ],
            None => target,
        };
        e.pending = Some(target);
        self.decode_job(Job {
            key,
            bytes,
            target,
            thumb: false,
            also,
        });
    }

    pub(crate) fn request_thumb(&mut self, key: ImageKey, target: [u32; 2]) {
        let Some(e) = self.entries.get_mut(&key) else {
            return;
        };
        let Some(bytes) = e.bytes.clone() else {
            return;
        };
        e.thumb_pending = Some(target);
        self.stats.thumbs_decoded += 1;
        self.decode_job(Job {
            key,
            bytes,
            target,
            thumb: true,
            also: None,
        });
    }

    fn decode_job(&mut self, job: Job) {
        match &mut self.decoder {
            Decoder::Inline { done } => done.push(job.run()),
            Decoder::Workers { jobs, .. } => {
                let _ = jobs.send(job);
            }
        }
    }

    pub(crate) fn take_done(&mut self) -> Vec<Done> {
        let mut out = std::mem::take(&mut self.inline_left);
        match &mut self.decoder {
            Decoder::Inline { done } => out.append(done),
            Decoder::Workers { done, .. } => {
                for rx in done.iter_mut() {
                    while let Some(d) = rx.recv() {
                        out.push(d);
                    }
                }
            }
        }
        out
    }

    pub(crate) fn has_done(&self) -> bool {
        !self.inline_left.is_empty()
            || match &self.decoder {
                Decoder::Inline { done } => !done.is_empty(),
                Decoder::Workers { done, .. } => done.iter().any(|r| !r.is_empty()),
            }
    }

    pub(crate) fn alloc_slot(&mut self) -> u32 {
        if let Some(s) = self.free_slots.pop() {
            return s;
        }
        let s = self.next_slot;
        self.next_slot += 1;
        s
    }

    pub(crate) fn free_slot(&mut self, slot: u32) {
        if (slots::SURFACE..slots::SURFACE_END).contains(&slot) && !self.free_slots.contains(&slot)
        {
            self.free_slots.push(slot);
        }
    }
}

impl crate::world::World {
    pub fn image_from_bytes(&mut self, bytes: Arc<[u8]>) -> ImageKey {
        self.images.add_bytes(bytes)
    }

    pub fn image_canvas(&mut self, size: [u32; 2]) -> ImageKey {
        assert!(
            size.into_iter()
                .all(|n| (1..=slots::MAX_IMAGE_SIDE).contains(&n))
        );
        let key = ImageKey(self.images.next);
        self.images.next += 1;
        let slot = self.images.alloc_slot();
        self.images.entries.insert(
            key,
            Entry {
                natural: Some(size),
                slot: Some(slot),
                canvas: true,
                ..Default::default()
            },
        );
        self.images.ask = true;
        key
    }

    pub fn image_source(
        &mut self,
        parent: NodeIdx,
        l: crate::style::LayoutStyle,
        v: crate::style::Visual,
        source: &str,
        max_bytes: u64,
        fit: ImageFit,
    ) -> NodeIdx {
        let key = self.source_entry(source, max_bytes);
        self.ensure_fetch(key);
        self.image(parent, l, v, key, fit)
    }

    pub fn summary_picture(
        &mut self,
        item: lince_wire::ItemId,
        source: &str,
        max_bytes: u64,
        fit: ImageFit,
    ) {
        let key = self.source_entry(source, max_bytes);
        self.set_summary_picture(item, Some((key, fit)));
    }

    pub fn summary_picture_key(
        &mut self,
        item: lince_wire::ItemId,
        pic: Option<(ImageKey, ImageFit)>,
    ) {
        self.set_summary_picture(item, pic);
    }

    fn source_entry(&mut self, source: &str, max_bytes: u64) -> ImageKey {
        if let Some(&k) = self.images.sources.get(source) {
            return k;
        }
        let key = ImageKey(self.images.next);
        self.images.next += 1;
        let src: Arc<str> = Arc::from(source);
        self.images.entries.insert(
            key,
            Entry {
                source: Some(src.clone()),
                max_bytes,
                ..Default::default()
            },
        );
        self.images.sources.insert(src, key);
        key
    }

    pub fn retry_image(&mut self, source: &str) {
        let Some(&key) = self.images.sources.get(source) else {
            return;
        };
        let Some(entry) = self.images.entries.get_mut(&key) else {
            return;
        };
        if entry.error.take().is_some() {
            entry.bytes = None;
            self.image_error_changed(key);
            self.ensure_fetch(key);
        }
    }

    fn ensure_fetch(&mut self, key: ImageKey) {
        let Some(e) = self.images.entries.get(&key) else {
            return;
        };
        if e.bytes.is_some() || e.fetch.is_some() || e.error.is_some() {
            return;
        }
        let (Some(src), max) = (e.source.clone(), e.max_bytes) else {
            return;
        };
        let id = self.fetch(&src, max);
        if let Some(e) = self.images.entries.get_mut(&key) {
            e.fetch = Some(id);
        }
        self.images.fetching.insert(id, key);
        self.images.stats.fetches += 1;
    }

    fn set_summary_picture(&mut self, item: lince_wire::ItemId, pic: Option<(ImageKey, ImageFit)>) {
        let old = self.images.summaries.get(&item).copied();
        if old == pic {
            return;
        }
        if let Some((k, _)) = old
            && let Some(e) = self.images.entries.get_mut(&k)
        {
            e.thumb_users = e.thumb_users.saturating_sub(1);
        }
        match pic {
            Some(p) => {
                self.images.summaries.insert(item, p);
                if let Some(e) = self.images.entries.get_mut(&p.0) {
                    e.thumb_users += 1;
                }
            }
            None => {
                self.images.summaries.remove(&item);
            }
        }
        self.images.ask = true;
        self.redraw_summary(item);
    }

    fn redraw_summary(&mut self, item: lince_wire::ItemId) {
        if let Some(it) = self.items.get_mut(&item)
            && it.summary.is_some()
        {
            it.summary_dirty = true;
            self.items_dirty.insert(item);
        }
    }

    fn redraw_summaries_of(&mut self, key: ImageKey) {
        let items: Vec<lince_wire::ItemId> = self
            .images
            .summaries
            .iter()
            .filter(|(_, p)| p.0 == key)
            .map(|(i, _)| *i)
            .collect();
        for item in items {
            self.redraw_summary(item);
        }
    }

    pub(crate) fn summary_picture_gone(&mut self, item: lince_wire::ItemId) {
        self.set_summary_picture(item, None);
    }

    pub fn image(
        &mut self,
        parent: NodeIdx,
        l: crate::style::LayoutStyle,
        v: crate::style::Visual,
        key: ImageKey,
        fit: ImageFit,
    ) -> NodeIdx {
        use crate::style::Sizing;
        let fills = l.size == [Sizing::Fill(1.0), Sizing::Fill(1.0)]
            && self.rows.parent[parent as usize] == crate::rows::NIL;
        let n = self.owner_node(parent, crate::rows::NodeKind::Box, l, v);
        let item = self.rows.item[n as usize];
        if fills && !self.images.summaries.contains_key(&item) && self.items.contains_key(&item) {
            self.set_summary_picture(item, Some((key, fit)));
        }
        self.images.nodes.insert(
            n,
            ImageNode {
                key,
                fit,
                tint: None,
            },
        );
        self.images.ask = true;
        if let Some(e) = self.images.entries.get_mut(&key) {
            e.users += 1;
        }
        self.rows
            .semantics
            .entry(n)
            .or_insert(crate::rows::Semantics {
                role: crate::rows::Role::Image,
                ..Default::default()
            });
        n
    }

    pub fn set_image_pixels(&mut self, key: ImageKey, size: [u32; 2], pixels: Arc<[u8]>) {
        let Some(e) = self.images.entries.get_mut(&key) else {
            return;
        };
        let (Some(slot), Some(natural)) = (e.slot, e.natural) else {
            return;
        };
        if e.users == 0
            || size[0] > natural[0]
            || size[1] > natural[1]
            || pixels.len() != size[0] as usize * size[1] as usize * 4
        {
            return;
        }
        let old = e.sent.replace(size);
        e.smaller_since = None;
        self.images.resident = self
            .images
            .resident
            .saturating_sub(old.map_or(0, resident_bytes))
            + resident_bytes(size);
        self.shell.push(lince_wire::ShellRequest::Image {
            slot,
            width: size[0],
            height: size[1],
            pixels,
        });
    }

    pub fn glyph_image(
        &mut self,
        parent: NodeIdx,
        l: crate::style::LayoutStyle,
        key: ImageKey,
        tint: u32,
    ) -> NodeIdx {
        let n = self.image(
            parent,
            l,
            crate::style::Visual::NONE,
            key,
            ImageFit::Contain,
        );
        if let Some(im) = self.images.nodes.get_mut(&n) {
            im.tint = Some(tint);
        }
        self.rows.semantics.remove(&n);
        n
    }

    pub fn set_glyph_tint(&mut self, n: NodeIdx, tint: u32) {
        if let Some(im) = self.images.nodes.get_mut(&n)
            && im.tint != Some(tint)
        {
            self.images.ask |= im.tint.is_none();
            im.tint = Some(tint);
            self.paint_dirty.insert(self.rows.boundary[n as usize]);
        }
    }

    pub(crate) fn image_node_released(&mut self, n: NodeIdx) {
        self.images.sized.remove(&n);
        self.images.errors.remove(&n);
        if let Some(im) = self.images.nodes.remove(&n) {
            self.images.ask = true;
            if let Some(e) = self.images.entries.get_mut(&im.key) {
                e.users = e.users.saturating_sub(1);
            }
        }
    }

    pub fn image_error(&mut self, n: NodeIdx) -> crate::reactive::Signal<Option<Arc<str>>> {
        let error = self
            .images
            .nodes
            .get(&n)
            .and_then(|im| self.images.entries.get(&im.key))
            .and_then(|e| e.error.clone());
        let signal = crate::reactive::RtExt::signal(self, error);
        self.images.errors.insert(n, signal);
        signal
    }

    fn image_error_changed(&mut self, key: ImageKey) {
        let error = self.images.entries.get(&key).and_then(|e| e.error.clone());
        let signals: Vec<_> = self
            .images
            .errors
            .iter()
            .filter(|(n, _)| self.images.nodes.get(n).is_some_and(|im| im.key == key))
            .map(|(_, s)| *s)
            .collect();
        for signal in signals {
            if self.rt.signal_alive(signal.id) {
                crate::reactive::RtExt::set(self, signal, error.clone());
            }
        }
    }

    pub fn image_natural(&mut self, n: NodeIdx) -> crate::reactive::Signal<Option<[u32; 2]>> {
        let now = self
            .images
            .nodes
            .get(&n)
            .and_then(|im| self.images.entries.get(&im.key))
            .and_then(|e| e.natural);
        let s = crate::reactive::RtExt::signal(self, now);
        self.images.sized.insert(n, s);
        s
    }

    pub(crate) fn image_aspect(&self, n: NodeIdx) -> Option<f32> {
        if !self.media.nodes.is_empty() && self.media.nodes.contains_key(&n) {
            return self.media_aspect(n);
        }
        let im = self.images.nodes.get(&n)?;
        let nat = self.images.entries.get(&im.key)?.natural?;
        Some(nat[1] as f32 / nat[0].max(1) as f32)
    }

    pub(crate) fn image_width(&self, n: NodeIdx) -> Option<f32> {
        if !self.media.nodes.is_empty() && self.media.nodes.contains_key(&n) {
            return self.media_width(n);
        }
        let im = self.images.nodes.get(&n)?;
        Some(self.images.entries.get(&im.key)?.natural?[0] as f32)
    }

    pub(crate) fn images_landed(&mut self) {
        if !self.store.landed.is_empty() {
            self.images.ask = true;
            for id in std::mem::take(&mut self.store.landed) {
                let Some(key) = self.images.fetching.remove(&id) else {
                    continue;
                };
                let answer = self.take_fetched(id);
                let Some(e) = self.images.entries.get_mut(&key) else {
                    continue;
                };
                e.fetch = None;
                match answer {
                    Some(Ok(bytes)) => {
                        e.bytes = Some(bytes);
                        self.images.stats.landed += 1;
                    }
                    Some(Err(why)) => {
                        e.error = Some(why);
                        self.image_error_changed(key);
                    }
                    None => {}
                }
            }
        }
        let done = self.images.take_done();
        if !done.is_empty() {
            self.images.ask = true;
        }
        for d in done {
            if d.thumb {
                self.thumb_landed(d);
                continue;
            }
            let Some(e) = self.images.entries.get_mut(&d.key) else {
                continue;
            };
            if e.pending != Some(d.target) {
                continue;
            }
            e.pending = None;
            if let Some(t) = d.also
                && e.thumb_users > 0
                && !e
                    .thumb
                    .is_some_and(|(_, s)| s[0] >= t.size[0] && s[1] >= t.size[1])
            {
                e.thumb_ready = Some(t);
            }
            let redraw =
                e.slot.is_none() || d.result.as_ref().is_ok_and(|dec| dec.average != e.average);
            let (relayout, send) = match d.result {
                Ok(dec) => {
                    let relayout = e.natural != Some(dec.natural);
                    e.natural = Some(dec.natural);
                    e.average = dec.average;
                    e.error = None;
                    (relayout, (e.users > 0).then_some(dec))
                }
                Err(why) => {
                    e.error = Some(why);
                    (false, None)
                }
            };
            let (slot, old) = (e.slot, e.sent);
            self.image_error_changed(d.key);
            if let Some(dec) = send {
                let slot = slot.unwrap_or_else(|| self.images.alloc_slot());
                self.images.resident = self
                    .images
                    .resident
                    .saturating_sub(old.map_or(0, resident_bytes))
                    + resident_bytes(dec.size);
                if let Some(e) = self.images.entries.get_mut(&d.key) {
                    e.slot = Some(slot);
                    e.sent = Some(dec.size);
                }
                self.shell.push(lince_wire::ShellRequest::Image {
                    slot,
                    width: dec.size[0],
                    height: dec.size[1],
                    pixels: dec.pixels,
                });
            }
            if redraw {
                self.redraw_summaries_of(d.key);
            }
            let nodes: Vec<NodeIdx> = self
                .images
                .nodes
                .iter()
                .filter(|(_, im)| im.key == d.key)
                .map(|(n, _)| *n)
                .collect();
            let natural = self.images.entries.get(&d.key).and_then(|e| e.natural);
            for n in nodes {
                if !self.rows.is_live(n) {
                    continue;
                }
                if let Some(&s) = self.images.sized.get(&n)
                    && self.rt.signal_alive(s.id)
                {
                    crate::reactive::RtExt::set(self, s, natural);
                }
                self.paint_dirty.insert(self.rows.boundary[n as usize]);
                if relayout {
                    self.rows.mark(n, crate::rows::dirty::MEASURE);
                    self.layout_dirty.insert(self.rows.item[n as usize]);
                }
            }
        }
    }

    fn thumb_landed(&mut self, d: Done) {
        let Some(e) = self.images.entries.get_mut(&d.key) else {
            return;
        };
        if e.thumb_pending != Some(d.target) {
            return;
        }
        e.thumb_pending = None;
        let dec = match d.result {
            Ok(dec) => dec,
            Err(why) => {
                e.error = Some(why);
                self.image_error_changed(d.key);
                return;
            }
        };
        e.natural = Some(dec.natural);
        e.average = dec.average;
        e.error = None;
        if e.thumb_users > 0 {
            self.send_thumb(d.key, dec);
        }
        self.redraw_summaries_of(d.key);
    }

    fn send_thumb(&mut self, key: ImageKey, dec: Decoded) {
        let Some(e) = self.images.entries.get_mut(&key) else {
            return;
        };
        e.thumb_ready = None;
        let old = e.thumb;
        let slot = match old {
            Some((s, _)) => s,
            None => self.images.alloc_slot(),
        };
        self.images.resident = self
            .images
            .resident
            .saturating_sub(old.map_or(0, |t| resident_bytes(t.1)))
            + resident_bytes(dec.size);
        if let Some(e) = self.images.entries.get_mut(&key) {
            e.thumb = Some((slot, dec.size));
        }
        self.shell.push(lince_wire::ShellRequest::Image {
            slot,
            width: dec.size[0],
            height: dec.size[1],
            pixels: dec.pixels,
        });
    }

    pub(crate) fn images_ask(&mut self) {
        if !std::mem::take(&mut self.images.ask) {
            return;
        }
        let mut want: FxHashMap<ImageKey, [u32; 2]> = FxHashMap::default();
        for (&n, im) in &self.images.nodes {
            if !self.rows.is_live(n) {
                continue;
            }
            let b = self.rows.lbox[n as usize];
            let (ppl, scale) = self
                .items
                .get(&self.rows.item[n as usize])
                .map_or((1.0, 1.0), |it| (it.px_per_logical, it.scale));
            let k = (ppl * scale).max(0.01);
            let mut px = [
                (b.w * k).ceil().max(1.0) as u32,
                (b.h * k).ceil().max(1.0) as u32,
            ];
            if im.tint.is_some() {
                px = px
                    .map(|side| side.max(side.saturating_mul(MASK_SAMPLES).min(MASK_RASTER_LIMIT)));
            }
            let w = want.entry(im.key).or_insert([0, 0]);
            *w = [w[0].max(px[0]), w[1].max(px[1])];
        }
        let mut asks = Vec::new();
        let now = self.now_ns;
        let mut down_at: Option<u64> = None;
        for (&key, e) in self.images.entries.iter_mut() {
            let Some(&px) = want.get(&key) else {
                e.smaller_since = None;
                continue;
            };
            e.want = px;
            if e.pending.is_some() || e.error.is_some() || e.bytes.is_none() {
                continue;
            }
            let mut need = match e.natural {
                Some(nat) => fit_size(nat, px),
                None => px,
            };
            if let Some(r) = e.refused {
                need = [
                    need[0].min((r[0] / 2).max(1)),
                    need[1].min((r[1] / 2).max(1)),
                ];
            }
            let short = match e.sent {
                None => true,
                Some(s) => need[0] > s[0] || need[1] > s[1],
            };
            let long = e.sent.is_some_and(|s| need[0] < s[0] && need[1] < s[1]);
            if long {
                let since = *e.smaller_since.get_or_insert(now);
                let due = since.saturating_add(DOWN_AFTER_NS);
                if now >= due {
                    e.smaller_since = None;
                    asks.push((key, px));
                } else {
                    down_at = Some(down_at.map_or(due, |t| t.min(due)));
                }
            } else {
                e.smaller_since = None;
            }
            if short {
                asks.push((key, px));
            }
        }
        self.images.down_at = down_at;
        asks.sort_unstable_by_key(|a| a.0);
        let thumbs = if asks.is_empty() {
            FxHashMap::default()
        } else {
            self.thumb_targets(true)
        };
        for (key, px) in asks {
            let also = thumbs.get(&key).copied().filter(|&t| {
                self.images.entries.get(&key).is_some_and(|e| {
                    let need = e.natural.map_or(t, |nat| thumb_size(nat, t));
                    let has = |s: [u32; 2]| need[0] <= s[0] && need[1] <= s[1];
                    !e.thumb.is_some_and(|(_, s)| has(s))
                        && !e.thumb_ready.as_ref().is_some_and(|d| has(d.size))
                })
            });
            self.images.request(key, px, also);
        }
        self.thumbs_ask();
        let mut drops = Vec::new();
        let mut redraw = Vec::new();
        let mut unused = Vec::new();
        {
            let Images {
                entries, resident, ..
            } = &mut self.images;
            for (&key, e) in entries.iter_mut() {
                if e.users == 0
                    && let Some(slot) = e.slot.take()
                {
                    *resident = resident.saturating_sub(e.sent.take().map_or(0, resident_bytes));
                    drops.push(slot);
                    redraw.push(key);
                }
                if e.thumb_users == 0 {
                    e.thumb_ready = None;
                }
                if e.thumb_users == 0
                    && let Some((slot, size)) = e.thumb.take()
                {
                    *resident = resident.saturating_sub(resident_bytes(size));
                    drops.push(slot);
                }
                if e.users == 0 && (e.source.is_some() || e.canvas) {
                    if e.thumb_users == 0 {
                        unused.push(key);
                    } else if e.thumb.is_some() && e.thumb_pending.is_none() {
                        e.bytes = None;
                    }
                }
            }
        }
        drops.sort_unstable();
        for slot in drops {
            self.shell
                .push(lince_wire::ShellRequest::DropImage { slot });
        }
        redraw.sort_unstable();
        for key in redraw {
            self.redraw_summaries_of(key);
        }
        unused.sort_unstable();
        for key in unused {
            if let Some(e) = self.images.entries.remove(&key) {
                if let Some(src) = &e.source {
                    self.images.sources.remove(src);
                }
                if let Some(id) = e.fetch {
                    self.images.fetching.remove(&id);
                    self.cancel_fetch(id);
                    self.images.stats.cancelled += 1;
                }
                self.images.stats.forgotten += 1;
            }
        }
    }

    fn thumbs_ask(&mut self) {
        let want = self.thumb_targets(false);
        if want.is_empty() {
            return;
        }
        let mut thumbs = Vec::new();
        let mut ready = Vec::new();
        let mut fetches = Vec::new();
        for (&key, &px) in &want {
            let Some(e) = self.images.entries.get_mut(&key) else {
                continue;
            };
            e.thumb_want = px;
            if e.thumb_pending.is_some() || e.error.is_some() {
                continue;
            }
            let need = e.natural.map_or(px, |nat| thumb_size(nat, px));
            if e.thumb
                .is_some_and(|(_, s)| need[0] <= s[0] && need[1] <= s[1])
            {
                continue;
            }
            if e.thumb_ready
                .as_ref()
                .is_some_and(|d| need[0] <= d.size[0] && need[1] <= d.size[1])
            {
                ready.push(key);
            } else if e.bytes.is_some() {
                thumbs.push((key, px));
            } else if e.source.is_some() {
                fetches.push(key);
            }
        }
        ready.sort_unstable();
        for key in ready {
            if let Some(dec) = self
                .images
                .entries
                .get_mut(&key)
                .and_then(|e| e.thumb_ready.take())
            {
                self.images.stats.thumbs_from_live += 1;
                self.send_thumb(key, dec);
                self.redraw_summaries_of(key);
            }
        }
        thumbs.sort_unstable_by_key(|t| t.0);
        for (key, px) in thumbs {
            self.images.request_thumb(key, px);
        }
        fetches.sort_unstable();
        for key in fetches {
            self.ensure_fetch(key);
        }
    }

    fn thumb_targets(&self, live_too: bool) -> FxHashMap<ImageKey, [u32; 2]> {
        let mut want: FxHashMap<ImageKey, [u32; 2]> = FxHashMap::default();
        for (&item, &(key, _)) in &self.images.summaries {
            let Some(it) = self.items.get(&item) else {
                continue;
            };
            if it.demand < lince_wire::Lod::Summary
                || it.size[0] <= 0.0
                || (!live_too && it.is_live() && it.release_at.is_none())
            {
                continue;
            }
            let k = THUMB_LIVE_SCALE * it.px_per_logical.max(0.01);
            let px = [
                (it.size[0] * k).ceil().max(1.0) as u32,
                (it.size[1] * k).ceil().max(1.0) as u32,
            ];
            let w = want.entry(key).or_insert([0, 0]);
            *w = [w[0].max(px[0]), w[1].max(px[1])];
        }
        want
    }

    pub(crate) fn image_failed(&mut self, slot: u32) {
        self.images.ask = true;
        let Some(e) = self
            .images
            .entries
            .values_mut()
            .find(|e| e.slot == Some(slot))
        else {
            return;
        };
        let bytes = e.sent.map_or(0, resident_bytes);
        e.refused = e.sent.take().or(Some(e.want));
        self.images.resident = self.images.resident.saturating_sub(bytes);
    }

    pub(crate) fn image_prims(
        &self,
        n: NodeIdx,
        pos: [f32; 2],
        size: [f32; 2],
        node: u32,
        clip: u32,
    ) -> Vec<lince_wire::Prim> {
        let mut out = Vec::new();
        let Some(im) = self.images.nodes.get(&n) else {
            return out;
        };
        let Some(e) = self.images.entries.get(&im.key) else {
            return out;
        };
        let (x, y, w, h) = (pos[0], pos[1], size[0], size[1]);
        let rect = match (im.fit, e.natural) {
            (ImageFit::Contain, Some(nat)) => {
                let k = (w / nat[0].max(1) as f32).min(h / nat[1].max(1) as f32);
                let (pw, ph) = (nat[0] as f32 * k, nat[1] as f32 * k);
                [x + (w - pw) * 0.5, y + (h - ph) * 0.5, pw, ph]
            }
            _ => [x, y, w, h],
        };
        if let Some(tint) = im.tint {
            if let Some(slot) = e.slot {
                let item = self.rows.item[n as usize];
                let theme = self.theme_of(item);
                let colour = if crate::theme::is_reference(tint) {
                    theme.readable_on(tint, crate::encode::backdrop(self, n))
                } else {
                    tint
                };
                out.push(lince_wire::Prim::surface(
                    lince_wire::Kind::Image,
                    rect,
                    slot,
                    colour,
                    lince_wire::prim_flags::ALPHA_MASK,
                    node,
                    clip,
                ));
            }
            return out;
        }
        if e.average >> 24 == 0xFF {
            out.push(lince_wire::Prim::rect(
                lince_wire::Kind::Rect,
                rect,
                e.average,
                0,
                lince_wire::StyleId(0),
                node,
                clip,
            ));
        } else if e.average >> 24 == 0 && e.slot.is_none() && e.error.is_none() {
            out.push(lince_wire::Prim::rect(
                lince_wire::Kind::Rect,
                rect,
                self.theme_of(self.rows.item[n as usize]).colour(PENDING),
                0,
                lince_wire::StyleId(0),
                node,
                clip,
            ));
        }
        if let Some(slot) = e.slot {
            out.push(lince_wire::Prim::surface(
                lince_wire::Kind::Image,
                rect,
                slot,
                0xFFFF_FFFF,
                0,
                node,
                clip,
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba(rgba));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 96])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_jpeg_shown_small_is_decoded_at_a_dct_scale_into_the_same_version() {
        let bytes = jpeg(1600, 1200);
        let (img, natural) =
            decode_jpeg_scaled(&bytes, [200, 150], false).expect("the scaled path");
        assert_eq!(natural, [1600, 1200]);
        assert_eq!(
            [img.width(), img.height()],
            [400, 300],
            "a quarter: the smallest scale covering 256 × 192"
        );
        let scaled = decode(&bytes, [200, 150]).expect("decoded");
        assert_eq!((scaled.natural, scaled.size), ([1600, 1200], [256, 192]));
        let general = {
            let mut img = image::load_from_memory(&bytes).unwrap();
            img = img.resize_exact(256, 192, image::imageops::FilterType::Triangle);
            img.into_rgba8().into_raw()
        };
        let worst = scaled
            .pixels
            .iter()
            .zip(&general)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(worst <= 12, "within the codec's error: {worst}");
        assert!(
            decode_jpeg_scaled(&bytes, [900, 700], false).is_none(),
            "needed at more than half: the general decoder"
        );
        assert!(
            decode_jpeg_scaled(&png(64, 64, [1, 2, 3, 255]), [8, 8], false).is_none(),
            "not a JPEG"
        );
        let thumb = decode_thumb(&bytes, [120, 90]).expect("thumbnail");
        assert_eq!(thumb.size, thumb_size([1600, 1200], [120, 90]));
    }

    #[test]
    fn versions_fit_the_view_in_powers_of_two_and_never_exceed_the_picture() {
        assert_eq!(fit_size([4000, 3000], [300, 200]), [512, 384]);
        assert_eq!(fit_size([4000, 3000], [513, 10]), [1024, 768]);
        assert_eq!(
            fit_size([100, 50], [4000, 4000]),
            [100, 50],
            "never above the picture"
        );
        assert_eq!(
            fit_size([20_000, 10_000], [20_000, 20_000]),
            [8192, 4096],
            "at most the Stage's largest side"
        );
    }

    #[test]
    fn a_picture_decodes_premultiplied_with_its_average() {
        let d = decode(&png(64, 32, [200, 100, 50, 128]), [16, 16]).unwrap();
        assert_eq!(d.natural, [64, 32]);
        assert_eq!(d.size, [16, 8]);
        assert_eq!(d.pixels.len(), 16 * 8 * 4);
        let a = 128u32;
        assert_eq!(d.pixels[0] as u32, (200 * a + 127) / 255, "premultiplied");
        assert_eq!(d.average >> 24, 128);
        assert!(decode(b"not a picture", [16, 16]).is_err());
    }
}
