//! Register the same worker as the application before creating any runtime.
//! The acceptance runner invokes this program once, dedicated to one case.
#![recursion_limit="256"]
#[cfg(target_os="linux")]
#[path="../../engine/tests/support/karma.rs"]
mod fixture;
#[cfg(target_os="linux")]
mod dispatch;

#[cfg(target_os="linux")]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    if std::env::args().nth(1).as_deref()==Some(lince_worker::CHILD_COMMAND) {
        return lince_worker::child::main_with(lince_laboratory::METHODS);
    }
    const CASE:&str = "equal_dispatch_outputs_and_release";
    if std::env::args().any(|a|a=="--list") {
        println!("{CASE}: test");
        return ExitCode::SUCCESS;
    }
    let test=std::panic::catch_unwind(||{
        let performance=std::env::args().any(|a|a=="--ignored");
        if performance {
            assert_eq!(std::env::var("LINCE_GEIST_EXCLUSIVE").as_deref(),Ok("1"));
            assert!(std::env::var_os("LINCE_GEIST_MEASUREMENT").is_some());
            assert!(cfg!(feature="measure") && !cfg!(debug_assertions),
                "Use the release measurement build in an exclusive session");
        }
        tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(2)
            .build().unwrap().block_on(dispatch::equal_dispatch_outputs_and_release(performance));
    });
    let result=if test.is_ok(){"ok"}else{"FAILED"};
    println!("test {CASE} ... {result}");
    println!("test result: {result}. {} passed; {} failed; 0 ignored; 0 measured; 0 filtered out",
        usize::from(test.is_ok()),usize::from(test.is_err()));
    if test.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

#[cfg(not(target_os="linux"))]
fn main() {
    eprintln!("The local confined Laboratory worker is available on Linux only.");
}
