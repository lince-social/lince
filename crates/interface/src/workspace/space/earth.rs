use super::*;
use crate::adapter::spaces::map::{Maps, view::palette};
use ground::Ground;
use lince_controls::theme::Token;
use lince_map::{
    Coordinate, Tile,
    geometry::{MAX_LATITUDE, WORLD_METERS},
    raster::{GroundCache, Label, SurfaceLayers},
    source::{EarthAccess, MAX_PHOTO_ZOOM, photo_limit},
};
use lince_world::{scale::frame::Rel, terrain::Field};
pub(super) use nucleus::canvas::declaration::space::BrushProfile;
use nucleus::canvas::declaration::space::{Brush, Globe};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

type Decode = tokio::sync::OnceCell<Result<Arc<Data>, Arc<str>>>;
#[derive(Default)]
struct Tiles(RefCell<HashMap<Key, std::sync::Weak<Decode>>>);
impl Tiles {
    fn request(&self, key: Key) -> Arc<Decode> {
        let mut tiles = self.0.borrow_mut();
        if let Some(tile) = tiles.get(&key).and_then(std::sync::Weak::upgrade) {
            return tile;
        }
        if tiles.len() > 256 {
            tiles.retain(|_, v| v.strong_count() != 0);
        }
        let tile = Arc::new(Decode::new());
        tiles.insert(key, Arc::downgrade(&tile));
        tile
    }
}
pub(super) struct Sources(
    pub Maps,
    pub tokio::runtime::Handle,
    pub RefCell<Option<lince_map::Settings>>,
    Tiles,
    Arc<tokio::sync::Semaphore>,
    Arc<GroundCache>,
);

pub(crate) fn connect(w: &mut World, maps: Maps, runtime: tokio::runtime::Handle) {
    let mut changes = maps.changes();
    w.set_ext(Rc::new(Sources(
        maps.clone(),
        runtime.clone(),
        RefCell::default(),
        Tiles::default(),
        Arc::new(tokio::sync::Semaphore::new(4)),
        Arc::default(),
    )));
    let poster = w.poster();
    let task = runtime.spawn(async move {
        loop {
            let revision = *changes.borrow_and_update();
            let result = maps.store().await.map(|store| store.settings().clone());
            poster.post(move |w| {
                let Some(src) = w.ext::<Sources>() else {
                    return;
                };
                if revision != *src.0.changes().borrow() {
                    return;
                }
                let previous = src.2.replace(result.as_ref().ok().cloned());
                let changed = !previous
                    .as_ref()
                    .zip(result.as_ref().ok())
                    .is_some_and(|(a, b)| {
                        a.local_directory == b.local_directory
                            && a.archives == b.archives
                            && a.server == b.server
                            && a.dataset_version == b.dataset_version
                            && a.max_zoom == b.max_zoom
                    });
                if changed
                    || previous.as_ref().is_some_and(|a| {
                        result
                            .as_ref()
                            .is_ok_and(|b| a.earth != b.earth || a.online != b.online)
                    })
                {
                    src.3.0.borrow_mut().clear();
                }
                if let Some(all) = w.ext::<Surfaces>() {
                    for h in all.mounted.borrow().iter() {
                        let mut map = h.earth.borrow_mut();
                        map.set_online(result.as_ref().is_ok_and(|s| s.online));
                        if changed {
                            map.cache.clear();
                        }
                        if let Err(e) = &result {
                            map.status = e.to_string();
                        }
                        drop(map);
                        h.refresh(w);
                        if w.peek(h.menu) == Some(Menu::Layers) {
                            w.set_always(h.menu, Menu::Layers);
                        }
                    }
                }
            });
            if changes.changed().await.is_err() {
                break;
            }
        }
    });
    w.on_cleanup(move |_| task.abort());
}

pub(super) fn configure(
    w: &mut World,
    h: &Rc<Surface>,
    change: impl FnOnce(&mut lince_map::Settings) + Send + 'static,
) {
    let Some(src) = w.ext::<Sources>() else {
        return;
    };
    let maps = src.0.clone();
    let poster = w.poster();
    let item = h.item;
    src.1.spawn(async move {
        if let Err(e) = maps.configure(change).await {
            poster.post(move |w| {
                let Some(all) = w.ext::<Surfaces>() else {
                    return;
                };
                let Some(c) = all
                    .mounted
                    .borrow()
                    .iter()
                    .find(|c| c.item == item)
                    .cloned()
                else {
                    return;
                };
                w.set(c.message, e.to_string());
            });
        }
    });
}

