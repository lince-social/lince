//! The test executable doubles as a single-threaded bracket worker. Only the
//! test launcher selects a fault. No production job or feature enables one.
use lince_laboratory::bracket::history::{self, BRACKET, Rebuild};
use lince_worker::{CHILD_COMMAND, Cancel, Launcher, Method, child};
use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

static STAGING: OnceLock<PathBuf> = OnceLock::new();
const MARKER: &str = "seventh-feature-started";

fn worker(mode: &str, scratch: &Path) -> ExitCode {
    // This launcher runs one job at a time with a private scratch root.
    // Resolve its single staging directory before entering Landlock.
    let mut dirs = fs::read_dir(scratch).unwrap();
    let staging = dirs.next().unwrap().unwrap().path();
    assert!(dirs.next().is_none());
    drop(dirs);
    STAGING.set(staging).unwrap();
    let run: fn(&[u8], &[u8]) -> Result<Vec<u8>, String> = match mode {
        "crash" => |input, feature| {
            if feature == b"top_scale=1.1" {
                std::process::exit(73);
            }
            history::method(input, feature)
        },
        "stall" => |input, feature| {
            if feature == b"top_scale=1.1" {
                fs::write(STAGING.get().unwrap().join(MARKER), b"ready").unwrap();
                thread::sleep(Duration::from_secs(10));
            }
            history::method(input, feature)
        },
        _ => panic!("unexpected worker mode"),
    };
    child::main_with(&[Method {
        name: history::METHOD,
        run,
    }])
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() == Some(std::ffi::OsStr::new(CHILD_COMMAND)) {
        return worker(
            &args.next().unwrap().to_string_lossy(),
            Path::new(&args.next().unwrap()),
        );
    }
    let scratch = tempfile::tempdir().unwrap();
    let normal = Launcher::new(
        env!("CARGO_BIN_EXE_lince-laboratory-worker"),
        vec![CHILD_COMMAND.into()],
        scratch.path(),
    );
    let faulty = |mode: &str| {
        Launcher::new(
            std::env::current_exe().unwrap(),
            vec![
                CHILD_COMMAND.into(),
                mode.into(),
                scratch.path().as_os_str().into(),
            ],
            scratch.path(),
        )
    };
    let mut history = Rebuild::new(BRACKET).unwrap();
    let mut features = history::features();
    let fresh = || Cancel::new().unwrap();
    match history.rebuild(&features, &normal, &fresh()) {
        Ok(n) => assert_eq!(n, 10),
        Err(reason) if reason.starts_with("refused: confinement is required") => {
            eprintln!("Skipped confined bracket crash and cancellation: {reason}");
            return ExitCode::SUCCESS;
        }
        Err(e) => panic!("initial bracket build failed: {e}"),
    }
    let kept = serde_json::to_vec(history.accepted()).unwrap();
    let stats = history.stats();
    features[0] = b"width=92".to_vec();
    let crash = history
        .rebuild(&features, &faulty("crash"), &fresh())
        .unwrap_err();
    assert!(
        crash.contains("73") && crash.contains("without answering"),
        "{crash}"
    );
    assert_eq!(history.stats(), stats);
    assert_eq!(serde_json::to_vec(history.accepted()).unwrap(), kept);
    assert!(fs::read_dir(scratch.path()).unwrap().next().is_none());

    let cancel = fresh();
    thread::scope(|scope| {
        scope.spawn(|| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !fs::read_dir(scratch.path())
                .unwrap()
                .flatten()
                .any(|d| d.path().join(MARKER).is_file())
            {
                assert!(
                    Instant::now() < deadline,
                    "worker never started its seventh feature"
                );
                thread::sleep(Duration::from_millis(2));
            }
            cancel.cancel();
        });
        let err = history
            .rebuild(&features, &faulty("stall"), &cancel)
            .unwrap_err();
        assert!(err.contains("cancelled"), "{err}");
    });
    assert_eq!(history.stats(), stats);
    assert_eq!(serde_json::to_vec(history.accepted()).unwrap(), kept);
    assert!(fs::read_dir(scratch.path()).unwrap().next().is_none());
    // The failed attempts may not contribute even their completed prefixes.
    assert_eq!(history.rebuild(&features, &normal, &fresh()).unwrap(), 10);
    features[9] = b"bore=16".to_vec();
    assert_eq!(history.rebuild(&features, &normal, &fresh()).unwrap(), 1);
    assert_eq!(history.accepted().solid.sketch.bore, 16.);
    eprintln!("Confined bracket worker recovered from {crash} and external cancellation");
    ExitCode::SUCCESS
}
