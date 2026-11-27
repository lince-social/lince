//! Files the interface may reach (`05u` #40): no component names a path. A component asks for the
//! interface's own file picker (an ordinary element, trusted built-in code); a confirm gesture the
//! Stage saw on that picker lets the picker's choice through to the Program, which mints a grant
//! (`engine::file_grants`); the component receives the grant's source text, which says nothing of
//! the path. A drop onto the canvas grants reading only; writing comes only from a picker's mode.
//!
//! ```text
//! Content                                   Stage (the gesture gate)              Program
//!   ShellRequest::FilePicker {            ─▶ a session: the picker on top of
//!     picker, requester, name, mode, …}      everything but the call UI, opaque
//!                                            over its box, taking the keys
//!   (the user clicks a PICK control of    ─▶ the gesture noted
//!    the picker, or presses Return in it)
//!   ShellRequest::FilePicked {            ─▶ within PICK_WINDOW_NS of it, once:
//!     picker, paths }                        a FileGesture ─────────────────────▶ mint each path
//!   ◀── UiEvent::FileGranted { item, grants } ◀── Stage::file_granted ◀────────────
//! ```

/// What a grant allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileMode {
    Read,
    ReadWrite,
    /// Create one new file: the picker returns a folder and a new name, and the grant covers that
    /// one name, which must not exist yet. Its first save creates the file exclusively (it fails
    /// if a file appeared there meanwhile); from then on it is read-write for that file. Reading
    /// it before answers "not found". No path ever reaches Content.
    Create,
}

/// What a grant covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileScope {
    /// The one file.
    File,
    /// The folder and everything under it.
    Folder,
}

/// A grant as the component that asked receives it (`UiEvent::FileGranted`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileGrant {
    /// What `Fetch` and `SaveFile` take: `file:<32 hexadecimal digits>` for the granted file or
    /// folder, followed by `/<path>` for a path inside a granted folder. Holding it is the access;
    /// it says nothing of where the file is.
    pub source: Box<str>,
    /// The file's or folder's own name, to show (none of the folders above it).
    pub name: Box<str>,
    pub mode: FileMode,
    pub scope: FileScope,
}

/// How long after a confirm gesture on a picker its `ShellRequest::FilePicked` is honoured.
pub const PICK_WINDOW_NS: u64 = 1_000_000_000;
