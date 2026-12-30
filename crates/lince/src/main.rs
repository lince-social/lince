#![forbid(unsafe_code)]
#![recursion_limit = "256"]

mod admin;
mod build_info;
mod fiote_laboratory;
mod geist;
mod lingua;
mod module_transfer;
mod radio;

use std::{env, io::Error, net::SocketAddr, path::PathBuf};

use utils::desktop_setup::{read_staged_setup, remove_staged_setup};
use utils::logging::{init, set_quiet};

#[cfg(all(target_os = "linux", any(feature = "ui", feature = "park")))]
fn drive(arguments: Vec<String>) -> Result<(), Error> {
    if lince_interface::product::drive(arguments) == std::process::ExitCode::SUCCESS {
        Ok(())
    } else {
        std::process::exit(1)
    }
}

#[cfg(not(all(target_os = "linux", any(feature = "ui", feature = "park"))))]
fn drive(_: Vec<String>) -> Result<(), Error> {
    Err(Error::other(
        "Laboratory requires a Lince executable with the interface included.",
    ))
}

#[cfg(all(target_os = "linux", any(feature = "ui", feature = "park")))]
fn bounded_worker() -> Result<(), Error> {
    let status = lince_interface::product::bounded_worker();
    if status == std::process::ExitCode::SUCCESS {
        Ok(())
    } else {
        std::process::exit(70)
    }
}

#[cfg(all(target_os = "linux", not(any(feature = "ui", feature = "park"))))]
fn bounded_worker() -> Result<(), Error> {
    if cell::geist::bounded_worker() == std::process::ExitCode::SUCCESS {
        Ok(())
    } else {
        std::process::exit(70)
    }
}

#[cfg(not(target_os = "linux"))]
fn bounded_worker() -> Result<(), Error> {
    Err(Error::other("Bounded workers require a Linux host."))
}

#[cfg(all(target_os = "linux", any(feature = "ui", feature = "park")))]
fn bounded_tool() -> Result<(), Error> {
    let status = lince_interface::product::bounded_tool();
    if status == std::process::ExitCode::SUCCESS {
        Ok(())
    } else {
        std::process::exit(70)
    }
}

#[cfg(not(all(target_os = "linux", any(feature = "ui", feature = "park"))))]
fn bounded_tool() -> Result<(), Error> {
    Err(Error::other(
        "The confining shim requires a Linux Lince executable with the interface included.",
    ))
}