#[derive(Clone, Copy)]
pub(super) enum Tool {
    City,
    Terrain,
    Raise,
    Lower,
    Tunnel,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Patch {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}
impl Patch {
    pub fn at(self, u: f64, v: f64) -> Coordinate {
        let n = (1u32 << self.z) as f64;
        Coordinate::from_normalized((self.x as f64 + u) / n, (self.y as f64 + v) / n)
    }
    pub fn intersects(self, b: &Brush) -> bool {
        let corner = self.at(0., 0.);
        let end = self.at(1., 1.);
        let x = (b.longitude - corner.longitude).rem_euclid(360.);
        let extent = b.radius / (111320. * b.latitude.to_radians().cos().max(0.01));
        (x <= (end.longitude - corner.longitude).rem_euclid(360.) + extent || x >= 360. - extent)
            && b.latitude <= corner.latitude + extent
            && b.latitude >= end.latitude - extent
    }
    pub fn grid(self, steps: usize, plan: &Plan, globe: &Globe, field: &Field) -> [Vec<f64>; 2] {
        let axis: Vec<_> = (0..=steps).map(|i| i as f64 / steps as f64).collect();
        let mut axes = [axis.clone(), axis];
        let n = f64::from(1u32 << self.z);
        let side = WORLD_METERS * self.at(0.5, 0.5).latitude.to_radians().cos() / n;
        let mut refine = |c: Coordinate, radius: f64| {
            if radius <= 0. || radius > 4. * side / steps as f64 {
                return;
            }
            let [x, y] = c.normalized();
            let uv = [
                (x * n - f64::from(self.x) + n * 0.5).rem_euclid(n) - n * 0.5,
                y * n - f64::from(self.y),
            ];
            let r = radius / side;
            if uv.iter().any(|v| *v < -r || *v > 1. + r) {
                return;
            }
            for (axis, centre) in axes.iter_mut().zip(uv) {
                if axis.len() >= steps + 28 {
                    continue;
                }
                for j in -4..=4 {
                    let t = centre + f64::from(j) * r / 4.;
                    if t > 0. && t < 1. {
                        axis.push(t)
                    }
                }
            }
        };
        if plan.clearance < 12. {
            refine(plan.origin, 1.6);
        }
        for b in globe.strokes.iter().rev().filter(|b| b.height != 0.) {
            refine(
                Coordinate {
                    latitude: b.latitude,
                    longitude: b.longitude,
                },
                b.radius,
            );
        }
        if globe.relief {
            for survey in &globe.surveys {
                refine(
                    Coordinate {
                        latitude: survey.centre[0],
                        longitude: survey.centre[1],
                    },
                    f64::from(survey.size[0].max(survey.size[1])) * 0.5 * survey.pitch_m,
                );
            }
        }
        let [a, b] = globe.floor_origin;
        for effect in field.effects.iter().filter(|e| e.enabled) {
            let [x, y] = effect.centre.map(|p| p / 100.);
            let latitude = a - y * 360. / WORLD_METERS;
            let longitude = b + x * 360. / (WORLD_METERS * a.to_radians().cos().max(0.001));
            if latitude.abs() < MAX_LATITUDE {
                refine(
                    Coordinate {
                        latitude,
                        longitude,
                    },
                    effect.extent[0].max(effect.extent[1]) / 100.,
                );
            }
        }
        for axis in &mut axes {
            axis.sort_unstable_by(f64::total_cmp);
            axis.dedup_by(|a, b| (*a - *b).abs() < 1e-10);
        }
        axes
    }
    pub fn parent(self, z: u8) -> Self {
        let k = self.z - z;
        Self {
            z,
            x: self.x >> k,
            y: self.y >> k,
        }
    }
    pub(super) fn containing(c: Coordinate, z: u8) -> (Self, [f64; 2]) {
        let n = f64::from(1u32 << z);
        let [x, y] = c.normalized();
        let (x, y) = (x.rem_euclid(1.) * n, (y * n).clamp(0., n - 1e-9));
        (
            Self {
                z,
                x: x as u32,
                y: y as u32,
            },
            [x.fract(), y.fract()],
        )
    }
    pub fn sub(self, parent: Self, u: f64, v: f64) -> [f64; 2] {
        let n = 1u32 << (self.z - parent.z);
        [
            (f64::from(self.x - parent.x * n) + u) / f64::from(n),
            (f64::from(self.y - parent.y * n) + v) / f64::from(n),
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Kind {
    City(Style),
    Photo,
    Elevation,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Key(Kind, Patch);

impl Key {
    fn permits(self, access: EarthAccess) -> bool {
        let (enabled, limit) = match self.0 {
            Kind::City(_) => (access.streets, 12),
            Kind::Photo => (access.photo, 9),
            Kind::Elevation => (access.elevation, 9),
        };
        enabled && (!access.metered || self.1.z <= limit)
    }
}

pub(super) struct Composite {
    pub mix: u8,
    pub strokes: Vec<Brush>,
    pub sources: [(Patch, Arc<[u32]>); 2],
    pub pixels: Arc<[u32]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct Style {
    base: [u32; 3],
    extra: [u32; 3],
    layers: SurfaceLayers,
}

struct CaptionEntry {
    ink: [u32; 2],
    last_used: u64,
    image: Arc<lince_map::vector::Caption>,
}

#[derive(Default)]
struct Captions {
    tick: u64,
    bytes: usize,
    entries: HashMap<String, CaptionEntry>,
}

impl Captions {
    fn get(&mut self, name: &str, ink: [u32; 2]) -> Option<Arc<lince_map::vector::Caption>> {
        self.tick = self.tick.saturating_add(1);
        if let Some(entry) = self.entries.get_mut(name)
            && entry.ink == ink
        {
            entry.last_used = self.tick;
            return Some(entry.image.clone());
        }
        let image = Arc::new(lince_map::vector::caption(name, ink[0], ink[1])?);
        if let Some(old) = self.entries.remove(name) {
            self.bytes -= std::mem::size_of_val(&*old.image.texels);
        }
        let bytes = std::mem::size_of_val(&*image.texels);
        while self.entries.len() >= 96 || self.bytes + bytes > 8 * 1024 * 1024 {
            let key = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_used)?
                .0
                .clone();
            let old = self.entries.remove(&key)?;
            self.bytes -= std::mem::size_of_val(&*old.image.texels);
        }
        self.entries.insert(
            name.to_owned(),
            CaptionEntry {
                ink,
                last_used: self.tick,
                image: image.clone(),
            },
        );
        self.bytes += bytes;
        Some(image)
    }
}

#[derive(Default)]
pub(super) struct Map {
    cache: HashMap<Key, (Arc<Data>, u64, Arc<Decode>)>,
    waiting: HashMap<Key, (u64, tokio::task::JoinHandle<()>)>,
    pub composites: RefCell<HashMap<Patch, Composite>>,
    glyphs: RefCell<Captions>,
    retry: Option<Instant>,
    attempts: HashMap<Key, u8>,
    misses: HashMap<Key, Instant>,
    pub theme: [u32; 3],
    pub live: u32,
    style: Style,
    clock: u64,
    weights: HashMap<Key, usize>,
    pub range: f64,
    pub online: bool,
    pub city_mix: u8,
    source_max: Option<u8>,
    access: EarthAccess,
    pub status: String,
    pub coverage: String,
    pub completed: u64,
    pub cancelled: u64,
    pub retries: u64,
    pub peak: usize,
}
impl Drop for Map {
    fn drop(&mut self) {
        self.pause();
    }
}

pub(super) struct Data {
    pub pages: Vec<Arc<[u32]>>,
    pub pixels: Arc<[u32]>,
    pub labels: Vec<Label>,
    pub mesh: lince_map::vector::Mesh,
    pub outlines: Vec<lince_map::raster::HeightOutline>,
    heights: Vec<f32>,
}

fn shrink(source: &[u32]) -> Arc<[u32]> {
    let side = source.len().isqrt();
    let mut result = Vec::with_capacity(source.len() / 4);
    for rows in source.chunks_exact(2 * side) {
        for x in (0..side).step_by(2) {
            let pixels = [rows[x], rows[x + 1], rows[x + side], rows[x + 1 + side]];
            let sum = |mask: u32| pixels.iter().map(|v| v & mask).sum::<u32>() >> 2 & mask;
            result.push(0xff000000 | sum(0xff00ff) | sum(0xff00));
        }
    }
    result.into()
}

fn brightness(pixel: u32) -> u8 {
    let [r, g, b, _] = pixel.to_le_bytes().map(u16::from);
    ((r + 2 * g + b + 2) >> 2) as u8
}

fn chroma(pixel: u32) -> u16 {
    let [r, g, b, _] = pixel.to_le_bytes().map(i32::from);
    let co = (r - b + 257) >> 1;
    let cg = (2 * g - r - b + 514) >> 2;
    u16::from_le_bytes([co.min(255) as u8, cg.min(255) as u8])
}

fn photo_pages(levels: &[Arc<[u32]>]) -> Vec<Arc<[u32]>> {
    let mut packed = Vec::with_capacity(levels[0].len() / 2 + 1);
    let mut starts = Vec::new();
    for pair in levels.windows(2) {
        if pair[0].len() >= 1024 {
            starts.push(packed.len());
        }
        packed.extend(
            pair[0]
                .chunks_exact(4)
                .map(|pixels| u32::from_le_bytes(std::array::from_fn(|i| brightness(pixels[i])))),
        );
        packed.extend(pair[1].chunks(2).map(|pixels| {
            u32::from(chroma(pixels[0]))
                | (pixels.get(1).map_or(0, |&p| u32::from(chroma(p))) << 16)
        }));
    }
    packed.push(levels.last().unwrap()[0]);
    starts
        .into_iter()
        .map(|i| Arc::from(&packed[i..]))
        .collect()
}

fn indexed_pages(levels: &[Arc<[u32]>]) -> Vec<Arc<[u32]>> {
    let bucket =
        |p: u32| (((p & 0xf8) << 7) | ((p & 0xf800) >> 6) | ((p & 0xf80000) >> 19)) as usize;
    let mut bins = vec![[0u32; 4]; 32768];
    let mut used = Vec::new();
    for &pixel in levels.iter().flat_map(|v| v.iter()) {
        let k = bucket(pixel);
        let b = &mut bins[k];
        if b[3] == 0 {
            used.push(k);
        }
        let [r, g, bv, _] = pixel.to_le_bytes();
        b[0] += u32::from(r);
        b[1] += u32::from(g);
        b[2] += u32::from(bv);
        b[3] += 1;
    }
    used.sort_unstable_by_key(|&i| std::cmp::Reverse(bins[i][3]));
    let mean = |i: usize| {
        let [r, g, b, n] = bins[i];
        [r, g, b].map(|v| ((v + n / 2) / n) as u8)
    };
    let mut palette = [0u32; 256];
    let mut codes = vec![0u8; bins.len()];
    for (i, &k) in used.iter().take(256).enumerate() {
        let [r, g, b] = mean(k);
        palette[i] = u32::from_le_bytes([r, g, b, 255]);
        codes[k] = i as u8;
    }
    for &k in used.iter().skip(256) {
        let [r, g, b] = mean(k);
        let d = |a: u8, b: u8| i32::from(a.abs_diff(b)).pow(2);
        codes[k] = (0..256)
            .min_by_key(|&i| {
                let [x, y, z, _] = palette[i].to_le_bytes();
                d(x, r) + d(y, g) + d(z, b)
            })
            .unwrap() as u8;
    }
    let mut words = Vec::new();
    let mut pages = Vec::new();
    for level in levels.iter().rev() {
        words.extend(level.rchunks(4).map(|chunk| {
            let mut bytes = [0; 4];
            for (dst, &pixel) in bytes.iter_mut().zip(chunk) {
                *dst = codes[bucket(pixel)];
            }
            u32::from_le_bytes(bytes)
        }));
        if level.len() >= 1024 {
            let mut page = Vec::with_capacity(256 + words.len());
            page.extend_from_slice(&palette);
            page.extend(words.iter().rev().copied());
            pages.push(Arc::from(page));
        }
    }
    pages.reverse();
    pages
}

const RESIDENT: usize = 64 * 1024 * 1024;

impl Data {
    fn bytes(&self) -> usize {
        use std::mem::size_of_val;
        size_of_val(self.pixels.as_ref())
            + self
                .pages
                .iter()
                .map(|a| size_of_val(a.as_ref()))
                .sum::<usize>()
            + size_of_val(&self.heights[..])
            + size_of_val(&self.mesh.vertices[..])
            + size_of_val(&self.mesh.indices[..])
            + size_of_val(&self.labels[..])
            + self
                .labels
                .iter()
                .map(|s| s.name.len() + s.road.bytes())
                .sum::<usize>()
            + size_of_val(&self.outlines[..])
            + self
                .outlines
                .iter()
                .map(|s| size_of_val(&s.path[..]))
                .sum::<usize>()
    }
    fn decode(key: Key, tile: Tile, bytes: &[u8], parsed: &GroundCache) -> Result<Self, String> {
        let mut data = Self::read(key, tile, bytes, parsed)?;
        if !data.pixels.is_empty() {
            let mut pixels = data.pixels.clone();
            let mut levels = Vec::new();
            loop {
                if pixels.len() == 256 * 256 {
                    data.pixels = pixels.clone();
                }
                levels.push(pixels.clone());
                if pixels.len() == 1 {
                    break;
                }
                pixels = shrink(&pixels);
            }
            data.pages = if matches!(key.0, Kind::City(_)) {
                indexed_pages(&levels)
            } else {
                photo_pages(&levels)
            };
        }
        Ok(data)
    }

    fn read(
        Key(kind, patch): Key,
        tile: Tile,
        bytes: &[u8],
        parsed: &GroundCache,
    ) -> Result<Self, String> {
        if let Kind::City(theme) = kind {
            let extra = (patch.z - tile.z).min(4);
            let parent = patch.parent(tile.z + extra);
            let p = [parent.x - (tile.x << extra), parent.y - (tile.y << extra)];
            let mut colors = palette(theme.base);
            for (colour, slot) in theme.extra.into_iter().zip([
                &mut colors.water,
                &mut colors.nature,
                &mut colors.roads,
            ]) {
                if colour != 0 {
                    *slot = colour.to_le_bytes()
                }
            }
            let lince_map::vector::Ground {
                pixels,
                labels,
                outlines,
                mesh,
            } = parsed.scaled_ground(
                tile,
                extra,
                p,
                bytes,
                colors,
                theme.layers,
                if patch.z >= 14 { 2 } else { 1 },
            )?;
            return Ok(Self {
                pages: Default::default(),
                pixels,
                labels,
                mesh,
                outlines,
                heights: vec![],
            });
        }
        let reader =
            image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::WebP);
        let (width, height) = reader.into_dimensions().map_err(|e| e.to_string())?;
        if width != height || !(2..=1024).contains(&width) {
            return Err("Invalid Earth tile dimensions".into());
        }
        let image = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP)
            .map_err(|e| e.to_string())?
            .into_rgb8();
        let mut out = Self {
            pages: Default::default(),
            pixels: Arc::default(),
            labels: vec![],
            mesh: Default::default(),
            outlines: vec![],
            heights: vec![],
        };
        if kind == Kind::Elevation {
            out.heights = image
                .pixels()
                .map(|pixel| {
                    let [r, g, b] = pixel.0;
                    (r as f32 * 256. + g as f32 + b as f32 / 256. - 32768.).clamp(-11000., 9000.)
                })
                .collect();
        } else {
            let image = if matches!(width, 256 | 512) {
                image
            } else {
                let side = if width > 256 { 512 } else { 256 };
                image::imageops::resize(&image, side, side, image::imageops::FilterType::Lanczos3)
            };
            out.pixels = image
                .pixels()
                .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255]))
                .collect();
        }
        Ok(out)
    }
    fn sample(&self, [u, v]: [f64; 2]) -> f64 {
        let n = self.heights.len().isqrt();
        let coord = |x: f64| (x * n as f64 - 0.5).clamp(0., (n - 1) as f64);
        let (x, y) = (coord(u), coord(v));
        let a = x as usize;
        let b = (a + 1).min(n - 1);
        let mix = |i: usize| {
            self.heights[i * n + a] as f64 * (1. - x.fract())
                + self.heights[i * n + b] as f64 * x.fract()
        };
        mix(y as usize) * (1. - y.fract()) + mix((y as usize + 1).min(n - 1)) * y.fract()
    }
}

