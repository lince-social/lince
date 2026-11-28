//! Lince next: the new interface, built directly on the new core (`05-staged-plan.md`,
//! "Execution from 24 November").
//!
//! The program wires the core's parts into one process (`05n` §1): the Stage, Content and
//! Dynamics threads, the journal of the saved scene, workers, and today's backend in process with
//! an adapter that turns its whole-row results into row changes. This round: the fixtures, a
//! headless check of the adapter, the whole path on the Stage's null host (`e2e`), and the first
//! window inside the host compositor. Decisions are in `DECISIONS.md` (P-12 lists the threads).
//!
//! This library has two faces:
//!
//! - [`product`]: what Lince itself (`crates/lince`) starts — the window, Park nested and Park as
//!   the session — on the product's own data directory and the Cell the product opened;
//! - [`development`]: the `lince-next` binary's commands (`src/main.rs` is only its `main`), on a
//!   development data directory that is never the owner's, and the driver's cases, each on a
//!   temporary Cell (the product's `lince drive` runs them through here too).
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`product`] | The product's entry points: the interface on the product's data and Cell |
//! | [`config`] | Commands, options, the development data directory and its guard |
//! | [`backend`] | The Cell in process |
//! | [`adapter`] | Whole-row results into snapshots and deltas, on the Cell's runtime |
//! | [`bus`] | What the adapter sends Content (interim copy of Content's input types) |
//! | [`fields`] | Field ids of Record rows |
//! | [`mirror`] | A stand-in for Content's store, for checks |
//! | [`fixtures`] | The workloads' Records and scenes |
//! | [`headless`] | The headless run and its record |
//! | [`e2e`] | Backend, adapter, Content and the Stage on its null host, together |
//! | [`window`] | The first window: the same inside the host compositor, measured |
//! | [`elements`] | The workspace's default elements: seeded once, restored, declared |
//! | [`adding`] | Saved placements added while the program runs, through the Stage's extension |
//! | [`store`] | The store's kinds, the Organ's Add, and declaring added or restored placements |
//! | [`castles`] | Custom Castles: capture, files, and adding them again |
//! | [`grants`] | File grants by gesture: minted off the Stage thread, answered through it |
//! | [`folders`] | The folder listing behind the interface's file picker |
//! | [`priority`] | Thread priorities: the frontend above the backend |
//! | [`lesson`] | The lesson engine: the handbook's lessons on the practice workspace |
//! | [`memory`] | The memory audit, and freed memory given back after a burst of releases |
//! | [`heap_audit`] | The live heap by allocating thread (`--features heap-audit`) |
//! | [`launch`] | Programs launched onto the Stage's socket, without the Stage's driver settings, at the base priority |
//! | [`caps`] | `CAP_SYS_NICE` used at start and never passed on to launched programs |
//! | [`driver`] | Cases driven by the names of controls, each on a temporary Cell of its own |

// Unsafe code only for FFI (07 §3): glibc's allocator in `memory` (the trim) and the audit's
// counting allocator in `heap_audit`, each allowed where it is, with its SAFETY comment.
#![deny(unsafe_code)]
// The window's run record is one `serde_json::json!` literal, deeper than the default allows.
#![recursion_limit = "256"]

mod access;
mod adapter;
mod adding;
mod area_draw;
mod areas;
mod backend;
mod background;
mod boards;
mod bus;
mod caps;
mod carry;
mod canvas_host;
mod castles;
mod cjk;
mod commands;
mod config;
mod containers;
mod cursor;
mod desktop;
mod appearance;
mod desktop_settings;
mod drafts;
mod driver;
mod e2e;
mod effect_editor;
mod effect_preview;
mod effect_text;
mod effects;
mod elements;
mod fields;
mod files;
mod fixtures;
mod folders;
mod grants;
mod headless;
mod heap_audit;
mod import_old;
mod input_settings;
mod launch;
mod lesson;
mod practice;
mod practice_fixture;
mod fiote;
mod media;
mod licences;
mod ide;
mod insight;
mod instinct;
mod item_properties;
mod life;
mod memory;
mod mirror;
mod notice;
mod opening;
mod overview;
mod priority;
pub mod product;
mod programs;
mod records;
mod rendering;
mod sands;
mod saving;
mod scene_doc;
mod demeter;
mod spaces;
mod sync;
mod store;
mod terminal;
mod theme;
mod tool_settings;
mod tools;
mod trash;
mod tray;
mod trust;
mod undo;
mod window;
mod workspace;
mod world3d;

