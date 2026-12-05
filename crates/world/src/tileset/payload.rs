//! Tile payloads (D05.2, RP.R2): 12-byte vertices — positions quantised to 16 bits in the tile's
//! box, octahedral normals in two signed bytes, texture coordinates in 16 bits over the tile's
//! range — against the 28 bytes of the arena's [`Vertex`]; block-compressed textures
//! ([`super::texture`]); and a compact byte form for the disk cache and transfer.
//!
//! **The byte form.** No meshoptimizer crate is locked, so the codec is written here in its spirit:
//! a fixed header, then every vertex as the zig-zag LEB128 deltas of its seven components from the
//! previous vertex, then every index as the zig-zag LEB128 delta from the previous index, then the
//! texture blocks as they are. Decoding checks every count against fixed limits and every index
//! against the vertex count before allocating, so a hostile payload is refused, never trusted
//! (B15's decode limits).

use super::id::TileId;
use super::texture::{Format, Texture};
use crate::gpu::Vertex;
use crate::math::{DVec3, Vec3};
use crate::mesh::MeshData;
use bytemuck::{Pod, Zeroable};
use std::ops::Range;

/// Bytes of one packed vertex.
pub const VERTEX_BYTES: usize = std::mem::size_of::<PackedVertex>();
/// The most vertices a payload may hold.
pub const MAX_VERTICES: usize = 1 << 20;
/// The most indices a payload may hold.
pub const MAX_INDICES: usize = 3 << 21;
/// The widest texture side a payload may hold.
pub const MAX_TEXTURE_SIDE: u32 = 2048;
/// The most textures a payload may hold.
pub const MAX_TEXTURES: usize = 4;
/// The most child regions (an octree's eight).
pub const MAX_PARTS: usize = 8;

const MAGIC: &[u8; 4] = b"LTP1";

/// One vertex of a payload. 12 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Pod, Zeroable)]
pub struct PackedVertex {
    /// Position in the product's box, 0–65535 along each axis.
    pub pos: [u16; 3],
    /// Octahedral unit normal, each component −127–127.
    pub normal: [i8; 2],
    /// Texture coordinates over the product's range, 0–65535.
    pub uv: [u16; 2],
}

/// The box positions are quantised in: its low corner in the layer's frame and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuantBox {
    pub origin: DVec3,
    pub extent: Vec3,
}

impl QuantBox {
    /// The box around `points` (a point box grows to a millimetre).
    pub fn around(points: impl Iterator<Item = DVec3>) -> QuantBox {
        let mut lo = DVec3::splat(f64::MAX);
        let mut hi = DVec3::splat(f64::MIN);
        for p in points {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        if lo.x > hi.x {
            return QuantBox {
                origin: DVec3::ZERO,
                extent: Vec3::splat(1e-3),
            };
        }
        let e = (hi - lo).as_vec3();
        QuantBox {
            origin: lo,
            extent: Vec3::new(e.x.max(1e-3), e.y.max(1e-3), e.z.max(1e-3)),
        }
    }

    pub fn quantise(&self, p: DVec3) -> [u16; 3] {
        let r = p - self.origin;
        let q = |v: f64, e: f32| ((v / e as f64) * 65535.0).round().clamp(0.0, 65535.0) as u16;
        [
            q(r.x, self.extent.x),
            q(r.y, self.extent.y),
            q(r.z, self.extent.z),
        ]
    }

    /// A quantised position relative to the box's origin.
    pub fn local(&self, q: [u16; 3]) -> Vec3 {
        Vec3::new(
            q[0] as f32 / 65535.0 * self.extent.x,
            q[1] as f32 / 65535.0 * self.extent.y,
            q[2] as f32 / 65535.0 * self.extent.z,
        )
    }

    /// The largest distance quantisation moves a point along each axis.
    pub fn tolerance(&self) -> Vec3 {
        self.extent * (0.5 / 65535.0)
    }
}

/// Octahedral encoding of a unit normal in two signed bytes.
pub fn oct8(n: Vec3) -> [i8; 2] {
    let n = n.normalize_or_zero();
    let l1 = n.x.abs() + n.y.abs() + n.z.abs();
    let (mut x, mut y) = if l1 > 0.0 {
        (n.x / l1, n.y / l1)
    } else {
        (0.0, 0.0)
    };
    if n.z < 0.0 {
        let (ox, oy) = (x, y);
        x = (1.0 - oy.abs()) * if ox >= 0.0 { 1.0 } else { -1.0 };
        y = (1.0 - ox.abs()) * if oy >= 0.0 { 1.0 } else { -1.0 };
    }
    let q = |v: f32| (v.clamp(-1.0, 1.0) * 127.0).round() as i8;
    [q(x), q(y)]
}

/// Inverse of [`oct8`].
pub fn oct8_decode(v: [i8; 2]) -> Vec3 {
    let (x, y) = (v[0] as f32 / 127.0, v[1] as f32 / 127.0);
    let z = 1.0 - x.abs() - y.abs();
    let (mut nx, mut ny) = (x, y);
    if z < 0.0 {
        nx = (1.0 - y.abs()) * if x >= 0.0 { 1.0 } else { -1.0 };
        ny = (1.0 - x.abs()) * if y >= 0.0 { 1.0 } else { -1.0 };
    }
    Vec3::new(nx, ny, z).normalize_or_zero()
}

/// A decoded product of one tile of one layer at one revision.
#[derive(Clone, Debug, PartialEq)]
pub struct Product {
    pub layer: u32,
    pub tile: TileId,
    /// The layer's revision the product was made from.
    pub revision: u64,
    pub bounds: QuantBox,
    /// Texture coordinates' range: `[u0, v0, du, dv]`.
    pub uv_box: [f32; 4],
    pub vertices: Vec<PackedVertex>,
    pub indices: Vec<u32>,
    /// Index counts of the regions of the tile's children, in child order: a node drawn while some
    /// children replace it leaves their regions out.
    pub parts: Vec<u32>,
    /// The largest distance between this product and its source, in the layer's units.
    pub error: f32,
    pub textures: Vec<Texture>,
}

impl Product {
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }

