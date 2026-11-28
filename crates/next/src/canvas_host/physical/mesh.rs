//! Thumbnails from the completed CPU mesh of a particular assigned item.
use super::*;
use image::RgbaImage;
use lince_world::effect::mesh::Geometry;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Clone)]
pub(super) struct Source {
    report: (u64, u64),
    geometry: Arc<Geometry>,
}

impl Source {
    pub fn read(w: &World, item: ItemId) -> Option<Self> {
        if !w.items.contains_key(&item) || w.cell_source(item).is_some() { return None; }
        let (report, geometry) = w.ext::<crate::effects::Installed>()?.projection_mesh(item)?;
        Some(Self { report, geometry })
    }

    fn same(&self, other: &Self) -> bool {
        self.report == other.report && Arc::ptr_eq(&self.geometry, &other.geometry)
    }
}

struct Entry {
    source: Source,
    generation: Arc<()>,
    started: bool,
    pixels: Option<Arc<RgbaImage>>,
}

struct Job {
    item: ItemId,
    generation: std::sync::Weak<()>,
    answer: Receiver<Option<Arc<RgbaImage>>>,
}

#[derive(Default)]
pub(super) struct Cache {
    pub owners: BTreeMap<String, ItemId>,
    entries: BTreeMap<ItemId, Entry>,
    jobs: Vec<Job>,
}

impl Cache {
    pub fn update(&mut self, owners: BTreeMap<String, ItemId>, sources: BTreeMap<ItemId, Source>) {
        self.owners = owners;
        self.entries.retain(|item, entry| sources.get(item).is_some_and(|s| s.same(&entry.source)));
        for (item, source) in sources {
            self.entries.entry(item).or_insert_with(|| Entry { source, generation: Arc::new(()), started: false, pixels: None });
        }
        self.jobs.retain(|job| {
            let pixels = match job.answer.try_recv() {
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => None,
                Ok(result) => result,
            };
            if let Some(entry) = self.entries.get_mut(&job.item)
                && job.generation.ptr_eq(&Arc::downgrade(&entry.generation)) {
                entry.pixels = pixels;
            }
            false
        });
        // At most two thumbnail jobs, including jobs whose authorization expired.
        for (&item, entry) in self.entries.iter_mut().filter(|(_, e)| !e.started).take(2 - self.jobs.len()) {
            entry.started = true;
            let geometry = entry.source.geometry.clone();
            let (send, answer) = mpsc::channel();
            let generation = Arc::downgrade(&entry.generation);
            let active = generation.clone();
            Handle::current().spawn_blocking(move || {
                if active.strong_count() == 0 { return; }
                let picture = crate::effects::mesh::picture_rgba(&geometry, [90, 90], 0).ok().map(Arc::new);
                let _ = send.send(picture);
            });
            self.jobs.push(Job { item, generation, answer });
        }
    }

    pub fn tile(&self, item: ItemId, rect: [f64; 4], meters: [f64; 2], card: bool) -> Option<Tile> {
        let entry = self.entries.get(&item)?;
        let pixels = entry.pixels.as_ref()?.clone();
        let [x, y, w, h] = rect;
        let longest = meters[0].max(meters[1]);
        let dims = meters.map(|m| (m / longest * 1024.).round().clamp(64., 1024.));
        let edge = (if card { 32.0_f64 } else { 90.0_f64 }).min(w * dims[0] * 0.45).min(h * dims[1]);
        if !edge.is_finite() || edge < 1.0 { return None; }
        // Keep the original origin when the assignment runs over the edge of the surface.
        let rect = [x, y, edge / dims[0], edge / dims[1]];
        Some(Tile { item, report: entry.source.report, pixels, rect })
    }
}

#[derive(Clone)]
pub(super) struct Tile {
    item: ItemId,
    report: (u64, u64),
    pixels: Arc<RgbaImage>,
    pub rect: [f64; 4],
}

impl PartialEq for Tile {
    fn eq(&self, other: &Self) -> bool {
        self.item == other.item && self.report == other.report && self.rect == other.rect
            && Arc::ptr_eq(&self.pixels, &other.pixels)
    }
}

impl Tile {
    /// Composite the straight RGBA thumbnail over a premultiplied RGBA pixel.
    pub fn paint(&self, u: f64, v: f64, pixel: &mut [u8; 4]) {
        let [x, y, width, height] = self.rect;
        let (u, v) = ((u-x)/width, (v-y)/height);
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) { return; }
        let x = (u * f64::from(self.pixels.width())) as u32;
        let y = (v * f64::from(self.pixels.height())) as u32;
        let Some(sample) = self.pixels.get_pixel_checked(x, y) else { return };
        let [r, g, b, alpha] = sample.0;
        if alpha == 0 { return; }
        if alpha == 255 {
            *pixel = sample.0;
            return;
        }
        let alpha = u16::from(alpha);
        for (dest, source) in pixel.iter_mut().zip([r, g, b, 255]) {
            *dest = ((u16::from(source) * alpha + u16::from(*dest) * (255 - alpha) + 127) / 255) as u8;
        }
    }
}