fn backoff(error: &str, attempt: u8) -> u64 {
    if error.contains("404") || error.contains("No coverage") {
        return 900;
    }
    let base = if error.contains("429") {
        60
    } else if error.contains("timed out") {
        6
    } else {
        3
    };
    (base << attempt.min(7)).min(600)
}

async fn load(
    maps: Maps,
    key: Key,
    online: bool,
    parsed: Arc<GroundCache>,
) -> Result<Data, Arc<str>> {
    let Key(kind, p) = key;
    let store = maps.store().await?;
    let (name, z) = match kind {
        Kind::City(_) => ("osm", 14),
        Kind::Photo => ("sat", MAX_PHOTO_ZOOM),
        Kind::Elevation => ("dem", 12),
    };
    let limit = store.settings().max_zoom;
    let limit = if kind == Kind::Photo {
        photo_limit(limit)
    } else {
        limit
    };
    let Patch { z, x, y } = p.parent(z.min(p.z).min(limit));
    let t = Tile { z, x, y };
    if let Some(bytes) = lince_map::samples::earth(name, t) {
        return maps
            .render(move || Data::decode(key, t, bytes, &parsed))
            .await;
    }
    let online = online && key.permits(store.settings().earth);
    let bytes = match kind {
        Kind::City(_) => store.local_or_load(t, online).await?,
        _ => store.surface(t, kind == Kind::Elevation, online).await?,
    };
    if bytes.is_empty() {
        return Err("No coverage".into());
    }
    maps.render(move || Data::decode(key, t, &bytes, &parsed))
        .await
}

