// non-lean-yet
// Scope: mod fiote, type Result, fn dispatch.
// BeautifulRust (baseline lines):
// - [review: §5 Panics] Prove runtime index bounds or use checked access on fallible input. Sites
//   15, 17, 19.

use std::{ffi::OsString, path::Path};

#[path = "maintenance/fiote.rs"]
#[cfg(any(feature = "authoring", test))]
mod fiote;

pub(crate) type Result<T> = std::result::Result<T, String>;

pub(crate) fn dispatch(_root: &Path, args: &[OsString]) -> Result<()> {
    match args.first().and_then(|arg| arg.to_str()) {
        #[cfg(any(feature = "authoring", test))]
        Some("fiote") => fiote::dispatch(_root, &args[1..]),
        _ => Err("Usage: cargo xtask maintenance fiote <export|validate|render> [asset-directory]".into()),
    }
}
