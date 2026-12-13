//! What the program is told to do, and where its data lives.
//!
//! The development data directory is separate from the owner's: the owner's Lince is running and
//! holds the real one. The program computes where the owner's directory is (a path, nothing is
//! opened) and refuses any data directory that is it, inside it, or contains it.

use std::path::{Path, PathBuf};

/// Environment variable that names the development data directory.
pub const DATA_ENV: &str = "LINCE_INTERFACE_DATA";

/// What to run.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Fill the development data directory with the fixture Records and scenes.
    Fixtures(FixtureOptions),
    /// The backend, the adapter and its checks, without a window.
    Headless(HeadlessOptions),
    /// The whole path without a window: backend, adapter, Content, the Stage on its null host.
    E2e(E2eOptions),
    /// The first window: the relation view's cards in a window inside the host compositor.
    Window(WindowOptions),
    /// Cases driven by the names of the program's controls, each on a temporary data directory
    /// and Cell of its own (`driver`).
    Drive(crate::driver::suite::Options),
    Help,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FixtureOptions {
    /// Records of the relation view (H1, H3).
    pub records: usize,
    /// Links among them.
    pub links: usize,
    /// Records behind the daily scene's Areas.
    pub daily_records: usize,
    pub seed: u64,
    /// Rebuild the scene journal even if one exists.
    pub fresh_scene: bool,
}