fn main() -> Result<(), Error> {
    utils::build_info::set_revision(option_env!("LINCE_REVISION").unwrap_or("unknown"));
    let mut args = env::args().collect::<Vec<String>>();
    match args.get(1).map(String::as_str) {
        Some("--source") => {
            println!("{}", utils::build_info::source_url());
            return Ok(());
        }
        Some("lan") => return lince_lan::run(&args[2..]),
        Some("radio") => return radio::run(&args[2..]),
        #[cfg(all(target_os = "linux", feature = "park"))]
        Some("park-commands") => return lince_interface::product::park_commands(&args[2..]),
        _ => {}
    }
    if args.get(1).is_some_and(|argument| argument == "drive") {
        return drive(args.split_off(2));
    }
    if args.get(1).is_some_and(|argument| argument == "bounded-tool") {
        return bounded_tool();
    }
    if args
        .get(1)
        .is_some_and(|argument| argument == "bounded-worker")
    {
        return bounded_worker();
    }
    let application = if has_arg(&args, "--park") || has_arg(&args, "--park-nested") {
        args.iter()
            .position(|argument| argument == "--")
            .map(|index| {
                let application = args.split_off(index + 1);
                args.pop();
                application
            })
    } else {
        None
    };
    if args.get(1).is_some_and(|argument| argument == "geist") {
        return geist::run(&args[2..]);
    }
    if has_arg(&args, "--build-info") {
        return build_info::print();
    }
    if has_arg(&args, "--park-status") {
        #[cfg(all(target_os = "linux", feature = "park"))]
        {
            let directory = match &args[1..] {
                [_] => utils::config::lince_data_dir()
                    .ok_or_else(|| Error::other("Cannot find the Lince data directory"))?,
                [flag, option, path] | [option, path, flag]
                    if flag == "--park-status" && option == "--directory" && !path.is_empty() =>
                {
                    PathBuf::from(path)
                }
                _ => return Err(Error::other("Use lince --park-status [--directory PATH]")),
            };
            let status = utils::instance::park_status(&directory)?;
            println!("{status}");
            return Ok(());
        }
        #[cfg(not(all(target_os = "linux", feature = "park")))]
        return Err(Error::other(
            "Park status requires Linux and the park feature",
        ));
    }
    if has_arg(&args, "--park-performance-check") {
        if args.len() != 2 {
            return Err(Error::other(
                "Use lince --park-performance-check without a personal data directory",
            ));
        }
        #[cfg(all(target_os = "linux", feature = "park"))]
        return drive(
            ["--suite", "stress", "--host", "headless"]
                .map(String::from)
                .to_vec(),
        );
        #[cfg(not(all(target_os = "linux", feature = "park")))]
        return Err(Error::other(
            "Park performance checks require Linux and the park feature",
        ));
    }
    if has_arg(&args, "--park-power") {
        return Err(Error::other(
            "Display power is not available in this Park session yet: its compositor has no display-power protocol.",
        ));
    }
    if args.get(1).is_some_and(|argument| argument == "lingua") {
        if let Err(error) = lingua::dispatch(&args[2..]) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if has_arg(&args, "--mcp-stdio") {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let result = runtime.block_on(cell::bridge_stdio());
        runtime.shutdown_background();
        return result.map_err(Error::other);
    }
    if has_arg(&args, "--simulation") {
        let result = std::thread::Builder::new()
            .name("lince-simulation".into())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || -> simulation::Result<u8> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(simulation::cli::run(&args))
            })?
            .join()
            .map_err(|_| Error::other("simulation thread panicked"))?;
        let code = match result {
            Ok(code) => code,
            Err(error) => {
                eprintln!("{error}");
                3
            }
        };
        std::process::exit(i32::from(code));
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return Ok(());
    }
    let park_mode = has_arg(&args, "--park") || has_arg(&args, "--park-nested");
    #[cfg(not(all(target_os = "linux", feature = "park")))]
    if park_mode {
        return Err(Error::other(
            "Park requires Linux and the park feature. Run cargo xtask park session.",
        ));
    }
    if park_mode && has_arg(&args, "--server") {
        return Err(Error::other("Choose either --park or --server."));
    }
    #[cfg(any(
        all(target_os = "linux", any(feature = "ui", feature = "park")),
        all(any(target_os = "windows", target_os = "macos"), feature = "ui")
    ))]
    let mode = interface_mode(&args)?;
    if has_arg(&args, "--park-trace") {
        if !park_mode || !cfg!(feature = "measure") {
            return Err(Error::other(
                "--park-trace requires a Park session in a measure build",
            ));
        }
        if arg_value(&args, "--park-trace").is_none_or(|p| p.is_empty() || p.starts_with("--")) {
            return Err(Error::other("Pass a new output file after --park-trace"));
        }
    }
    if application
        .as_ref()
        .is_some_and(|arguments| arguments.first().is_none_or(String::is_empty))
    {
        return Err(Error::other("Pass an application executable after --."));
    }
    #[cfg(not(feature = "facade"))]
    if has_arg(&args, "--facade") {
        return Err(Error::other(
            "Facade is not included in this executable. Run `cargo xtask facade` or compile with `--features facade`.",
        ));
    }
    if has_arg(&args, "--laboratory-fiote") && has_arg(&args, "--laboratory-headless") {
        return fiote_laboratory::headless(&args);
    }
    if has_arg(&args, "--laboratory-headless") {
        let mut arguments = vec!["--suite".to_string(), "all".to_string()];
        if let Some(path) = arg_value(&args, "--laboratory-output") {
            arguments.extend(["--report".to_string(), path]);
        }
        return drive(arguments);
    }
    #[cfg(not(all(
        any(target_os = "linux", target_os = "windows", target_os = "macos"),
        feature = "ui"
    )))]
    if has_arg(&args, "--laboratory-fiote") {
        return Err(Error::other(
            "Laboratory requires a Lince executable with the interface included.",
        ));
    }
    let server_mode = !park_mode
        && (has_arg(&args, "--server")
            || cfg!(not(all(
                any(
                    target_os = "linux",
                    target_os = "windows",
                    target_os = "macos"
                ),
                feature = "ui"
            ))));
    #[cfg(all(target_os = "linux", any(feature = "ui", feature = "park")))]
    let backend_priority = if !server_mode && !admin::is_command(&args) {
        lince_interface::product::start_of_process();
        Some(lince_interface::product::backend_priority())
    } else {
        None
    };
    set_quiet(has_arg(&args, "--quiet"));
    init()?;

    let mut runtime = tokio::runtime::Builder::new_multi_thread();
    runtime.enable_all().thread_stack_size(32 * 1024 * 1024);
    #[cfg(all(target_os = "linux", any(feature = "ui", feature = "park")))]
    if let Some(priority) = backend_priority {
        runtime.on_thread_start(priority.on_thread_start());
    }
    let runtime = runtime.build()?;

    if let Some(data_dir) = arg_value(&args, "--directory") {
        utils::config::set_lince_data_dir_override(PathBuf::from(data_dir))?;
    }

    if has_arg(&args, "--module-transfer") {
        let root = utils::config::lince_data_dir().ok_or_else(|| Error::other("Cannot find the Lince data directory"))?;
        return runtime.block_on(module_transfer::dispatch(&args, &root));
    }
    if let Some(result) = runtime.block_on(admin::dispatch(&args)) {
        return match result {
            Ok(()) => Ok(()),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        };
    }

    let _storage_host = if server_mode {
        let data_dir = utils::config::lince_data_dir()
            .ok_or_else(|| Error::other("Cannot find the Lince data directory"))?;
        Some(utils::instance::claim_headless(&data_dir)?)
    } else {
        None
    };
    #[cfg(all(target_os = "windows", feature = "ui"))]
    let instance = if server_mode {
        None
    } else {
        let data_dir = utils::config::lince_data_dir()
            .ok_or_else(|| Error::other("Cannot find the Lince data directory"))?;
        Some(utils::instance::claim_headless(&data_dir)?)
    };
    #[cfg(any(
        all(target_os = "linux", any(feature = "ui", feature = "park")),
        all(target_os = "macos", feature = "ui")
    ))]
    let instance = if !server_mode {
        let data_dir = utils::config::lince_data_dir()
            .ok_or_else(|| Error::other("Cannot find the Lince data directory"))?;
        let claimed = if park_mode {
            utils::instance::Claim::Owned(utils::instance::claim_session(&data_dir)?)
        } else {
            utils::instance::claim(&data_dir)?
        };
        match claimed {
            utils::instance::Claim::Owned(instance) => Some(instance),
            utils::instance::Claim::Shown if has_arg(&args, "--laboratory-fiote") => {
                return Err(Error::other(
                    "Lince is already running. Open Laboratory and choose Test real Fiote conversation in that window.",
                ));
            }
            utils::instance::Claim::Shown => return Ok(()),
        }
    } else {
        None
    };
    let listen_addr = resolve_listen_addr(&args)?;

    let diagnostics = utils::diagnostics::Diagnostics::global();
    let _journal = match utils::config::lince_data_dir() {
        Some(directory) => match utils::diagnostics::Journal::open(
            directory.join("notifications.json"),
            diagnostics.clone(),
        ) {
            Ok(journal) => Some(journal),
            Err(error) => {
                let message = format!(
                    "Could not open notification history. Existing history has been kept: {error}"
                );
                diagnostics.report("lince::startup", &message);
                eprintln!("{message}");
                None
            }
        },
        None => return Err(Error::other("Cannot find the Lince data directory")),
    };

    let staged_setup = read_staged_setup()?;
    let language = startup_language(&args)?.or_else(|| {
        staged_setup
            .as_ref()
            .and_then(|setup| setup.language.clone())
    });
    let staged_password = initial_admin_password(&args)?.or_else(|| {
        staged_setup
            .as_ref()
            .and_then(|setup| setup.initial_admin_password.clone())
    });
    if staged_setup.is_some() {
        remove_staged_setup()?;
    }

    let options = cell::CellOptions {
        data_dir: None,
        local_base_url: listen_addr.as_ref().map(|addr| format!("http://{addr}")),
        language,
        peer_port: arg_value(&args, "--peer-port")
            .map(|port| {
                port.parse::<u16>()
                    .map_err(|error| Error::other(format!("Invalid peer port: {error}")))
            })
            .transpose()?,
    };
    let open = || runtime.block_on(cell::Cell::open(options));
    #[cfg(all(target_os = "linux", any(feature = "ui", feature = "park")))]
    let opened = match backend_priority {
        Some(priority) => priority.run(open)?,
        None => open(),
    };
    #[cfg(not(all(target_os = "linux", any(feature = "ui", feature = "park"))))]
    let opened = open();
    let mut cell = opened.map_err(|error| {
        diagnostics.report(
            "cell::startup",
            &format!("Lince could not start this Cell: {error}"),
        );
        error
    })?;

    simulation::karma_preview::install(&cell.runtime().engine).map_err(Error::other)?;

    if server_mode || (has_arg(&args, "--facade") && staged_password.is_some()) {
        if let Err(error) = runtime.block_on(cell::ensure_admin(
            &cell.runtime().store,
            cell::AdminBootstrap {
                auth_required: true,
                mandatory: true,
                staged_password,
            },
        )) {
            runtime.block_on(cell.shutdown());
            diagnostics.report("cell::startup", &error.to_string());
            return Err(error);
        }
    }

    #[cfg(feature = "facade")]
    let _facade = if has_arg(&args, "--facade") {
        let address = listen_addr.as_deref().unwrap_or("127.0.0.1:6174");
        let origin = arg_value(&args, "--facade-origin")
            .or_else(|| std::env::var("LINCE_FACADE_ORIGIN").ok());
        let started = runtime.block_on(async {
            if let Some(origin) = origin.as_deref() {
                lince_facade::Facade::start_public(cell.runtime().clone(), address, origin).await
            } else {
                lince_facade::Facade::start(cell.runtime().clone(), address).await
            }
        });
        match started {
            Ok(facade) => {
                println!(
                    "Facade: {}",
                    origin.unwrap_or_else(|| format!("http://{}", facade.address))
                );
                Some(facade)
            }
            Err(error) => {
                runtime.block_on(cell.shutdown());
                return Err(error);
            }
        }
    } else {
        None
    };

    #[cfg(feature = "facade")]
    let facade_address = _facade.as_ref().map(|facade| facade.address.to_string());
    #[cfg(not(feature = "facade"))]
    let facade_address = None;
    runtime.block_on(cell.start_information(server_mode, facade_address))?;
    let information = cell
        .runtime()
        .information
        .clone()
        .expect("information service started");

    if server_mode {
        let mut updates = information.clone();
        let signal = runtime.block_on(async {
            tokio::select! {
                signal = tokio::signal::ctrl_c() => signal,
                _ = updates.wait_for_restart() => Ok(()),
            }
        });
        runtime.block_on(cell.shutdown());
        signal?;
        #[cfg(feature = "facade")]
        drop(_facade);
        if information.ready_to_restart() {
            utils::self_update::net::restart_program(&information.state.borrow().executable)?;
        }
        return Ok(());
    }

    #[cfg(any(
        all(target_os = "linux", any(feature = "ui", feature = "park")),
        all(any(target_os = "windows", target_os = "macos"), feature = "ui")
    ))]
    {
        use lince_interface::product::Interface;
        let data_dir = utils::config::lince_data_dir()
            .expect("the data directory was resolved before opening the Cell");
        let interface = Interface {
            data_dir: data_dir.clone(),
            runtime: runtime.handle().clone(),
            cell: cell.runtime().clone(),
            instance: instance.as_ref(),
            mode,
            applications: application.into_iter().collect(),
            showoff: has_arg(&args, "--showoff"),
            laboratory: has_arg(&args, "--laboratory-fiote"),
        };
        #[cfg(feature = "measure")]
        let ended = match arg_value(&args, "--park-trace") {
            Some(path) => lince_interface::product::run_with_trace(interface, path.as_ref()),
            None => lince_interface::product::run(interface),
        };
        #[cfg(not(feature = "measure"))]
        let ended = lince_interface::product::run(interface);
        runtime.block_on(cell.shutdown());
        let ended = ended?;
        if park_mode {
            drop(instance);
            return Ok(());
        }
        #[cfg(feature = "facade")]
        drop(_facade);
        if let Some(request) = ended.exchange {
            let id=runtime.block_on(cell::module_transfer::prepare(&data_dir,request))?;
            eprintln!("Transfer {id} verified. Both Cells are read-only. Use lince --module-transfer status and retire or cancel before moving hardware.");
            drop(instance);
            return Ok(());
        }
        if let Some(request) = ended.backup {
            let executable = information.state.borrow().executable.clone();
            drop(_journal);
            drop(information);
            drop(runtime);
            eprintln!("Creating encrypted owner backup; Lince will reopen when finished");
            let captured = cell::owner_backup::capture_stopped(&data_dir, request);
            let message = match captured {
                Ok(_) => "Encrypted owner backup saved. The archive includes retained Records, owner keys and saved Lingua workspaces. It excludes external attachments, the desktop journal and live messaging sessions. Copy the complete data directory with Lince stopped for a directory backup".to_string(),
                Err(error) => format!("Owner backup failed. The running data and any earlier backup were kept: {error}"),
            };
            let journal = match utils::diagnostics::Journal::open(
                data_dir.join("notifications.json"),
                diagnostics.clone(),
            ) {
                Ok(journal) => Some(journal),
                Err(error) => {
                    eprintln!("Could not retain the owner-backup result: {error}");
                    None
                }
            };
            diagnostics.report("lince::owner-backup", &message);
            eprintln!("{message}");
            drop(journal);
            drop(instance);
            return Err(lince_interface::product::restart(&executable));
        }
        drop(instance);
        if information.ready_to_restart() {
            let executable = information.state.borrow().executable.clone();
            return Err(lince_interface::product::restart(&executable));
        }
    }
    Ok(())
}

