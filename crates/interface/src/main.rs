//! `lince-interface`: the interface's development program, for development and measurement.
//!
//! Everything is the library's (`lince_interface::development`): the commands (`fixtures`, `headless`,
//! `e2e`, `window`, `drive`), the development data directory and the refusal of the owner's Lince
//! data directory. The product (`crates/lince`) starts the same interface through
//! `lince_interface::product`, on its own data directory and Cell.

#![forbid(unsafe_code)]

use std::process::ExitCode;

/// The Rust heap on jemalloc (P-58's comparison); `--features heap-audit` sets the library's
/// counting allocator instead, and the library refuses both at once.
#[cfg(feature = "jemalloc")]
#[global_allocator]
static JEMALLOC: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

fn main() -> ExitCode {
    lince_interface::development(std::env::args().skip(1).collect())
}
