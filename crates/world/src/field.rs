//! One sparse field container (Workspace architecture M7, stage 032a).
//!
//! A field belongs to a frame and declares its sample size. Its samples live in bricks of 8³,
//! hashed by integer brick coordinates; empty space costs nothing. A [`DistanceField`] holds a
//! narrow-band signed distance in 16 bits per sample (negative inside the material); a
//! [`stencil::TypedField`] holds a scalar or a vector with its unit and is stepped by one stencil
//! kernel. The retained source of a distance field is its edit log ([`log::Log`]): adding or
//! subtracting a sphere, box, capsule or swept brush, and protected openings, analytic negative
//! volumes that every later edit respects.
//!
//! | Module | Contents |
//! | --- | --- |
//! | here | bricks, the distance field, edits applied per brick, budgets, brick chunks |
//! | [`log`] | edits, shapes and their distances, the log with undo and redo, its text |
//! | [`extract`] | per-brick render meshes and collision products by Surface Nets, the collider swaps |
//! | [`query`] | distance and gradient, sphere and capsule support, the ray march, spans for walking |
//! | [`stencil`] | typed bricks with two buffers and the one stencil kernel |
//! | [`cave`] | stage 033's cave: an overhang and a protected passage, simplified, walked, reopened |
//!
//! **Exactness.** Every edit is a pointwise minimum (add) or maximum (subtract, opening) of the
//! quantised samples with the quantised distance of a shape. Quantising is monotone and
//! idempotent, so applying an edit to the stored samples gives the same bits as replaying the log
//! from nothing, and re-applying the openings after each edit gives the same bits as applying
//! them last (minimum and maximum distribute over each other). Undo replays the log over the
//! bricks the undone edit could reach; the result is bit for bit the field before that edit.
//!
//! Coordinates are the field's own, in metres, z up; [`Frame`] places them in the world.

pub mod cave;
pub mod extract;
pub mod log;
pub mod query;
pub mod stencil;

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hash, Hasher};

use crate::math::{Quat, Vec3};
use lince_scene::WorldPos;

pub use log::{Edit, Log, Op, Shape};

/// Samples along a brick's side.
pub const SIDE: usize = 8;
/// Samples in a brick.
pub const SAMPLES: usize = SIDE * SIDE * SIDE;
/// The narrow band's half width, in samples: distances beyond it are stored as "far".
pub const BAND_SAMPLES: f32 = 3.0;
/// The stored value of a sample at or beyond the band (outside: positive; inside: negative).
pub const FAR: i16 = i16::MAX;
/// World units per metre (`lince_scene::WorldPos`: 100 units are one metre).
pub const UNITS_PER_METRE: f64 = 100.0;

/// A brick's integer coordinates: brick `k` holds samples `8k .. 8k + 7` on each axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BrickKey(pub [i32; 3]);

impl Hash for BrickKey {
    fn hash<H: Hasher>(&self, h: &mut H) {
        let [x, y, z] = self.0;
        h.write_u64(
            u64::from(x as u32) ^ (u64::from(y as u32) << 21) ^ (u64::from(z as u32) << 42),
        );
    }
}

impl BrickKey {
    /// The brick holding global sample `s`, and the sample's index inside it.
    #[inline]
    pub fn of_sample(s: [i32; 3]) -> (BrickKey, usize) {
        let side = SIDE as i32;
        let key = BrickKey([
            s[0].div_euclid(side),
            s[1].div_euclid(side),
            s[2].div_euclid(side),
        ]);
        let at = index(
            s[0].rem_euclid(side) as usize,
            s[1].rem_euclid(side) as usize,
            s[2].rem_euclid(side) as usize,
        );
        (key, at)
    }

    /// Its first sample, global.
    #[inline]
    pub fn origin(self) -> [i32; 3] {
        let side = SIDE as i32;
        [self.0[0] * side, self.0[1] * side, self.0[2] * side]
    }

    /// The brick `d` bricks away.
    #[inline]
    pub fn offset(self, d: [i32; 3]) -> BrickKey {
        BrickKey([self.0[0] + d[0], self.0[1] + d[1], self.0[2] + d[2]])
    }
}

