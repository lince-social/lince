//! Lince's interface.
//!
//! The program wires the core's parts into one process (`05n` §1): the Stage, Content and
//! Dynamics threads, the journal of the saved scene, workers, and the backend in process with an
//! adapter that turns its whole-row results into row changes. Decisions are in `DECISIONS.md`
//! (P-12 lists the threads).
//!
//! This library has two faces:
//!
//! - [`product`]: what Lince itself (`crates/lince`) starts — the window, Park nested and Park as
//!   the session — on the product's own data directory and the Cell the product opened;
//! - [`development`]: the `lince-interface` binary's commands (`src/main.rs` is only its `main`), on a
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
//! | [`window`] | The first window: the same inside the host compositor (measured with `--features measure`) |
//! | [`elements`] | The workspace's default elements: seeded once, restored, declared |
//! | [`adding`] | Saved placements added while the program runs, through the Stage's extension |
//! | [`store`] | The store's kinds, the Organ's Add, and declaring added or restored placements |
//! | [`castles`] | Custom Castles: capture, files, and adding them again |
//! | [`grants`] | File grants by gesture: minted off the Stage thread, answered through it |
//! | [`folders`] | The folder listing behind the interface's file picker |
//! | [`priority`] | Thread priorities: the frontend above the backend |
//! | [`lesson`] | The lesson engine: the handbook's lessons on the practice workspace |
//! | [`memory`] | The memory audit (`--features measure`), and freed memory given back after a burst of releases |
//! | [`heap_audit`] | The live heap by allocating thread (`--features heap-audit`) |
//! | [`launch`] | Programs launched onto the Stage's socket, without the Stage's driver settings, at the base priority |
//! | [`caps`] | `CAP_SYS_NICE` used at start and never passed on to launched programs |
//! | [`driver`] | Cases driven by the names of controls, each on a temporary Cell of its own |

#![deny(unsafe_code)]
#![recursion_limit = "256"]

mod access;
mod adapter;
mod adding;
mod appearance;
mod area_draw;
mod area_influence;
mod areas;
mod backend;
mod background;
mod boards;
mod bus;
mod canvas_host;
mod caps;
mod carry;
mod castles;
mod character_appearance;
mod cjk;
mod commands;
mod component_settings;
mod components;
mod config;
mod containers;
mod cursor;
mod demeter;
mod desktop;
mod desktop_settings;
mod drafts;
mod driver;
mod lab_form;
pub use driver::domains::register as register_domain_model;
mod city_revisit;
mod composed_walk;
mod control_picker;
mod curated_revision;
mod e2e;
mod effect_editor;
mod effect_preview;
mod effect_text;
mod effects;
mod elements;
mod fields;
mod files;
mod fiote;
mod fixtures;
mod folders;
mod gallery;
mod generated_review;
mod grants;
mod headless;
mod heap_audit;
mod ide;
mod import_old;
mod import_review;
mod input_settings;
mod insight;
mod instinct;
mod item_properties;
mod launch;
mod lesson;
mod licences;
mod life;
mod local_time;
mod measured_registration;
mod media;
mod memory;
mod mirror;
mod model_picture;
mod named_feed_event;
mod notice;
mod offline_package;
mod opening;
mod operations;
mod orbit_fly_walk;
mod overview;
mod periodic_observation;
mod place_form;
mod place_fragment;
mod place_package_io;
mod possession;
mod practice;
mod practice_fixture;
mod priority;
pub mod product;
mod programs;
mod records;
mod region_review;
mod rendering;
mod representations;
mod sands;
mod specialist_study;
mod lj_minimum;
mod lj_motion;
mod hydrogen_orbital;
mod reaction_crossing;
mod conformation_score;
mod oxygen_equilibrium;
mod robertson;
mod phase_exchange;
mod spruce_growth;
mod saving;
mod scale_route;
mod scene_doc;
mod shared_geometry;
mod spaces;
mod store;
mod sync;
mod terminal;
mod terrain_drape;
mod theme;
mod trash;
mod tray;
mod trust;
mod undo;
mod visitor_copy;
mod window;
mod workspace;
mod world3d;

use std::os::unix::process::CommandExt;
use std::process::ExitCode;