fn initial_admin_password(args: &[String]) -> Result<Option<String>, Error> {
    if let Some(path) = arg_value(args, "--initial-admin-password-file") {
        let raw = std::fs::read_to_string(&path)
            .map_err(|error| Error::other(format!("Cannot read `{path}`: {error}")))?;
        let password = raw.trim().to_string();
        if password.is_empty() {
            return Err(Error::other(format!("`{path}` is empty")));
        }
        return Ok(Some(password));
    }
    Ok(arg_value(args, "--initial-admin-password")
        .map(|password| password.trim().to_string())
        .filter(|password| !password.is_empty()))
}

fn print_help() {
    println!("Usage: lince [OPTIONS]");
    println!("  --source                     Print the source URL for this build");
    println!(
        "  --build-info                 Print build revision, target and capabilities as JSON"
    );
    println!();
    println!("Runs this Lince Cell — Karma, Transfers, sync, file sync and the peer");
    println!("endpoint.");
    if cfg!(feature = "ui") {
        println!("Without --server Lince opens a desktop window.");
        if cfg!(target_os = "linux") {
            println!("Closing the window keeps the Cell running when the tray is available.");
        } else {
            println!("Closing the window stops the Cell.");
        }
    }
    println!();
    println!("  lince geist [--directory PATH] [--stream]   Read behavior requests from stdin");
    println!("  lince --directory PATH --module-transfer status   Inspect a stopped Cell and its exchange options");
    println!("Options:");
    println!("  lan --help            Prepare an independent LAN with local DNS and DHCP");
    println!("  radio --help          Exchange small private notes over Meshtastic");
    println!("  -h, --help            Show this help message");
    println!("  lingua FILE          Run a Lingua script; check, fmt, and eval are also available");
    println!("      --directory <path> Override the Lince data directory");
    println!("      --language <en|pt-BR|art-x-ithkuil> Choose the interface language at startup");
    #[cfg(all(target_os = "linux", feature = "park"))]
    {
        println!("  park-commands check|install [--directory PATH]   Read Park commands from JSON on stdin");
        println!(
            "      --park           Run Lince as the desktop session, on the displays themselves"
        );
        println!("                       (Linux, park feature; from a free virtual terminal)");
        println!(
            "      --park-nested    Run the same desktop session inside the current desktop, in a window"
        );
        println!(
            "      --park-performance-check  Run the Laboratory's stress cases on a temporary Cell"
        );
        println!("      --park-duration N  Limit a nested session to N seconds");
        println!("      --park-outputs N   Simulate N outputs in a nested session");
        println!(
            "      --park-status      Print the running session's display and frame counters as JSON"
        );
        #[cfg(feature = "measure")]
        println!("      --park-trace FILE  Save per-display timings to a new file when Park ends");
        println!("                       Pass -- PROGRAM ARGUMENTS to open an application in Park");
    }
    println!("      --showoff        Open the saved Laboratory showoff workspace");
    println!("      --port <port>     Override the local HTTP listen port");
    println!(
        "      --peer-port <port> Save the peer UDP port for this Cell (default 6175; 0 automatic)"
    );
    println!("      --listen-addr <addr>  Override the local listen address");
    println!("      --quiet          Suppress normal status output");
    println!("      --simulation [cases]  Run scenarios, or resume a generated campaign");
    println!("      --cases <count>      Stop a generated campaign after this many cases");
    println!("      --simulation --replay <run>  Verify a saved deterministic run");
    println!("      --simulation-output <path>  Save run bundles in this directory");
    #[cfg(all(target_os = "linux", feature = "ui"))]
    println!("      --no-tray        Skip the tray icon and quit when the window closes");
    #[cfg(feature = "facade")]
    {
        println!("      --facade         Serve the browser Kanban and record view");
        println!(
            "      --facade-origin <https://domain>  Public origin behind a local HTTPS reverse proxy"
        );
        println!("                       at http://127.0.0.1:6174 (or --listen-addr / --port)");
    }
    println!();
    println!("Server mode:");
    #[cfg(all(target_os = "linux", any(feature = "ui", feature = "park")))]
    {
        println!(
            "      --laboratory-headless    Run the Interface cases without a window, each on a temporary Cell"
        );
        println!("      --laboratory-output PATH Save the JSON report to this file");
        println!(
            "  lince drive [--suite all|protein|edit|input|TAG] [--host null|headless] [--report FILE] [FILE.case]..."
        );
        println!(
            "                       The same driver with its own options; never on this Cell's data"
        );
        println!(
            "      --laboratory-fiote     Open Laboratory, where the real Fiote conversation test starts"
        );
    }
    {
        println!(
            "      --laboratory-fiote --laboratory-headless  Real Fiote conversation test without a window (uses provider usage)"
        );
        println!("      --laboratory-record UID  Existing Fiote to test");
        println!("      --laboratory-separate    Create a test Fiote with the chosen connection");
        println!("      --laboratory-profile ID  Native connection saved for that Fiote");
        println!("      --laboratory-model ID    Override the model for this test thread only");
        println!("      --laboratory-reasoning LEVEL  Override reasoning for this test only");
    }
    println!("      --server         Headless: run the Cell with no window. Requires an");
    println!("                       admin account — pass one on first run:");
    println!("      --initial-admin-password-file <path>  Create the first admin from a file");
    println!("      --initial-admin-password <password>   Same, but visible in `ps`");
    println!();
    println!("Administering a Cell with no window (run as the Cell's own user):");
    println!(
        "  lince credentials import-legacy FILE   Recover old encrypted credentials once; no ongoing vault password"
    );
    println!("  lince organ list                       Contacts, their trust, their login");
    println!("  lince ailuros inspect                  Hardware devices and their Signals");
    println!("  lince ailuros enroll KEY NAME SLUG EXPIRY  Enroll a disabled JPEG camera");
    println!("  lince ailuros enable <device-uid>       Enable a provisioned device");
    println!("  lince ailuros disable <device-uid>      Revoke device publication");
    println!("  lince organ users                      Who can log into this Cell");
    println!("  lince organ trust <who> known          Let them sync");
    println!("  lince organ login <who> <username>     Let them ENTER as that user (live mode)");
    println!("  lince organ logout <who>               Take it back");
    println!("  lince discovery                        Show the discovery doors");
    println!("  lince discovery accept-unknown on      Allow pairing; turn off once paired");
    println!();
    println!("To learn more visit https://lince.social")
}