use std::os::unix::process::CommandExt;
use std::process::ExitCode;

// The audit's counting allocator and jemalloc are two global allocators: one at a time. (The
// jemalloc allocator itself is the `lince-next` binary's, `src/main.rs`.)
#[cfg(all(feature = "jemalloc", feature = "heap-audit"))]
compile_error!("the features `jemalloc` and `heap-audit` each set the global allocator: build with one");

/// The environment variable jemalloc reads its options from (the sys crate's `_rjem_` prefix).
const JEMALLOC_CONF: &str = "_RJEM_MALLOC_CONF";

use config::Command;

/// The handbook's source for this run (P-51): `LINCE_CONTENT` as inherited when it is usable
/// (empty, or a local path outside the owner's Lince directory `owner`), else the repository's
/// handbook, else none.
fn content_source(owner: Option<&std::path::Path>) -> String {
    if let Ok(v) = std::env::var("LINCE_CONTENT") {
        match lesson::check_content(&v, owner) {
            Ok(()) => return v,
            Err(e) => eprintln!("lince-next: {e}; the repository's handbook is used instead"),
        }
    }
    let repo = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/trails"));
    match repo.canonicalize() {
        Ok(p) if p.join("Lince.lingua").is_file() => {
            let s = p.to_string_lossy().into_owned();
            if lesson::check_content(&s, owner).is_ok() { s } else { String::new() }
        }
        _ => String::new(),
    }
}

fn fail(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("lince-next: {message}");
    ExitCode::FAILURE
}

