//! Pictures (`02c` §7.3 "images → Image with a Demand", 01 §7.5): decoded on Content's workers
//! at the size the views need, sent to the Stage's image slots, sent again sharper when the
//! picture is shown larger, dropped when nothing shows it.
//!
//! A tool shows a picture with [`World::image`]: a node laid out like a box (a fixed size, or
//! the picture's aspect at the width it gets) and drawn as an `Image` prim over a placeholder of
//! the picture's average colour; the Stage draws nothing for the slot until its texture landed.
//! Decoding (PNG, JPEG, GIF's first frame, WebP; EXIF orientation applied) runs on two worker
//! threads in the real loop and inline under the stage double, so tests stay deterministic. A
//! version is resampled to the device pixels the node covers, rounded up to a power of two and
//! at most `slots::MAX_IMAGE_SIDE` (and never above the picture's own size); a slot keeps its
//! number while sharper versions replace each other (the Stage swaps atomically).

use crate::rows::NodeIdx;
use lince_wire::slots;
use rustc_hash::FxHashMap;
use std::sync::{mpsc, Arc, Mutex};

/// A picture Content knows, by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImageKey(pub u64);

/// What a picture shows before anything of it is known (its bytes on their way).
pub const PENDING: u32 = crate::style::rgba(222, 224, 230, 255);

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

/// Decodes `bytes` and resamples to fit within `target` device pixels (never above the
/// picture's size, never above `slots::MAX_IMAGE_SIDE`).
pub fn decode(bytes: &[u8], target: [u32; 2]) -> Result<Decoded, Arc<str>> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| Arc::<str>::from(e.to_string()))?;
    let mut dec = reader.into_decoder().map_err(|e| Arc::<str>::from(format!("not a picture Lince reads: {e}")))?;
    let orientation = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(dec).map_err(|e| Arc::<str>::from(e.to_string()))?;
    img.apply_orientation(orientation);
    let natural = [img.width().max(1), img.height().max(1)];
    let size = fit_size(natural, target);
    let rgba = if size == natural { img.into_rgba8() } else { img.resize_exact(size[0], size[1], image::imageops::FilterType::Triangle).into_rgba8() };
    let mut px = rgba.into_raw();
    let mut sum = [0u64; 4];
    for p in px.as_chunks_mut::<4>().0 {
        // Premultiply (sRGB-encoded, as the Stage expects).
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
        for (s, v) in sum.iter_mut().zip(p.iter()) {
            *s += *v as u64;
        }
    }
    let n = (px.len() / 4).max(1) as u64;
    let average = (sum[0] / n) as u32 | ((sum[1] / n) as u32) << 8 | ((sum[2] / n) as u32) << 16 | ((sum[3] / n) as u32) << 24;
    Ok(Decoded { natural, size, pixels: Arc::from(px), average })
}

/// The pixel size of a version: the picture fitted within `target`, rounded up to a power of
/// two on its longer side so a slowly growing view is not sent a new version every step, and at
/// most the picture's own size and `slots::MAX_IMAGE_SIDE`.
pub fn fit_size(natural: [u32; 2], target: [u32; 2]) -> [u32; 2] {
    let (nw, nh) = (natural[0].max(1) as f64, natural[1].max(1) as f64);
    let long_target = (target[0].max(target[1]).max(1) as f64).min(slots::MAX_IMAGE_SIDE as f64);
    let long_natural = nw.max(nh);
    let long = (long_target.ceil() as u32).next_power_of_two().min(long_natural as u32).min(slots::MAX_IMAGE_SIDE) as f64;
    let k = long / long_natural;
    [((nw * k).round() as u32).max(1), ((nh * k).round() as u32).max(1)]
}

/// One picture.
#[derive(Debug, Default)]
pub struct Entry {
    pub bytes: Option<Arc<[u8]>>,
    /// Known after the first decode.
    pub natural: Option<[u32; 2]>,
    pub average: u32,
    /// The Stage's slot for it, once a version was sent.
    pub slot: Option<u32>,
    /// The version the slot holds (or is getting).
    pub sent: Option<[u32; 2]>,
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
}

/// A node that shows a picture.
#[derive(Clone, Copy, Debug)]
pub struct ImageNode {
    pub key: ImageKey,
    pub fit: ImageFit,
}

/// A decode job, and its result.
struct Job {
    key: ImageKey,
    bytes: Arc<[u8]>,
    target: [u32; 2],
}

pub(crate) struct Done {
    pub key: ImageKey,
    pub target: [u32; 2],
    pub result: Result<Decoded, Arc<str>>,
}