fn has_arg(args: &[String], expected: &str) -> bool {
    args.iter().any(|arg| arg == expected)
}

#[cfg(any(
    all(target_os = "linux", any(feature = "ui", feature = "park")),
    all(any(target_os = "windows", target_os = "macos"), feature = "ui")
))]
fn interface_mode(args: &[String]) -> Result<lince_interface::product::Mode, Error> {
    use lince_interface::product::{MAX_OUTPUTS, Mode};

    let nested = has_arg(args, "--park-nested");
    if !nested && (has_arg(args, "--park-outputs") || has_arg(args, "--park-duration")) {
        return Err(Error::other(
            "--park-outputs and --park-duration require --park-nested",
        ));
    }
    if has_arg(args, "--park") {
        if nested {
            return Err(Error::other("Choose either --park or --park-nested"));
        }
        return Ok(Mode::ParkSession);
    }
    if !nested {
        return Ok(Mode::Window {
            tray: cfg!(target_os = "linux") && !has_arg(args, "--no-tray"),
        });
    }
    let number = |flag: &str| -> Result<Option<u64>, Error> {
        let mut values = args
            .iter()
            .enumerate()
            .filter(|(_, arg)| arg.as_str() == flag);
        let Some((i, _)) = values.next() else {
            return Ok(None);
        };
        let value = args.get(i + 1).and_then(|v| v.parse::<u64>().ok());
        if values.next().is_some() || value.is_none_or(|v| v == 0) {
            return Err(Error::other(format!(
                "Pass one positive integer after {flag}"
            )));
        }
        Ok(value)
    };
    let outputs = number("--park-outputs")?.unwrap_or(1);
    if outputs > MAX_OUTPUTS as u64 {
        return Err(Error::other(format!(
            "Park supports at most {MAX_OUTPUTS} outputs"
        )));
    }
    Ok(Mode::ParkNested {
        outputs: outputs as usize,
        seconds: number("--park-duration")?,
    })
}

