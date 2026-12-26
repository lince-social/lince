use std::io;

pub fn print() -> io::Result<()> {
    let information = serde_json::json!({
        "version": utils::build_info::VERSION,
        "revision": utils::build_info::revision(),
        "source": utils::build_info::source_url(),
        "target": utils::build_info::target_triple(),
        "instrumented": cfg!(feature = "measure"),
        "profile": env!("LINCE_PROFILE"),
        "opt_level": env!("LINCE_OPT_LEVEL"),
        "optimized": !cfg!(debug_assertions) && env!("LINCE_OPT_LEVEL") != "0",
        "content": {"embedded": false, "delivery": "external"},
        "features": {
            "facade": cfg!(feature = "facade"),
            "ui": cfg!(all(any(target_os = "linux", target_os = "windows", target_os = "macos"), feature = "ui")),
            "instinct": cfg!(feature = "instinct"),
            "park": cfg!(all(target_os = "linux", feature = "park"))
        }
    });
    serde_json::to_writer(io::stdout().lock(), &information).map_err(io::Error::other)?;
    println!();
    Ok(())
}
