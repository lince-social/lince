use crate::gpu::{BLOCK_HEADER_RECORDS, SPLAT_BLOCK, SplatGpu};
use crate::math::Vec3;
use bytemuck::{Pod, Zeroable};
use std::path::Path;

pub const MAGIC: [u8; 8] = *b"LWSPLAT1";
pub const VERSION: u32 = 1;
pub const NONE: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Header {
    pub magic: [u8; 8],
    pub version: u32,
    pub n_chunks: u32,
    pub n_splats: u64,
    pub n_records: u64,
    pub chunks_offset: u64,
    pub records_offset: u64,
    pub height_offset: u64,
    pub height_len: u64,
    pub bounds_lo: [f32; 3],
    pub root: u32,
    pub bounds_hi: [f32; 3],
    pub depth: u32,
    pub area_total: f32,
    pub sh_degree: u32,
    pub sh_offset: u64,
    pub n_sh_records: u64,
    pub _reserved: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ChunkRecord {
    pub first_record: u64,
    pub n_splats: u32,
    pub n_blocks: u32,
    pub first_child: u32,
    pub n_children: u32,
    pub parent: u32,
    pub level: u32,
    pub centre: [f32; 3],
    pub radius: f32,
    pub area_unit: f32,
    pub error: f32,
    pub sh_record: u32,
    pub sh_degree: u32,
}

impl ChunkRecord {
    pub fn is_leaf(&self) -> bool {
        self.first_child == NONE
    }

    pub fn records(&self) -> u32 {
        self.n_blocks * BLOCK_HEADER_RECORDS as u32 + self.n_splats
    }

    pub fn sh_records(&self) -> u32 {
        if self.sh_record == NONE {
            0
        } else {
            self.n_blocks + self.n_splats * sh_records_per_splat(self.sh_degree)
        }
    }

    pub fn children(&self) -> std::ops::Range<u32> {
        if self.is_leaf() {
            0..0
        } else {
            self.first_child..self.first_child + self.n_children
        }
    }

    pub fn centre(&self) -> Vec3 {
        Vec3::from_array(self.centre)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlockHeader {
    pub lo: [f32; 3],
    pub step: [f32; 3],
    pub slo: [f32; 3],
    pub sstep: [f32; 3],
}

impl BlockHeader {
    pub fn to_records(&self) -> [SplatGpu; BLOCK_HEADER_RECORDS] {
        let b = |v: f32| v.to_bits();
        [
            SplatGpu {
                w: [b(self.lo[0]), b(self.lo[1]), b(self.lo[2]), b(self.slo[0])],
            },
            SplatGpu {
                w: [
                    b(self.step[0]),
                    b(self.step[1]),
                    b(self.step[2]),
                    b(self.slo[1]),
                ],
            },
            SplatGpu {
                w: [
                    b(self.slo[2]),
                    b(self.sstep[0]),
                    b(self.sstep[1]),
                    b(self.sstep[2]),
                ],
            },
        ]
    }

    pub fn from_records(r: &[SplatGpu]) -> BlockHeader {
        let f = |i: usize| f32::from_bits(r[i / 4].w[i % 4]);
        BlockHeader {
            lo: [f(0), f(1), f(2)],
            slo: [f(3), f(7), f(8)],
            step: [f(4), f(5), f(6)],
            sstep: [f(9), f(10), f(11)],
        }
    }

    #[inline]
    pub fn position(&self, w0: u32) -> Vec3 {
        let (x, y, z) = unpack_11_10_11(w0);
        Vec3::new(
            self.lo[0] + x as f32 * self.step[0],
            self.lo[1] + y as f32 * self.step[1],
            self.lo[2] + z as f32 * self.step[2],
        )
    }

    #[inline]
    pub fn scale(&self, w2: u32) -> Vec3 {
        let (x, y, z) = unpack_11_10_11(w2);
        Vec3::new(
            (self.slo[0] + x as f32 * self.sstep[0]).exp2(),
            (self.slo[1] + y as f32 * self.sstep[1]).exp2(),
            (self.slo[2] + z as f32 * self.sstep[2]).exp2(),
        )
    }
}

pub fn sh_records_per_splat(degree: u32) -> u32 {
    (super::ShCoeffs::count(degree as u8) as u32).div_ceil(16)
}

#[inline]
pub fn pack_11_10_11(x: u32, y: u32, z: u32) -> u32 {
    (x & 0x7FF) | ((y & 0x3FF) << 11) | ((z & 0x7FF) << 21)
}

#[inline]
pub fn unpack_11_10_11(w: u32) -> (u32, u32, u32) {
    (w & 0x7FF, (w >> 11) & 0x3FF, w >> 21)
}

enum Backing {
    Mapped(memmap2::Mmap),
    Owned(Vec<u64>),
}

pub struct SplatCloud {
    backing: Backing,
    pub header: Header,
}

impl std::fmt::Debug for SplatCloud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SplatCloud")
            .field("header", &self.header)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatError(pub String);

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FormatError {}

impl SplatCloud {
    pub fn open(path: &Path) -> Result<SplatCloud, FormatError> {
        let file = std::fs::File::open(path)
            .map_err(|e| FormatError(format!("{}: {e}", path.display())))?;
        // SAFETY: the map is read-only and private to this process. Cloud files are written once
        // by the importer (a new file, then renamed) and never modified in place, so the bytes do
        // not change under the map; a truncated file is caught by the bounds checks below before
        // any section is read.
        let map = unsafe { memmap2::Mmap::map(&file) }
            .map_err(|e| FormatError(format!("{}: {e}", path.display())))?;
        SplatCloud::from_backing(Backing::Mapped(map))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<SplatCloud, FormatError> {
        let mut words = vec![0u64; bytes.len().div_ceil(8)];
        bytemuck::cast_slice_mut::<u64, u8>(&mut words)[..bytes.len()].copy_from_slice(bytes);
        SplatCloud::from_backing(Backing::Owned(words))
    }

    fn from_backing(backing: Backing) -> Result<SplatCloud, FormatError> {
        let bytes: &[u8] = match &backing {
            Backing::Mapped(m) => m,
            Backing::Owned(v) => bytemuck::cast_slice(v),
        };
        if bytes.len() < size_of::<Header>() {
            return Err(FormatError("cloud file too short".into()));
        }
        let header = *bytemuck::from_bytes::<Header>(&bytes[..size_of::<Header>()]);
        if header.magic != MAGIC || header.version != VERSION {
            return Err(FormatError("not a cloud file of this version".into()));
        }
        let end = |off: u64, n: u64, size: u64| off.checked_add(n.checked_mul(size)?);
        let chunks_end = end(
            header.chunks_offset,
            header.n_chunks as u64,
            size_of::<ChunkRecord>() as u64,
        );
        let records_end = end(header.records_offset, header.n_records, 16);
        let height_end = end(header.height_offset, header.height_len, 4);
        let sh_end = end(header.sh_offset, header.n_sh_records, 16);
        let len = bytes.len() as u64;
        for (what, e, off) in [
            ("chunk table", chunks_end, header.chunks_offset),
            ("records", records_end, header.records_offset),
            ("height order", height_end, header.height_offset),
            ("colour by direction", sh_end, header.sh_offset),
        ] {
            match e {
                Some(e) if e <= len && off % 16 == 0 => {}
                _ => return Err(FormatError(format!("cloud file: {what} out of bounds"))),
            }
        }
        let cloud = SplatCloud { backing, header };
        for (i, c) in cloud.chunks().iter().enumerate() {
            if c.first_record + c.records() as u64 > header.n_records || c.n_splats > 65_536 {
                return Err(FormatError(format!("cloud file: chunk {i} out of bounds")));
            }
            if c.sh_record != NONE
                && (c.sh_record as u64 + c.sh_records() as u64 > header.n_sh_records
                    || c.sh_degree > 3)
            {
                return Err(FormatError(format!(
                    "cloud file: chunk {i} colour by direction out of bounds"
                )));
            }
            if !c.is_leaf() && (c.first_child as u64 + c.n_children as u64) > header.n_chunks as u64
            {
                return Err(FormatError(format!(
                    "cloud file: chunk {i} has missing children"
                )));
            }
        }
        if header.root >= header.n_chunks.max(1) {
            return Err(FormatError("cloud file: no root".into()));
        }
        Ok(cloud)
    }

    pub fn bytes(&self) -> &[u8] {
        match &self.backing {
            Backing::Mapped(m) => m,
            Backing::Owned(v) => bytemuck::cast_slice(v),
        }
    }

    pub fn chunks(&self) -> &[ChunkRecord] {
        let h = &self.header;
        let start = h.chunks_offset as usize;
        bytemuck::cast_slice(
            &self.bytes()[start..start + h.n_chunks as usize * size_of::<ChunkRecord>()],
        )
    }

    pub fn chunk(&self, i: u32) -> &ChunkRecord {
        &self.chunks()[i as usize]
    }

    pub fn records(&self) -> &[SplatGpu] {
        let h = &self.header;
        let start = h.records_offset as usize;
        bytemuck::cast_slice(&self.bytes()[start..start + h.n_records as usize * 16])
    }

    pub fn chunk_records(&self, i: u32) -> &[SplatGpu] {
        let c = self.chunk(i);
        let s = c.first_record as usize;
        &self.records()[s..s + c.records() as usize]
    }

    pub fn chunk_byte_range(&self, i: u32) -> std::ops::Range<usize> {
        let c = self.chunk(i);
        let s = self.header.records_offset as usize + c.first_record as usize * 16;
        s..s + c.records() as usize * 16
    }

    pub fn sh_records(&self) -> &[SplatGpu] {
        let h = &self.header;
        let start = h.sh_offset as usize;
        bytemuck::cast_slice(&self.bytes()[start..start + h.n_sh_records as usize * 16])
    }

    pub fn chunk_sh_records(&self, i: u32) -> &[SplatGpu] {
        let c = self.chunk(i);
        if c.sh_record == NONE {
            return &[];
        }
        let s = c.sh_record as usize;
        &self.sh_records()[s..s + c.sh_records() as usize]
    }

    pub fn chunk_sh_byte_range(&self, i: u32) -> std::ops::Range<usize> {
        let c = self.chunk(i);
        let s = self.header.sh_offset as usize + c.sh_record as usize * 16;
        s..s + c.sh_records() as usize * 16
    }

    pub fn decode_sh(&self, chunk: u32, i: u32) -> super::ShCoeffs {
        let c = self.chunk(chunk);
        if c.sh_record == NONE || c.sh_degree == 0 {
            return super::ShCoeffs::NONE;
        }
        let r = self.chunk_sh_records(chunk);
        let scale = f32::from_bits(r[(i / SPLAT_BLOCK as u32) as usize].w[0]);
        let per = sh_records_per_splat(c.sh_degree) as usize;
        let first = c.n_blocks as usize + i as usize * per;
        let bytes: &[u8] = bytemuck::cast_slice(&r[first..first + per]);
        let mut v = [0.0f32; super::SH_REST];
        for (j, x) in v
            .iter_mut()
            .enumerate()
            .take(super::ShCoeffs::count(c.sh_degree as u8))
        {
            *x = (bytes[j] as i8).max(-127) as f32 / 127.0 * scale;
        }
        super::ShCoeffs::from_f32(c.sh_degree as u8, &v)
    }

    pub fn block_header(&self, chunk: u32, block: u32) -> BlockHeader {
        let r = self.chunk_records(chunk);
        let b = block as usize * BLOCK_HEADER_RECORDS;
        BlockHeader::from_records(&r[b..b + BLOCK_HEADER_RECORDS])
    }

    pub fn splat(&self, chunk: u32, i: u32) -> SplatGpu {
        let c = self.chunk(chunk);
        self.chunk_records(chunk)[(c.n_blocks as usize * BLOCK_HEADER_RECORDS) + i as usize]
    }

    pub fn decode(&self, chunk: u32, i: u32) -> super::Gaussian {
        let h = self.block_header(chunk, i / SPLAT_BLOCK as u32);
        let s = self.splat(chunk, i);
        let c = crate::math::unpack_rgba8(s.w[3]);
        super::Gaussian {
            pos: h.position(s.w[0]),
            rot: decode_rotation(s.w[1]),
            scale: h.scale(s.w[2]),
            colour: [c[0], c[1], c[2]],
            opacity: c[3],
            sh: self.decode_sh(chunk, i),
        }
    }

    pub fn height_order(&self) -> &[u32] {
        let h = &self.header;
        let start = h.height_offset as usize;
        bytemuck::cast_slice(&self.bytes()[start..start + h.height_len as usize * 4])
    }

    pub fn root(&self) -> u32 {
        self.header.root
    }
}

pub fn encode_rotation(q: crate::math::Quat) -> u32 {
    let q = q.normalize();
    let mut c = [q.x, q.y, q.z, q.w];
    let mut m = 0;
    for i in 1..4 {
        if c[i].abs() > c[m].abs() {
            m = i;
        }
    }
    if c[m] < 0.0 {
        for v in &mut c {
            *v = -*v;
        }
    }
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let quant = |v: f32| (((v / k).clamp(-1.0, 1.0) + 1.0) * 0.5 * 1023.0).round() as u32;
    let rest: Vec<u32> = (0..4).filter(|&i| i != m).map(|i| quant(c[i])).collect();
    rest[0] | (rest[1] << 10) | (rest[2] << 20) | ((m as u32) << 30)
}

pub fn decode_rotation(w: u32) -> crate::math::Quat {
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let d = |v: u32| (v as f32 / 1023.0 * 2.0 - 1.0) * k;
    let (a, b, c) = (d(w & 0x3FF), d((w >> 10) & 0x3FF), d((w >> 20) & 0x3FF));
    let e = (1.0 - a * a - b * b - c * c).max(0.0).sqrt();
    let v = match w >> 30 {
        0 => [e, a, b, c],
        1 => [a, e, b, c],
        2 => [a, b, e, c],
        _ => [a, b, c, e],
    };
    crate::math::Quat::from_array(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{Quat, Rng};

    #[test]
    fn layouts() {
        assert_eq!(size_of::<Header>(), 128);
        assert_eq!(size_of::<ChunkRecord>(), 64);
    }

    #[test]
    fn rotations_survive_quantisation() {
        let mut rng = Rng::new(8);
        for _ in 0..5000 {
            let q = rng.quat();
            let back = decode_rotation(encode_rotation(q));
            let dot = (q.x * back.x + q.y * back.y + q.z * back.z + q.w * back.w).abs();
            assert!(dot > 0.99999 - 1e-5, "{q:?} → {back:?} ({dot})");
            let v = crate::math::Vec3::new(0.3, -0.8, 0.5);
            assert!((q.rotate(v) - back.rotate(v)).length() < 0.005);
        }
        assert!((decode_rotation(encode_rotation(Quat::IDENTITY)).w - 1.0).abs() < 1e-6);
    }

    #[test]
    fn packing() {
        assert_eq!(
            unpack_11_10_11(pack_11_10_11(2047, 1023, 2047)),
            (2047, 1023, 2047)
        );
        assert_eq!(unpack_11_10_11(pack_11_10_11(5, 600, 1234)), (5, 600, 1234));
        let h = BlockHeader {
            lo: [1.0, 2.0, 3.0],
            step: [0.5, 0.25, 0.125],
            slo: [-3.0, -2.0, -1.0],
            sstep: [0.01, 0.02, 0.03],
        };
        assert_eq!(BlockHeader::from_records(&h.to_records()), h);
    }

    #[test]
    fn rejects_garbage() {
        assert!(SplatCloud::from_bytes(&[0u8; 64]).is_err());
        assert!(SplatCloud::from_bytes(&[0u8; 4096]).is_err());
    }
}
