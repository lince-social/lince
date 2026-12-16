//! Desktop automation for external helpers (`lince_park_control_v1`): the contract's side.
//!
//! The Compositor carries the protocol (who may bind, the rate, the flow, the limits: its X-11);
//! here is what a helper reads and what a command does, on the Stage thread, in the turn the
//! request arrives. The contract — the JSON of snapshots, invocations and failures — is the
//! product's, as `crates/host/src/control.rs` defines it: a helper written against that contract
//! reads the same entries and gets the same failures.
//!
//! - **What a helper reads** (`WINDOW_LIST`): the session (locked, active), the context a command
//!   is invoked against (the shown workspace, the output, the program window with the keyboard),
//!   the command catalogue — the desktop and Park commands of the Program's table, each with why
//!   it cannot run now, if it cannot — the canvas workspaces in the user's order, the outputs and
//!   the program windows with their titles, app ids and parents. Paged at 48 KiB; a revision
//!   that moved fails the next page (`stale-target`), and subscribers hear which parts changed.
//! - **What a helper does** (`DESKTOP_CONTROL`, plus what the command needs: windows, outputs,
//!   capture, launching): a registered command against the context it captured. The Stage runs
//!   its own commands at once (`applied`); the Program's are delivered to Content as a bound
//!   chord's are (`dispatched`).
//! - **The owner's side**: [`AutomationLink`] — the status the Park page shows, "Revoke automation
//!   connections", and the socket of a helper started with grants (`--helper`).

use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

use lince_compositor as comp;
use lince_compositor::Automation;
use lince_stage::host::Host;
use lince_stage::stage::Stage;
use lince_workspace::keys::Scope;
use serde::{Deserialize, Serialize};

use super::Programs;

pub const RESPONSE_LIMIT: usize = comp::control::RESPONSE_LIMIT;
pub const CHANGE_WINDOW: u32 = 1;
pub const CHANGE_WORKSPACE: u32 = 2;
pub const CHANGE_OUTPUT: u32 = 4;
pub const CHANGE_CONTEXT: u32 = 8;
pub const CHANGE_COMMANDS: u32 = 16;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub id: String,
    pub label: String,
    pub unavailable: Option<String>,
}