/// Where decoding runs.
enum Decoder {
    /// On the caller's thread, at once (the stage double).
    Inline { done: Vec<Done> },
    /// On worker threads; results come back through a ring that wakes Content.
    Workers { jobs: mpsc::Sender<Job>, done: Vec<lince_wire::Receiver<Done>> },
}

/// Content's pictures.
pub struct Images {
    pub entries: FxHashMap<ImageKey, Entry>,
    pub nodes: FxHashMap<NodeIdx, ImageNode>,
    /// Pictures by source ([`crate::world::World::image_source`]): one fetch per source, shared by its
    /// nodes.
    pub sources: FxHashMap<Arc<str>, ImageKey>,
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
    /// The resident bytes Content keeps (256 MiB).
    pub budget: u64,
}

impl std::fmt::Debug for Images {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Images").field("entries", &self.entries.len()).field("nodes", &self.nodes.len()).field("resident", &self.resident).finish_non_exhaustive()
    }
}

impl Default for Images {
    fn default() -> Self {
        Images { entries: FxHashMap::default(), nodes: FxHashMap::default(), sources: FxHashMap::default(), fetching: FxHashMap::default(), stats: ImageStats::default(), ask: false, next: 1, free_slots: Vec::new(), next_slot: slots::SURFACE, decoder: Decoder::Inline { done: Vec::new() }, inline_left: Vec::new(), resident: 0, budget: 256 << 20 }
    }
}

