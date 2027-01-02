use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lince_content::world::World;
use serde::{Deserialize, Serialize};

pub(crate) mod park_commands;

pub const FILE: &str = "park.json";
const MAX_BYTES: u64 = 1 << 20;

pub const NOT_CHOSEN: &str = "Choose this command in park.json, in Lince's data directory.";
pub const WHILE_LOCKED: &str = "This command is not permitted while locked.";
pub const NO_COMPOSITOR: &str = "Programs open inside Lince only while its compositor runs.";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    Clipboard,
    WindowList,
    WindowControl,
    OutputControl,
    Capture,
    InputMethod,
    DesktopControl,
    Launch,
}

impl Capability {
    pub const ALL: [Self; 8] = [
        Self::Clipboard,
        Self::WindowList,
        Self::WindowControl,
        Self::OutputControl,
        Self::Capture,
        Self::InputMethod,
        Self::DesktopControl,
        Self::Launch,
    ];
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Description {
    pub program: String,
    #[serde(default)]
    pub arguments: Vec<String>,
    #[serde(default)]
    pub directory: Option<PathBuf>,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
}

impl Description {
    pub fn valid(&self) -> bool {
        !self.program.is_empty()
            && self.program.len() <= 4096
            && !self.program.contains('\0')
            && self.capabilities.len() <= Capability::ALL.len()
            && self
                .capabilities
                .iter()
                .enumerate()
                .all(|(index, capability)| !self.capabilities[..index].contains(capability))
            && self.arguments.len() <= 4096
            && self
                .arguments
                .iter()
                .all(|argument| !argument.contains('\0'))
            && self.arguments.iter().map(String::len).sum::<usize>() <= 262_144
    }

