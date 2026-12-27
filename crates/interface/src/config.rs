use std::path::{Path, PathBuf};

pub const DATA_ENV: &str = "LINCE_INTERFACE_DATA";

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Fixtures(FixtureOptions),
    Headless(HeadlessOptions),
    E2e(E2eOptions),
    Window(WindowOptions),
    Drive(crate::driver::suite::Options),
    Help,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FixtureOptions {
    pub records: usize,
    pub links: usize,
    pub daily_records: usize,
    pub seed: u64,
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
    pub edits: usize,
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
    pub edits: usize,
    pub zoom: f64,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Host {
    #[default]
    Nested,
    Drm,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowOptions {
    #[cfg(feature = "measure")]
    pub script: bool,
    #[cfg(feature = "measure")]
    pub physics: bool,
    pub seconds: u64,
    pub priorities: bool,
    #[cfg(feature = "measure")]
    pub backend_load: usize,
    pub zoom: f64,
    pub centre: Option<[f64; 2]>,
    pub fullscreen: bool,
    pub width: u32,
    pub height: u32,
    #[cfg(feature = "measure")]
    pub record: Option<PathBuf>,
    #[cfg(feature = "measure")]
    pub park_trace: bool,
    pub compositor: bool,
    pub programs: Vec<String>,
    pub helpers: Vec<String>,
    pub xwayland: bool,
    #[cfg(feature = "measure")]
    pub back_to_back: bool,
    pub access: bool,
    #[cfg(feature = "measure")]
    pub elements: bool,
    #[cfg(feature = "measure")]
    pub terminal: bool,
    #[cfg(feature = "measure")]
    pub editor: bool,
    #[cfg(feature = "measure")]
    pub snapshot: bool,
    #[cfg(feature = "measure")]
    pub pan_seconds: u64,
    #[cfg(feature = "measure")]
    pub elements_remove: bool,
    #[cfg(feature = "measure")]
    pub images: u32,
    #[cfg(feature = "measure")]
    pub room: bool,
    #[cfg(feature = "measure")]
    pub switch: bool,
    #[cfg(any(target_os = "linux", test))]
    pub trim: bool,
    pub host: Host,
    pub session: bool,
    pub drive: Option<crate::driver::Drive>,
    pub until_end: bool,
    pub opens: Opens,
    pub applications: Vec<Vec<String>>,
    pub outputs: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Opens {
    pub showoff: bool,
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
            #[cfg(any(target_os = "linux", test))]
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

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub data_dir: PathBuf,
    pub cell: Option<PathBuf>,
    pub backend_threads: usize,
    pub command: Command,
}

impl Config {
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
           launch, clipboard, comma-separated);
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
           launch, clipboard, comma-separated); --no-trim keeps freed memory in the allocator;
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

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Config, String> {
    let mut args = args.into_iter();
    let mut data_dir = std::env::var_os(DATA_ENV).map(PathBuf::from);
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
                        #[cfg(any(target_os = "linux", test))]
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
