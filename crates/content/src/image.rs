//! Pictures (`02c` §7.3 "images → Image with a Demand", 01 §7.5): decoded on Content's workers
//! at the size the views need, sent to the Stage's image slots, sent again sharper when the
//! picture is shown larger, dropped when nothing shows it.
//!
//! A component shows a picture with [`World::image`]: a node laid out like a box (a fixed size, or
//! the picture's aspect at the width it gets) and drawn as an `Image` prim over a placeholder of
//! the picture's average colour; the Stage draws nothing for the slot until its texture landed.
//! Decoding (PNG, JPEG, GIF's first frame, WebP; EXIF orientation applied) runs on two worker
//! threads in the real loop and inline under the stage double, so tests stay deterministic. A
//! version is resampled to the device pixels the node covers, rounded up to a power of two and
//! at most `slots::MAX_IMAGE_SIDE` (and never above the picture's own size); a slot keeps its
//! number while sharper versions replace each other (the Stage swaps atomically).
//!
//! A picture card's summary shows its picture too (C-107): an item whose root shows a picture
//! filling it, or one a component named ([`World::summary_picture`]), draws that picture inside its
//! summary's frame. The summary uses the Live version while one is at hand; where none will be
//! (an item never built, or let go 2 s after its Live demand ended) a thumbnail is decoded at the
//! summary's largest drawn size — the box at the Live threshold, at most [`THUMB_MAX_SIDE`] —
//! and kept while a summary shows it. A picture by source is fetched for a summary only then.

use crate::rows::NodeIdx;
use lince_wire::slots;
use rustc_hash::FxHashMap;
use std::sync::{Arc, Mutex, mpsc};

/// A picture Content knows, by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImageKey(pub u64);

/// What a picture shows before anything of it is known (its bytes on their way).
pub const PENDING: u32 = crate::theme::colour(crate::theme::slot::SURFACE);

/// How a picture fills its node's box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ImageFit {
    /// The whole picture, as large as fits, centred; the rest of the box shows the placeholder.
    #[default]
    Contain,
    /// Stretched to the box.
    Fill,
}

/// A decoded version, premultiplied sRGB RGBA8.
#[derive(Clone, Debug)]
pub struct Decoded {
    /// The picture's own size, after orientation.
    pub natural: [u32; 2],
    pub size: [u32; 2],
    pub pixels: Arc<[u8]>,
    /// Premultiplied average colour, for the placeholder.
    pub average: u32,
}

/// The content scale below which the Stage draws an item as its summary (its `LIVE_SCALE`): a
/// summary is never drawn larger than its box at this scale, so neither is a thumbnail made.
pub const THUMB_LIVE_SCALE: f32 = 0.45;
/// A summary's thumbnail has at most this many device pixels on its longer side.
pub const THUMB_MAX_SIDE: u32 = 128;

/// A picture shown smaller than its version for this long gets a smaller version, its memory
/// given back (`02d` "Images"; render's round 12 under main's one-off). Never sooner, so a pan or a
/// zoom that passes by decodes nothing again; a larger version is asked for at once, as before.
pub const DOWN_AFTER_NS: u64 = 5_000_000_000;

/// The pixel size of a thumbnail for a summary needing `target` device pixels: the picture
/// fitted within it exactly (a summary does not grow with the zoom), at most the picture's own
/// size and [`THUMB_MAX_SIDE`] on its longer side.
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

/// Decodes `bytes` and resamples to fit within `target` device pixels (never above the
/// picture's size, never above `slots::MAX_IMAGE_SIDE`).
pub fn decode(bytes: &[u8], target: [u32; 2]) -> Result<Decoded, Arc<str>> {
    decode_as(bytes, target, false)
}

/// Decodes a summary's thumbnail of `bytes` for `target` device pixels ([`thumb_size`]): the
/// workers' job for a picture card's summary.
pub fn decode_thumb(bytes: &[u8], target: [u32; 2]) -> Result<Decoded, Arc<str>> {
    decode_as(bytes, target, true)
}

/// A summary's thumbnail for `target` device pixels ([`thumb_size`]) made from a Live version's
/// pixels — already decoded and premultiplied, so a linear filter is right — in place of a second
/// decode of the bytes; `None` when the version is smaller than the thumbnail would be (C-111).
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

/// As [`decode`], at [`thumb_size`] when `thumb`.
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

/// A JPEG decoded at the smallest of 1/8, 1/4 and 1/2 of its size that still covers the version
/// `target` asks for (02d "Images": the DCT does that part of the scaling, for a fraction of a full
/// decode's work and memory), with its EXIF orientation applied, and the picture's own size after
/// it. `None` for anything else, for a JPEG the version needs at more than half its size (the
/// general decoder is faster at full size), or one this path does not take (CMYK, 16-bit): the
/// general path decodes those (render's round 12 under main's one-off).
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