/// A sample's index inside its brick, x fastest: a row of 8 along x is contiguous.
#[inline]
pub fn index(i: usize, j: usize, k: usize) -> usize {
    i + SIDE * (j + SIDE * k)
}

/// The hasher of brick keys: one multiply and a fold, enough for integer coordinates.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }

    fn write_u64(&mut self, v: u64) {
        let m = (self.0 ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = m ^ (m >> 29);
    }
}

/// A map by brick key.
pub type KeyMap<V> = HashMap<BrickKey, V, BuildHasherDefault<KeyHasher>>;
/// A set of brick keys.
pub type KeySet = HashSet<BrickKey, BuildHasherDefault<KeyHasher>>;

/// Where a field sits in the world: the origin of its coordinates and their rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub origin: WorldPos,
    pub rotation: Quat,
}

impl Default for Frame {
    fn default() -> Frame {
        Frame {
            origin: WorldPos::ORIGIN,
            rotation: Quat::IDENTITY,
        }
    }
}

impl Frame {
    /// The world position of field point `p` (metres in the field's coordinates).
    pub fn world_of(&self, p: Vec3) -> WorldPos {
        let r = self.rotation.rotate_d(p.as_dvec3()) * UNITS_PER_METRE;
        WorldPos {
            cell: self.origin.cell,
            offset: [
                self.origin.offset[0] + r.x,
                self.origin.offset[1] + r.y,
                self.origin.offset[2] + r.z,
            ],
        }
        .normalized()
    }
}

/// A brick of a distance field.
#[derive(Clone, Debug, PartialEq)]
pub enum Brick {
    /// Samples within the band somewhere: each sample quantised over the band.
    Band(Box<[i16; SAMPLES]>),
    /// Every sample inside the material by the band or more: a key and nothing else.
    Solid,
}

/// What a distance field costs (D08.6).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Budget {
    /// Bricks holding samples.
    pub band_bricks: usize,
    /// Bricks wholly inside, held as a key alone.
    pub solid_bricks: usize,
    /// Bytes of the bricks: their samples and their entries in the map.
    pub bytes: usize,
    /// Bytes of one brick holding samples.
    pub bytes_per_band_brick: usize,
    /// Bytes the same region would take as a dense grid of 16-bit samples.
    pub dense_bytes: usize,
}

/// A sparse field of narrow-band signed distance bricks with its edit log.
#[derive(Clone, Debug)]
pub struct DistanceField {
    pub frame: Frame,
    /// Metres between samples.
    sample: f32,
    /// The band's half width, metres.
    band: f32,
    bricks: KeyMap<Brick>,
    log: Log,
    /// Bricks whose products must be extracted again: changed, or a neighbour whose halo changed.
    dirty: KeySet,
}

/// The brick range an edit can change: its shape's bounds grown by the band.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reach {
    lo: [i32; 3],
    hi: [i32; 3],
}

impl Reach {
    fn holds(&self, k: BrickKey) -> bool {
        (0..3).all(|a| (self.lo[a]..=self.hi[a]).contains(&k.0[a]))
    }

    fn keys(&self) -> Vec<BrickKey> {
        let mut out = Vec::new();
        for z in self.lo[2]..=self.hi[2] {
            for y in self.lo[1]..=self.hi[1] {
                for x in self.lo[0]..=self.hi[0] {
                    out.push(BrickKey([x, y, z]));
                }
            }
        }
        out
    }
}

impl DistanceField {
    /// An empty field: `sample` metres between samples, the band [`BAND_SAMPLES`] wide.
    pub fn new(frame: Frame, sample: f32) -> DistanceField {
        DistanceField {
            frame,
            sample,
            band: sample * BAND_SAMPLES,
            bricks: KeyMap::default(),
            log: Log::default(),
            dirty: KeySet::default(),
        }
    }

    /// Metres between samples.
    pub fn sample(&self) -> f32 {
        self.sample
    }