#[cfg(all(feature = "jemalloc", feature = "heap-audit"))]
compile_error!(
    "the features `jemalloc` and `heap-audit` each set the global allocator: build with one"
);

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
            Err(e) => eprintln!("lince-interface: {e}; the repository's handbook is used instead"),
        }
    }
    let repo = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/trails"
    ));
    match repo.canonicalize() {
        Ok(p) if p.join("Lince.lingua").is_file() => {
            let s = p.to_string_lossy().into_owned();
            if lesson::check_content(&s, owner).is_ok() {
                s
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

fn fail(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("lince-interface: {message}");
    ExitCode::FAILURE
}

/// The methods this program gives its bounded workers (Workspace M8): the Laboratory's study
/// (stage 135) and the glTF importer that keeps every element (stage 076, D09.6).
pub const WORKER_METHODS: &[lince_worker::Method] = &[
    lince_worker::Method {
        name: lince_laboratory::study::METHOD,
        run: lince_laboratory::study::method,
    },
    lince_worker::Method {
        name: lince_world::model::elements::METHOD,
        run: lince_world::model::elements::method,
    },
];

/// Every method this program's bounded workers run: [`WORKER_METHODS`], then each Laboratory
/// method (`lince_laboratory::METHODS`: the op-amp, material import and specialist studies)
/// not already among them. The castles start this program again as their worker
/// (`Launcher::this_program`), so a method missing here fails as unknown in the product.
pub fn worker_methods() -> Vec<lince_worker::Method> {
    let mut all = WORKER_METHODS.to_vec();
    for m in lince_laboratory::METHODS {
        if !all.iter().any(|a| a.name == m.name) {
            all.push(*m);
        }
    }
    all
}

/// The `lince-interface` binary's whole run on `args` (the arguments after the program's name): its
/// development commands on the development data directory, which is never the owner's Lince
/// directory, and `drive`, whose cases each get a temporary Cell. Call it first thing in `main`,
/// while the process has one thread.
///
/// The product runs its `drive` command through here as well (`product::drive`): the restart
/// below starts the calling program again with the same arguments, so that program must route
/// them here again.
pub fn development(args: Vec<String>) -> ExitCode {
    // A bounded worker (Workspace M8): the launcher starts this program again as one; it runs
    // before anything else here starts a thread or changes the environment.
    if args.first().map(String::as_str) == Some(lince_worker::CHILD_COMMAND) {
        return lince_worker::child::main_with(&worker_methods());
    }
    if let Err(e) = lince_stage::gpu::driver_env::set_for_process() {
        eprintln!("lince: the Stage's driver settings were not set: {e:?}");
    }
    engine::commands::set_child_env(lince_stage::gpu::driver_env::remove_from);
    let config = match config::parse(args.clone()) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("lince-interface: {e}\n\n{}", config::USAGE);
            return ExitCode::from(2);
        }
    };
    if config.command == Command::Help {
        println!("{}", config::USAGE);
        return ExitCode::SUCCESS;
    }
    let owner = utils::config::lince_data_dir();
    if std::env::var("LINCE_DISCOVERY_INTERNET").as_deref() != Ok("0") {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(e) => return fail(format!("cannot find this program to restart it: {e}")),
        };
        let content = content_source(owner.as_deref());
        let mut command = std::process::Command::new(exe);
        command
            .args(&args)
            .env("LINCE_DISCOVERY_INTERNET", "0")
            .env("LINCE_CONTENT", content);
        lince_stage::gpu::driver_env::remove_from(&mut command);
        if cfg!(feature = "jemalloc") && std::env::var_os(JEMALLOC_CONF).is_none() {
            command.env(JEMALLOC_CONF, "background_thread:true,max_background_threads:1,dirty_decay_ms:1000,muzzy_decay_ms:0");
        }
        let error = command.exec();
        return fail(format!("could not restart with networking off: {error}"));
    }
    caps::clear_inherited();
    launch::remember_base_nice();
    if let Err(e) = config::check_separate(&config.data_dir, owner.as_deref()) {
        return fail(e);
    }
    if let Err(e) = std::fs::create_dir_all(config.cell_dir()) {
        return fail(format!(
            "cannot create {}: {e}",
            config.cell_dir().display()
        ));
    }
    if let Err(e) = utils::config::set_lince_data_dir_override(config.cell_dir()) {
        return fail(e);
    }
    if utils::config::lince_data_dir().as_deref() != Some(config.cell_dir().as_path()) {
        return fail("the data directory override did not take");
    }
    lince_stage::gpu::cache_file::set_cache_dir(config.data_dir.join("cache"));
    if let Err(e) = lesson::set_up_source(config.data_dir.join("content-library"), owner.as_deref())
    {
        eprintln!("lince-interface: no lessons in this run: {e}");
    }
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
                #[cfg(feature = "measure")]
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
                if passed {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
            Err(e) => fail(format!("drive: {e}")),
        },
        Command::Help => ExitCode::SUCCESS,
    }
}