/// The pixel size of a version: the picture fitted within `target`, rounded up to a power of
/// two on its longer side so a slowly growing view is not sent a new version every step, and at
/// most the picture's own size and `slots::MAX_IMAGE_SIDE`.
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

/// One picture.
#[derive(Debug, Default)]
pub struct Entry {
    pub bytes: Option<Arc<[u8]>>,
    /// A live pixel producer owns this image until its last node is released.
    pub canvas: bool,
    /// Known at creation for canvases and after the first decode for files.
    pub natural: Option<[u32; 2]>,
    pub average: u32,
    /// The Stage's slot for it, once a version was sent.
    pub slot: Option<u32>,
    /// The version the slot holds (or is getting).
    pub sent: Option<[u32; 2]>,
    /// Since when the views have needed a smaller version than the one sent (render's round 12
    /// under main's one-off): after [`DOWN_AFTER_NS`] a smaller one takes its place.
    pub smaller_since: Option<u64>,
    /// The largest pixel size a node asked for.
    pub want: [u32; 2],
    /// A decode in flight, for this size.
    pub pending: Option<[u32; 2]>,
    /// The nodes showing it.
    pub users: u32,
    /// Why it cannot be shown.
    pub error: Option<Arc<str>>,
    /// The Stage refused a version: the next one is at most half its size.
    pub refused: Option<[u32; 2]>,
    /// Where its bytes come from ([`crate::world::World::image_source`]), and the fetch on its way.
    pub source: Option<Arc<str>>,
    pub fetch: Option<crate::bus::FetchId>,
    /// The most bytes a fetch of its source may bring.
    pub max_bytes: u64,
    /// The thumbnail summaries show where no Live version is at hand (C-107): its slot and size.
    pub thumb: Option<(u32, [u32; 2])>,
    /// The largest thumbnail a summary asks for, and a thumbnail decode in flight.
    pub thumb_want: [u32; 2],
    pub thumb_pending: Option<[u32; 2]>,
    /// The items whose summaries show it.
    pub thumb_users: u32,
    /// A thumbnail made with a Live version (C-111), kept until a summary needs it: sent then in
    /// place of a decode of the bytes; dropped when no summary shows the picture.
    pub thumb_ready: Option<Decoded>,
}

/// A node that shows a picture.
#[derive(Clone, Copy, Debug)]
pub struct ImageNode {
    pub key: ImageKey,
    pub fit: ImageFit,
    /// A glyph's colour (a literal or a theme reference, resolved against the item's theme when
    /// drawn): the picture's pixels are multiplied by it, and no placeholder is drawn under it
    /// ([`crate::world::World::glyph_image`]). `None`: a picture, drawn as it is.
    pub tint: Option<u32>,
}

/// A decode job, and its result.
struct Job {
    key: ImageKey,
    bytes: Arc<[u8]>,
    target: [u32; 2],
    /// A summary's thumbnail, not a Live version.
    thumb: bool,
    /// With a Live version, a summary's thumbnail for this many device pixels too, made from its
    /// pixels (C-111).
    also: Option<[u32; 2]>,
}

pub(crate) struct Done {
    pub key: ImageKey,
    pub target: [u32; 2],
    pub thumb: bool,
    pub result: Result<Decoded, Arc<str>>,
    /// The thumbnail made with the Live version, when the job asked for one.
    pub also: Option<Decoded>,
}

impl Job {
    /// Decodes it: the version, and a thumbnail from its pixels when asked.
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

/// Where decoding runs.
enum Decoder {
    /// On the caller's thread, at once (the stage double).
    Inline { done: Vec<Done> },
    /// On worker threads; results come back through a ring that wakes Content.
    Workers {
        jobs: mpsc::Sender<Job>,
        done: Vec<lince_wire::Receiver<Done>>,
    },
}

/// Content's pictures.
pub struct Images {
    pub entries: FxHashMap<ImageKey, Entry>,
    pub nodes: FxHashMap<NodeIdx, ImageNode>,
    /// Pictures by source ([`crate::world::World::image_source`]): one fetch per source, shared by its
    /// nodes.
    pub sources: FxHashMap<Arc<str>, ImageKey>,
    /// The picture each item's summary shows, and how it fills the frame (C-107).
    pub summaries: FxHashMap<lince_wire::ItemId, (ImageKey, ImageFit)>,
    /// Fetches on their way: the picture each is for.
    fetching: FxHashMap<crate::bus::FetchId, ImageKey>,
    pub stats: ImageStats,
    /// Something that decides which versions pictures want changed (a node made or gone, a size,
    /// a scale, a version or bytes landed, a refusal): `images_ask` looks only then, so a turn
    /// that touched no picture costs nothing here.
    pub(crate) ask: bool,
    next: u64,
    /// Free slots below the highest handed out; `next_slot` above.
    free_slots: Vec<u32>,
    next_slot: u32,
    decoder: Decoder,
    /// Results decoded inline before the workers started.
    inline_left: Vec<Done>,
    /// Bytes of the versions the Stage holds (with mips, about 4/3 of w·h·4).
    pub resident: u64,
    /// When the earliest picture shown smaller than its version is due for a smaller one
    /// ([`DOWN_AFTER_NS`]): Content's loop wakes then and looks again.
    pub down_at: Option<u64>,
    /// The resident bytes Content keeps (256 MiB).
    pub budget: u64,
    /// Picture nodes whose own size a component follows ([`crate::world::World::image_natural`]).
    sized: FxHashMap<NodeIdx, crate::reactive::Signal<Option<[u32; 2]>>>,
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
        }
    }
}