    /// The band's half width, metres.
    pub fn band(&self) -> f32 {
        self.band
    }

    /// The edit log, the field's source.
    pub fn log(&self) -> &Log {
        &self.log
    }

    /// The bricks held.
    pub fn bricks(&self) -> &KeyMap<Brick> {
        &self.bricks
    }

    /// The brick at `key`, if held.
    pub fn brick(&self, key: BrickKey) -> Option<&Brick> {
        self.bricks.get(&key)
    }

    /// Whether `other` holds the same bricks with the same bits.
    pub fn same_samples(&self, other: &DistanceField) -> bool {
        self.bricks == other.bricks
    }

    /// A distance in metres quantised over the band: monotone, so it commutes with min and max.
    #[inline]
    pub fn quantise(&self, d: f32) -> i16 {
        let t = (d / self.band).clamp(-1.0, 1.0);
        (t * FAR as f32).round() as i16
    }

    /// A stored value as metres.
    #[inline]
    pub fn metres(&self, v: i16) -> f32 {
        v as f32 / FAR as f32 * self.band
    }

    /// The stored value of global sample `s`: far outside where no brick is held.
    #[inline]
    pub fn value(&self, s: [i32; 3]) -> i16 {
        let (key, at) = BrickKey::of_sample(s);
        match self.bricks.get(&key) {
            Some(Brick::Band(b)) => b[at],
            Some(Brick::Solid) => -FAR,
            None => FAR,
        }
    }

    /// The field point of global sample `s`.
    #[inline]
    pub fn point(&self, s: [i32; 3]) -> Vec3 {
        Vec3::new(
            s[0] as f32 * self.sample,
            s[1] as f32 * self.sample,
            s[2] as f32 * self.sample,
        )
    }

    fn reach(&self, shape: &Shape) -> Reach {
        let (lo, hi) = shape.bounds();
        let g = self.band;
        let side = SIDE as i32;
        let brick = |v: f32, up: bool| {
            let s = v / self.sample;
            let s = (if up { s.ceil() } else { s.floor() }) as i32;
            s.div_euclid(side)
        };
        Reach {
            lo: [
                brick(lo.x - g, false),
                brick(lo.y - g, false),
                brick(lo.z - g, false),
            ],
            hi: [
                brick(hi.x + g, true),
                brick(hi.y + g, true),
                brick(hi.z + g, true),
            ],
        }
    }

    /// The bricks `edit` could change.
    pub fn reach_of(&self, edit: &Edit) -> Vec<BrickKey> {
        self.reach(&edit.shape).keys()
    }

    /// Takes `edit` into the log (dropping what could be redone) and applies it to the bricks it
    /// reaches, with the openings re-applied after it.
    pub fn apply(&mut self, edit: Edit) {
        let reach = self.reach(&edit.shape);
        self.log.push(edit);
        let applied = self.log.applied();
        let (index, edit) = (applied.len() - 1, &applied[applied.len() - 1]);
        let openings: Vec<(Reach, &Shape)> = applied[..index]
            .iter()
            .filter(|e| e.op == Op::Protect)
            .map(|e| (self.reach(&e.shape), &e.shape))
            .collect();
        let mut out = Vec::new();
        for key in reach.keys() {
            let mut s = self.samples_of(key);
            self.edit_samples(&mut s, key, edit.op, &edit.shape);
            for (r, shape) in &openings {
                if r.holds(key) {
                    self.edit_samples(&mut s, key, Op::Protect, shape);
                }
            }
            out.push((key, s));
        }
        for (key, s) in out {
            self.store(key, s);
        }
    }

    /// Undoes the last applied edit: the bricks it reached are replayed from the log without it.
    /// False when nothing is left to undo.
    pub fn undo(&mut self) -> bool {
        let Some(edit) = self.log.undo().cloned() else {
            return false;
        };
        let keys = self.reach(&edit.shape).keys();
        self.replay(&keys);
        true
    }

