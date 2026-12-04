//! The files of the Stage's caches across runs (render's DR-74): where they live, one per driver
//! and device, and their validation before anything of them reaches the driver.
//!
//! **Where.** `LINCE_STAGE_CACHE_DIR` when set, else the directory the program gives the Stage
//! ([`set_cache_dir`], before the Stage starts: lince-interface passes its development data's
//! `cache/`). Otherwise nothing is kept: no default under the user's home, so tests and agents'
//! runs write nothing there (the measurement scripts set the variable to a temporary directory),
//! and never the owner's Lince cache directory (`~/.cache/lince`, where DR-24's file was).
//! `LINCE_STAGE_PIPELINE_CACHE=off` disables the pipeline cache, `=<file>` names its file
//! outright (measurements).
//!
//! **One file per driver and device**: `stage-pipelines-<vendor>-<device>-<driver>-<cache uuid>.bin`.
//! Before, one file served every driver: a lavapipe run replaced the GPU's cache with its own, and
//! the GPU's next start compiled everything again.
//!
//! **Validated on load.** Our header — a magic, a format version, the vendor, device, driver
//! version and pipeline cache UUID it was written for, the blob's length and a 64-bit FNV-1a sum
//! of it — and the blob's own Vulkan header (`VkPipelineCacheHeaderVersionOne`) must match the
//! device, and the length and sum the bytes. A driver reads a blob it takes as its own without
//! checking its contents: a truncated or damaged file must never reach it (a corrupted shader
//! binary could hang the GPU). Anything else is ignored and the cache starts empty.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The directory the program gave (`set_cache_dir`).
static CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Where the Stage keeps its caches across runs, for the whole process; called once, before the
/// Stage starts. Later calls change nothing.
pub fn set_cache_dir(dir: PathBuf) {
    let _ = CACHE_DIR.set(dir);
}

/// Magic of our pipeline cache files.
const MAGIC: &[u8; 8] = b"LNCSTPC1";
/// Bytes of our header.
pub const HEADER_BYTES: usize = 56;

/// What a pipeline cache is for: the device and its driver, as the Vulkan header names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheKey {
    pub vendor_id: u32,
    pub device_id: u32,
    pub driver_version: u32,
    pub uuid: [u8; 16],
}

/// Why a cache file was not used (the start-up scenario reports it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejected {
    Missing,
    TooShort,
    BadMagic,
    OtherDevice,
    BadLength,
    BadSum,
    BadVulkanHeader,
}

impl Rejected {
    pub fn code(self) -> u32 {
        self as u32 + 2
    }
}

/// 64-bit FNV-1a.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The cache directory (see the module's docs), or `None` without one. `configured` stands for
/// the program's directory (tests).
pub fn cache_dir(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("LINCE_STAGE_CACHE_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    configured
        .or_else(|| CACHE_DIR.get().map(PathBuf::as_path))
        .map(Path::to_path_buf)
}

/// The pipeline cache's file for `key` (see the module's docs), or `None` when disabled.
pub fn pipeline_file(configured: Option<&Path>, key: &CacheKey) -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("LINCE_STAGE_PIPELINE_CACHE") {
        if v.is_empty() || v == "off" {
            return None;
        }
        return Some(PathBuf::from(v));
    }
    let uuid: String = key.uuid.iter().map(|b| format!("{b:02x}")).collect();
    Some(cache_dir(configured)?.join(format!(
        "stage-pipelines-{:04x}-{:04x}-{:08x}-{uuid}.bin",
        key.vendor_id, key.device_id, key.driver_version
    )))
}

/// Our file: the header for `key` and `blob`, then the blob.
pub fn encode(key: &CacheKey, blob: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_BYTES + blob.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&key.vendor_id.to_le_bytes());
    out.extend_from_slice(&key.device_id.to_le_bytes());
    out.extend_from_slice(&key.driver_version.to_le_bytes());
    out.extend_from_slice(&key.uuid);
    out.extend_from_slice(&(blob.len() as u64).to_le_bytes());
    out.extend_from_slice(&fnv1a(blob).to_le_bytes());
    debug_assert_eq!(out.len(), HEADER_BYTES);
    out.extend_from_slice(blob);
    out
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(a)
}

