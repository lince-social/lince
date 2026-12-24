#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_members: usize,
    pub max_path_len: usize,
    pub max_member_bytes: u64,
    pub max_total_expanded_bytes: u64,
    pub max_manifest_bytes: u64,
}

impl Limits {
    pub const DEFAULT: Self = Self {
        max_members: 4096,
        max_path_len: 1024,
        max_member_bytes: 64 * 1024 * 1024,
        max_total_expanded_bytes: 512 * 1024 * 1024,
        max_manifest_bytes: 1024 * 1024,
    };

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