    /// Applies again the last undone edit. False when nothing is left to redo.
    pub fn redo(&mut self) -> bool {
        let Some(edit) = self.log.redo().cloned() else {
            return false;
        };
        let keys = self.reach(&edit.shape).keys();
        self.replay(&keys);
        true
    }

    /// A field rebuilt from a log alone (a reopened document): every brick an applied edit
    /// reaches, replayed in order. Edits after the log's cursor stay for redo.
    pub fn from_log(frame: Frame, sample: f32, log: Log) -> DistanceField {
        let mut f = DistanceField::new(frame, sample);
        f.log = log;
        let mut keys = KeySet::default();
        for e in f.log.applied() {
            keys.extend(f.reach(&e.shape).keys());
        }
        let mut keys: Vec<BrickKey> = keys.into_iter().collect();
        keys.sort_unstable();
        f.replay(&keys);
        f
    }

    /// The same field rebuilt from its own log, for checks: equal bits prove the log holds it.
    pub fn rebuilt(&self) -> DistanceField {
        DistanceField::from_log(self.frame, self.sample, self.log.clone())
    }

    /// Bricks `keys` recomputed from nothing by the applied edits that reach them.
    fn replay(&mut self, keys: &[BrickKey]) {
        let applied = self.log.applied();
        let reaches: Vec<Reach> = applied.iter().map(|e| self.reach(&e.shape)).collect();
        let mut out = Vec::with_capacity(keys.len());
        for &key in keys {
            let mut s = [FAR; SAMPLES];
            for (i, e) in applied.iter().enumerate() {
                if !reaches[i].holds(key) {
                    continue;
                }
                self.edit_samples(&mut s, key, e.op, &e.shape);
                for (j, o) in applied[..i].iter().enumerate() {
                    if o.op == Op::Protect && reaches[j].holds(key) {
                        self.edit_samples(&mut s, key, Op::Protect, &o.shape);
                    }
                }
            }
            out.push((key, s));
        }
        for (key, s) in out {
            self.store(key, s);
        }
    }

    /// Brick `key`'s samples as stored (far outside when not held).
    fn samples_of(&self, key: BrickKey) -> [i16; SAMPLES] {
        match self.bricks.get(&key) {
            Some(Brick::Band(b)) => **b,
            Some(Brick::Solid) => [-FAR; SAMPLES],
            None => [FAR; SAMPLES],
        }
    }

    /// One edit on brick `key`'s samples `s`: a minimum with the shape for an addition, a
    /// maximum with its complement for a subtraction or an opening.
    fn edit_samples(&self, s: &mut [i16; SAMPLES], key: BrickKey, op: Op, shape: &Shape) {
        let o = key.origin();
        let h = self.sample;
        let lo = self.point(o) - Vec3::splat(self.band);
        let hi = self.point([o[0] + 7, o[1] + 7, o[2] + 7]) + Vec3::splat(self.band);
        let Some(local) = shape.near(lo, hi) else {
            return;
        };
        for k in 0..SIDE {
            for j in 0..SIDE {
                let row = index(0, j, k);
                let y = (o[1] + j as i32) as f32 * h;
                let z = (o[2] + k as i32) as f32 * h;
                for (i, v) in s[row..row + SIDE].iter_mut().enumerate() {
                    let p = Vec3::new((o[0] + i as i32) as f32 * h, y, z);
                    let d = local.distance(p);
                    *v = match op {
                        Op::Add => (*v).min(self.quantise(d)),
                        Op::Subtract | Op::Protect => (*v).max(self.quantise(-d)),
                    };
                }
            }
        }
    }

