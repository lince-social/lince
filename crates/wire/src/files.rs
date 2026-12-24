#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileMode {
    Read,
    ReadWrite,
    Create,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileScope {
    File,
    Folder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileGrant {
    pub source: Box<str>,
    pub name: Box<str>,
    pub mode: FileMode,
    pub scope: FileScope,
}

pub const PICK_WINDOW_NS: u64 = 1_000_000_000;