    /// The index ranges of the children's regions.
    pub fn part_ranges(&self) -> Vec<Range<u32>> {
        let mut at = 0u32;
        self.parts
            .iter()
            .map(|&n| {
                let r = at..at + n;
                at += n;
                r
            })
            .collect()
    }

    /// The index ranges to draw when the children in `mask` (bit `i`: child `i`) are drawn instead.
    pub fn ranges_masked(&self, mask: u8) -> Vec<Range<u32>> {
        if self.parts.is_empty() {
            return if mask == 0 {
                vec![0..self.indices.len() as u32]
            } else {
                Vec::new()
            };
        }
        let mut out: Vec<Range<u32>> = Vec::new();
        for (i, r) in self.part_ranges().into_iter().enumerate() {
            if (mask >> i) & 1 == 1 || r.is_empty() {
                continue;
            }
            match out.last_mut() {
                Some(last) if last.end == r.start => last.end = r.end,
                _ => out.push(r),
            }
        }
        out
    }

    /// Bytes of indices when uploaded: 16-bit while the vertices allow it.
    pub fn index_width(&self) -> usize {
        if self.vertices.len() <= 1 << 16 { 2 } else { 4 }
    }

    /// Bytes a draw of this payload uploads: packed vertices, indices and texture blocks.
    pub fn packed_bytes(&self) -> usize {
        self.vertices.len() * VERTEX_BYTES
            + self.indices.len() * self.index_width()
            + self.textures.iter().map(|t| t.blocks.len()).sum::<usize>()
    }

    /// Bytes of the same content uncompressed: arena vertices of 28 bytes, 32-bit indices, RGBA8
    /// and RG8 texels.
    pub fn source_bytes(&self) -> usize {
        self.vertices.len() * std::mem::size_of::<Vertex>()
            + self.indices.len() * 4
            + self
                .textures
                .iter()
                .map(Texture::source_bytes)
                .sum::<usize>()
    }

    /// Bytes held in memory while decoded.
    pub fn decoded_bytes(&self) -> usize {
        self.vertices.len() * VERTEX_BYTES
            + self.indices.len() * 4
            + self.textures.iter().map(|t| t.blocks.len()).sum::<usize>()
    }

    /// The vertex position relative to the box's origin.
    pub fn local_position(&self, v: &PackedVertex) -> Vec3 {
        self.bounds.local(v.pos)
    }

    /// The vertex's texture coordinates.
    pub fn uv(&self, v: &PackedVertex) -> [f32; 2] {
        [
            self.uv_box[0] + v.uv[0] as f32 / 65535.0 * self.uv_box[2],
            self.uv_box[1] + v.uv[1] as f32 / 65535.0 * self.uv_box[3],
        ]
    }