/// Counters of pictures by source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageStats {
    pub fetches: u64,
    pub landed: u64,
    pub cancelled: u64,
    pub forgotten: u64,
    /// Summaries' thumbnails decoded from bytes, and made with a Live version (C-111).
    pub thumbs_decoded: u64,
    pub thumbs_from_live: u64,
}

/// Resident bytes of a version: the texture and its mips.
pub fn resident_bytes(size: [u32; 2]) -> u64 {
    size[0] as u64 * size[1] as u64 * 4 * 4 / 3
}

impl Images {
    /// A picture from bytes Content has.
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

    /// Decoding moves to two worker threads that wake Content's loop through `wake`.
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

    /// Asks for a version of `key` that fits `target` device pixels, and a summary's thumbnail
    /// for `also` device pixels made from it (C-111).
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

    /// Asks for a summary's thumbnail of `key` for `target` device pixels (C-107).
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

    /// Decodes inline under the stage double, else on the workers.
    fn decode_job(&mut self, job: Job) {
        match &mut self.decoder {
            Decoder::Inline { done } => done.push(job.run()),
            Decoder::Workers { jobs, .. } => {
                let _ = jobs.send(job);
            }
        }
    }

    /// Decoded versions that came back.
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

    /// Whether decoded versions wait to be taken.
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

    /// The Stage gave back a slot (`FreeMsg::Surface`).
    pub(crate) fn free_slot(&mut self, slot: u32) {
        if (slots::SURFACE..slots::SURFACE_END).contains(&slot) && !self.free_slots.contains(&slot)
        {
            self.free_slots.push(slot);
        }
    }
}

impl crate::world::World {
    /// A picture from bytes Content has (a pasted image, a test).
    pub fn image_from_bytes(&mut self, bytes: Arc<[u8]>) -> ImageKey {
        self.images.add_bytes(bytes)
    }

    /// A fixed-size drawing, attached with [`Self::image`] in the same turn
    /// and filled by [`Self::set_image_pixels`]. The first drawing can arrive
    /// before layout. A decode can never overwrite a later drawing or zoom.
    /// Its key and slot live until the last node goes away.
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

    /// A node showing the picture at `source` (a stored file or blob a Record names, a URL):
    /// fetched once per source however many nodes show it (`Request::Fetch`, at most
    /// `max_bytes`), a placeholder until its bytes land, then decoded on the image workers like
    /// [`World::image`]. The bytes are kept while a node shows it; when none does, a fetch on its
    /// way is cancelled and the bytes are let go (the decoded pixels go as for any picture).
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

    /// Item `item`'s summary shows the picture at `source` inside its frame (C-107), as `fit`
    /// says: an item drawn as a summary before it was ever built (zoomed out from the start)
    /// still shows its picture. Fetched only when a summary needs it, at most `max_bytes`. An
    /// item whose root shows a picture filling it does this by itself.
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

    /// As [`World::summary_picture`], for a picture Content holds the bytes of
    /// ([`World::image_from_bytes`]); `None`: the summary shows no picture.
    pub fn summary_picture_key(
        &mut self,
        item: lince_wire::ItemId,
        pic: Option<(ImageKey, ImageFit)>,
    ) {
        self.set_summary_picture(item, pic);
    }

    /// The picture by source `source`, known or new (not fetched yet).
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

    /// Fetches a picture by source whose bytes are neither here nor on their way.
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

    /// The picture item `item`'s summary shows, if any: summaries showing it are drawn again.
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

    /// Item `item`'s summary is encoded again, if it has one.
    fn redraw_summary(&mut self, item: lince_wire::ItemId) {
        if let Some(it) = self.items.get_mut(&item)
            && it.summary.is_some()
        {
            it.summary_dirty = true;
            self.items_dirty.insert(item);
        }
    }

    /// The summaries that show picture `key` are encoded again (a version or a thumbnail came or
    /// went).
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

