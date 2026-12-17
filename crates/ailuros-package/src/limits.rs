//! The bounds a reader applies to packed and unpacked projects alike.
//!
//! Version 1 declares no sizes of its own, so every bound is the caller's. The defaults below are
//! what an interactive editor opens by hand; a test or a constrained host builds its own with
//! [`Limits::new`] and checks behaviour exactly at and one beyond each bound. Nothing in this crate
//! trusts a declared size: the archive's central directory can claim anything, so the readers count
//! the bytes they actually stream and compare those counts with these numbers.

/// The bounds one read or write applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most payload members one package declares, excluding the manifest.
    pub max_members: usize,
    /// The most bytes one member path may occupy in UTF-8.
    pub max_path_len: usize,
    /// The most bytes one member may expand to.
    pub max_member_bytes: u64,
    /// The most bytes all members together may expand to.
    pub max_total_expanded_bytes: u64,
    /// The most bytes `manifest.json` may occupy.
    pub max_manifest_bytes: u64,
}

impl Limits {
    /// 4096 members, 1024 byte paths, 64 MiB per member, 512 MiB expanded, a 1 MiB manifest.
    pub const DEFAULT: Self = Self {
        max_members: 4096,
        max_path_len: 1024,
        max_member_bytes: 64 * 1024 * 1024,
        max_total_expanded_bytes: 512 * 1024 * 1024,
        max_manifest_bytes: 1024 * 1024,
    };

    /// Build injected bounds. A test uses small numbers to reach each bound deliberately.
    pub const fn new(
        max_members: usize,
        max_path_len: usize,
        max_member_bytes: u64,
        max_total_expanded_bytes: u64,
        max_manifest_bytes: u64,
    ) -> Self {
        Self {
            max_members,
            max_path_len,
            max_member_bytes,
            max_total_expanded_bytes,
            max_manifest_bytes,
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self::DEFAULT
    }
}
