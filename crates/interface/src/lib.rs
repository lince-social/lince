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
#[cfg(target_os = "linux")]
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
mod geist;
pub use geist::media as geist_media;
mod lab_form;
pub use driver::domains::register as register_domain_model;
mod city_revisit;
mod compose_local;
mod composed_walk;
mod conformation_score;
mod control_picker;
mod curated_revision;
mod depth_changes;
#[cfg(target_os = "linux")]
mod e2e;
mod effect_editor;
mod effect_preview;
mod effect_text;
mod effects;
mod elements;
mod fields;
mod files;
mod fiote;
mod firmware_tools;
mod fixtures;
mod folders;
mod gallery;
mod generated_review;
mod globe_place;
mod grants;
mod headless;
mod heap_audit;
mod hosted_visit;
mod hydrogen_orbital;
mod ide;
mod import_review;
mod input_settings;
mod insight;
mod instinct;
mod item_properties;
mod launch;
mod lesson;
mod licences;
mod life;
mod lj_minimum;
mod lj_motion;
mod local_time;
mod lynx;
mod measured_registration;
mod media;
#[cfg(target_os = "linux")]
mod memory;
mod mesh_bake;
mod mirror;
mod model_picture;
mod named_feed_event;
mod notice;
mod observe_follow;
mod offline_package;
mod opening;
mod operations;
mod orbit_fly_walk;
mod overview;
mod oxygen_equilibrium;
mod periodic_observation;
mod phase_exchange;
mod photo_reconstruction;
mod place_form;
mod place_fragment;
mod place_mesh_file;
mod place_package_io;
mod possession;
mod practice;
mod practice_fixture;
mod priority;
mod private;
pub mod product;
#[cfg_attr(not(target_os = "linux"), path = "programs/native.rs")]
mod programs;
mod reaction_crossing;
mod reconstruction_task;
mod records;
mod region_review;
mod relation;
mod rendering;
mod representations;
mod robertson;
mod room_content;
mod room_wall;
mod sands;
mod saving;
mod scale_route;
mod scene_doc;
#[cfg(target_os = "linux")]
mod screenshot;
mod shared_geometry;
mod spaces;
mod specialist_study;
mod spruce_growth;
mod store;
mod study_waiter;
mod sync;
mod terminal;
mod terrain_drape;
mod theme;
mod tour;
mod trash;
mod tray;
mod trust;
mod undo;
mod visitor_copy;
mod window;
mod workspace;
mod world3d;

#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::process::ExitCode;

#[cfg(all(feature = "jemalloc", feature = "heap-audit"))]
compile_error!(
    "the features `jemalloc` and `heap-audit` each set the global allocator: build with one"
);

const JEMALLOC_CONF: &str = "_RJEM_MALLOC_CONF";

use config::Command;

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

pub const WORKER_METHODS: &[lince_worker::Method] = &[
    lince_worker::Method {
        name: lince_laboratory::study::METHOD,
        run: lince_laboratory::study::method,
    },
    lince_worker::Method {
        name: lince_world::model::elements::METHOD,
        run: lince_world::model::elements::method,
    },
    photo_reconstruction::METHOD,
    depth_changes::METHOD,
];

pub fn development(args: Vec<String>) -> ExitCode {
    #[cfg(target_os = "linux")]
    if args.first().map(String::as_str) == Some(lince_worker::CHILD_COMMAND) {
        return crate::product::bounded_worker();
    }
    #[cfg(target_os = "linux")]
    if args.first().map(String::as_str) == Some(lince_worker::TOOL_COMMAND) {
        return crate::product::bounded_tool();
    }
    #[cfg(target_os = "linux")]
    if let Err(e) = lince_stage::gpu::driver_env::set_for_process() {
        eprintln!("lince: the Stage's driver settings were not set: {e:?}");
    }
    #[cfg(target_os = "linux")]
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
        #[cfg(unix)]
        let error = command.exec();
        #[cfg(windows)]
        let error = match command.status() {
            Ok(status) => {
                return if status.success() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                };
            }
            Err(error) => error,
        };
        return fail(format!("could not restart with networking off: {error}"));
    }
    #[cfg(target_os = "linux")]
    caps::clear_inherited();
    #[cfg(target_os = "linux")]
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
        #[cfg(not(target_os = "linux"))]
        Command::E2e(_) => fail("The headless Stage harness requires Linux"),
        #[cfg(target_os = "linux")]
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