    /// Item `item` went: its summary shows nothing any more.
    pub(crate) fn summary_picture_gone(&mut self, item: lince_wire::ItemId) {
        self.set_summary_picture(item, None);
    }

    /// A node showing picture `key`: laid out like a box (a fixed size, or the picture's aspect
    /// at the width it gets, with `Sizing::Fit` height), drawn over a placeholder of the
    /// picture's average colour. Give it a name for assistive technology with
    /// `Semantics { role: Role::Image, name: Some(alt) }`.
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

    /// New pixels for picture `key` while it is shown (premultiplied sRGB RGBA8 of `size`, at most
    /// its own size): sent to the slot it has, which the Stage swaps as it does a sharper version
    /// — a picture that changes by itself (a mesh's picture that moves with the time) keeps its
    /// slot, with no decode. A picture not shown (no slot) is left as it is: its next version is
    /// decoded from its bytes. Sent more often than every [`DOWN_AFTER_NS`], it keeps its size.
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

    /// A node showing picture `key` as a glyph: fitted in (`ImageFit::Contain`), its pixels
    /// multiplied by `tint` (a colour or a theme reference, such as an icon's Ink: a change of
    /// theme draws it in the new colour, as any style), with no placeholder under it. For
    /// pictures that are white with alpha, such as the shared icons (`lince_controls::icon`).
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

    /// Changes the colour of glyph `n` ([`World::glyph_image`]).
    pub fn set_glyph_tint(&mut self, n: NodeIdx, tint: u32) {
        if let Some(im) = self.images.nodes.get_mut(&n)
            && im.tint != Some(tint)
        {
            im.tint = Some(tint);
            self.paint_dirty.insert(self.rows.boundary[n as usize]);
        }
    }

    /// The node `n` went (its scope was disposed).
    pub(crate) fn image_node_released(&mut self, n: NodeIdx) {
        self.images.sized.remove(&n);
        if let Some(im) = self.images.nodes.remove(&n) {
            self.images.ask = true;
            if let Some(e) = self.images.entries.get_mut(&im.key) {
                e.users = e.users.saturating_sub(1);
            }
        }
    }

    /// The own size (after orientation) of the picture node `n` shows, as a signal of the
    /// caller's scope: `None` until its bytes are decoded, then set as each decode lands (an
    /// Image Sand's "W × H"). Costs a map entry per followed node, nothing per turn.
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

    /// Height over width of the picture a node shows, once known.
    pub(crate) fn image_aspect(&self, n: NodeIdx) -> Option<f32> {
        if !self.media.nodes.is_empty() && self.media.nodes.contains_key(&n) {
            return self.media_aspect(n);
        }
        let im = self.images.nodes.get(&n)?;
        let nat = self.images.entries.get(&im.key)?.natural?;
        Some(nat[1] as f32 / nat[0].max(1) as f32)
    }

    /// The picture's own width in logical px, once known.
    pub(crate) fn image_width(&self, n: NodeIdx) -> Option<f32> {
        if !self.media.nodes.is_empty() && self.media.nodes.contains_key(&n) {
            return self.media_width(n);
        }
        let im = self.images.nodes.get(&n)?;
        Some(self.images.entries.get(&im.key)?.natural?[0] as f32)
    }

    /// Decoded versions that came back go to the Stage, and the nodes showing them are laid out
    /// (a newly known aspect) and drawn again. Before layout, once per turn.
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
                    Some(Err(why)) => e.error = Some(why),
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

    /// A summary's thumbnail came back: sent to a slot of its own while a summary shows it.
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

    /// Sends picture `key`'s thumbnail to its slot (the one it had, else a new one), in place of
    /// a thumbnail made with a Live version that had not been needed.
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

    /// Pictures shown larger than the version they have ask for a sharper one; pictures nothing
    /// shows give their slot back. After layout, once per turn.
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
            let px = [
                (b.w * k).ceil().max(1.0) as u32,
                (b.h * k).ceil().max(1.0) as u32,
            ];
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

    /// Thumbnails for the summaries that show a picture where no Live version will be at hand —
    /// an item not built, or let go 2 s after its Live demand ended — at the summary's largest
    /// drawn size; a picture by source is fetched for them only now (C-107).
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

    /// The device pixels each summary picture's thumbnail needs: the largest box at the Live
    /// threshold among the items whose summaries show it — every one (`live_too`), or only those
    /// that need it now, an item not built or let go.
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

    /// The Stage refused a version (`UiEvent::ImageFailed`): the next is at most half its size.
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

    /// Prims of an image node: the placeholder, then the picture fitted into the box.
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
                    0,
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

    /// A JPEG shown at a quarter of its size or less is decoded at a DCT scale (render's round 12
    /// under main's one-off): the same version, within the codec's error, as the full decode
    /// resampled; one needed at more than half its size takes the general decoder.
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