/// The driver's blob of a file written for `key`, once every check passed.
pub fn decode<'a>(file: &'a [u8], key: &CacheKey) -> Result<&'a [u8], Rejected> {
    if file.len() < HEADER_BYTES {
        return Err(Rejected::TooShort);
    }
    if &file[..8] != MAGIC || u32_at(file, 8) != 1 {
        return Err(Rejected::BadMagic);
    }
    let written = CacheKey {
        vendor_id: u32_at(file, 12),
        device_id: u32_at(file, 16),
        driver_version: u32_at(file, 20),
        uuid: file[24..40].try_into().map_err(|_| Rejected::TooShort)?,
    };
    if written != *key {
        return Err(Rejected::OtherDevice);
    }
    let blob = &file[HEADER_BYTES..];
    if u64_at(file, 40) != blob.len() as u64 {
        return Err(Rejected::BadLength);
    }
    if u64_at(file, 48) != fnv1a(blob) {
        return Err(Rejected::BadSum);
    }
    if blob.len() < 32
        || (u32_at(blob, 0) as usize) < 32
        || u32_at(blob, 0) as usize > blob.len()
        || u32_at(blob, 4) != 1
        || u32_at(blob, 8) != key.vendor_id
        || u32_at(blob, 12) != key.device_id
        || blob[16..32] != key.uuid
    {
        return Err(Rejected::BadVulkanHeader);
    }
    Ok(blob)
}

/// Writes `bytes` to `path` atomically: a temporary file beside it, renamed over it.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> CacheKey {
        CacheKey {
            vendor_id: 0x8086,
            device_id: 0x9a49,
            driver_version: 109_056_002,
            uuid: [7; 16],
        }
    }

    fn vulkan_blob(k: &CacheKey, body: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&32u32.to_le_bytes());
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&k.vendor_id.to_le_bytes());
        b.extend_from_slice(&k.device_id.to_le_bytes());
        b.extend_from_slice(&k.uuid);
        b.extend_from_slice(body);
        b
    }

    #[test]
    fn a_file_round_trips_and_every_damage_is_refused() {
        let k = key();
        let blob = vulkan_blob(&k, b"pipelines");
        let file = encode(&k, &blob);
        assert_eq!(decode(&file, &k), Ok(&blob[..]));
        assert_eq!(
            decode(&file[..HEADER_BYTES - 1], &k),
            Err(Rejected::TooShort)
        );
        assert_eq!(
            decode(&file[..file.len() - 1], &k),
            Err(Rejected::BadLength),
            "truncated"
        );
        let mut flipped = file.clone();
        *flipped.last_mut().expect("bytes") ^= 1;
        assert_eq!(decode(&flipped, &k), Err(Rejected::BadSum), "damaged");
        let mut magic = file.clone();
        magic[0] = b'X';
        assert_eq!(decode(&magic, &k), Err(Rejected::BadMagic));
        let other = CacheKey {
            driver_version: 1,
            ..k
        };
        assert_eq!(
            decode(&file, &other),
            Err(Rejected::OtherDevice),
            "another driver's file"
        );
        let lying = encode(&k, &vulkan_blob(&CacheKey { device_id: 1, ..k }, b"x"));
        assert_eq!(
            decode(&lying, &k),
            Err(Rejected::BadVulkanHeader),
            "a blob whose own header names another device"
        );
        assert_eq!(
            decode(&encode(&k, b"short"), &k),
            Err(Rejected::BadVulkanHeader)
        );
    }

    #[test]
    fn the_file_is_named_by_driver_and_device() {
        let k = key();
        let dir = Path::new("/tmp/cache");
        if std::env::var_os("LINCE_STAGE_PIPELINE_CACHE").is_none()
            && std::env::var_os("LINCE_STAGE_CACHE_DIR").is_none()
        {
            let f = pipeline_file(Some(dir), &k).expect("a file");
            assert_eq!(
                f,
                dir.join("stage-pipelines-8086-9a49-06801002-07070707070707070707070707070707.bin")
            );
            assert_ne!(
                pipeline_file(Some(dir), &CacheKey { device_id: 2, ..k }),
                Some(f),
                "another device, another file"
            );
        }
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