    /// The product as one mesh of the arena of today's opaque pass (positions relative to
    /// `bounds.origin`, which is where its object stands): what the upload job stages.
    pub fn to_mesh_data(&self) -> MeshData {
        let vertices: Vec<Vertex> = self
            .vertices
            .iter()
            .map(|v| {
                crate::mesh::vertex(
                    self.local_position(v),
                    oct8_decode(v.normal),
                    self.uv(v),
                    [1.0; 4],
                )
            })
            .collect();
        let mut data = MeshData::single(vertices, self.indices.clone());
        if let Some(l) = data.levels.first_mut() {
            l.error = self.error;
        }
        data
    }

    /// Payload sizes, given the length of its byte form.
    pub fn sizes(&self, encoded: usize) -> Sizes {
        Sizes {
            products: 1,
            vertices: self.vertices.len(),
            triangles: self.triangles(),
            source: self.source_bytes(),
            packed: self.packed_bytes(),
            encoded,
            texture_source: self.textures.iter().map(Texture::source_bytes).sum(),
            texture_blocks: self.textures.iter().map(|t| t.blocks.len()).sum(),
        }
    }
}

/// Payload sizes, summed over products.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sizes {
    pub products: usize,
    pub vertices: usize,
    pub triangles: usize,
    /// Uncompressed: 28-byte vertices, 32-bit indices, RGBA8 or RG8 texels.
    pub source: usize,
    /// As uploaded: 12-byte vertices, 16- or 32-bit indices, texture blocks.
    pub packed: usize,
    /// The byte form on disk.
    pub encoded: usize,
    pub texture_source: usize,
    pub texture_blocks: usize,
}

impl Sizes {
    pub fn add(&mut self, o: &Sizes) {
        self.products += o.products;
        self.vertices += o.vertices;
        self.triangles += o.triangles;
        self.source += o.source;
        self.packed += o.packed;
        self.encoded += o.encoded;
        self.texture_source += o.texture_source;
        self.texture_blocks += o.texture_blocks;
    }
}

/// What decoding refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PayloadError(pub String);

impl std::fmt::Display for PayloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PayloadError {}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

fn unzigzag(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// The byte form of a product.
pub fn encode(p: &Product) -> Vec<u8> {
    let mut out = Vec::with_capacity(96 + p.vertices.len() * 8 + p.indices.len() * 2);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&p.layer.to_le_bytes());
    out.extend_from_slice(&p.tile.bits().to_le_bytes());
    out.extend_from_slice(&p.revision.to_le_bytes());
    for v in p.bounds.origin.to_array() {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in p.bounds.extent.to_array() {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in p.uv_box {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&p.error.to_le_bytes());
    out.extend_from_slice(&(p.vertices.len() as u32).to_le_bytes());
    out.extend_from_slice(&(p.indices.len() as u32).to_le_bytes());
    out.push(p.parts.len() as u8);
    for n in &p.parts {
        out.extend_from_slice(&n.to_le_bytes());
    }
    out.push(p.textures.len() as u8);
    for t in &p.textures {
        out.push(match t.format {
            Format::Bc7 => 7,
            Format::Bc5 => 5,
        });
        out.extend_from_slice(&t.width.to_le_bytes());
        out.extend_from_slice(&t.height.to_le_bytes());
        out.extend_from_slice(&t.blocks);
    }
    let mut prev = [0i64; 7];
    for v in &p.vertices {
        let now = [
            v.pos[0] as i64,
            v.pos[1] as i64,
            v.pos[2] as i64,
            v.normal[0] as i64,
            v.normal[1] as i64,
            v.uv[0] as i64,
            v.uv[1] as i64,
        ];
        for (n, q) in now.iter().zip(prev.iter_mut()) {
            put_varint(&mut out, zigzag(n - *q));
            *q = *n;
        }
    }
    let mut last = 0i64;
    for &i in &p.indices {
        put_varint(&mut out, zigzag(i as i64 - last));
        last = i as i64;
    }
    out
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], PayloadError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.bytes.len())
            .ok_or_else(|| PayloadError("The payload ends early.".into()))?;
        let bytes: &'a [u8] = self.bytes;
        let s = &bytes[self.at..end];
        self.at = end;
        Ok(s)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], PayloadError> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }

    fn u8(&mut self) -> Result<u8, PayloadError> {
        Ok(self.array::<1>()?[0])
    }

    fn u32(&mut self) -> Result<u32, PayloadError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, PayloadError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, PayloadError> {
        let v = f32::from_le_bytes(self.array()?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(PayloadError(
                "The payload holds a number that is not finite.".into(),
            ))
        }
    }

    fn f64(&mut self) -> Result<f64, PayloadError> {
        let v = f64::from_le_bytes(self.array()?);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(PayloadError(
                "The payload holds a number that is not finite.".into(),
            ))
        }
    }

    fn varint(&mut self) -> Result<u64, PayloadError> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.u8()?;
            v |= ((b & 0x7F) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(PayloadError("The payload holds an overlong number.".into()))
    }

    fn delta(&mut self, prev: i64, lo: i64, hi: i64) -> Result<i64, PayloadError> {
        let v = prev
            .checked_add(unzigzag(self.varint()?))
            .filter(|v| (lo..=hi).contains(v))
            .ok_or_else(|| PayloadError("The payload holds a value out of range.".into()))?;
        Ok(v)
    }
}