fn startup_language(args: &[String]) -> Result<Option<String>, Error> {
    if !has_arg(args, "--language") {
        return Ok(None);
    }
    let tag = arg_value(args, "--language")
        .ok_or_else(|| Error::other("Pass en, pt-BR or art-x-ithkuil after --language"))?;
    let language = lince_i18n::Language::from_tag(&tag)
        .ok_or_else(|| Error::other("Choose en, pt-BR or art-x-ithkuil for --language"))?;
    Ok(Some(language.tag().into()))
}

fn arg_value(args: &[String], expected: &str) -> Option<String> {
    args.windows(2)
        .find_map(|window| (window[0] == expected).then(|| window[1].clone()))
}

fn resolve_listen_addr(args: &[String]) -> Result<Option<String>, Error> {
    if let Some(listen_addr) = arg_value(args, "--listen-addr") {
        validate_listen_addr(&listen_addr)?;
        return Ok(Some(listen_addr));
    }

    let Some(port) = arg_value(args, "--port") else {
        return Ok(None);
    };
    let port = port
        .parse::<u16>()
        .map_err(|error| Error::other(format!("Invalid port `{port}`: {error}")))?;
    let listen_addr = format!("127.0.0.1:{port}");
    validate_listen_addr(&listen_addr)?;
    Ok(Some(listen_addr))
}

fn validate_listen_addr(listen_addr: &str) -> Result<(), Error> {
    listen_addr
        .parse::<SocketAddr>()
        .map(|_| ())
        .map_err(|error| Error::other(format!("Invalid listen address `{listen_addr}`: {error}")))
}