#[derive(Clone)]
pub(super) struct Plan {
    pub origin: Coordinate,
    pub clearance: f64,
    pub patches: Vec<Patch>,
    pub frame: Rel,
    pub body: lince_world::scale::geodesy::Ellipsoid,
    pub range: f64,
}

impl Plan {
    pub fn union(plans: &[&Self]) -> Option<Self> {
        let mut merged = Self::clone(*plans.first()?);
        merged.patches.clear();
        let mut seen = HashSet::new();
        let count = plans.iter().map(|p| p.patches.len()).max().unwrap_or(0);
        for i in 0..count {
            for plan in plans {
                if let Some(&p) = plan.patches.get(i)
                    && seen.insert(p)
                {
                    merged.patches.push(p);
                }
                merged.clearance = merged.clearance.min(plan.clearance);
            }
        }
        Some(merged)
    }

    pub fn new(s: &Space, v: &View, aspect: f64) -> Option<Self> {
        Self::above(s, v, aspect, 0., 768.)
    }
    pub fn above(
        s: &Space,
        v: &View,
        aspect: f64,
        ground: f64,
        screen_height: f64,
    ) -> Option<Self> {
        let g = Ground::at(s, v)?;
        let [lat, lon, h] = g.at;
        if (s.diorama(v.node) && v.distance < 2000.)
            || lat.abs() > MAX_LATITUDE
            || h > 6_000_000.
            || s.nodes[v.node].form != Form::Frame && s.nodes[v.node].form != Form::Body
        {
            return None;
        }
        let frame = Rel {
            trans: V::ZERO,
            rot: navigation::rotation(v).conjugate(),
            scale: 1.,
        };
        let frame = Rel {
            trans: frame.rot.rotate(g.frame.trans - navigation::eye(v)),
            rot: frame.rot * g.frame.rot,
            scale: 1.,
        };
        let clearance = (h - ground).max(0.);
        let range = if s.globe.range == 0 {
            ((h.max(0.) * (12756274. + h)).sqrt() + 2500.).max(3500.)
        } else {
            f64::from(s.globe.range)
        }
        .max(clearance * (1.5 + 0.4 * aspect));
        let origin = Coordinate {
            latitude: lat,
            longitude: lon,
        };
        let m = WORLD_METERS * lat.to_radians().cos();
        let half = (v.fov.to_radians() * 0.5).tan();
        let focal = screen_height * 0.5 / half;
        let projected = (256. * 1.6 / focal).clamp(0.28, 1.5);
        let z = (m / (clearance.max(10.) * projected))
            .log2()
            .round()
            .clamp(2., s.globe.detail as f64) as u8;
        let anchor = Patch::containing(origin, z).0;
        let mut candidates = vec![(0_f64, anchor)];
        let mut inner: Option<(i64, i64)> = None;
        let mut included = HashSet::from([anchor]);
        for level in (1..=z).rev() {
            let n = 1u32 << level;
            let (a, _) = Patch::containing(origin, level);
            let x0 = (i64::from(a.x) - 1).div_euclid(2) * 2;
            let y0 = (i64::from(a.y) - 1).div_euclid(2) * 2;
            let side = m / f64::from(n);
            for x in x0..x0 + 4 {
                for y in y0..y0 + 4 {
                    if !(0..i64::from(n)).contains(&y) {
                        continue;
                    }
                    if let Some((ix, iy)) = inner
                        && (x - ix).rem_euclid(i64::from(n)) < 2
                        && (iy..iy + 2).contains(&y)
                    {
                        continue;
                    }
                    let patch = Patch {
                        z: level,
                        x: x.rem_euclid(i64::from(n)) as u32,
                        y: y as u32,
                    };
                    let c = patch.at(0.5, 0.5);
                    let p = frame.apply(g.body.site([c.latitude, c.longitude, ground]).trans);
                    let r = side * 0.85
                        + if s.globe.relief {
                            (side * 0.4).min(3000.)
                        } else {
                            0.
                        };
                    let d = p.length();
                    if d - r > range
                        || p.z > r
                        || p.x.abs() > r + (-p.z + r) * half * aspect
                        || p.y.abs() > r + (-p.z + r) * half
                    {
                        continue;
                    }
                    if included.insert(patch) {
                        candidates.push((d + p.x.abs() * 0.5, patch));
                    }
                }
            }
            inner = Some((x0.div_euclid(2), y0.div_euclid(2)));
            if side > range * 1.5 {
                break;
            }
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        Some(Self {
            origin,
            clearance,
            patches: candidates.into_iter().map(|p| p.1).collect(),
            frame,
            body: g.body,
            range,
        })
    }
}

pub(super) fn metres(lat: f64, lon: f64, a: f64, b: f64) -> [f64; 2] {
    [
        ((lon - b + 180.).rem_euclid(360.) - 180.) * (WORLD_METERS / 360.) * a.to_radians().cos(),
        (a - lat) * (WORLD_METERS / 360.),
    ]
}

fn weight(b: &Brush, c: Coordinate) -> f64 {
    let [x, y] = metres(c.latitude, c.longitude, b.latitude, b.longitude);
    let (sin, cos) = b.profile.heading_deg.to_radians().sin_cos();
    let major = x * cos + y * sin;
    let minor = (y * cos - x * sin) / b.profile.aspect;
    let t = ((1. - major.hypot(minor) / b.radius) / b.profile.feather).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn survey_height(
    s: &nucleus::canvas::declaration::space::Survey,
    lat: f64,
    lon: f64,
    base: f64,
) -> f64 {
    let [dx, dy] = metres(lat, lon, s.centre[0], s.centre[1]);
    let [w, h] = s.size.map(|n| f64::from(n) - 1.);
    let x = dx / s.pitch_m + w * 0.5;
    let y = dy / s.pitch_m + h * 0.5;
    let edge = x.min(w - x).min(y).min(h - y);
    if edge <= 0. {
        return base;
    }
    let i = y.floor() as usize * usize::from(s.size[0]) + x.floor() as usize;
    let row =
        |j: usize| f64::from(s.msl_m[j]) * (1. - x.fract()) + f64::from(s.msl_m[j + 1]) * x.fract();
    let z = row(i) * (1. - y.fract()) + row(i + usize::from(s.size[0])) * y.fract();
    let t = edge.min(1.);
    base + (z - base) * t * t * (3. - 2. * t)
}

pub(super) fn mix_at(globe: &Globe, c: Coordinate, mix: u8) -> f64 {
    let mut value = f64::from(mix) / 16.;
    for b in &globe.strokes {
        if let Some(city) = b.city {
            value += (f64::from(u8::from(city)) - value) * weight(b, c);
        }
    }
    value
}

pub(super) fn painted(globe: &Globe, c: Coordinate) -> bool {
    mix_at(globe, c, if globe.city { 16 } else { 0 }) >= 0.5
}

impl Map {
    pub fn set_mix(&mut self, globe: &Globe, plan: Option<&Plan>) {
        let Some(plan) = plan else {
            self.range = 0.;
            return;
        };
        self.range = plan.range;
        if globe.automatic {
            let edge = if self.city_mix > 0 { 6800. } else { 6500. };
            self.city_mix = (((edge - plan.clearance) / 2600.).clamp(0., 1.) * 16.).round() as u8;
        } else {
            self.city_mix = if globe.city { 16 } else { 0 };
        }
    }
    pub fn style_for(&self, globe: &Globe) -> Globe {
        let mut style = globe.clone();
        if style.automatic {
            style.city = self.city_mix > 0;
        }
        style
    }

    pub fn set_online(&mut self, online: bool) {
        self.pause();
        self.weights.clear();
        self.misses.clear();
        self.attempts.clear();
        self.retry = None;
        self.status.clear();
        self.online = online;
    }

    pub fn pause(&mut self) {
        self.composites.borrow_mut().clear();
        self.glyphs.replace(Captions::default());
        for (_, (_, handle)) in self.waiting.drain() {
            handle.abort()
        }
    }
    pub fn height(&self, s: &Space, field: &Field, lat: f64, lon: f64) -> f64 {
        let mut h = 0.;
        if s.globe.relief && lat.abs() <= MAX_LATITUDE {
            let c = Coordinate {
                latitude: lat,
                longitude: lon,
            };
            let (p, _) = Patch::containing(c, 12);
            for z in (1..=12).rev() {
                if let Some((data, _, _)) = self.cache.get(&Key(Kind::Elevation, p.parent(z))) {
                    h = data.sample(Patch::containing(c, z).1);
                    break;
                }
            }
        }
        if s.globe.relief {
            for survey in &s.globe.surveys {
                h = survey_height(survey, lat, lon, h);
            }
        }
        if !field.effects.is_empty() {
            let a = s.globe.floor_origin;
            let [x, y] = metres(lat, lon, a[0], a[1]);
            h += field.height(x * 100., y * 100.) / 100.;
        }
        for b in &s.globe.strokes {
            if b.height != 0. {
                h += b.height
                    * weight(
                        b,
                        Coordinate {
                            latitude: lat,
                            longitude: lon,
                        },
                    );
            }
        }
        h
    }
    pub fn volumes(&self, s: &Space, field: &Field) -> Vec<lince_wire::scale::SurfaceVolume> {
        let [lat, lon] = s.globe.floor_origin;
        s.globe
            .strokes
            .iter()
            .filter(|b| b.profile.tunnel)
            .map(|b| {
                let [x, y] = metres(b.latitude, b.longitude, lat, lon);
                let top = self.height(s, field, b.latitude, b.longitude) - b.height;
                lince_wire::scale::SurfaceVolume {
                    centre: [100. * x, 100. * y, 100. * top - 28.],
                    half: [b.radius * 21., b.radius * b.profile.aspect * 102., 28.],
                    east_scale: b.latitude.to_radians().cos().max(0.001)
                        / lat.to_radians().cos().max(0.001),
                    heading: b.profile.heading_deg.to_radians(),
                }
            })
            .collect()
    }
    pub fn sample_colour(&self, globe: &Globe, c: Coordinate) -> u32 {
        let city = painted(&self.style_for(globe), c);
        let p = Patch::containing(c, globe.detail).0;
        if let Some((parent, tile)) = self.image(p, city) {
            let [u, v] = Patch::containing(c, parent.z).1;
            let [r, g, b, _] =
                tile.pixels[(v * 256.) as usize * 256 + (u * 256.) as usize].to_le_bytes();
            return u32::from_be_bytes([0, r, g, b]);
        }
        super::render::marble(c.latitude, c.longitude)
    }

    pub fn caption(&self, label: &Label) -> Option<Arc<lince_map::vector::Caption>> {
        let ink = [self.caption_ink(label.rank), self.theme[0] | 0xff000000];
        self.glyphs.borrow_mut().get(&label.name, ink)
    }

    pub fn caption_ink(&self, rank: u8) -> u32 {
        let [ground, ink, accent] = self.style.base.map(u32::to_le_bytes);
        let (tint, weight) = match rank {
            0 => (ground, 3),
            1 | 2 => (ground, 7),
            6 => (accent, 46),
            _ => (ground, 14),
        };
        let mut colour = [255u8; 4];
        for i in 0..3 {
            colour[i] =
                ((u32::from(ink[i]) * (100 - weight) + u32::from(tint[i]) * weight) / 100) as u8;
        }
        u32::from_le_bytes(colour)
    }

    pub fn building_ink(&self) -> u32 {
        self.style
            .layers
            .footprint
            .map(u32::from_le_bytes)
            .unwrap_or(self.theme[1])
    }

    pub fn image(&self, p: Patch, city: bool) -> Option<(Patch, &Data)> {
        let kind = if city {
            Kind::City(self.style)
        } else {
            Kind::Photo
        };
        (1..=p.z).rev().find_map(|z| {
            let k = p.parent(z);
            self.cache
                .get(&Key(kind, k))
                .map(|(a, _, _)| (k, a.as_ref()))
        })
    }

    fn progress(&self, plan: &Plan, globe: &Globe, wanted: &[Key]) -> String {
        let city = painted(globe, plan.origin);
        let layer = if city { "City" } else { "Terrain" };
        let kind = if city {
            Kind::City(self.style)
        } else {
            Kind::Photo
        };
        let zoom = plan.patches.iter().map(|p| p.z).max().unwrap_or(1);
        let target = wanted
            .iter()
            .filter(|k| k.0 == kind)
            .map(|k| k.1.z)
            .max()
            .unwrap_or(zoom);
        let focus = Patch::containing(plan.origin, zoom).0;
        let mut total = 0;
        let mut complete = 0;
        let mut missing = 0;
        for k in wanted.iter().filter(|k| k.0 == kind && k.1.z == target) {
            total += 1;
            if self.cache.contains_key(k) {
                complete += 1;
            } else if self.misses.contains_key(k) {
                missing += 1;
            }
        }
        if complete + missing < total {
            return format!("{layer} · Refining z{target} · {complete}/{total}");
        }
        match self.image(focus, city) {
            Some((p, _)) if p.z == target && missing == 0 => format!("{layer} · z{target}"),
            Some((p, _)) if p.z == target => format!("{layer} · z{target} · partial"),
            Some((p, _)) => format!("{layer} · z{} of z{target}", p.z),
            None if missing > 0 => format!("{layer} · No local detail here"),
            None => format!("{layer} · Loading"),
        }
    }

    pub fn resident(&self) -> usize {
        self.cache
            .values()
            .map(|(v, _, _)| v.bytes())
            .sum::<usize>()
            + self.glyphs.borrow().bytes
    }

    fn reclaim(&mut self) {
        let mut bytes = self.resident();
        if self.cache.len() > 144 || bytes > RESIDENT {
            let mut by_age: Vec<_> = self
                .cache
                .iter()
                .map(|(&k, (v, stamp, _))| (*stamp, k, v.bytes()))
                .collect();
            by_age.sort_unstable_by_key(|&(stamp, _, _)| stamp);
            for (_, k, size) in by_age {
                if self.cache.len() <= 144 && bytes <= RESIDENT {
                    break;
                }
                self.cache.remove(&k);
                bytes -= size;
            }
        }
        self.peak = self.peak.max(bytes);
    }

    fn demand(&mut self, plan: &Plan, globe: &Globe) -> Vec<Key> {
        let mut out = vec![];
        let mut seen = HashSet::new();
        for (i, &p) in plan.patches.iter().enumerate() {
            let mut want = |kind, level: u8| {
                let max = match kind {
                    Kind::City(_) => self.source_max.map_or(level, |z| z + 4),
                    Kind::Photo => self.source_max.map_or(level, photo_limit),
                    Kind::Elevation => self.source_max.unwrap_or(level),
                };
                let k = Key(kind, p.parent(p.z.min(level.min(max))));
                if seen.insert(k) {
                    out.push(k)
                }
            };
            if globe.relief {
                if i < 8 && p.z > 9 {
                    want(Kind::Elevation, 9)
                }
                want(Kind::Elevation, 12)
            }
            let city = painted(globe, p.at(0.5, 0.5));
            let both = globe
                .strokes
                .iter()
                .any(|b| b.city.is_some() && p.intersects(b));
            if city || both {
                if self.access.metered && p.z > 12 {
                    want(Kind::City(self.style), 12);
                }
                if i < 16 && p.z > 14 {
                    want(Kind::City(self.style), 14);
                }
                want(Kind::City(self.style), globe.detail);
            }
            if globe.automatic || !city || both || self.image(p, true).is_none() {
                if i < 8 {
                    if p.z > 6 {
                        want(Kind::Photo, 6)
                    }
                    if p.z > 9 {
                        want(Kind::Photo, 9)
                    }
                }
                want(Kind::Photo, 12);
                if (!city || both) && p.z > 12 {
                    let limit =
                        p.z.min(MAX_PHOTO_ZOOM)
                            .min(self.source_max.map_or(MAX_PHOTO_ZOOM, photo_limit));
                    let best = (13..=limit)
                        .rev()
                        .find(|&z| self.cache.contains_key(&Key(Kind::Photo, p.parent(z))))
                        .unwrap_or(12);
                    if best > 12 {
                        want(Kind::Photo, best);
                    }
                    if best < limit {
                        want(
                            Kind::Photo,
                            if best == 12 { 13 } else { limit.min(best + 2) },
                        );
                        if best + 1 < limit
                            && best > 12
                            && self
                                .misses
                                .contains_key(&Key(Kind::Photo, p.parent(best + 2)))
                        {
                            want(Kind::Photo, best + 1);
                        }
                    }
                }
            }
        }
        out.truncate(112);
        self.weights.retain(|k, _| seen.contains(k));
        let mut budget = RESIDENT.saturating_sub(self.glyphs.borrow().bytes);
        for (i, k) in out.iter().enumerate() {
            let cost = if let Some((d, _, _)) = self.cache.get(k) {
                let bytes = d.bytes();
                self.weights.insert(*k, bytes);
                bytes
            } else {
                self.weights.get(k).copied().unwrap_or(0)
            };
            if cost > budget {
                out.truncate(i);
                break;
            }
            budget -= cost;
        }
        out
    }
}

impl Surface {
    pub(super) fn stream(self: &Rc<Self>, w: &mut World, plan: Option<&Plan>) {
        let mut map = self.earth.borrow_mut();
        let Some(plan) = plan else {
            map.pause();
            return;
        };
        let theme = w.theme_of(self.item);
        let colour = |t: Token| theme.colours[t as usize];
        let base = [
            colour(Token::CanvasBackground),
            colour(Token::Ink),
            colour(Token::Accent),
        ];
        let declaration = self.data.borrow();
        let globe = &declaration.globe;
        map.set_mix(globe, Some(plan));
        let g = &map.style_for(globe);
        map.style = Style {
            base,
            extra: [
                colour(Token::MapWater),
                colour(Token::MapGreen),
                colour(Token::MapRoad),
            ],
            layers: SurfaceLayers {
                footprint: Some(colour(Token::MapBuilding))
                    .filter(|v| *v != 0)
                    .map(u32::to_le_bytes),
                hide_buildings: !g.buildings,
                tagged_heights: g.tagged_heights,
                hide_places: !g.places,
                hide_symbols: !g.symbols,
                hide_streets: !g.labels,
            },
        };
        map.theme = [
            base[0],
            base[1],
            Some(colour(Token::MapRoute))
                .filter(|v| *v != 0)
                .unwrap_or(base[2]),
        ];
        map.live = colour(Token::MapLive);
        map.range = plan.range;
        let Some(src) = w.ext::<Sources>() else {
            return;
        };
        if let Some(settings) = src.2.borrow().as_ref()
            && map.online != settings.online
        {
            map.set_online(settings.online);
        }
        map.source_max = src.2.borrow().as_ref().map(|s| s.max_zoom);
        map.access = src.2.borrow().as_ref().map(|s| s.earth).unwrap_or_default();
        let access = map.access;
        let wanted = map.demand(plan, g);
        let online = map.online;
        map.clock += 1;
        let generation = map.clock;
        map.composites
            .borrow_mut()
            .retain(|p, _| plan.patches.contains(p));
        let waiting = map.waiting.len();
        map.waiting.retain(|key, (_, handle)| {
            if !wanted.contains(key) {
                handle.abort();
                false
            } else {
                true
            }
        });
        let cancelled = waiting - map.waiting.len();
        map.cancelled += cancelled as u64;
        let now = Instant::now();
        map.misses.retain(|key, until| {
            wanted.contains(key) && (!online || !key.permits(access) || *until > now)
        });
        map.attempts.retain(|key, _| wanted.contains(key));
        map.coverage = map.progress(plan, g, &wanted);
        if online
            && let Some(&until) = map
                .misses
                .iter()
                .filter(|(k, _)| k.permits(access))
                .map(|(_, until)| until)
                .min()
            && map.retry.is_none_or(|t| t > until)
        {
            map.retry = Some(until);
            let h = Rc::downgrade(self);
            w.after(
                until.saturating_duration_since(now).as_nanos() as u64 + 1_000_000,
                move |w| {
                    if let Some(h) = h.upgrade()
                        && h.earth.borrow().retry == Some(until)
                    {
                        h.earth.borrow_mut().retry = None;
                        h.refresh(w);
                    }
                },
            );
        }
        let mut pending = vec![];
        for key in wanted {
            if let Some((_, stamp, _)) = map.cache.get_mut(&key) {
                *stamp = generation
            } else if !map.waiting.contains_key(&key) && !map.misses.contains_key(&key) {
                pending.push(key)
            }
        }
        map.reclaim();
        for key in pending.into_iter().take(4 - map.waiting.len()) {
            let maps = src.0.clone();
            let poster = w.poster();
            let item = self.item;
            let request = src.3.request(key);
            let admission = src.4.clone();
            let parsed = src.5.clone();
            if map.attempts.contains_key(&key) {
                map.retries += 1;
            }
            let task = src.1.spawn(async move {
                let result = request
                    .get_or_init(|| async move {
                        let _permit = admission
                            .acquire_owned()
                            .await
                            .map_err(|_| Arc::<str>::from("Map service closed"))?;
                        load(maps, key, online, parsed).await.map(Arc::new)
                    })
                    .await
                    .clone();
                poster.post(move |w| {
                    let Some(all) = w.ext::<Surfaces>() else {
                        return;
                    };
                    let Some(h) = all
                        .mounted
                        .borrow()
                        .iter()
                        .find(|h| h.item == item)
                        .cloned()
                    else {
                        return;
                    };
                    let mut m = h.earth.borrow_mut();
                    if m.waiting
                        .get(&key)
                        .is_none_or(|(ticket, _)| *ticket != generation)
                        || m.online != online
                    {
                        return;
                    }
                    m.waiting.remove(&key);
                    match result {
                        Ok(data) => {
                            m.completed += 1;
                            let clock = m.clock;
                            m.cache.insert(key, (data, clock, request));
                            m.attempts.remove(&key);
                            if m.misses.is_empty() {
                                m.status.clear();
                            }
                        }
                        Err(e) => {
                            if !(key.0 == Kind::Photo
                                && key.1.z > 12
                                && (e.contains("404") || e.contains("No local surface coverage")))
                            {
                                m.status = e.to_string();
                            }
                            let attempt = m.attempts.entry(key).or_default();
                            let seconds = backoff(&e, *attempt);
                            *attempt = attempt.saturating_add(1);
                            m.misses
                                .insert(key, Instant::now() + Duration::from_secs(seconds));
                        }
                    }
                    drop(m);
                    if matches!(key.0, Kind::Elevation) && !h.moving.get() && !h.flat.get() {
                        let prior = h.camera.borrow().clone();
                        h.constrain();
                        if (navigation::eye(&prior) - navigation::eye(&h.camera.borrow())).length()
                            > 0.0001
                        {
                            h.seek.set(true);
                        }
                    }
                    h.refresh(w);
                });
            });
            map.waiting.insert(key, (generation, task));
        }
    }

    pub(super) fn contact(&self, ray: V) -> Option<[f64; 3]> {
        let v = self.camera.borrow().clone();
        let plan = Plan::new(&self.data.borrow(), &v, 1.)?;
        let mut a = 0_f64;
        let mut b = plan.range;
        let point = |t| plan.body.geographic(plan.frame.inverse().apply(ray * t));
        let above = |t| {
            let [lat, lon, h] = point(t);
            h > self.support(lat, lon, h)
        };
        let mut d = 0.1_f64;
        while d < b && above(d) {
            a = d;
            d *= 1.15;
        }
        b = b.min(d);
        if above(b) {
            return None;
        }
        for _ in 0..24 {
            let m = (a + b) * 0.5;
            if above(m) { a = m } else { b = m }
        }
        Some(point(b))
    }
    pub(super) fn paint(&self, w: &mut World, tool: Tool, ray: V) {
        let Some([latitude, longitude, _]) = self.contact(ray) else {
            w.set(self.message, "Choose a visible point on Earth".into());
            return;
        };
        let Some(g) = Ground::at(&self.data.borrow(), &self.camera.borrow()) else {
            return;
        };
        let b = (g.frame.apply(
            g.body
                .site([latitude, longitude, self.height(latitude, longitude)])
                .trans,
        ) - navigation::eye(&self.camera.borrow()))
        .length();
        let (height, city) = match tool {
            Tool::City => (0., Some(true)),
            Tool::Terrain => (0., Some(false)),
            Tool::Raise => (1., None),
            Tool::Lower => (-1., None),
            Tool::Tunnel => (-1., None),
        };
        let radius = if self.radius.get() > 0. {
            self.radius.get()
        } else {
            (b * 0.07).clamp(3., 100000.)
        };
        let mut profile = self.profile.get();
        let (radius, depth) = if matches!(tool, Tool::Tunnel) {
            profile.tunnel = true;
            profile.feather = 0.6;
            profile.aspect = 0.52;
            let radius = radius.clamp(12., 48.);
            (radius, -(radius * 0.25).clamp(3.5, 10.))
        } else {
            (radius, height * radius.min(40.) * 0.16)
        };
        self.edit(w, |s| {
            s.globe.strokes.push(Brush {
                profile,
                latitude,
                longitude,
                radius,
                height: depth,
                city,
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metered_sources_restrict_downloads_without_hiding_finer_local_tiles() {
        let mut access = EarthAccess {
            metered: true,
            ..Default::default()
        };
        let allowed = |access, kind, z| Key(kind, Patch { x: 5, y: 6, z }).permits(access);
        let roads = Kind::City(Style::default());
        assert!(allowed(access, roads, 12));
        assert!(!allowed(access, roads, 13));
        assert!(!allowed(access, Kind::Photo, 10));
        assert!(allowed(access, Kind::Elevation, 9));
        access.photo = false;
        access.metered = false;
        assert!(!allowed(access, Kind::Photo, 6));
        assert!(allowed(access, Kind::Elevation, 12));
        assert!(allowed(access, roads, 18));
    }

    #[test]
    fn native_satellite_tile_keeps_full_detail_and_packed_mip_tail() {
        let tile = Tile {
            z: 12,
            x: 1465,
            y: 2406,
        };
        let key = Key(
            Kind::Photo,
            Patch {
                z: tile.z,
                x: tile.x,
                y: tile.y,
            },
        );
        let data = Data::decode(
            key,
            tile,
            lince_map::samples::earth("sat", tile).unwrap(),
            &GroundCache::default(),
        )
        .unwrap();
        assert_eq!(data.pages.len(), 5);
        assert_eq!(
            data.pages.iter().map(|p| p.len()).collect::<Vec<_>>(),
            [131073, 32769, 8193, 2049, 513]
        );
        assert_eq!(&data.pages[0][512 * 512 * 3 / 8..], data.pages[1].as_ref());
        for (i, &p) in data.pixels.iter().enumerate() {
            assert_eq!(data.pages[1][i / 4].to_le_bytes()[i % 4], brightness(p));
            let encoded = data.pages[0][512 * 512 / 4 + i / 2] >> ((i % 2) * 16);
            assert_eq!(encoded as u16, chroma(p));
            let [co, cg] = chroma(p).to_le_bytes().map(|v| i32::from(v) - 128);
            let y = i32::from(brightness(p));
            for (v, c) in [y + co - cg, y + cg, y - co - cg]
                .into_iter()
                .zip(p.to_le_bytes())
            {
                assert!((v - i32::from(c)).abs() <= 2);
            }
        }
    }

    #[test]
    fn technical_pages_keep_colour_edges_and_the_complete_mip_tail() {
        let mut levels = vec![Arc::<[u32]>::from(
            (0..512 * 512)
                .map(|i| [0xff282811, 0xff827456, 0xff1983bb, 0xff4858ff][i % 4])
                .collect::<Vec<_>>(),
        )];
        while levels.last().unwrap().len() > 1 {
            levels.push(shrink(levels.last().unwrap()));
        }
        let pages = indexed_pages(&levels);
        assert_eq!(
            pages.iter().map(|p| p.len()).collect::<Vec<_>>(),
            [87638, 22102, 5718, 1622, 598]
        );
        for (i, p) in pages.iter().enumerate() {
            for (n, &rgb) in levels[i..].iter().flat_map(|v| v.iter()).enumerate() {
                let idx = p[256 + n / 4].to_le_bytes()[n % 4];
                assert_eq!(p[usize::from(idx)], rgb);
            }
        }
    }

    #[test]
    fn mipmaps_preserve_neutral_coverage() {
        let tile = vec![0xffabcdef; 256 * 256];
        let half = shrink(&tile);
        assert_eq!(half.len(), 128 * 128);
        assert!(half.iter().all(|p| *p == tile[0]));
        assert_eq!(
            shrink(&[0xff000000, 0xff000000, 0xffffffff, 0xffffffff])[0],
            0xff7f7f7f
        );
    }

    #[test]
    fn failed_requests_back_off_and_release_the_last_decode() {
        assert!(backoff("429", 0) > backoff("Map request timed out", 0));
        assert!(backoff("404", 0) > backoff("429", 0));
        assert!(backoff("Map request timed out", 6) > backoff("Map request timed out", 2));
        let cache = Tiles::default();
        let key = Key(Kind::Photo, Patch { z: 8, x: 5, y: 15 });
        let first = cache.request(key);
        assert!(Arc::ptr_eq(&first, &cache.request(key)));
        let weak = Arc::downgrade(&first);
        drop(first);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn a_busy_pan_keeps_recent_labels_and_repaints_the_same_name_after_theme_change() {
        let mut cache = Captions::default();
        let ink = [0xff000000, 0xffffffff];
        let first = cache.get("Porto Alegre", ink).unwrap();
        for i in 0..180 {
            cache.get(&format!("Rua {i}"), ink).unwrap();
            assert!(Arc::ptr_eq(
                &first,
                &cache.get("Porto Alegre", ink).unwrap()
            ));
            assert!(cache.entries.len() <= 96);
            assert!(cache.bytes <= 8 * 1024 * 1024);
        }
        assert!(!cache.entries.contains_key("Rua 0"));
        let changed = cache.get("Porto Alegre", [ink[1], ink[0]]).unwrap();
        assert_ne!(first.texels, changed.texels);
        let stored: usize = cache
            .entries
            .values()
            .map(|e| std::mem::size_of_val(&*e.image.texels))
            .sum();
        assert_eq!(stored, cache.bytes);
    }

    #[test]
    fn coverage_waits_for_neighbouring_tiles_and_distinguishes_missing_data() {
        let mut space = super::super::tests::sample();
        space.globe.automatic = false;
        space.globe.city = true;
        let v = space.camera.as_ref().unwrap();
        let plan = Plan::new(&space, v, 1.6).unwrap();
        let mut map = Map::default();
        let wanted = map.demand(&plan, &space.globe);
        let zoom = space.globe.detail;
        let centre = Key(
            Kind::City(map.style),
            Patch::containing(plan.origin, zoom).0,
        );
        assert!(wanted.contains(&centre));
        let image = || {
            (
                Arc::new(Data {
                    pages: Default::default(),
                    pixels: Arc::default(),
                    labels: vec![],
                    mesh: Default::default(),
                    outlines: vec![],
                    heights: vec![],
                }),
                0,
                Arc::new(Decode::new()),
            )
        };
        map.cache.insert(centre, image());
        assert!(
            map.progress(&plan, &space.globe, &wanted)
                .contains("Refining")
        );
        for &key in &wanted {
            if key != centre {
                map.misses.insert(key, Instant::now());
            }
        }
        assert!(
            map.progress(&plan, &space.globe, &wanted)
                .ends_with("partial")
        );
        map.misses.clear();
        for &key in &wanted {
            map.cache.insert(key, image());
        }
        assert_eq!(
            map.progress(&plan, &space.globe, &wanted),
            format!("City · z{zoom}")
        );
    }

    #[test]
    fn orbital_rings_never_draw_a_wrapped_parent_over_its_children() {
        let space = super::super::tests::sample();
        let mut v = space.camera.clone().unwrap();
        v.node = space.nodes.iter().position(|n| !n.land.is_empty()).unwrap();
        v.travel = Travel::Fly;
        for [lat, lon, height] in [
            [-18., -55., 4_400_000.],
            [0., 179.99999, 5_800_000.],
            [0., -179.99999, 5_800_000.],
            [64., -170., 2_500_000.],
            [-64., 170., 2_500_000.],
        ] {
            let site = navigation::surface(&space.nodes[v.node], [lat, lon, height]);
            let rot = site.rot * navigation::angles([80., 0., 0.]);
            navigation::set_rotation(&mut v, rot);
            v.offset = (site.trans - rot.rotate(V::Z) * v.distance).to_array();
            let plan = Plan::above(&space, &v, 1.6, 0., 1200.).unwrap();
            assert!(!plan.patches.is_empty());
            let mut seen = HashSet::new();
            for &tile in &plan.patches {
                assert!(seen.insert(tile));
            }
            for &tile in &plan.patches {
                for z in 1..tile.z {
                    assert!(
                        !seen.contains(&tile.parent(z)),
                        "{lat}, {lon} {tile:?} overlaps z{z}"
                    );
                }
            }
        }
    }

    #[test]
    fn horizontal_trips_recompute_the_visible_set_without_wheel_input() {
        let mut space = super::super::tests::sample();
        let mut v = space.camera.clone().unwrap();
        let mut map = Map::default();
        space.globe.automatic = false;
        space.globe.city = true;
        v.node = space.nodes.iter().position(|n| !n.land.is_empty()).unwrap();
        v.travel = Travel::Fly;
        let mut before = None;
        for [lat, lon, height] in [
            [-30.04740, -51.17429, 4.],
            [-30.03760, -51.17380, 4.],
            [-30.03368, -51.15939, 4.],
            [-30.02088, -51.29152, 4.],
            [-29.9851, -51.1589, 7800.],
            [45.9765, 7.65825, 1200.],
            [35.65, 139.76, 4.],
            [0., 179.99999, 4.],
            [0., -179.99999, 4.],
        ] {
            let site = navigation::surface(&space.nodes[v.node], [lat, lon, height]);
            let rot = site.rot * navigation::angles([10., 0., 0.]);
            navigation::set_rotation(&mut v, rot);
            v.offset = (site.trans - rot.rotate(V::Z) * v.distance).to_array();
            let plan = Plan::above(&space, &v, 1.6, 0., 1200.).unwrap();
            let demand = map.demand(&plan, &space.globe);
            assert!(!demand.is_empty() && demand.len() <= 112);
            assert!(demand.iter().any(|k| k.0 == Kind::Photo));
            if height == 4. {
                let focus = Patch::containing(plan.origin, space.globe.detail).0;
                assert!(
                    demand.contains(&Key(Kind::City(map.style), focus)),
                    "{lat}, {lon}"
                );
            }
            assert_eq!(map.demand(&plan, &space.globe), demand);
            if let Some(prior) = before {
                assert_ne!(prior, demand);
            }
            before = Some(demand);
        }
    }

    #[test]
    fn visible_detail_respects_display_density_the_layer_and_the_users_limit() {
        let mut space = super::super::tests::sample();
        space.globe.automatic = false;
        let mut v = space.camera.clone().unwrap();
        let body = space.nodes.iter().position(|n| !n.land.is_empty()).unwrap();
        let site = navigation::surface(&space.nodes[body], [-30.047, -51.17429, 0.]);
        v.node = body;
        v.offset = site.trans.to_array();
        v.distance = 2400.;
        v.travel = Travel::Orbit;
        v.fov = 55.;
        navigation::set_rotation(&mut v, site.rot * navigation::angles([78., 0., 0.]));
        let level = |s: &Space, height: f64| {
            let plan = Plan::above(s, &v, 1.6, 0., height).unwrap();
            let mut map = Map::default();
            let wants = map.demand(&plan, &s.globe);
            assert!(wants.len() <= 112);
            assert_eq!(wants.len(), wants.iter().collect::<HashSet<_>>().len());
            let z = wants
                .iter()
                .filter_map(|Key(kind, p)| match kind {
                    Kind::Elevation => {
                        assert!(p.z <= 12);
                        None
                    }
                    Kind::City(_) if s.globe.city => Some(p.z),
                    Kind::Photo => (!s.globe.city).then_some(p.z),
                    _ => panic!("wrong layer requested"),
                })
                .max()
                .unwrap();
            z
        };
        space.globe.automatic = false;
        space.globe.city = true;
        assert!(level(&space, 1440.) > level(&space, 480.));
        space.globe.detail = 14;
        assert_eq!(level(&space, 1440.), 14);
        space.globe.city = false;
        assert_eq!(level(&space, 1440.), 13);
        space.globe.detail = 10;
        assert_eq!(level(&space, 1440.), 10);
    }
}