/// The `lince-next` binary's whole run on `args` (the arguments after the program's name): its
/// development commands on the development data directory, which is never the owner's Lince
/// directory, and `drive`, whose cases each get a temporary Cell. Call it first thing in `main`,
/// while the process has one thread.
///
/// The product runs its `drive` command through here as well (`product::drive`): the restart
/// below starts the calling program again with the same arguments, so that program must route
/// them here again.
pub fn development(args: Vec<String>) -> ExitCode {
    // The Stage's GPU driver settings (render's DR-79: Intel's driver without its slab
    // allocator), written into the environment while the process has one thread; programs
    // launched from here never inherit them (`launch`, and the restart below).
    if let Err(e) = lince_stage::gpu::driver_env::set_for_process() {
        eprintln!("lince: the Stage's driver settings were not set: {e:?}");
    }
    // Commands the engine runs for the user (a Karma command's `sh -c` or program) are programs
    // launched from here too: the same driver settings are taken out of their environment, by the
    // hook the engine's command runner applies to every child it starts.
    engine::commands::set_child_env(lince_stage::gpu::driver_env::remove_from);
    let config = match config::parse(args.clone()) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("lince-next: {e}\n\n{}", config::USAGE);
            return ExitCode::from(2);
        }
    };
    if config.command == Command::Help {
        println!("{}", config::USAGE);
        return ExitCode::SUCCESS;
    }
    // Where the owner's Lince keeps its data: a path, computed before the override, never opened.
    let owner = utils::config::lince_data_dir();
    // The development Cell stays off relays and LAN discovery, and the handbook comes from the
    // repository unless a usable one is named (P-51). Both are read from the environment, which may
    // only be changed before any thread exists: restart once with them.
    if std::env::var("LINCE_DISCOVERY_INTERNET").as_deref() != Ok("0") {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => return fail(format!("cannot find this program to restart it: {e}")),
        };
        let content = content_source(owner.as_deref());
        let mut command = std::process::Command::new(exe);
        command.args(&args).env("LINCE_DISCOVERY_INTERNET", "0").env("LINCE_CONTENT", content);
        // The restarted process sets the driver settings itself (they are then its own, kept out
        // of the programs it launches); a value the user set is inherited as usual.
        lince_stage::gpu::driver_env::remove_from(&mut command);
        // jemalloc reads its options once, from the environment, when the first allocation
        // starts it (P-58): unless they are given, freed memory goes back one second after it
        // was freed, by one background thread, without the lazy state that keeps pages resident.
        if cfg!(feature = "jemalloc") && std::env::var_os(JEMALLOC_CONF).is_none() {
            command.env(JEMALLOC_CONF, "background_thread:true,max_background_threads:1,dirty_decay_ms:1000,muzzy_decay_ms:0");
        }
        let error = command.exec();
        return fail(format!("could not restart with networking off: {error}"));
    }
    // The restarted process, still with one thread (P-66, P-67): a capability the session gave it
    // stays usable here (the Stage's queue priority, the frontend's nice values) and is never
    // passed on, since every later thread copies this one's emptied ambient and inheritable sets;
    // and programs start at this nice value, whatever thread starts them. The restart above needs
    // the ambient set: the restarted process holds the capability only through it.
    caps::clear_inherited();
    launch::remember_base_nice();
    if let Err(e) = config::check_separate(&config.data_dir, owner.as_deref()) {
        return fail(e);
    }
    if let Err(e) = std::fs::create_dir_all(config.cell_dir()) {
        return fail(format!("cannot create {}: {e}", config.cell_dir().display()));
    }
    if let Err(e) = utils::config::set_lince_data_dir_override(config.cell_dir()) {
        return fail(e);
    }
    if utils::config::lince_data_dir().as_deref() != Some(config.cell_dir().as_path()) {
        return fail("the data directory override did not take");
    }
    // The Stage's caches across runs (render's DR-74): its pipeline cache in the development data's
    // `cache/`, set before any Stage starts; never under the user's home.
    lince_stage::gpu::cache_file::set_cache_dir(config.data_dir.join("cache"));
    // The handbook's library keeps its catalogue in the development data directory (P-51).
    if let Err(e) = lesson::set_up_source(config.data_dir.join("content-library"), owner.as_deref()) {
        eprintln!("lince-next: no lessons in this run: {e}");
    }
    // The backend's warnings on standard error, as today's program shows them.
    let _ = utils::logging::init();
    match &config.command {
        Command::Fixtures(options) => {
            let backend = match backend::Backend::open(&config.cell_dir(), config.backend_threads) {
                Ok(b) => b,
                Err(e) => return fail(format!("cannot open the development Cell: {e}")),
            };
            let result = fixtures::generate(&backend, &config.scene_dir(), options);
            backend.shutdown();
            match result {
                Ok(report) => {
                    println!("{report:#?}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(format!("fixtures: {e}")),
            }
        }
        Command::Headless(options) => match headless::run(&config, options) {
            Ok(record) => {
                let text = format!("{record:#}");
                println!("{text}");
                if let Some(path) = &options.record
                    && let Err(e) = std::fs::write(path, &text)
                {
                    return fail(format!("cannot write {}: {e}", path.display()));
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(format!("headless: {e}")),
        },
        Command::E2e(options) => match e2e::run(&config, options) {
            Ok(record) => {
                let text = format!("{record:#}");
                println!("{text}");
                if let Some(path) = &options.record
                    && let Err(e) = std::fs::write(path, &text)
                {
                    return fail(format!("cannot write {}: {e}", path.display()));
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(format!("e2e: {e}")),
        },
        Command::Window(options) => match window::run(&config, options) {
            Ok(record) => {
                let text = format!("{record:#}");
                println!("{text}");
                if let Some(path) = &options.record
                    && let Err(e) = std::fs::write(path, &text)
                {
                    return fail(format!("cannot write {}: {e}", path.display()));
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(format!("window: {e}")),
        },
        Command::Drive(options) => match driver::suite::command(&config, options) {
            Ok((report, passed)) => {
                println!("{report:#}");
                if passed { ExitCode::SUCCESS } else { ExitCode::FAILURE }
            }
            Err(e) => fail(format!("drive: {e}")),
        },
        Command::Help => ExitCode::SUCCESS,
    }
}