    fn bounded(&self) -> bool {
        self.valid()
            && self.arguments.len() <= 64
            && self.arguments.iter().all(|argument| argument.len() <= 4096)
            && self.directory.as_ref().is_none_or(|directory| {
                directory.is_absolute()
                    && directory.as_os_str().len() <= 4096
                    && !directory.to_string_lossy().contains('\0')
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Terminal,
    Launcher,
    Lock,
    Startup,
    StopStartup,
}

impl Program {
    pub const ALL: [Self; 5] = [
        Self::Terminal,
        Self::Launcher,
        Self::Lock,
        Self::Startup,
        Self::StopStartup,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Launcher => "Application launcher",
            Self::Lock => "Screen locker",
            Self::Startup => "Session startup",
            Self::StopStartup => "Stop the startup program",
        }
    }

    pub fn of_command(id: &str) -> Option<Program> {
        match id {
            "launch.terminal" => Some(Self::Terminal),
            "launch.launcher" => Some(Self::Launcher),
            "session.lock" => Some(Self::Lock),
            "launch.startup" => Some(Self::Startup),
            "launch.stop-startup" => Some(Self::StopStartup),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    BrightnessDown,
    BrightnessUp,
    VolumeDown,
    VolumeUp,
    VolumeMute,
    MicrophoneMute,
    MediaPlayPause,
    MediaNext,
    MediaPrevious,
    ScreenshotScreen,
    ScreenshotRegion,
    Editor,
    DisplayOff,
    DisplayOn,
}

impl Action {
    pub const ALL: [Self; 14] = [
        Self::BrightnessDown,
        Self::BrightnessUp,
        Self::VolumeDown,
        Self::VolumeUp,
        Self::VolumeMute,
        Self::MicrophoneMute,
        Self::MediaPlayPause,
        Self::MediaNext,
        Self::MediaPrevious,
        Self::ScreenshotScreen,
        Self::ScreenshotRegion,
        Self::Editor,
        Self::DisplayOff,
        Self::DisplayOn,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::BrightnessDown => "hardware.brightness-down",
            Self::BrightnessUp => "hardware.brightness-up",
            Self::VolumeDown => "hardware.volume-down",
            Self::VolumeUp => "hardware.volume-up",
            Self::VolumeMute => "hardware.volume-mute",
            Self::MicrophoneMute => "hardware.microphone-mute",
            Self::MediaPlayPause => "media.play-pause",
            Self::MediaNext => "media.next",
            Self::MediaPrevious => "media.previous",
            Self::ScreenshotScreen => "capture.screen",
            Self::ScreenshotRegion => "capture.region",
            Self::Editor => "launch.editor",
            Self::DisplayOff => "hardware.display-off",
            Self::DisplayOn => "hardware.display-on",
        }
    }

    pub fn of_command(id: &str) -> Option<Action> {
        Self::ALL.into_iter().find(|action| action.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::BrightnessDown => "Decrease brightness",
            Self::BrightnessUp => "Increase brightness",
            Self::VolumeDown => "Decrease volume",
            Self::VolumeUp => "Increase volume",
            Self::VolumeMute => "Toggle audio mute",
            Self::MicrophoneMute => "Toggle microphone mute",
            Self::MediaPlayPause => "Play or pause media",
            Self::MediaNext => "Next media track",
            Self::MediaPrevious => "Previous media track",
            Self::ScreenshotScreen => "Capture the screen",
            Self::ScreenshotRegion => "Capture a region",
            Self::Editor => "Open the chosen editor",
            Self::DisplayOff => "Turn displays off",
            Self::DisplayOn => "Turn displays on",
        }
    }

    pub fn repeats(self) -> bool {
        matches!(
            self,
            Self::BrightnessDown | Self::BrightnessUp | Self::VolumeDown | Self::VolumeUp
        )
    }

    pub fn lockable(self) -> bool {
        matches!(
            self,
            Self::BrightnessDown
                | Self::BrightnessUp
                | Self::VolumeDown
                | Self::VolumeUp
                | Self::VolumeMute
                | Self::MicrophoneMute
                | Self::MediaPlayPause
                | Self::MediaNext
                | Self::MediaPrevious
                | Self::DisplayOff
                | Self::DisplayOn
        )
    }

    pub fn capability(self) -> Option<Capability> {
        match self {
            Self::ScreenshotScreen | Self::ScreenshotRegion => Some(Capability::Capture),
            Self::DisplayOff | Self::DisplayOn => Some(Capability::OutputControl),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub command: Description,
    #[serde(default)]
    pub allow_when_locked: bool,
}

impl Command {
    pub fn validate(&self, action: Action) -> Result<(), String> {
        if !self.command.bounded() {
            return Err("Use an executable, up to 64 literal arguments of at most 4096 bytes, and an absolute working directory.".into());
        }
        if self.allow_when_locked && !action.lockable() {
            return Err(
                "Only hardware, display-power and media controls can be allowed while locked."
                    .into(),
            );
        }
        if self
            .command
            .capabilities
            .iter()
            .any(|capability| Some(*capability) != action.capability())
        {
            return Err("Only screenshot commands may request capture access, and only display-power commands may request output-control access.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(transparent)]
pub struct External(pub BTreeMap<Action, Command>);

impl External {
    pub fn validate(&self) -> Result<(), String> {
        self.0.iter().try_for_each(|(action, command)| {
            command
                .validate(*action)
                .map_err(|error| format!("{}: {error}", action.label()))
        })
    }

    pub fn command(&self, action: Action, locked: bool) -> Result<Description, String> {
        if locked && !action.lockable() {
            return Err(WHILE_LOCKED.into());
        }
        let Some(command) = self.0.get(&action) else {
            return screenshot(action, "", false).ok_or_else(|| NOT_CHOSEN.into());
        };
        command.validate(action)?;
        if locked && !command.allow_when_locked {
            return Err(WHILE_LOCKED.into());
        }
        Ok(command.command.clone())
    }
}

const SAVE_SCRIPT: &str = r#"set -eu
mode=$1
directory=$2
pointer=$3
output=${4-}
command -v grim >/dev/null
geometry=
if [ "$mode" = region ]; then
    command -v slurp >/dev/null
    geometry=$(env -u WAYLAND_SOCKET slurp) || exit 0
    [ -n "$geometry" ] || exit 0
fi
if [ -z "$directory" ]; then
    directory=$(xdg-user-dir PICTURES 2>/dev/null) || directory="$HOME/Pictures"
    [ -n "$directory" ] || directory="$HOME/Pictures"
fi
mkdir -p -- "$directory"
file=$(mktemp "$directory/Screenshot-$(date +%Y-%m-%d_%H-%M-%S)-XXXXXX.png")
trap 'rm -f -- "$file"' EXIT
set --
if [ "$pointer" = true ]; then set -- "$@" -c; fi
if [ "$mode" = region ]; then set -- "$@" -g "$geometry"; fi
if [ "$mode" = screen ] && [ -n "$output" ]; then set -- "$@" -o "$output"; fi
grim "$@" "$file"
trap - EXIT
"#;

const COPY_SCRIPT: &str = r#"# Drop the capture connection before opening a regular desktop clipboard connection.
if [ -n "${WAYLAND_SOCKET-}" ]; then
    wayland_fd=$WAYLAND_SOCKET
    exec {wayland_fd}>&-
    unset WAYLAND_SOCKET
fi
exec wl-copy --type image/png < "$file"
"#;

pub fn screenshot(action: Action, directory: &str, show_pointer: bool) -> Option<Description> {
    let mode = match action {
        Action::ScreenshotScreen => "screen",
        Action::ScreenshotRegion => "region",
        _ => return None,
    };
    Some(Description {
        program: "bash".into(),
        arguments: vec![
            "-c".into(),
            format!("{SAVE_SCRIPT}{COPY_SCRIPT}"),
            "lince-screenshot".into(),
            mode.into(),
            directory.into(),
            show_pointer.to_string(),
        ],
        directory: None,
        capabilities: vec![Capability::Capture],
    })
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PointerSettings {
    pub tap: Option<bool>,
    pub natural_scroll: Option<bool>,
    pub left_handed: Option<bool>,
    pub acceleration: Option<f64>,
}

impl PointerSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self
            .acceleration
            .is_some_and(|speed| !speed.is_finite() || !(-1.0..=1.0).contains(&speed))
        {
            return Err(
                "Pointer acceleration must be a finite number from -1 to 1, or the device default."
                    .into(),
            );
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub fn apply(&self, input: &mut lince_host_drm::config::InputConfig) {
        if let Some(tap) = self.tap {
            input.tap = Some(tap);
        }
        if let Some(natural) = self.natural_scroll {
            input.natural_scroll = Some(natural);
            input.natural_scroll_mouse = Some(natural);
        }
        if let Some(left) = self.left_handed {
            input.left_handed = Some(left);
        }
        if let Some(speed) = self.acceleration {
            input.accel_speed = Some(speed);
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub graphics: crate::desktop_settings::Graphics,
    pub pointer: PointerSettings,
    pub external: External,
    pub terminal: Option<Description>,
    pub launcher: Option<Description>,
    pub lock: Option<Description>,
    pub ready: Option<Description>,
    pub stop_startup: Option<Description>,
}

impl Settings {
    pub fn program(&self, program: Program) -> Option<&Description> {
        match program {
            Program::Terminal => &self.terminal,
            Program::Launcher => &self.launcher,
            Program::Lock => &self.lock,
            Program::Startup => &self.ready,
            Program::StopStartup => &self.stop_startup,
        }
        .as_ref()
    }

    pub fn validate(&self) -> Result<(), String> {
        self.pointer.validate()?;
        self.external.validate()?;
        for program in Program::ALL {
            if self.program(program).is_some_and(|value| !value.bounded()) {
                return Err(format!(
                    "{} needs an executable name, up to 64 literal arguments, and an optional absolute working directory.",
                    program.label()
                ));
            }
        }
        Ok(())
    }

    pub fn parse(bytes: &[u8]) -> Result<Settings, String> {
        let settings: Settings = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn read(data: &Path) -> (Settings, Option<String>) {
        use std::io::Read;
        let path = data.join(FILE);
        let mut bytes = Vec::new();
        match std::fs::File::open(&path)
            .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Settings::default(), None),
            Err(e) => (
                Settings::default(),
                Some(format!("{}: {e}", path.display())),
            ),
            Ok(n) if n as u64 > MAX_BYTES => (
                Settings::default(),
                Some(format!("{}: larger than 1 MiB", path.display())),
            ),
            Ok(_) => match Settings::parse(&bytes) {
                Ok(settings) => (settings, None),
                Err(e) => (
                    Settings::default(),
                    Some(format!("{}: {e}", path.display())),
                ),
            },
        }
    }

    pub fn command(&self, id: &str, locked: bool) -> Option<Result<Description, String>> {
        if let Some(action) = Action::of_command(id) {
            return Some(self.external.command(action, locked));
        }
        let program = Program::of_command(id)?;
        if locked {
            return Some(Err(WHILE_LOCKED.into()));
        }
        Some(match (self.program(program), program) {
            (Some(chosen), _) => Ok(chosen.clone()),
            (None, Program::Terminal) => Ok(Description {
                program: terminal_program(std::env::var_os("TERM"), std::env::var_os("PATH")),
                arguments: Vec::new(),
                directory: None,
                capabilities: Vec::new(),
            }),
            (None, _) => Err(NOT_CHOSEN.into()),
        })
    }
}

pub fn document(data: &Path) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    use std::io::Read;
    let path = data.join(FILE);
    let mut bytes = Vec::new();
    match std::fs::File::open(&path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
    {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::Map::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
        Ok(n) if n as u64 > MAX_BYTES => Err(format!("{}: larger than 1 MiB", path.display())),
        Ok(_) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display())),
    }
}

pub fn update(
    data: &Path,
    edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>),
) -> Result<Settings, String> {
    try_update(data, |doc| {
        edit(doc);
        Ok(())
    })
}

fn try_update(
    data: &Path,
    edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>) -> Result<(), String>,
) -> Result<Settings, String> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut doc = document(data)?;
    edit(&mut doc)?;
    let bytes =
        serde_json::to_vec_pretty(&serde_json::Value::Object(doc)).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("park.json exceeds 1 MiB.".into());
    }
    let settings = Settings::parse(&bytes)?;
    std::fs::create_dir_all(data).map_err(|e| e.to_string())?;
    let written = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new_in(data)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist(data.join(FILE)).map_err(|e| e.error)?;
        std::fs::File::open(data)?.sync_all()
    })();
    written.map_err(|e| e.to_string())?;
    Ok(settings)
}

pub fn with_park_input(
    mut input: crate::input_settings::InputSettings,
    data: &Path,
) -> crate::input_settings::InputSettings {
    use std::io::Read;
    let mut bytes = Vec::new();
    let read = std::fs::File::open(data.join(FILE))
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes));
    if !read.is_ok_and(|n| n as u64 <= MAX_BYTES) {
        return input;
    }
    let Ok(serde_json::Value::Object(file)) = serde_json::from_slice::<serde_json::Value>(&bytes)
    else {
        return input;
    };
    let mut doc = serde_json::Map::new();
    if input.keyboard.is_none()
        && let Some(keyboard) = file.get("keyboard")
    {
        doc.insert("keyboard".into(), keyboard.clone());
    }
    if input.absolute.is_empty()
        && let Some(devices) = file.get("devices")
    {
        doc.insert("absolute".into(), devices.clone());
    }
    if doc.is_empty() {
        return input;
    }
    let park = crate::input_settings::decode(&doc);
    if park.keyboard.is_some() {
        input.keyboard = park.keyboard;
    }
    if !park.absolute.is_empty() {
        input.absolute = park.absolute;
    }
    for why in park.refused {
        eprintln!("lince-interface: {FILE}: {why}");
        input.refused.push(why);
    }
    input
}

pub fn starts_program(id: &str) -> bool {
    park_commands::custom(id) || Action::of_command(id).is_some() || Program::of_command(id).is_some()
}

fn terminal_program(term: Option<std::ffi::OsString>, path: Option<std::ffi::OsString>) -> String {
    #[cfg(windows)]
    let executable = |path: &Path| path.is_file() || path.with_extension("exe").is_file();
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    #[cfg(unix)]
    let executable = |path: &Path| {
        path.metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    };
    term.and_then(|term| term.into_string().ok())
        .filter(|term| !term.is_empty())
        .filter(|term| {
            if term.contains('/') {
                executable(Path::new(term))
            } else {
                path.as_ref().is_some_and(|path| {
                    std::env::split_paths(path).any(|directory| executable(&directory.join(term)))
                })
            }
        })
        .unwrap_or_else(|| "ghostty".into())
}

#[derive(Debug)]
pub struct Desktop {
    settings: Settings,
    socket: Option<String>,
    x_display: Option<u32>,
    locked: Arc<AtomicBool>,
}

pub fn lock_flag(w: &World) -> Option<Arc<AtomicBool>> {
    w.ext::<Desktop>().map(|desktop| desktop.locked.clone())
}

pub(crate) fn graphics(w: &World) -> crate::desktop_settings::Graphics {
    w.ext::<Desktop>().map(|d| d.settings.graphics).unwrap_or_default()
}

pub fn install(
    w: &mut World,
    settings: Settings,
    problem: Option<String>,
    socket: Option<String>,
    x_display: Option<u32>,
    session: bool,
) {
    if let Some(problem) = problem {
        w.notices.push(Arc::from(format!(
            "The desktop settings were not read: {problem}"
        )));
    }
    let desktop = Rc::new(Desktop {
        settings,
        socket,
        x_display,
        locked: Arc::default(),
    });
    w.set_ext(desktop.clone());
    if session && let Some(ready) = desktop.settings.program(Program::Startup).cloned() {
        start(w, &desktop, "launch.startup", ready);
    }
}

pub fn replace(w: &mut World, settings: Settings) {
    let Some(old) = w.ext::<Desktop>() else {
        return;
    };
    w.set_ext(Rc::new(Desktop {
        settings,
        socket: old.socket.clone(),
        x_display: old.x_display,
        locked: old.locked.clone(),
    }));
    #[cfg(target_os = "linux")]
    if let Some(p) = w.ext::<crate::store::Placing>()
        && let Some(adder) = &p.adder
    {
        screenshot_keys(w, adder);
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn screenshot_keys(w: &World, adder: &crate::adding::Adder) {
    let Some(desktop) = w.ext::<Desktop>() else { return };
    if let Some(socket) = &desktop.socket {
        adder.screenshot_keys(crate::screenshot::keys(
            &desktop.settings.external,
            socket.clone(),
            desktop.locked.clone(),
            w.poster(),
        ));
    }
}

pub fn run(w: &mut World, id: &str) -> bool {
    if !starts_program(id) {
        return false;
    }
    let Some(desktop) = w.ext::<Desktop>() else {
        return true;
    };
    match desktop
        .settings
        .command(id, desktop.locked.load(Ordering::Relaxed))
    {
        Some(Ok(program)) => start(w, &desktop, id, program),
        Some(Err(why)) => w.notices.push(Arc::from(why)),
        None => {}
    }
    true
}

#[cfg(target_os = "linux")]
fn clipboard_access(id: &str, program: &Description) -> bool {
    Program::of_command(id) == Some(Program::Startup)
        || program.capabilities.contains(&Capability::Clipboard)
}

fn start(w: &mut World, desktop: &Desktop, what: &str, program: Description) {
    let Some(socket) = desktop.socket.clone() else {
        return w.notices.push(Arc::from(NO_COMPOSITOR));
    };
    #[cfg(target_os = "linux")]
    let clipboard = w
        .ext::<crate::programs::AutomationLink>()
        .filter(|_| clipboard_access(what, &program))
        .map(|link| (*link).clone());
    let (x_display, poster, what) = (desktop.x_display, w.poster(), what.to_string());
    let locked = desktop.locked.clone();
    let name = program.program.clone();
    let spawned = std::thread::Builder::new()
        .name("program".into())
        .stack_size(256 << 10)
        .spawn(move || {
            if park_commands::custom(&what) && locked.load(Ordering::Acquire) {
                return;
            }
            let mut command = crate::launch::direct(
                &program.program,
                &program.arguments,
                program.directory.as_deref(),
                &socket,
                x_display,
            );
            match crate::launch::at_base(|| {
                #[cfg(target_os = "linux")]
                if let Some(link) = clipboard {
                    return crate::programs::spawn_helper(
                        &link,
                        lince_compositor::Automation::CLIPBOARD,
                        command,
                    );
                }
                command.spawn()
            }) {
                Ok(mut child) => {
                    let _ = child.wait();
                }
                Err(e) => poster.post(move |w: &mut World| {
                    w.notices.push(Arc::from(format!(
                        "{what}: {} did not start ({e})",
                        program.program
                    )))
                }),
            }
        });
    if let Err(e) = spawned {
        w.notices
            .push(Arc::from(format!("{name} did not start ({e})")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command() -> Command {
        Command {
            command: Description {
                program: "chosen-program".into(),
                arguments: vec![
                    String::new(),
                    "$(echo literal)".into(),
                    "line\nvalue".into(),
                ],
                directory: Some("/tmp".into()),
                capabilities: Vec::new(),
            },
            allow_when_locked: false,
        }
    }

    #[test]
    fn literal_commands_round_trip_and_only_allowed_hardware_controls_run_locked() {
        let mut external = External::default();
        for action in Action::ALL {
            external.0.insert(action, command());
        }
        let encoded = serde_json::to_vec(&external).unwrap();
        assert_eq!(
            serde_json::from_slice::<External>(&encoded).unwrap(),
            external
        );
        for action in Action::ALL {
            assert!(external.command(action, false).is_ok());
            assert!(external.command(action, true).is_err());
            external.0.get_mut(&action).unwrap().allow_when_locked = true;
            assert_eq!(external.command(action, true).is_ok(), action.lockable());
            external.0.get_mut(&action).unwrap().allow_when_locked = false;
        }
    }

    #[test]
    fn a_command_cannot_take_another_actions_access_or_pass_its_bounds() {
        for action in Action::ALL {
            for capability in Capability::ALL {
                let mut candidate = command();
                candidate.command.capabilities.push(capability);
                assert_eq!(
                    candidate.validate(action).is_ok(),
                    action.capability() == Some(capability)
                );
            }
        }
        for action in [
            Action::Editor,
            Action::ScreenshotScreen,
            Action::ScreenshotRegion,
        ] {
            let mut candidate = command();
            candidate.allow_when_locked = true;
            assert!(
                candidate.validate(action).is_err(),
                "never allowed while locked"
            );
        }
        let mut candidate = command();
        candidate.command.directory = Some("relative".into());
        assert!(candidate.validate(Action::Editor).is_err());
        candidate.command.directory = None;
        candidate.command.arguments = vec![String::new(); 65];
        assert!(candidate.validate(Action::Editor).is_err());
        candidate.command.arguments = vec!["x\0y".into()];
        assert!(candidate.validate(Action::Editor).is_err());
        assert!(serde_json::from_str::<External>(r#"{"arbitrary-launch":{}}"#).is_err());
    }

    #[test]
    fn brightness_and_volume_repeat_and_nothing_else() {
        let repeating: Vec<Action> = Action::ALL.into_iter().filter(|a| a.repeats()).collect();
        assert_eq!(
            repeating,
            [
                Action::BrightnessDown,
                Action::BrightnessUp,
                Action::VolumeDown,
                Action::VolumeUp
            ]
        );
    }

    #[test]
    fn every_action_is_a_table_command() {
        let table = crate::commands::table();
        for action in Action::ALL {
            assert!(
                table.iter().any(|c| &*c.id == action.id()),
                "{}",
                action.id()
            );
            assert_eq!(Action::of_command(action.id()), Some(action));
        }
        for id in [
            "launch.terminal",
            "launch.launcher",
            "session.lock",
            "launch.startup",
            "launch.stop-startup",
        ] {
            assert!(table.iter().any(|c| &*c.id == id) && starts_program(id));
        }
        assert!(!starts_program("session.logout") && !starts_program("view.overview"));
    }

    #[test]
    fn session_program_controls_use_the_chosen_commands_only_while_unlocked() {
        let s = Settings::parse(
            br#"{"ready":{"program":"my-bar"},"stop_startup":{"program":"stop-my-bar"}}"#,
        )
        .unwrap();
        for (id, program) in [
            ("launch.startup", "my-bar"),
            ("launch.stop-startup", "stop-my-bar"),
        ] {
            assert_eq!(s.command(id, false).unwrap().unwrap().program, program);
            assert_eq!(s.command(id, true), Some(Err(WHILE_LOCKED.into())));
            assert_eq!(
                Settings::default().command(id, false),
                Some(Err(NOT_CHOSEN.into()))
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_session_shell_and_explicit_helpers_get_background_clipboard_access() {
        let settings = Settings::parse(
            br#"{"ready":{"program":"sh","arguments":["-c","exec my-shell"]}}"#,
        )
        .unwrap();
        let mut command = settings.command("launch.startup", false).unwrap().unwrap();
        assert!(clipboard_access("launch.startup", &command));
        for id in [
            "launch.stop-startup",
            "launch.terminal",
            "launch.launcher",
            "session.lock",
        ] {
            assert!(!clipboard_access(id, &command));
        }
        command.capabilities.push(Capability::Clipboard);
        assert!(clipboard_access("launch.launcher", &command));
    }

    #[test]
    fn the_file_reads_parks_shape_and_skips_what_is_not_its_own() {
        let text = br#"{"outputs":{},"keyboard":{"layout":"br"},"pointer":{"tap":false,"acceleration":0.5},
            "terminal":{"program":"foot","arguments":["-e","fish"]},
            "external":{"volume-up":{"command":{"program":"wpctl","arguments":["set-volume","@DEFAULT_AUDIO_SINK@","5%+"]},"allow_when_locked":true}}}"#;
        let s = Settings::parse(text).unwrap();
        assert_eq!(
            (s.pointer.tap, s.pointer.acceleration),
            (Some(false), Some(0.5))
        );
        assert_eq!(
            s.command("launch.terminal", false)
                .unwrap()
                .unwrap()
                .program,
            "foot"
        );
        assert_eq!(
            s.command("hardware.volume-up", true)
                .unwrap()
                .unwrap()
                .program,
            "wpctl"
        );
        assert_eq!(
            s.command("launch.terminal", true),
            Some(Err(WHILE_LOCKED.into()))
        );
        assert_eq!(
            s.command("launch.launcher", false),
            Some(Err(NOT_CHOSEN.into()))
        );
        assert_eq!(s.command("view.overview", false), None);
        let shot = s.command("capture.region", false).unwrap().unwrap();
        assert_eq!(
            (
                shot.program.as_str(),
                shot.arguments[3].as_str(),
                shot.capabilities.as_slice()
            ),
            ("bash", "region", &[Capability::Capture][..])
        );
        assert_eq!(
            s.command("capture.screen", true),
            Some(Err(WHILE_LOCKED.into()))
        );
        assert!(Settings::parse(br#"{"pointer":{"acceleration":2.0}}"#).is_err());
        assert!(Settings::parse(br#"{"lock":{"program":""}}"#).is_err());
        assert!(
            Settings::parse(br#"{"launcher":{"program":"x","directory":"relative"}}"#).is_err()
        );
        assert_eq!(Settings::parse(b"{}").unwrap(), Settings::default());
    }

    #[test]
    fn a_missing_file_is_the_defaults_and_a_bad_one_says_why() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Settings::read(dir.path()), (Settings::default(), None));
        std::fs::write(dir.path().join(FILE), b"{\"pointer\":").unwrap();
        let (settings, problem) = Settings::read(dir.path());
        assert_eq!(settings, Settings::default());
        assert!(problem.is_some_and(|p| p.contains(FILE)));
    }

    #[test]
    fn the_pointers_choices_are_set_and_the_rest_kept() {
        let mut input = lince_host_drm::config::InputConfig::default();
        let before = input.clone();
        PointerSettings::default().apply(&mut input);
        assert_eq!(input, before, "nothing chosen changes nothing");
        PointerSettings {
            tap: Some(false),
            natural_scroll: Some(true),
            left_handed: Some(true),
            acceleration: Some(-0.25),
        }
        .apply(&mut input);
        assert_eq!(
            (
                input.tap,
                input.natural_scroll,
                input.natural_scroll_mouse,
                input.left_handed,
                input.accel_speed
            ),
            (Some(false), Some(true), Some(true), Some(true), Some(-0.25))
        );
        assert_eq!(input.accel_profile, before.accel_profile);
    }

    #[test]
    fn the_terminal_is_terms_program_when_there_is_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("myterm");
        std::fs::write(&program, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = Some(dir.path().as_os_str().to_owned());
        assert_eq!(
            terminal_program(Some("myterm".into()), path.clone()),
            "myterm"
        );
        assert_eq!(
            terminal_program(Some("xterm-256color".into()), path.clone()),
            "ghostty",
            "a terminfo name is no program"
        );
        assert_eq!(
            terminal_program(Some(program.clone().into_os_string()), None),
            program.to_string_lossy()
        );
        assert_eq!(terminal_program(None, path), "ghostty");
    }
}