/// Counters of pictures by source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageStats {
    pub fetches: u64,
    pub landed: u64,
    pub cancelled: u64,
    pub forgotten: u64,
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
        self.entries.insert(key, Entry { bytes: Some(bytes), ..Default::default() });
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
            let _ = std::thread::Builder::new().name(format!("content-decode-{k}")).spawn(move || {
                loop {
                    let Ok(job) = crate::jobs::next_work(&rx, &mut tx) else { return };
                    let Some(job) = job else { continue };
                    let result = decode(&job.bytes, job.target);
                    tx.send(Done { key: job.key, target: job.target, result });
                }
            });
            done.push(drx);
        }
        // Results decoded inline before the switch are kept for `take_done`.
        if let Decoder::Inline { done: old } = std::mem::replace(&mut self.decoder, Decoder::Workers { jobs, done }) {
            self.inline_left.extend(old);
        }
    }

    /// Asks for a version of `key` that fits `target` device pixels.
    pub(crate) fn request(&mut self, key: ImageKey, target: [u32; 2]) {
        let Some(e) = self.entries.get_mut(&key) else {
            return;
        };
        let Some(bytes) = e.bytes.clone() else {
            return;
        };
        let target = match e.refused {
            Some(r) => [target[0].min(r[0] / 2).max(1), target[1].min(r[1] / 2).max(1)],
            None => target,
        };
        e.pending = Some(target);
        match &mut self.decoder {
            Decoder::Inline { done } => done.push(Done { key, target, result: decode(&bytes, target) }),
            Decoder::Workers { jobs, .. } => {
                let _ = jobs.send(Job { key, bytes, target });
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
        if (slots::SURFACE..slots::SURFACE_END).contains(&slot) && !self.free_slots.contains(&slot) {
            self.free_slots.push(slot);
        }
    }
}

// ── the World's side ─────────────────────────────────────────────────────────────────────────

impl crate::world::World {
    /// A picture from bytes Content has (a pasted image, a test).
    pub fn image_from_bytes(&mut self, bytes: Arc<[u8]>) -> ImageKey {
        self.images.add_bytes(bytes)
    }

    /// A node showing the picture at `source` (a stored file or blob a Record names, a URL):
    /// fetched once per source however many nodes show it (`Request::Fetch`, at most
    /// `max_bytes`), a placeholder until its bytes land, then decoded on the image workers like
    /// [`World::image`]. The bytes are kept while a node shows it; when none does, a fetch on its
    /// way is cancelled and the bytes are let go (the decoded pixels go as for any picture).
    pub fn image_source(&mut self, parent: NodeIdx, l: crate::style::LayoutStyle, v: crate::style::Visual, source: &str, max_bytes: u64, fit: ImageFit) -> NodeIdx {
        let key = match self.images.sources.get(source) {
            Some(&k) => k,
            None => {
                let key = ImageKey(self.images.next);
                self.images.next += 1;
                let id = self.fetch(source, max_bytes);
                let src: Arc<str> = Arc::from(source);
                self.images.entries.insert(key, Entry { source: Some(src.clone()), fetch: Some(id), ..Default::default() });
                self.images.sources.insert(src, key);
                self.images.fetching.insert(id, key);
                self.images.stats.fetches += 1;
                key
            }
        };
        self.image(parent, l, v, key, fit)
    }

    /// A node showing picture `key`: laid out like a box (a fixed size, or the picture's aspect
    /// at the width it gets, with `Sizing::Fit` height), drawn over a placeholder of the
    /// picture's average colour. Give it a name for assistive technology with
    /// `Semantics { role: Role::Image, name: Some(alt) }`.
    pub fn image(&mut self, parent: NodeIdx, l: crate::style::LayoutStyle, v: crate::style::Visual, key: ImageKey, fit: ImageFit) -> NodeIdx {
        // A chunk of its own: a version landing draws this picture again, not what is around it.
        let n = self.owner_node(parent, crate::rows::NodeKind::Box, l, v);
        self.images.nodes.insert(n, ImageNode { key, fit });
        self.images.ask = true;
        if let Some(e) = self.images.entries.get_mut(&key) {
            e.users += 1;
        }
        self.rows.semantics.entry(n).or_insert(crate::rows::Semantics { role: crate::rows::Role::Image, ..Default::default() });
        n
    }

    /// The node `n` went (its scope was disposed).
    pub(crate) fn image_node_released(&mut self, n: NodeIdx) {
        if let Some(im) = self.images.nodes.remove(&n) {
            self.images.ask = true;
            if let Some(e) = self.images.entries.get_mut(&im.key) {
                e.users = e.users.saturating_sub(1);
            }
        }
    }

    /// Height over width of the picture a node shows, once known.
    pub(crate) fn image_aspect(&self, n: NodeIdx) -> Option<f32> {
        let im = self.images.nodes.get(&n)?;
        let nat = self.images.entries.get(&im.key)?.natural?;
        Some(nat[1] as f32 / nat[0].max(1) as f32)
    }

    /// The picture's own width in logical px, once known.
    pub(crate) fn image_width(&self, n: NodeIdx) -> Option<f32> {
        let im = self.images.nodes.get(&n)?;
        Some(self.images.entries.get(&im.key)?.natural?[0] as f32)
    }

    /// Decoded versions that came back go to the Stage, and the nodes showing them are laid out
    /// (a newly known aspect) and drawn again. Before layout, once per turn.
    pub(crate) fn images_landed(&mut self) {
        // Bytes that came for pictures by source: decoded once a node asks (`images_ask`).
        if !self.store.landed.is_empty() {
            self.images.ask = true;
            for id in std::mem::take(&mut self.store.landed) {
                let Some(key) = self.images.fetching.remove(&id) else { continue };
                let answer = self.take_fetched(id);
                let Some(e) = self.images.entries.get_mut(&key) else { continue };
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
        // Versions that came back.
        let done = self.images.take_done();
        if !done.is_empty() {
            self.images.ask = true;
        }
        for d in done {
            let Some(e) = self.images.entries.get_mut(&d.key) else { continue };
            if e.pending != Some(d.target) {
                continue;
            }
            e.pending = None;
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
                self.images.resident = self.images.resident.saturating_sub(old.map_or(0, resident_bytes)) + resident_bytes(dec.size);
                if let Some(e) = self.images.entries.get_mut(&d.key) {
                    e.slot = Some(slot);
                    e.sent = Some(dec.size);
                }
                self.shell.push(lince_wire::ShellRequest::Image { slot, width: dec.size[0], height: dec.size[1], pixels: dec.pixels });
            }
            // Its nodes draw again (the picture, its placeholder, its aspect).
            let nodes: Vec<NodeIdx> = self.images.nodes.iter().filter(|(_, im)| im.key == d.key).map(|(n, _)| *n).collect();
            for n in nodes {
                if !self.rows.is_live(n) {
                    continue;
                }
                self.paint_dirty.insert(self.rows.boundary[n as usize]);
                if relayout {
                    self.rows.mark(n, crate::rows::dirty::MEASURE);
                    self.layout_dirty.insert(self.rows.item[n as usize]);
                }
            }
        }
    }

    /// Pictures shown larger than the version they have ask for a sharper one; pictures nothing
    /// shows give their slot back. After layout, once per turn.
    pub(crate) fn images_ask(&mut self) {
        if !std::mem::take(&mut self.images.ask) {
            return;
        }
        // What each picture is shown at: the largest box among its nodes, in device pixels.
        let mut want: FxHashMap<ImageKey, [u32; 2]> = FxHashMap::default();
        for (&n, im) in &self.images.nodes {
            if !self.rows.is_live(n) {
                continue;
            }
            let b = self.rows.lbox[n as usize];
            let (ppl, scale) = self.items.get(&self.rows.item[n as usize]).map_or((1.0, 1.0), |it| (it.px_per_logical, it.scale));
            let k = (ppl * scale).max(0.01);
            let px = [(b.w * k).ceil().max(1.0) as u32, (b.h * k).ceil().max(1.0) as u32];
            let w = want.entry(im.key).or_insert([0, 0]);
            *w = [w[0].max(px[0]), w[1].max(px[1])];
        }
        let mut asks = Vec::new();
        for (&key, e) in self.images.entries.iter_mut() {
            let Some(&px) = want.get(&key) else { continue };
            e.want = px;
            if e.pending.is_some() || e.error.is_some() || e.bytes.is_none() {
                continue;
            }
            // A version is sent again only when the view needs more than it has (and never more
            // than half of what the Stage refused).
            let mut need = match e.natural {
                Some(nat) => fit_size(nat, px),
                None => px,
            };
            if let Some(r) = e.refused {
                need = [need[0].min((r[0] / 2).max(1)), need[1].min((r[1] / 2).max(1))];
            }
            let short = match e.sent {
                None => true,
                Some(s) => need[0] > s[0] || need[1] > s[1],
            };
            if short {
                asks.push((key, px));
            }
        }
        asks.sort_unstable_by_key(|a| a.0);
        for (key, px) in asks {
            self.images.request(key, px);
        }
        // Pictures nothing shows give their slot back (`FreeMsg::Surface` returns it); a picture
        // by source also lets its bytes go, and its fetch if it is still on its way.
        let unused: Vec<ImageKey> = self.images.entries.iter().filter(|(_, e)| e.users == 0 && (e.slot.is_some() || e.source.is_some())).map(|(k, _)| *k).collect();
        for key in unused {
            if let Some(e) = self.images.entries.get_mut(&key)
                && let Some(slot) = e.slot.take()
            {
                let bytes = e.sent.take().map_or(0, resident_bytes);
                self.images.resident = self.images.resident.saturating_sub(bytes);
                self.shell.push(lince_wire::ShellRequest::DropImage { slot });
            }
            if self.images.entries.get(&key).is_some_and(|e| e.source.is_some())
                && let Some(e) = self.images.entries.remove(&key)
            {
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

    /// The Stage refused a version (`UiEvent::ImageFailed`): the next is at most half its size.
    pub(crate) fn image_failed(&mut self, slot: u32) {
        self.images.ask = true;
        let Some(e) = self.images.entries.values_mut().find(|e| e.slot == Some(slot)) else { return };
        let bytes = e.sent.map_or(0, resident_bytes);
        e.refused = e.sent.take().or(Some(e.want));
        self.images.resident = self.images.resident.saturating_sub(bytes);
    }

    /// Prims of an image node: the placeholder, then the picture fitted into the box.
    pub(crate) fn image_prims(&self, n: NodeIdx, pos: [f32; 2], size: [f32; 2], node: u32, clip: u32) -> Vec<lince_wire::Prim> {
        let mut out = Vec::new();
        let Some(im) = self.images.nodes.get(&n) else { return out };
        let Some(e) = self.images.entries.get(&im.key) else { return out };
        let (x, y, w, h) = (pos[0], pos[1], size[0], size[1]);
        let rect = match (im.fit, e.natural) {
            (ImageFit::Contain, Some(nat)) => {
                let k = (w / nat[0].max(1) as f32).min(h / nat[1].max(1) as f32);
                let (pw, ph) = (nat[0] as f32 * k, nat[1] as f32 * k);
                [x + (w - pw) * 0.5, y + (h - ph) * 0.5, pw, ph]
            }
            _ => [x, y, w, h],
        };
        if e.average >> 24 != 0 {
            out.push(lince_wire::Prim::rect(lince_wire::Kind::Rect, rect, e.average, 0, lince_wire::StyleId(0), node, clip));
        } else if e.slot.is_none() && e.error.is_none() {
            // Nothing known yet (its bytes are on their way): a neutral placeholder.
            out.push(lince_wire::Prim::rect(lince_wire::Kind::Rect, rect, PENDING, 0, lince_wire::StyleId(0), node, clip));
        }
        if let Some(slot) = e.slot {
            out.push(lince_wire::Prim::surface(lince_wire::Kind::Image, rect, slot, 0xFFFF_FFFF, 0, node, clip));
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

    #[test]
    fn versions_fit_the_view_in_powers_of_two_and_never_exceed_the_picture() {
        assert_eq!(fit_size([4000, 3000], [300, 200]), [512, 384]);
        assert_eq!(fit_size([4000, 3000], [513, 10]), [1024, 768]);
        assert_eq!(fit_size([100, 50], [4000, 4000]), [100, 50], "never above the picture");
        assert_eq!(fit_size([20_000, 10_000], [20_000, 20_000]), [8192, 4096], "at most the Stage's largest side");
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
