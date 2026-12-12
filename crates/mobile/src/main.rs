// non-lean-yet

fn main() -> Result<(), std::io::Error> {
    #[cfg(target_os = "linux")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("bounded-worker")) {
        return if cell::geist::bounded_worker() == std::process::ExitCode::SUCCESS {
            Ok(())
        } else {
            Err(std::io::Error::other("Laboratory worker failed"))
        };
    }
    let directory = std::env::args_os()
        .nth(1)
        .map(std::path::PathBuf::from)
        .ok_or_else(|| {
            std::io::Error::other("Pass a separate data directory for the mobile preview")
        })?;
    lince_mobile::run(directory);
    Ok(())
}