    /// Stores brick `key`'s new samples in their least form and marks what must be extracted
    /// again: the brick when a sample changed, and each neighbour whose halo holds one.
    fn store(&mut self, key: BrickKey, s: [i16; SAMPLES]) {
        let old = self.samples_of(key);
        let mut lo = [SIDE; 3];
        let mut hi = [0usize; 3];
        let mut changed = false;
        for (at, (a, b)) in old.iter().zip(s.iter()).enumerate() {
            if a != b {
                changed = true;
                let c = [at % SIDE, (at / SIDE) % SIDE, at / (SIDE * SIDE)];
                for ((l, h), v) in lo.iter_mut().zip(hi.iter_mut()).zip(c) {
                    *l = (*l).min(v);
                    *h = (*h).max(v);
                }
            }
        }
        if !changed {
            return;
        }
        if s.iter().all(|&v| v == FAR) {
            self.bricks.remove(&key);
        } else if s.iter().all(|&v| v == -FAR) {
            self.bricks.insert(key, Brick::Solid);
        } else {
            self.bricks.insert(key, Brick::Band(Box::new(s)));
        }
        let pick = |axis: usize| {
            let mut d = vec![0];
            if lo[axis] == 0 {
                d.push(-1);
            }
            if hi[axis] == SIDE - 1 {
                d.push(1);
            }
            d
        };
        let (dx, dy, dz) = (pick(0), pick(1), pick(2));
        for &z in &dz {
            for &y in &dy {
                for &x in &dx {
                    self.dirty.insert(key.offset([x, y, z]));
                }
            }
        }
    }

    /// The bricks to extract again, taken: sorted.
    pub fn take_dirty(&mut self) -> Vec<BrickKey> {
        let mut keys: Vec<BrickKey> = self.dirty.drain().collect();
        keys.sort_unstable();
        keys
    }

    /// What the field costs now (D08.6). `dense_bytes` covers the box of the bricks held.
    pub fn budget(&self) -> Budget {
        let entry = std::mem::size_of::<(BrickKey, Brick)>() + 1;
        let per_band = SAMPLES * std::mem::size_of::<i16>() + entry;
        let band_bricks = self
            .bricks
            .values()
            .filter(|b| matches!(b, Brick::Band(_)))
            .count();
        let solid_bricks = self.bricks.len() - band_bricks;
        let mut lo = [i32::MAX; 3];
        let mut hi = [i32::MIN; 3];
        for k in self.bricks.keys() {
            for ((l, h), v) in lo.iter_mut().zip(hi.iter_mut()).zip(k.0) {
                *l = (*l).min(v);
                *h = (*h).max(v);
            }
        }
        let dense_bricks: usize = if self.bricks.is_empty() {
            0
        } else {
            lo.iter()
                .zip(hi.iter())
                .map(|(l, h)| (h - l + 1) as usize)
                .product()
        };
        Budget {
            band_bricks,
            solid_bricks,
            bytes: band_bricks * per_band + solid_bricks * entry,
            bytes_per_band_brick: per_band,
            dense_bytes: dense_bricks * SAMPLES * std::mem::size_of::<i16>(),
        }
    }

    /// The brick at `key` as a chunk of the one store: its key, its kind and its samples, little
    /// endian. `None` when the brick is not held.
    pub fn chunk(&self, key: BrickKey) -> Option<Vec<u8>> {
        let brick = self.bricks.get(&key)?;
        let mut out = Vec::with_capacity(13 + SAMPLES * 2);
        for c in key.0 {
            out.extend_from_slice(&c.to_le_bytes());
        }
        match brick {
            Brick::Solid => out.push(0),
            Brick::Band(s) => {
                out.push(1);
                for v in s.iter() {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        Some(out)
    }

    /// A brick read back from [`DistanceField::chunk`]'s bytes.
    pub fn read_chunk(bytes: &[u8]) -> Option<(BrickKey, Brick)> {
        let int = |at: usize| {
            bytes
                .get(at..at + 4)
                .and_then(|b| <[u8; 4]>::try_from(b).ok())
                .map(i32::from_le_bytes)
        };
        let key = BrickKey([int(0)?, int(4)?, int(8)?]);
        match bytes.get(12)? {
            0 if bytes.len() == 13 => Some((key, Brick::Solid)),
            1 if bytes.len() == 13 + SAMPLES * 2 => {
                let mut s = Box::new([0i16; SAMPLES]);
                for (v, b) in s.iter_mut().zip(bytes[13..].as_chunks::<2>().0) {
                    *v = i16::from_le_bytes(*b);
                }
                Some((key, Brick::Band(s)))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