impl Default for FixtureOptions {
    fn default() -> Self {
        FixtureOptions {
            records: 1_000,
            links: 2_000,
            daily_records: 300,
            seed: 0x11CE,
            fresh_scene: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HeadlessOptions {
    /// Edits made through the backend while the query is live, to watch the row changes.
    pub edits: usize,
    /// Write the run's record as JSON here.
    pub record: Option<PathBuf>,
}

impl Default for HeadlessOptions {
    fn default() -> Self {
        HeadlessOptions {
            edits: 40,
            record: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct E2eOptions {
    /// Edits made through the backend once the cards are drawn.
    pub edits: usize,
    /// The camera's zoom; 1.0 shows cards large enough to be built.
    pub zoom: f64,
    /// The camera's centre; the saved camera's when absent.
    pub centre: Option<[f64; 2]>,
    pub record: Option<PathBuf>,
}

impl Default for E2eOptions {
    fn default() -> Self {
        E2eOptions {
            edits: 10,
            zoom: 1.0,
            centre: None,
            record: None,
        }
    }
}

/// The Stage's host for `window` (`--host`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Host {
    /// A window inside the running Wayland compositor.
    #[default]
    Nested,
    /// The displays themselves as the desktop (park mode): KMS through `lince-host-drm`, from a
    /// free virtual terminal.
    Drm,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowOptions {
    /// Scripted pan, zoom and drag, each measured.
    #[cfg(feature = "measure")]
    pub script: bool,
    /// H1's workload (`--physics`): the overview of the relation view while its graph layout
    /// runs, one card held and carried while the canvas pans, then the layout settling. Without
    /// it, H3's: pan, zoom and drag of built cards, and local echo.
    #[cfg(feature = "measure")]
    pub physics: bool,
    /// Keep the window open this long after the script.
    pub seconds: u64,
    /// Thread priorities (P-28): the frontend above the backend. Off with `--no-priorities`.
    pub priorities: bool,
    /// Busy work for the backend while the script runs: this many tasks running the relation
    /// view's query again and again (`--backend-load N`), to measure the frontend under it.
    #[cfg(feature = "measure")]
    pub backend_load: usize,
    pub zoom: f64,
    pub centre: Option<[f64; 2]>,
    pub fullscreen: bool,
    pub width: u32,
    pub height: u32,
    #[cfg(feature = "measure")]
    pub record: Option<PathBuf>,
    /// Collect per-display counters without entering the scripted fixture mode.
    #[cfg(feature = "measure")]
    pub park_trace: bool,
    /// Other programs' windows: the Compositor runs in the Stage's loop (`--compositor`), and
    /// these commands are started on its socket (`--program CMD`, repeatable).
    pub compositor: bool,
    pub programs: Vec<String>,
    /// Helpers started with desktop-automation permissions (`--helper GRANTS=CMD`, repeatable;
    /// implies the Compositor): each gets a connection of its own with exactly those grants.
    pub helpers: Vec<String>,
    /// Xwayland for X11 programs (`--xwayland`; implies the Compositor).
    pub xwayland: bool,
    /// A headless output at 1000 Hz instead of a window: frames back to back (`--back-to-back`).
    #[cfg(feature = "measure")]
    pub back_to_back: bool,
    /// Content's accessibility tree goes to the AccessKit adapter thread (off: `--no-access`).
    pub access: bool,
    /// The default elements' check (`--elements`, P-31): after the script, the toolbar (revealed
    /// by the corner mark) is carried by the Stage's move to a new place on the screen (or back
    /// to its default place when it was moved before), which the Stage saves; the next run
    /// restores it there.
    #[cfg(feature = "measure")]
    pub elements: bool,
    /// A terminal on the canvas (`--terminal`, unsaved): a shell in a pseudo-terminal through the
    /// Backend's terminal module; after the script, a line typed into it and a flood of output
    /// (`seq 1 100000`), measured.
    #[cfg(feature = "measure")]
    pub terminal: bool,
    /// A code editor on the canvas (`--editor`, unsaved) over a generated 100,000-line Rust
    /// document: after the script, scrolled with the wheel and typed into, measured (a text-heavy
    /// view).
    #[cfg(feature = "measure")]
    pub editor: bool,
    /// Pictures of the window (`--snapshot`): the first output as composed once the start-up is
    /// over and at the end of the run, written beside the record as `.start.ppm` and `.end.ppm`,
    /// where the host can read its output back (the headless host of `--back-to-back`; the nested
    /// host gives none).
    #[cfg(feature = "measure")]
    pub snapshot: bool,
    /// The canvas swept ±400 units at 400 units a second for this many seconds after the script
    /// (`--pan-seconds N`), as the phase "pan": other programs' windows playing while it moves.
    #[cfg(feature = "measure")]
    pub pan_seconds: u64,
    /// The default toolbar removed by the user's path (`--elements-remove`, P-31): revealed,
    /// selected with Ctrl + right click, Delete, and the deletion dialog's Delete chosen from the
    /// keyboard; the Stage saves the removal, and the next run does not bring it back.
    #[cfg(feature = "measure")]
    pub elements_remove: bool,
    /// Pictures on the canvas (`--images N`, unsaved): N items in a grid, each showing
    /// `files/pictures/pic-<i>.png` through Content's `image_source` (a Fetch the adapter answers);
    /// after the script, the time until every picture has landed and a pan over them, measured.
    #[cfg(feature = "measure")]
    pub images: u32,
    /// The spatial room (`--room`, P-47): the run starts on the fixture's Room workspace, shown in
    /// 3D over its World, instead of the relation view, without the script; it holds for
    /// `--seconds` and records its frames (the room's first frames: its uploads and imports).
    #[cfg(feature = "measure")]
    pub room: bool,
    /// The memory of a hidden workspace (`--switch`, P-56, P-57): once the session rests (the
    /// layout at rest, the pictures landed, the programs shown), the canvas goes to an empty
    /// workspace for 4.5 s and back, the process's and the GPU's memory sampled around each
    /// switch, and the whole memory audit at rest, after each switch and after a trim at the end.
    #[cfg(feature = "measure")]
    pub switch: bool,
    /// Freed heap memory given back to the system after a burst of Content's releases (P-58); off
    /// with `--no-trim`.
    pub trim: bool,
    /// The Stage's host (`--host nested|drm`, P-68): a window inside the running compositor, or
    /// the displays themselves as the desktop. `--back-to-back` takes the headless host instead.
    pub host: Host,
    /// The desktop session (`--session`, P-82): no script, other programs' windows and Xwayland,
    /// on the displays themselves unless a later `--host` says otherwise, and no end until "Log
    /// out of Park" (or the Stage's own end); `--seconds` is not read.
    pub session: bool,
    /// A case driven through this run (`driver`): no window, the case's own output on the null
    /// host or the headless host, and its steps once the program is up.
    pub drive: Option<crate::driver::Drive>,
    /// The run lasts until its window ends (the product's window, `product`): a close without a
    /// tray icon, "Quit Lince", a restart or an owner backup asked for, or the Stage's own end.
    /// `--seconds` is not read, and nothing of the workloads is waited for.
    pub until_end: bool,
    /// What the run opens by itself once Content runs (the product's `--showoff` and
    /// `--laboratory-fiote`).
    pub opens: Opens,
    /// Programs started on the Compositor's socket with literal arguments, no shell (the
    /// product's `-- PROGRAM ARGUMENTS`); `programs` are shell lines.
    pub applications: Vec<Vec<String>>,
    /// The nested host's windows, one output each (the product's `--park-outputs N`).
    pub outputs: usize,
}

/// What a run opens by itself, as the user would from the store or the palette.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Opens {
    /// The Showoff workspace (`driver::showoff`): shown, and made first when there is none.
    pub showoff: bool,
    /// The Laboratory's panel (`driver::laboratory`), where the real Fiote conversation test and
    /// the interface cases are started.
    pub laboratory: bool,
}

impl Default for WindowOptions {
    fn default() -> Self {
        WindowOptions {
            #[cfg(feature = "measure")]
            script: true,
            #[cfg(feature = "measure")]
            physics: false,
            seconds: 0,
            priorities: true,
            #[cfg(feature = "measure")]
            backend_load: 0,
            zoom: 1.0,
            centre: None,
            fullscreen: false,
            width: 1600,
            height: 900,
            #[cfg(feature = "measure")]
            record: None,
            #[cfg(feature = "measure")]
            park_trace: false,
            compositor: false,
            programs: Vec::new(),
            helpers: Vec::new(),
            xwayland: false,
            #[cfg(feature = "measure")]
            back_to_back: false,
            access: true,
            #[cfg(feature = "measure")]
            elements: false,
            #[cfg(feature = "measure")]
            terminal: false,
            #[cfg(feature = "measure")]
            editor: false,
            #[cfg(feature = "measure")]
            snapshot: false,
            #[cfg(feature = "measure")]
            pan_seconds: 0,
            #[cfg(feature = "measure")]
            elements_remove: false,
            #[cfg(feature = "measure")]
            images: 0,
            #[cfg(feature = "measure")]
            room: false,
            #[cfg(feature = "measure")]
            switch: false,
            trim: true,
            host: Host::Nested,
            session: false,
            drive: None,
            until_end: false,
            opens: Opens::default(),
            applications: Vec::new(),
            outputs: 1,
        }
    }
}

/// The program's configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// The data directory. In `lince-interface`, the development one: the Cell's data in `cell/`, the
    /// scene journal in `scene/`. In the product, Lince's own data directory: the Cell's data is
    /// the directory itself (`cell`), the scene journal in `scene/`, and the interface's other
    /// files beside the Cell's (`interface.lingua`, `park.json`, `custom-castles/`, …).
    pub data_dir: PathBuf,
    /// Where the Cell's data is when it is not `cell/` in the data directory.
    pub cell: Option<PathBuf>,
    /// Worker threads of the backend's runtime.
    pub backend_threads: usize,
    pub command: Command,
}

impl Config {
    /// The product's configuration: the interface on Lince's own data directory, whose Cell the
    /// product opened (`product`). No command: the product says what runs.
    pub fn product(data_dir: PathBuf) -> Config {
        Config {
            cell: Some(data_dir.clone()),
            data_dir,
            backend_threads: 2,
            command: Command::Help,
        }
    }

    pub fn cell_dir(&self) -> PathBuf {
        self.cell
            .clone()
            .unwrap_or_else(|| self.data_dir.join("cell"))
    }

    pub fn scene_dir(&self) -> PathBuf {
        self.data_dir.join("scene")
    }
}

/// The default development data directory: `$XDG_DATA_HOME/lince-interface/dev`.
pub fn default_data_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("lince-interface").join("dev"))
}

fn same_or_nested(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Refuses a data directory that is the owner's, inside it, or contains it. `owner` is where
/// today's Lince keeps its data; it is compared as given and, when it exists, resolved.
pub fn check_separate(data_dir: &Path, owner: Option<&Path>) -> Result<(), String> {
    if !data_dir.is_absolute() {
        return Err(format!(
            "the data directory must be an absolute path, not {}",
            data_dir.display()
        ));
    }
    let Some(owner) = owner else { return Ok(()) };
    let resolved = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if same_or_nested(data_dir, owner) || same_or_nested(&resolved(data_dir), &resolved(owner)) {
        return Err(format!(
            "{} is the owner's Lince data directory or overlaps it ({}); lince-interface uses its own",
            data_dir.display(),
            owner.display()
        ));
    }
    Ok(())
}

/// The usage text around the `window` command's own lines, which differ with `--features measure`.
macro_rules! usage {
    ($window:literal) => {
        concat!(
            "usage: lince-interface [--data DIR] [--backend-threads N] <command> [options]

commands:
  fixtures [--records N] [--links N] [--daily N] [--seed S] [--fresh-scene]
           fill the development data directory: Records and links for H1/H3, the daily scene
  headless [--edits N] [--record FILE.json]
           the backend and the adapter on the fixture query: row changes, checked
  e2e      [--edits N] [--zoom Z] [--centre X,Y] [--record FILE.json]
           backend, adapter, Content and the Stage on its null host, on the relation view
",
            $window,
            "  drive    [--suite all|protein|edit|input|TAG] [--host null|headless] [--report FILE.json] [--keep] [--list]
           [--limit SECONDS] [--patient] [FILE.case]...
           cases driven by the names of the program's controls (press, type, choose, wait for a
           state), each in a process of its own on a temporary data directory and Cell, never
           --data's; --suite runs the bundled cases, the mandatory Protein case first, after the
           requirements of Lince.lingua were tied to their cases; --host headless reads pictures
           back for the paint checks and snapshots (a GPU), null needs none; a wait ends early
           when nothing in the program changed for the case's patience (5 s), --patient lets
           every wait poll its whole timeout; the exit status says whether every case passed
  help

The data directory defaults to $XDG_DATA_HOME/lince-interface/dev (or $LINCE_INTERFACE_DATA). It is never
the owner's Lince data directory."
        )
    };
}

#[cfg(feature = "measure")]
pub const USAGE: &str = usage!(
    "  window   [--no-script] [--physics] [--seconds N] [--zoom Z] [--centre X,Y] [--fullscreen] [--size WxH]
           [--compositor] [--xwayland] [--program CMD]... [--no-access] [--back-to-back] [--record FILE.json]
           [--no-priorities] [--backend-load N] [--elements] [--terminal] [--editor] [--snapshot] [--pan-seconds N] [--elements-remove] [--images N] [--room] [--switch] [--no-trim]
           [--host nested|drm] [--session]
           the relation view in a window inside the host compositor, its cards placed by the graph
           layout; pan, zoom, drag and local echo measured over the cards (H3), or with --physics
           the overview while the layout runs, a card carried while the canvas pans (H1); with
           --compositor other programs' windows (each --program CMD is started on its socket);
           --helper GRANTS=CMD starts a helper with desktop-automation permissions on a connection
           of its own (window-list, window-control, output-control, capture, desktop-control,
           launch, comma-separated);
           with --elements the default toolbar moved to a new place, saved for the next run;
           with --terminal a shell in a terminal on the canvas, a line typed and a flood of output;
           with --editor a 100,000-line document in a code editor, scrolled and typed into;
           with --room the fixture's spatial room in 3D, held for --seconds without the script;
           with --switch the cards' workspace left for an empty one and back, memory sampled
           (after the session's pictures or programs); --no-trim keeps freed memory in the allocator;
           --host drm runs on the displays themselves as the desktop, from a free virtual terminal;
           --session is the desktop session: on the displays, with other programs' windows and
           Xwayland, no script, until \"Log out of Park\" (/session/logout in the palette)
"
);

#[cfg(not(feature = "measure"))]
pub const USAGE: &str = usage!(
    "  window   [--seconds N] [--zoom Z] [--centre X,Y] [--fullscreen] [--size WxH]
           [--compositor] [--xwayland] [--program CMD]... [--helper GRANTS=CMD]... [--no-access]
           [--no-priorities] [--no-trim] [--host nested|drm] [--session]
           the saved scene in a window inside the host compositor, held for --seconds; with
           --compositor other programs' windows (each --program CMD is started on its socket);
           --helper GRANTS=CMD starts a helper with desktop-automation permissions on a connection
           of its own (window-list, window-control, output-control, capture, desktop-control,
           launch, comma-separated); --no-trim keeps freed memory in the allocator;
           --host drm runs on the displays themselves as the desktop, from a free virtual terminal;
           --session is the desktop session: on the displays, with other programs' windows and
           Xwayland, until \"Log out of Park\" (/session/logout in the palette); the measured
           workloads (the script, --record and the rest) are in a build with --features measure
"
);

fn number<T: std::str::FromStr>(flag: &str, value: Option<String>) -> Result<T, String> {
    value
        .ok_or_else(|| format!("{flag} needs a value"))?
        .parse()
        .map_err(|_| format!("{flag}: not a number"))
}

/// Parses the arguments after the program name.
pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Config, String> {
    let mut args = args.into_iter();
    let mut data_dir = std::env::var_os(DATA_ENV).map(PathBuf::from);
    // A drive case with `data "…"` keeps its Cell in that folder: known before the process sets
    // its data directory override, which a later Cell may not change.
    let mut cell: Option<PathBuf> = None;
    let mut backend_threads = 2;
    let mut command = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => {
                data_dir = Some(PathBuf::from(
                    args.next().ok_or("--data needs a directory")?,
                ))
            }
            "--backend-threads" => backend_threads = number("--backend-threads", args.next())?,
            "fixtures" => {
                let mut o = FixtureOptions::default();
                while let Some(arg) = args.next() {
                    match arg.as_str() {
                        "--records" => o.records = number("--records", args.next())?,
                        "--links" => o.links = number("--links", args.next())?,
                        "--daily" => o.daily_records = number("--daily", args.next())?,
                        "--seed" => o.seed = number("--seed", args.next())?,
                        "--fresh-scene" => o.fresh_scene = true,
                        other => return Err(format!("fixtures: unknown option {other}")),
                    }
                }
                command = Some(Command::Fixtures(o));
            }
            "headless" => {
                let mut o = HeadlessOptions::default();
                while let Some(arg) = args.next() {
                    match arg.as_str() {
                        "--edits" => o.edits = number("--edits", args.next())?,
                        "--record" => {
                            o.record =
                                Some(PathBuf::from(args.next().ok_or("--record needs a file")?))
                        }
                        other => return Err(format!("headless: unknown option {other}")),
                    }
                }
                command = Some(Command::Headless(o));
            }
            "e2e" => {
                let mut o = E2eOptions::default();
                while let Some(arg) = args.next() {
                    match arg.as_str() {
                        "--edits" => o.edits = number("--edits", args.next())?,
                        "--zoom" => o.zoom = number("--zoom", args.next())?,
                        "--centre" => {
                            let v = args.next().ok_or("--centre needs X,Y")?;
                            let (x, y) = v.split_once(',').ok_or("--centre needs X,Y")?;
                            o.centre = Some([
                                x.trim().parse().map_err(|_| "--centre: not a number")?,
                                y.trim().parse().map_err(|_| "--centre: not a number")?,
                            ]);
                        }
                        "--record" => {
                            o.record =
                                Some(PathBuf::from(args.next().ok_or("--record needs a file")?))
                        }
                        other => return Err(format!("e2e: unknown option {other}")),
                    }
                }
                command = Some(Command::E2e(o));
            }
            "window" => {
                let mut o = WindowOptions::default();
                while let Some(arg) = args.next() {
                    match arg.as_str() {
                        #[cfg(feature = "measure")]
                        "--no-script" => o.script = false,
                        #[cfg(feature = "measure")]
                        "--physics" => {
                            o.physics = true;
                            o.zoom = 0.164;
                            o.centre = Some([0.0, 0.0]);
                        }
                        "--seconds" => o.seconds = number("--seconds", args.next())?,
                        "--no-priorities" => o.priorities = false,
                        #[cfg(feature = "measure")]
                        "--backend-load" => o.backend_load = number("--backend-load", args.next())?,
                        "--zoom" => o.zoom = number("--zoom", args.next())?,
                        "--centre" => {
                            let v = args.next().ok_or("--centre needs X,Y")?;
                            let (x, y) = v.split_once(',').ok_or("--centre needs X,Y")?;
                            o.centre = Some([
                                x.trim().parse().map_err(|_| "--centre: not a number")?,
                                y.trim().parse().map_err(|_| "--centre: not a number")?,
                            ]);
                        }
                        "--fullscreen" => o.fullscreen = true,
                        "--size" => {
                            let v = args.next().ok_or("--size needs WxH")?;
                            let (w, h) = v.split_once('x').ok_or("--size needs WxH")?;
                            o.width = w.parse().map_err(|_| "--size: not a number")?;
                            o.height = h.parse().map_err(|_| "--size: not a number")?;
                        }
                        #[cfg(feature = "measure")]
                        "--record" => {
                            o.record =
                                Some(PathBuf::from(args.next().ok_or("--record needs a file")?))
                        }
                        "--compositor" => o.compositor = true,
                        "--no-access" => o.access = false,
                        #[cfg(feature = "measure")]
                        "--elements" => o.elements = true,
                        #[cfg(feature = "measure")]
                        "--terminal" => o.terminal = true,
                        #[cfg(feature = "measure")]
                        "--editor" => o.editor = true,
                        #[cfg(feature = "measure")]
                        "--room" => {
                            o.room = true;
                            o.script = false;
                        }
                        #[cfg(feature = "measure")]
                        "--snapshot" => o.snapshot = true,
                        #[cfg(feature = "measure")]
                        "--switch" => o.switch = true,
                        "--no-trim" => o.trim = false,
                        #[cfg(feature = "measure")]
                        "--pan-seconds" => o.pan_seconds = number("--pan-seconds", args.next())?,
                        #[cfg(feature = "measure")]
                        "--elements-remove" => o.elements_remove = true,
                        #[cfg(feature = "measure")]
                        "--images" => o.images = number("--images", args.next())?,
                        "--xwayland" => o.xwayland = true,
                        #[cfg(feature = "measure")]
                        "--back-to-back" => o.back_to_back = true,
                        "--program" => o
                            .programs
                            .push(args.next().ok_or("--program needs a command")?),
                        "--helper" => {
                            let spec = args.next().ok_or("--helper needs GRANTS=CMD")?;
                            let (grants, cmd) =
                                spec.split_once('=').ok_or("--helper needs GRANTS=CMD")?;
                            crate::programs::parse_grants(grants)?;
                            if cmd.trim().is_empty() {
                                return Err("--helper needs a command after GRANTS=".into());
                            }
                            o.helpers.push(spec);
                        }
                        "--session" => {
                            o.session = true;
                            #[cfg(feature = "measure")]
                            {
                                o.script = false;
                            }
                            o.compositor = true;
                            o.xwayland = true;
                            o.host = Host::Drm;
                        }
                        "--host" => {
                            o.host = match args.next().as_deref() {
                                Some("nested") => Host::Nested,
                                Some("drm") => Host::Drm,
                                _ => return Err("--host needs nested or drm".into()),
                            }
                        }
                        other => return Err(format!("window: unknown option {other}")),
                    }
                }
                #[cfg(feature = "measure")]
                if o.back_to_back && o.host == Host::Drm {
                    return Err(
                        "--back-to-back runs on the headless host, not with --host drm".into(),
                    );
                }
                #[cfg(feature = "measure")]
                if o.session && (o.back_to_back || o.script) {
                    return Err("--session is the desktop itself: without the script, and not --back-to-back".into());
                }
                command = Some(Command::Window(o));
            }
            "drive" => {
                let o = crate::driver::suite::parse_options(&mut args)?;
                data_dir = Some(o.data_dir());
                cell = crate::driver::suite::data_cell(&o);
                command = Some(Command::Drive(o));
            }
            "help" | "--help" | "-h" => command = Some(Command::Help),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let data_dir = data_dir
        .or_else(default_data_dir)
        .ok_or("no data directory: pass --data DIR")?;
    Ok(Config {
        data_dir,
        cell,
        backend_threads: backend_threads.max(1),
        command: command.unwrap_or(Command::Help),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owners_directory_is_refused() {
        let owner = Path::new("/home/someone/.config/lince");
        assert!(check_separate(Path::new("/home/someone/.config/lince"), Some(owner)).is_err());
        assert!(
            check_separate(Path::new("/home/someone/.config/lince/next"), Some(owner)).is_err()
        );
        assert!(check_separate(Path::new("/home/someone/.config"), Some(owner)).is_err());
        assert!(check_separate(Path::new("relative/dir"), Some(owner)).is_err());
        assert!(
            check_separate(
                Path::new("/home/someone/.local/share/lince-interface/dev"),
                Some(owner)
            )
            .is_ok()
        );
    }

    /// The product's layout: the Cell's data is the data directory itself, the scene `scene/` in
    /// it; `lince-interface`'s keeps the Cell in `cell/`.
    #[test]
    fn the_products_cell_is_its_data_directory() {
        let product = Config::product(PathBuf::from("/home/someone/.config/lince"));
        assert_eq!(
            product.cell_dir(),
            PathBuf::from("/home/someone/.config/lince")
        );
        assert_eq!(
            product.scene_dir(),
            PathBuf::from("/home/someone/.config/lince/scene")
        );
        let development = parse(["--data", "/tmp/x", "help"].map(String::from)).expect("parse");
        assert_eq!(development.cell_dir(), PathBuf::from("/tmp/x/cell"));
        assert_eq!(development.scene_dir(), PathBuf::from("/tmp/x/scene"));
    }

    #[test]
    fn arguments() {
        let c = parse(
            [
                "--data",
                "/tmp/x",
                "fixtures",
                "--records",
                "50",
                "--fresh-scene",
            ]
            .map(String::from),
        )
        .expect("parse");
        assert_eq!(c.data_dir, PathBuf::from("/tmp/x"));
        assert_eq!(
            c.command,
            Command::Fixtures(FixtureOptions {
                records: 50,
                fresh_scene: true,
                ..FixtureOptions::default()
            })
        );
        assert!(parse(["--data", "/tmp/x", "headless", "--nope"].map(String::from)).is_err());
        assert_eq!(
            parse(["--data", "/tmp/x"].map(String::from))
                .expect("parse")
                .command,
            Command::Help
        );
    }

    #[test]
    fn window_arguments() {
        let c = parse(
            [
                "--data",
                "/tmp/x",
                "window",
                "--program",
                "foot",
                "--program",
                "vkcube --wsi wayland",
                "--no-access",
                "--size",
                "1280x720",
            ]
            .map(String::from),
        )
        .expect("parse");
        let Command::Window(o) = c.command else {
            panic!("a window")
        };
        assert!(!o.access && !o.compositor);
        assert_eq!(o.programs, ["foot", "vkcube --wsi wayland"]);
        assert_eq!((o.width, o.height), (1_280, 720));
        assert!(parse(["--data", "/tmp/x", "window", "--program"].map(String::from)).is_err());
        assert!(o.priorities, "priorities on by default");
        let c =
            parse(["--data", "/tmp/x", "window", "--no-priorities", "--no-trim"].map(String::from))
                .expect("parse");
        let Command::Window(o) = c.command else {
            panic!("a window")
        };
        assert!(!o.priorities && !o.trim);
        assert_eq!(
            o.host,
            Host::Nested,
            "a window inside the running compositor by default"
        );
        let c = parse(["--data", "/tmp/x", "window", "--host", "drm"].map(String::from))
            .expect("parse");
        let Command::Window(o) = c.command else {
            panic!("a window")
        };
        assert_eq!(o.host, Host::Drm);
        assert!(parse(["--data", "/tmp/x", "window", "--host", "x11"].map(String::from)).is_err());
        assert!(parse(["--data", "/tmp/x", "window", "--host"].map(String::from)).is_err());
        let c =
            parse(["--data", "/tmp/x", "window", "--session"].map(String::from)).expect("parse");
        let Command::Window(o) = c.command else {
            panic!("a window")
        };
        assert!(o.session && o.compositor && o.xwayland);
        assert_eq!(o.host, Host::Drm);
        let c = parse(
            [
                "--data",
                "/tmp/x",
                "window",
                "--session",
                "--host",
                "nested",
            ]
            .map(String::from),
        )
        .expect("parse");
        let Command::Window(o) = c.command else {
            panic!("a window")
        };
        assert_eq!((o.session, o.host), (true, Host::Nested));
        assert!(USAGE.contains("--session"));
    }

    /// Without `--features measure` the measured workloads' options are not known.
    #[cfg(not(feature = "measure"))]
    #[test]
    fn the_measured_options_need_the_measure_feature() {
        for flag in [
            "--record",
            "--no-script",
            "--physics",
            "--switch",
            "--back-to-back",
        ] {
            assert!(
                parse(["--data", "/tmp/x", "window", flag].map(String::from)).is_err(),
                "{flag}"
            );
        }
        assert!(!USAGE.contains("--physics"));
    }

    #[cfg(feature = "measure")]
    #[test]
    fn measured_window_arguments() {
        let c =
            parse(["--data", "/tmp/x", "window", "--physics"].map(String::from)).expect("parse");
        let Command::Window(o) = c.command else {
            panic!("a window")
        };
        assert!(o.physics);
        assert_eq!(
            (o.zoom, o.centre),
            (0.164, Some([0.0, 0.0])),
            "H1's overview"
        );
        assert!(o.backend_load == 0, "no load by default");
        let c = parse(["--data", "/tmp/x", "window", "--backend-load", "4"].map(String::from))
            .expect("parse");
        let Command::Window(o) = c.command else {
            panic!("a window")
        };
        assert!(o.backend_load == 4);
        let c = parse(["--data", "/tmp/x", "window", "--switch", "--no-trim"].map(String::from))
            .expect("parse");
        let Command::Window(o) = c.command else {
            panic!("a window")
        };
        assert!(o.switch && !o.trim);
        let c =
            parse(["--data", "/tmp/x", "window", "--host", "drm", "--no-script"].map(String::from))
                .expect("parse");
        let Command::Window(o) = c.command else {
            panic!("a window")
        };
        assert_eq!((o.host, o.script), (Host::Drm, false));
        assert!(
            parse(
                [
                    "--data",
                    "/tmp/x",
                    "window",
                    "--host",
                    "drm",
                    "--back-to-back"
                ]
                .map(String::from)
            )
            .is_err(),
            "the headless host and the displays: one host"
        );
        let c =
            parse(["--data", "/tmp/x", "window", "--session"].map(String::from)).expect("parse");
        let Command::Window(o) = c.command else {
            panic!("a window")
        };
        assert!(!o.script, "the session runs no script");
        assert!(
            parse(["--data", "/tmp/x", "window", "--session", "--back-to-back"].map(String::from))
                .is_err()
        );
    }
}