/// What the session's owner is shown.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Status {
    pub available: bool,
    pub active: bool,
    pub readers: u16,
    pub controllers: u16,
    pub pending: u16,
    pub locked: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Mode {
    pub size: [i32; 2],
    pub refresh_mhz: i32,
    pub preferred: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum QuarterTurn {
    #[default]
    Normal,
    Clockwise90,
    UpsideDown,
    Clockwise270,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AdaptiveSyncSupport {
    #[default]
    Unknown,
    Unsupported,
    Supported,
    RequiresModeset,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AdaptiveSyncStatus {
    pub support: AdaptiveSyncSupport,
    pub prepared: Option<bool>,
    pub effective: Option<bool>,
    pub pending: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Entry {
    Session {
        locked: bool,
        active: bool,
    },
    Context {
        value: Option<Context>,
    },
    Command {
        value: Command,
    },
    Window {
        surface: u64,
        title: String,
        app_id: String,
        parent: Option<u64>,
    },
    Workspace {
        id: u64,
        name: String,
        active: bool,
        output: Option<u64>,
    },
    Output {
        id: u64,
        name: String,
        position: [i32; 2],
        size: [u32; 2],
        scale: f64,
        rotation: Option<QuarterTurn>,
        adaptive_sync_requested: bool,
        adaptive_sync: AdaptiveSyncStatus,
        enabled: bool,
        refresh_mhz: Option<i32>,
        modes: Vec<Mode>,
    },
}

impl Entry {
    pub fn scope(&self) -> u32 {
        match self {
            Self::Context { .. } | Self::Session { .. } => CHANGE_CONTEXT,
            Self::Command { .. } => CHANGE_COMMANDS,
            Self::Window { .. } => CHANGE_WINDOW,
            Self::Workspace { .. } => CHANGE_WORKSPACE,
            Self::Output { .. } => CHANGE_OUTPUT,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Disposition {
    Applied,
    Dispatched,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Response {
    Snapshot {
        revision: u64,
        next: Option<u32>,
        entries: Vec<Entry>,
    },
    Complete {
        outcome: Disposition,
    },
    Failed {
        failure: Failure,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Item {
    Native { placement: [u8; 16] },
    Application { placement: [u8; 16], surface: u64 },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub owner: u64,
    pub canvas: String,
    pub workspace: u64,
    pub output: Option<u64>,
    pub item: Option<Item>,
}

impl Context {
    pub fn valid(&self) -> bool {
        self.owner != 0
            && self.workspace != 0
            && !self.canvas.is_empty()
            && self.canvas.len() <= 512
            && !self.canvas.chars().any(char::is_control)
            && self.output.is_none_or(|output| output != 0)
            && !matches!(self.item, Some(Item::Application { surface: 0, .. }))
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Arguments {
    #[default]
    None,
    Workspace {
        id: u64,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Invocation {
    pub command: String,
    pub context: Context,
    #[serde(default)]
    pub arguments: Arguments,
}

impl Invocation {
    pub fn validate(&self) -> Result<(), Failure> {
        if self.command.is_empty()
            || self.command.len() > 128
            || !self.command.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-')
            })
            || !self.context.valid()
            || matches!(self.arguments, Arguments::Workspace { id: 0 })
        {
            return Err(Failure::new(
                Error::InvalidArguments,
                "Use a registered command and a current published target.",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Error {
    UnknownCommand,
    InvalidArguments,
    Denied,
    StaleTarget,
    Unavailable,
    Busy,
    RateLimited,
    Cancelled,
    Locked,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    pub code: Error,
    pub message: String,
}

impl Failure {
    pub fn new(code: Error, message: impl AsRef<str>) -> Self {
        let message = message.as_ref();
        let mut end = message.len().min(4096);
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        Self {
            code,
            message: message[..end].into(),
        }
    }
}

/// Which parts differ between two snapshots, as the contract's change bits.
fn changed(previous: &[Entry], next: &[Entry]) -> u32 {
    [
        CHANGE_WINDOW,
        CHANGE_WORKSPACE,
        CHANGE_OUTPUT,
        CHANGE_CONTEXT,
        CHANGE_COMMANDS,
    ]
    .into_iter()
    .filter(|scope| {
        previous
            .iter()
            .filter(|e| e.scope() == *scope)
            .ne(next.iter().filter(|e| e.scope() == *scope))
    })
    .fold(0, |all, scope| all | scope)
}

/// One page of `entries` from `cursor`: as many whole entries as fit the response limit.
fn page(entries: &[Entry], revision: u64, requested: u64, cursor: u32) -> Response {
    if requested != 0 && requested != revision {
        return Response::Failed {
            failure: Failure::new(
                Error::StaleTarget,
                "The desktop snapshot changed; restart from revision zero and cursor zero.",
            ),
        };
    }
    if requested == 0 && cursor != 0 || cursor as usize > entries.len() {
        return Response::Failed {
            failure: Failure::new(
                Error::InvalidArguments,
                "Use a current snapshot revision and its returned page cursor.",
            ),
        };
    }
    let mut out = Vec::new();
    let mut bytes = 1024;
    for entry in entries.iter().skip(cursor as usize) {
        let length = serde_json::to_vec(entry).map_or(RESPONSE_LIMIT, |e| e.len() + 1);
        if bytes + length > RESPONSE_LIMIT {
            if out.is_empty() {
                return Response::Failed {
                    failure: Failure::new(
                        Error::Unavailable,
                        "This snapshot entry exceeds the bounded response size.",
                    ),
                };
            }
            break;
        }
        bytes += length;
        out.push(entry.clone());
    }
    let following = cursor as usize + out.len();
    Response::Snapshot {
        revision,
        next: (following < entries.len()).then_some(following as u32),
        entries: out,
    }
}

/// A title or an app id as a snapshot carries it: at most 512 bytes, no control characters.
fn bounded(text: &str) -> String {
    let mut out: String = text.chars().filter(|c| !c.is_control()).collect();
    let mut end = out.len().min(512);
    while !out.is_char_boundary(end) {
        end -= 1;
    }
    out.truncate(end);
    out
}

/// What `grants` lack for command `id`, as the product's rule gives it: every command needs
/// desktop control; starting programs, locking and the hardware keys need launching (captures
/// capture too, the displays' power output control too); the outputs' commands need output
/// control, and moving something to another output window control too; a window's record needs
/// the window list; the views, the workspaces, edit mode, the Operation and logging out need no
/// more; everything else acts on a window or an item and needs window control.
fn authority(grants: Automation, id: &str) -> Result<(), Failure> {
    let need = |required: Automation, name: &str| {
        if grants.contains(required) {
            Ok(())
        } else {
            Err(Failure::new(
                Error::Denied,
                format!("The connection lacks {name} permission for this command."),
            ))
        }
    };
    need(Automation::DESKTOP_CONTROL, "DesktopControl")?;
    let family = id.split('.').next().unwrap_or_default();
    match family {
        "launch" | "hardware" | "media" | "capture" => need(Automation::LAUNCH, "Launch")?,
        "session" if id == "session.lock" => need(Automation::LAUNCH, "Launch")?,
        "session" | "view" | "edit" | "operation" => {}
        "accessibility" => need(Automation::OUTPUT_CONTROL, "OutputControl")?,
        "focus" if id.starts_with("focus.monitor-") => {
            need(Automation::OUTPUT_CONTROL, "OutputControl")?
        }
        "item" | "row" | "workspace" if id.contains(".monitor-") => {
            need(Automation::WINDOW_CONTROL, "WindowControl")?;
            need(Automation::OUTPUT_CONTROL, "OutputControl")?;
        }
        "workspace"
            if id.starts_with("workspace.select-")
                || matches!(id, "workspace.previous" | "workspace.next") => {}
        "window" if id == "window.properties" => need(Automation::WINDOW_LIST, "WindowList")?,
        _ => need(Automation::WINDOW_CONTROL, "WindowControl")?,
    }
    if family == "capture" {
        need(Automation::CAPTURE, "Capture")?;
    }
    if id.starts_with("hardware.display-") {
        need(Automation::OUTPUT_CONTROL, "OutputControl")?;
    }
    Ok(())
}

/// The grants a `--helper` names: the product's capability names, comma-separated
/// ("window-list,desktop-control"). An unknown name is an error: a typing mistake never grants
/// less than the owner believes, nor more.
pub fn parse_grants(text: &str) -> Result<Automation, String> {
    let mut grants = Automation::NONE;
    for name in text.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        grants = grants.with(match name {
            "window-list" => Automation::WINDOW_LIST,
            "window-control" => Automation::WINDOW_CONTROL,
            "output-control" => Automation::OUTPUT_CONTROL,
            "capture" => Automation::CAPTURE,
            "desktop-control" => Automation::DESKTOP_CONTROL,
            "launch" => Automation::LAUNCH,
            other => return Err(format!("unknown automation permission '{other}' (window-list, window-control, output-control, capture, desktop-control, launch)")),
        });
    }
    Ok(grants)
}

type StatusListener = Box<dyn Fn(Status) + Send>;

#[derive(Default)]
struct LinkState {
    status: Status,
    revoke: bool,
    /// Helpers' connections waiting for the glue to take them, each with its grants.
    helpers: Vec<(UnixStream, Automation)>,
    listener: Option<StatusListener>,
}

/// The session owner's hold on desktop automation, from any thread: the status the Park page
/// shows, revoking, and the connection of a helper started with grants. The glue acts on it in
/// the Stage's loop, woken through its pipe.
#[derive(Clone)]
pub struct AutomationLink {
    state: Arc<Mutex<LinkState>>,
    wake: Arc<UnixStream>,
}

impl std::fmt::Debug for AutomationLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AutomationLink")
    }
}

impl AutomationLink {
    pub(super) fn new(wake: UnixStream) -> AutomationLink {
        AutomationLink {
            state: Arc::new(Mutex::new(LinkState {
                status: Status {
                    available: true,
                    active: true,
                    ..Default::default()
                },
                ..Default::default()
            })),
            wake: Arc::new(wake),
        }
    }

    fn wake(&self) {
        use std::io::Write;
        let _ = (&*self.wake).write(&[1]);
    }

    /// The status now.
    pub fn status(&self) -> Status {
        self.state
            .lock()
            .map(|s| s.status.clone())
            .unwrap_or_default()
    }

    /// `to` hears the status whenever it changes (on the Stage thread: it posts to its own).
    pub fn connect(&self, to: StatusListener) {
        if let Ok(mut s) = self.state.lock() {
            s.listener = Some(to);
        }
    }

    /// "Revoke automation connections": every helper's binding ends at the Stage's next turn.
    pub fn revoke(&self) {
        if let Ok(mut s) = self.state.lock() {
            s.revoke = true;
        }
        self.wake();
    }

    /// A connection for a helper the owner grants `grants`: the helper's end, to be its
    /// `WAYLAND_SOCKET`. The Compositor takes the other end at the Stage's next turn, with every
    /// shell global and exactly these grants.
    pub fn helper(&self, grants: Automation) -> std::io::Result<OwnedFd> {
        let (ours, theirs) = UnixStream::pair()?;
        self.state
            .lock()
            .map_err(|_| std::io::Error::other("the automation link is poisoned"))?
            .helpers
            .push((ours, grants));
        self.wake();
        Ok(theirs.into())
    }
}

/// The status as the Park page words it.
pub fn status_text(s: &Status) -> String {
    if !s.available {
        return "Desktop automation is not available in this session.".into();
    }
    if s.readers == 0 && s.controllers == 0 {
        return if s.locked {
            "No helper is connected. The session is locked.".into()
        } else {
            "No helper is connected.".into()
        };
    }
    let plural = |n: u16, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let mut text = format!(
        "{} can read the desktop's state; {} can run commands.",
        plural(s.readers, "helper", "helpers"),
        plural(s.controllers, "helper", "helpers")
    );
    if s.pending > 0 {
        text.push_str(&format!(
            " {} waiting.",
            plural(s.pending, "request is", "requests are")
        ));
    }
    if s.locked {
        text.push_str(
            " Paused while the session is locked: helpers can do nothing until it is unlocked.",
        );
    } else if !s.active {
        text.push_str(" The session is not active: commands are refused.");
    }
    text
}

/// Starts `command` as a helper granted `grants`: its `WAYLAND_SOCKET` is a connection of its
/// own, which the Compositor takes with those grants. The helper's end is inherited by this one
/// child: it is made inheritable only for the spawn, and closed here after.
pub fn spawn_helper(
    link: &AutomationLink,
    grants: Automation,
    mut command: std::process::Command,
) -> std::io::Result<std::process::Child> {
    use std::os::fd::AsRawFd;
    let fd = link.helper(grants)?;
    rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::empty())?;
    command.env("WAYLAND_SOCKET", fd.as_raw_fd().to_string());
    command.spawn()
}

/// Installs desktop automation on the edit panel's Park page (Content's thread): what is
/// connected, as a sentence that follows the glue's status, and what "Revoke automation
/// connections" does. The page's rows are the workspace components' (`lince_component_hosts`).
pub fn park_page(w: &mut lince_content::world::World, link: &AutomationLink) {
    use lince_content::reactive::RtExt;
    use lince_content::world::World;
    let status = w.signal(Arc::<str>::from(status_text(&link.status())));
    let poster = w.poster();
    link.connect(Box::new(move |s| {
        let text: Arc<str> = Arc::from(status_text(&s));
        poster.post(move |w: &mut World| {
            w.set(status, text);
        });
    }));
    let link = link.clone();
    w.set_ext(std::rc::Rc::new(lince_component_hosts::ParkAutomation {
        status,
        revoke: std::rc::Rc::new(move || link.revoke()),
    }));
}

/// What the glue keeps for automation.
pub(super) struct AutomationState {
    link: AutomationLink,
    /// The Program's command table: (id, label, scope), in its order — a command's place is its
    /// Program command's number.
    table: Vec<(Arc<str>, Arc<str>, Scope)>,
    /// The snapshot helpers read, and its revision.
    entries: Vec<Entry>,
    revision: u64,
    /// Whether any helper is bound (the Compositor's last status): nothing is built while none is.
    bound: bool,
}

impl AutomationState {
    pub(super) fn new(wake: UnixStream) -> AutomationState {
        let table = crate::commands::table()
            .into_iter()
            .map(|c| (c.id, c.name, c.scope))
            .collect();
        AutomationState {
            link: AutomationLink::new(wake),
            table,
            entries: Vec::new(),
            revision: 1,
            bound: false,
        }
    }

    pub(super) fn link(&self) -> AutomationLink {
        self.link.clone()
    }
}

/// A command helpers may invoke: the desktop's and Park's (the interface's and the 3D camera's
/// need their own input).
fn offered(scope: Scope) -> bool {
    matches!(scope, Scope::Desktop | Scope::Park)
}

/// The number a workspace command names ("workspace.select-3": 3), if `id` is one.
fn numbered_workspace(id: &str) -> Option<usize> {
    id.strip_prefix("workspace.select-")
        .or_else(|| id.strip_prefix("item.move-to-workspace-"))
        .or_else(|| id.strip_prefix("item.workspace-"))
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| (1..=9).contains(n))
}

impl Programs {
    /// The owner's hold on automation (the Park page, `--helper`).
    pub fn automation_link(&self) -> AutomationLink {
        self.automation.link()
    }

    /// What the owner asked through the link since the last turn: helpers to connect, a revoke.
    pub(super) fn automation_owner(&mut self) {
        let (helpers, revoke) = match self.automation.link.state.lock() {
            Ok(mut s) => (
                std::mem::take(&mut s.helpers),
                std::mem::take(&mut s.revoke),
            ),
            Err(_) => return,
        };
        for (stream, grants) in helpers {
            let caps = comp::ClientCaps {
                automation: grants,
                ..comp::ClientCaps::all()
            };
            if self.comp.insert_client(stream, caps).is_err() {
                eprintln!("lince-interface: a helper's connection could not be taken");
            }
        }
        if revoke {
            self.comp.automation_revoke();
        }
    }

    /// The Compositor's count of helpers changed: the owner's status follows.
    pub(super) fn automation_status<H: Host>(
        &mut self,
        stage: &Stage<H>,
        status: comp::AutomationStatus,
    ) {
        self.automation.bound = status.readers > 0 || status.controllers > 0;
        let new = Status {
            available: true,
            active: stage.session_active(),
            readers: status.readers,
            controllers: status.controllers,
            pending: status.pending,
            locked: self.comp.is_locked(),
        };
        let Ok(mut s) = self.automation.link.state.lock() else {
            return;
        };
        if s.status != new {
            s.status = new.clone();
            if let Some(l) = &s.listener {
                l(new);
            }
        }
    }

    /// The window that has the keyboard, as a context names it.
    fn automation_item(&self) -> Option<Item> {
        let root = self
            .comp
            .keyboard_focus()
            .and_then(|s| self.comp.window_root(s))?;
        let w = self.windows.get(&root).filter(|w| w.stage.is_some())?;
        Some(Item::Application {
            placement: w.pid.map_or([0; 16], |(p, _)| p.0.to_be_bytes()),
            surface: root.0,
        })
    }

    /// What a command is invoked against now: the shown workspace of the first output and the
    /// program window with the keyboard. `None` while no canvas is shown.
    fn automation_context<H: Host>(&self, stage: &Stage<H>) -> Option<Context> {
        let ws = stage.shown_workspace(0)?;
        Some(Context {
            owner: 1,
            canvas: "canvas".into(),
            workspace: u64::from(ws) + 1,
            output: Some(1),
            item: self.automation_item(),
        })
    }

    /// The whole snapshot now.
    fn automation_entries<H: Host>(&self, stage: &Stage<H>) -> Vec<Entry> {
        let (locked, active) = (self.comp.is_locked(), stage.session_active());
        let eligible = active && !locked;
        let mut entries = vec![
            Entry::Session { locked, active },
            Entry::Context {
                value: if eligible {
                    self.automation_context(stage)
                } else {
                    None
                },
            },
        ];
        if !eligible {
            return entries;
        }
        let busy = stage.asked_command_busy();
        entries.extend(
            self.automation
                .table
                .iter()
                .filter(|(_, _, scope)| offered(*scope))
                .map(|(id, label, scope)| {
                    let unavailable = if busy {
                        Some("Finish the current dialog or input interaction.".to_string())
                    } else {
                        crate::commands::unavailable(id, *scope, false).map(str::to_owned)
                    };
                    Entry::Command {
                        value: Command {
                            id: id.to_string(),
                            label: label.to_string(),
                            unavailable,
                        },
                    }
                }),
        );
        let shown = stage.shown_workspace(0);
        entries.extend(
            stage
                .canvas_workspaces()
                .iter()
                .map(|&ws| Entry::Workspace {
                    id: u64::from(ws) + 1,
                    name: String::new(),
                    active: shown == Some(ws),
                    output: (shown == Some(ws)).then_some(1),
                }),
        );
        entries.extend(stage.output_descs().iter().enumerate().map(|(k, o)| {
            let refresh_mhz =
                (o.period_ns > 0).then(|| (1_000_000_000_000u64 / o.period_ns) as i32);
            Entry::Output {
                id: k as u64 + 1,
                name: o.name.clone(),
                position: [0, 0],
                size: [o.width, o.height],
                scale: f64::from(o.scale),
                rotation: None,
                adaptive_sync_requested: false,
                adaptive_sync: AdaptiveSyncStatus::default(),
                enabled: true,
                refresh_mhz,
                modes: vec![Mode {
                    size: [o.width as i32, o.height as i32],
                    refresh_mhz: refresh_mhz.unwrap_or(0),
                    preferred: true,
                }],
            }
        }));
        let mut windows: Vec<_> = self
            .windows
            .iter()
            .filter(|(_, w)| w.stage.is_some())
            .collect();
        windows.sort_by_key(|(id, _)| id.0);
        entries.extend(windows.into_iter().map(|(id, w)| {
            Entry::Window {
                surface: id.0,
                title: bounded(self.titles.get(id).map_or("", |t| t)),
                app_id: bounded(w.app_id.as_deref().unwrap_or("")),
                parent: w
                    .parent
                    .filter(|p| self.windows.get(p).is_some_and(|p| p.stage.is_some()))
                    .map(|p| p.0),
            }
        }));
        entries
    }

    /// Builds the snapshot again while a helper is bound; when it differs the revision moves and
    /// subscribers hear which parts changed. Called once per dispatch and before each request;
    /// nothing while no helper is bound.
    pub(super) fn automation_refresh<H: Host>(&mut self, stage: &Stage<H>) {
        if !self.automation.bound {
            return;
        }
        let entries = self.automation_entries(stage);
        if entries != self.automation.entries {
            let scope = changed(&self.automation.entries, &entries);
            self.automation.entries = entries;
            self.automation.revision += 1;
            self.comp
                .automation_changed(self.automation.revision, scope);
        }
    }

    fn automation_answer(&mut self, request: comp::AutomationRequest, response: &Response) {
        match serde_json::to_string(response) {
            Ok(json) if json.len() <= RESPONSE_LIMIT => self.comp.automation_reply(request, &json),
            _ => self.comp.automation_reply(
                request,
                &comp::control::failed_json(
                    "unavailable",
                    "This reply exceeds the bounded response size.",
                ),
            ),
        }
    }

    /// A helper asks for a page of the snapshot.
    pub(super) fn automation_snapshot<H: Host>(
        &mut self,
        stage: &Stage<H>,
        request: comp::AutomationRequest,
        revision: u64,
        cursor: u32,
    ) {
        self.automation.bound = true;
        self.automation_refresh(stage);
        let response = page(
            &self.automation.entries,
            self.automation.revision,
            revision,
            cursor,
        );
        self.automation_answer(request, &response);
    }

    /// A helper invokes a command.
    pub(super) fn automation_invoke<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        request: comp::AutomationRequest,
        grants: Automation,
        body: &str,
    ) {
        self.automation.bound = true;
        self.automation_refresh(stage);
        let response = match self.automation_run(stage, grants, body) {
            Ok(outcome) => Response::Complete { outcome },
            Err(failure) => Response::Failed { failure },
        };
        self.stats.automation += 1;
        self.automation_answer(request, &response);
    }

    /// Checks an invocation as the product does, in its order — the schema, the command, the
    /// connection's permissions, the session, the captured context, the user's own interaction,
    /// whether the command can run at all, its arguments — and runs it.
    fn automation_run<H: Host>(
        &mut self,
        stage: &mut Stage<H>,
        grants: Automation,
        body: &str,
    ) -> Result<Disposition, Failure> {
        let invocation: Invocation = serde_json::from_str(body).map_err(|_| {
            Failure::new(
                Error::InvalidArguments,
                "Use the typed invocation schema; extra fields and invalid values are refused.",
            )
        })?;
        invocation.validate()?;
        if !grants.contains(Automation::DESKTOP_CONTROL) {
            return Err(Failure::new(
                Error::Denied,
                "The connection lacks DesktopControl permission for this command.",
            ));
        }
        let id = invocation.command.as_str();
        let (index, scope) = self
            .automation
            .table
            .iter()
            .enumerate()
            .find(|(_, (c, ..))| &**c == id)
            .map(|(k, (_, _, scope))| (k, *scope))
            .ok_or_else(|| {
                Failure::new(Error::UnknownCommand, "This command ID is not registered.")
            })?;
        if !offered(scope) {
            return Err(Failure::new(
                Error::Unavailable,
                "This command requires its ordinary native input interaction.",
            ));
        }
        authority(grants, id)?;
        if !stage.session_active() {
            return Err(Failure::new(
                Error::Unavailable,
                "The Park seat or nested view is inactive.",
            ));
        }
        if self.automation_context(stage).as_ref() != Some(&invocation.context) {
            return Err(Failure::new(
                Error::StaleTarget,
                "The captured canvas, workspace, output or selected item changed.",
            ));
        }
        if stage.asked_command_busy() {
            return Err(Failure::new(
                Error::Unavailable,
                "Finish the current dialog, key capture or management gesture before using desktop automation.",
            ));
        }
        if let Some(reason) = crate::commands::unavailable(id, scope, false) {
            return Err(Failure::new(Error::Unavailable, reason));
        }
        match (numbered_workspace(id), invocation.arguments) {
            (Some(number), Arguments::Workspace { id: target }) => {
                if stage
                    .canvas_workspaces()
                    .get(number - 1)
                    .map(|&ws| u64::from(ws) + 1)
                    != Some(target)
                {
                    return Err(Failure::new(
                        Error::StaleTarget,
                        "The numbered destination no longer refers to the captured workspace identity.",
                    ));
                }
            }
            (Some(_), Arguments::None) => {
                return Err(Failure::new(
                    Error::InvalidArguments,
                    "Workspace commands require the published destination identity.",
                ));
            }
            (None, Arguments::None) => {}
            (None, _) => {
                return Err(Failure::new(
                    Error::InvalidArguments,
                    "This command does not accept a workspace argument.",
                ));
            }
        }
        let command = crate::commands::stage_command(id)
            .or_else(|| crate::commands::program_command(index, id, scope, false))
            .ok_or_else(|| {
                Failure::new(
                    Error::Unavailable,
                    "This command is not available in this version yet.",
                )
            })?;
        match stage.asked_command(command) {
            Some(true) => Ok(Disposition::Applied),
            Some(false) => Ok(Disposition::Dispatched),
            None => Err(Failure::new(
                Error::Unavailable,
                "This command requires its ordinary native input interaction.",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(surface: u64) -> Entry {
        Entry::Window {
            surface,
            title: "ü".repeat(200),
            app_id: "app".into(),
            parent: None,
        }
    }

    #[test]
    fn pages_hold_whole_entries_within_the_limit_and_follow_the_revision() {
        let entries: Vec<Entry> = (1..=400).map(window).collect();
        let mut cursor = 0;
        let mut seen = 0;
        loop {
            let Response::Snapshot {
                revision,
                next,
                entries: got,
            } = page(&entries, 7, if cursor == 0 { 0 } else { 7 }, cursor)
            else {
                panic!("a page")
            };
            assert_eq!(revision, 7);
            assert!(
                serde_json::to_string(&Response::Snapshot {
                    revision,
                    next,
                    entries: got.clone()
                })
                .unwrap()
                .len()
                    <= RESPONSE_LIMIT
            );
            seen += got.len();
            match next {
                Some(n) => cursor = n,
                None => break,
            }
        }
        assert_eq!(seen, entries.len());
        assert!(
            matches!(page(&entries, 7, 6, 3), Response::Failed { failure } if failure.code == Error::StaleTarget)
        );
        assert!(
            matches!(page(&entries, 7, 0, 3), Response::Failed { failure } if failure.code == Error::InvalidArguments)
        );
        assert!(
            matches!(page(&entries, 7, 7, 401), Response::Failed { failure } if failure.code == Error::InvalidArguments)
        );
    }

    #[test]
    fn a_change_names_the_parts_that_differ() {
        let a = vec![
            Entry::Session {
                locked: false,
                active: true,
            },
            window(1),
        ];
        let b = vec![
            Entry::Session {
                locked: false,
                active: true,
            },
            window(1),
            window(2),
        ];
        let c = vec![
            Entry::Session {
                locked: true,
                active: true,
            },
            window(1),
        ];
        assert_eq!(changed(&a, &a), 0);
        assert_eq!(changed(&a, &b), CHANGE_WINDOW);
        assert_eq!(changed(&a, &c), CHANGE_CONTEXT);
        assert_eq!(changed(&b, &c), CHANGE_WINDOW | CHANGE_CONTEXT);
    }

    #[test]
    fn commands_need_the_permissions_the_product_asks() {
        let all = Automation(0x3f);
        let without = |g: Automation| Automation(all.0 & !g.0);
        let denied = |grants, id| authority(grants, id).is_err_and(|f| f.code == Error::Denied);
        assert!(denied(
            without(Automation::DESKTOP_CONTROL),
            "view.overview"
        ));
        for id in [
            "view.overview",
            "view.zoom-in",
            "edit.toggle",
            "operation.open",
            "workspace.select-2",
            "workspace.next",
            "session.logout",
        ] {
            assert!(authority(Automation::DESKTOP_CONTROL, id).is_ok(), "{id}");
        }
        assert!(denied(without(Automation::WINDOW_CONTROL), "item.close"));
        assert!(denied(without(Automation::WINDOW_CONTROL), "item.workspace-2"));
        assert_eq!(numbered_workspace("item.workspace-2"), Some(2));
        assert!(denied(
            without(Automation::WINDOW_CONTROL),
            "item.move-to-workspace-2"
        ));
        assert!(denied(
            without(Automation::WINDOW_CONTROL),
            "workspace.move-later"
        ));
        assert!(denied(without(Automation::LAUNCH), "launch.terminal"));
        assert!(denied(without(Automation::LAUNCH), "session.lock"));
        assert!(denied(without(Automation::CAPTURE), "capture.screen"));
        assert!(denied(
            without(Automation::OUTPUT_CONTROL),
            "hardware.display-off"
        ));
        assert!(denied(
            without(Automation::OUTPUT_CONTROL),
            "focus.monitor-left"
        ));
        assert!(denied(
            without(Automation::OUTPUT_CONTROL),
            "item.monitor-left"
        ));
        assert!(denied(
            without(Automation::WINDOW_CONTROL),
            "item.monitor-left"
        ));
        assert!(denied(
            without(Automation::OUTPUT_CONTROL),
            "accessibility.magnification-reset"
        ));
        assert!(denied(
            without(Automation::WINDOW_LIST),
            "window.properties"
        ));
        assert!(authority(all, "hardware.display-off").is_ok());
    }

    #[test]
    fn an_invocation_is_the_products_schema() {
        let body = r#"{"command":"workspace.select-2","context":{"owner":1,"canvas":"canvas","workspace":1,"output":1,"item":{"kind":"application","placement":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"surface":9}},"arguments":{"kind":"workspace","id":2}}"#;
        let i: Invocation = serde_json::from_str(body).unwrap();
        assert!(i.validate().is_ok());
        assert_eq!(i.arguments, Arguments::Workspace { id: 2 });
        assert_eq!(numbered_workspace(&i.command), Some(2));
        assert!(serde_json::from_str::<Invocation>(r#"{"command":"x","context":{"owner":1,"canvas":"c","workspace":1,"output":null,"item":null},"extra":1}"#).is_err());
        let bad: Invocation = serde_json::from_str(r#"{"command":"Bad Id","context":{"owner":1,"canvas":"c","workspace":1,"output":null,"item":null}}"#).unwrap();
        assert!(bad.validate().is_err());
        assert_eq!(
            serde_json::to_string(&Response::Failed {
                failure: Failure::new(Error::RateLimited, "x")
            })
            .unwrap(),
            comp::control::failed_json("rate-limited", "x")
        );
    }

    #[test]
    fn grants_are_named_as_the_product_names_them() {
        assert_eq!(
            parse_grants("window-list, desktop-control"),
            Ok(Automation::WINDOW_LIST.with(Automation::DESKTOP_CONTROL))
        );
        assert_eq!(parse_grants(""), Ok(Automation::NONE));
        assert!(parse_grants("window-list,everything").is_err());
    }

    #[test]
    fn the_status_reads_as_a_sentence() {
        assert_eq!(
            status_text(&Status {
                available: true,
                active: true,
                ..Default::default()
            }),
            "No helper is connected."
        );
        assert_eq!(
            status_text(&Status {
                available: true,
                active: true,
                readers: 1,
                controllers: 2,
                pending: 1,
                locked: false
            }),
            "1 helper can read the desktop's state; 2 helpers can run commands. 1 request is waiting."
        );
        assert_eq!(
            status_text(&Status {
                available: true,
                active: true,
                readers: 2,
                controllers: 0,
                pending: 3,
                locked: true
            }),
            "2 helpers can read the desktop's state; 0 helpers can run commands. 3 requests are waiting. Paused while the session is locked: helpers can do nothing until it is unlocked."
        );
        assert_eq!(
            status_text(&Status {
                available: true,
                active: false,
                readers: 0,
                controllers: 1,
                pending: 0,
                locked: false
            }),
            "0 helpers can read the desktop's state; 1 helper can run commands. The session is not active: commands are refused."
        );
    }
}