/// A product from its byte form, every count and index checked.
pub fn decode(bytes: &[u8]) -> Result<Product, PayloadError> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4)? != MAGIC {
        return Err(PayloadError("This is not a tile payload.".into()));
    }
    let layer = r.u32()?;
    let tile = TileId::from_bits(r.u64()?)
        .ok_or_else(|| PayloadError("The payload names no tile.".into()))?;
    let revision = r.u64()?;
    let origin = DVec3::new(r.f64()?, r.f64()?, r.f64()?);
    let extent = Vec3::new(r.f32()?, r.f32()?, r.f32()?);
    if extent.min_element() <= 0.0 {
        return Err(PayloadError("The payload's box is empty.".into()));
    }
    let uv_box = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
    let error = r.f32()?;
    let nv = r.u32()? as usize;
    let ni = r.u32()? as usize;
    if nv > MAX_VERTICES || ni > MAX_INDICES || ni % 3 != 0 {
        return Err(PayloadError(
            "The payload's counts are beyond the limits.".into(),
        ));
    }
    let n_parts = r.u8()? as usize;
    if n_parts > MAX_PARTS {
        return Err(PayloadError("The payload has too many parts.".into()));
    }
    let mut parts = Vec::with_capacity(n_parts);
    for _ in 0..n_parts {
        parts.push(r.u32()?);
    }
    if n_parts > 0 && parts.iter().map(|&n| n as usize).sum::<usize>() != ni {
        return Err(PayloadError(
            "The payload's parts do not cover its indices.".into(),
        ));
    }
    let n_tex = r.u8()? as usize;
    if n_tex > MAX_TEXTURES {
        return Err(PayloadError("The payload has too many textures.".into()));
    }
    let mut textures = Vec::with_capacity(n_tex);
    for _ in 0..n_tex {
        let format = match r.u8()? {
            7 => Format::Bc7,
            5 => Format::Bc5,
            _ => {
                return Err(PayloadError(
                    "The payload's texture format is unknown.".into(),
                ));
            }
        };
        let (width, height) = (r.u32()?, r.u32()?);
        if width == 0 || height == 0 || width > MAX_TEXTURE_SIDE || height > MAX_TEXTURE_SIDE {
            return Err(PayloadError(
                "The payload's texture size is beyond the limits.".into(),
            ));
        }
        let n = (width as usize).div_ceil(4) * (height as usize).div_ceil(4) * 16;
        textures.push(Texture {
            format,
            width,
            height,
            blocks: r.take(n)?.to_vec(),
        });
    }
    // Every vertex takes at least seven bytes and every index one: refuse before allocating.
    if bytes.len() - r.at < nv * 7 + ni {
        return Err(PayloadError("The payload ends early.".into()));
    }
    let mut vertices = Vec::with_capacity(nv);
    let mut prev = [0i64; 7];
    let ranges: [(i64, i64); 7] = [
        (0, 65535),
        (0, 65535),
        (0, 65535),
        (-127, 127),
        (-127, 127),
        (0, 65535),
        (0, 65535),
    ];
    for _ in 0..nv {
        for (p, &(lo, hi)) in prev.iter_mut().zip(ranges.iter()) {
            *p = r.delta(*p, lo, hi)?;
        }
        vertices.push(PackedVertex {
            pos: [prev[0] as u16, prev[1] as u16, prev[2] as u16],
            normal: [prev[3] as i8, prev[4] as i8],
            uv: [prev[5] as u16, prev[6] as u16],
        });
    }
    let mut indices = Vec::with_capacity(ni);
    let mut last = 0i64;
    let top = nv as i64 - 1;
    for _ in 0..ni {
        last = r.delta(last, 0, top)?;
        indices.push(last as u32);
    }
    if r.at != bytes.len() {
        return Err(PayloadError("The payload has bytes after its end.".into()));
    }
    Ok(Product {
        layer,
        tile,
        revision,
        bounds: QuantBox { origin, extent },
        uv_box,
        vertices,
        indices,
        parts,
        error,
        textures,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tileset::id::Subdivision;
    use crate::tileset::texture::encode_bc7;

    fn sample() -> Product {
        let bounds = QuantBox {
            origin: DVec3::new(1000.0, -50.0, 3.0),
            extent: Vec3::new(64.0, 64.0, 12.0),
        };
        let mut vertices = Vec::new();
        for y in 0..9u16 {
            for x in 0..9u16 {
                vertices.push(PackedVertex {
                    pos: [x * 8191, y * 8191, (x * y * 300) % 65535],
                    normal: oct8(Vec3::new(0.1 * x as f32, -0.05 * y as f32, 1.0)),
                    uv: [x * 8191, y * 8191],
                });
            }
        }
        let mut indices = Vec::new();
        for y in 0..8u32 {
            for x in 0..8u32 {
                let i = y * 9 + x;
                indices.extend_from_slice(&[i, i + 1, i + 10, i, i + 10, i + 9]);
            }
        }
        let texels: Vec<u8> = (0..32 * 32)
            .flat_map(|i| [(i % 251) as u8, 80, 40, 255])
            .collect();
        Product {
            layer: 3,
            tile: TileId::from_coords(Subdivision::Quadtree, 4, [3, 5, 0]).unwrap(),
            revision: 7,
            bounds,
            uv_box: [0.0, 0.0, 1.0, 1.0],
            vertices,
            indices,
            parts: vec![96, 96, 96, 96],
            error: 0.25,
            textures: vec![encode_bc7(&texels, 32, 32).unwrap()],
        }
    }

    #[test]
    fn a_vertex_is_twelve_bytes_and_a_payload_round_trips_smaller_than_its_source() {
        assert_eq!(VERTEX_BYTES, 12);
        let p = sample();
        let bytes = encode(&p);
        let back = decode(&bytes).unwrap();
        assert_eq!(back, p);
        let s = p.sizes(bytes.len());
        assert!(s.packed * 2 < s.source, "{s:?}");
        assert!(s.encoded < s.packed, "{s:?}");
        assert_eq!(s.texture_blocks * 4, s.texture_source);
        // 81 vertices: 16-bit indices.
        assert_eq!(p.index_width(), 2);
        assert_eq!(p.to_mesh_data().vertices.len(), 81);
    }

    #[test]
    fn quantised_positions_and_normals_stay_within_their_tolerances() {
        let b = QuantBox {
            origin: DVec3::new(-5.0, 2.0, 0.0),
            extent: Vec3::new(512.0, 512.0, 80.0),
        };
        let p = DVec3::new(100.123, 300.456, 41.789);
        let back = b.local(b.quantise(p)).as_dvec3() + b.origin;
        let tol = b.tolerance();
        assert!((back.x - p.x).abs() <= tol.x as f64 * 1.01);
        assert!((back.y - p.y).abs() <= tol.y as f64 * 1.01);
        assert!((back.z - p.z).abs() <= tol.z as f64 * 1.01);
        for n in [
            Vec3::Z,
            -Vec3::Z,
            Vec3::new(0.3, -0.8, 0.2),
            Vec3::new(-0.5, 0.5, -0.7),
        ] {
            let n = n.normalize_or_zero();
            let d = oct8_decode(oct8(n));
            assert!(n.dot(d) > 0.999, "{n:?} → {d:?}");
        }
    }

    #[test]
    fn masked_ranges_leave_out_the_childrens_regions() {
        let p = sample();
        assert_eq!(p.ranges_masked(0), vec![0..384]);
        assert_eq!(p.ranges_masked(0b0010), vec![0..96, 192..384]);
        assert_eq!(p.ranges_masked(0b1111), Vec::<Range<u32>>::new());
    }

    #[test]
    fn hostile_payloads_are_refused() {
        let bytes = encode(&sample());
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(decode(&longer).is_err());
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert!(decode(&bad).is_err());
        // A vertex count beyond the limit (offset of the count: magic, layer, tile, revision,
        // origin, extent, uv box, error).
        let at = 4 + 4 + 8 + 8 + 24 + 12 + 16 + 4;
        let mut huge = bytes.clone();
        huge[at..at + 4].copy_from_slice(&(MAX_VERTICES as u32 + 1).to_le_bytes());
        assert!(decode(&huge).is_err());
        // An index past the last vertex: the final index delta pushed up.
        let mut p = sample();
        let n = p.vertices.len() as u32;
        if let Some(last) = p.indices.last_mut() {
            *last = n;
        }
        assert!(decode(&encode(&p)).is_err());
    }
}
