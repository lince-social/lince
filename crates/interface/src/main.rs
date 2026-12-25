#![forbid(unsafe_code)]

use std::process::ExitCode;

#[cfg(feature = "jemalloc")]
#[global_allocator]
static JEMALLOC: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

fn main() -> ExitCode {
    if let Some(revision) = option_env!("LINCE_REVISION").or(option_env!("GIT_REVISION")) {
        utils::build_info::set_revision(revision);
    }
    lince_interface::development(std::env::args().skip(1).collect())
}
