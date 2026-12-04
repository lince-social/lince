//! What the editors show and send, as plain data. The Program fills it from its two settings
//! files and carries out each [`Change`]; the rules that are the wire's or the host's (XKB names,
//! a calibration that inverts, a command's bounds) are checked there, and the answer comes back as
//! the section's status line. What is checked here is only what a field must be to be read at all
//! (a whole number, a range the editor names).

use std::sync::Arc;

/// A section of the desktop settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Focus,
    Keyboard,
    Pointer,
    Overview,
    Gestures,
    Tablets,
    External,
    Programs,
    Displays,
    /// The application opening rules: their order, and each rule's editor.
    Opening,
}

impl Section {
    pub const ALL: [Section; 10] = [
        Section::Displays,
        Section::Keyboard,
        Section::Pointer,
        Section::Tablets,
        Section::Focus,
        Section::Gestures,
        Section::Overview,
        Section::External,
        Section::Programs,
        Section::Opening,
    ];

    /// Its place in the per-section arrays.
    pub fn index(self) -> usize {
        match self {
            Section::Focus => 0,
            Section::Keyboard => 1,
            Section::Pointer => 2,
            Section::Overview => 3,
            Section::Gestures => 4,
            Section::Tablets => 5,
            Section::External => 6,
            Section::Programs => 7,
            Section::Displays => 8,
            Section::Opening => 9,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Section::Focus => "Window focus",
            Section::Keyboard => "Keyboard",
            Section::Pointer => "Pointer and touchpad",
            Section::Overview => "Overview transfers",
            Section::Gestures => "Desktop gestures",
            Section::Tablets => "Touch and tablets",
            Section::External => "External programs",
            Section::Programs => "Session programs",
            Section::Displays => "Displays",
            Section::Opening => "Application opening rules",
        }
    }

    /// The section in a control's name: "Edit focus settings", "Save focus settings".
    pub fn what(self) -> &'static str {
        match self {
            Section::Focus => "focus settings",
            Section::Keyboard => "keyboard settings",
            Section::Pointer => "pointer settings",
            Section::Overview => "overview transfers",
            Section::Gestures => "desktop gestures",
            Section::Tablets => "touch and tablet settings",
            Section::External => "external programs",
            Section::Programs => "session programs",
            Section::Displays => "display settings",
            Section::Opening => "opening rules",
        }
    }
}

/// What an editor holds of a value while it is edited: its text fields and its switches, in the
/// value's own order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub texts: Vec<String>,
    pub flags: Vec<u8>,
}

impl Draft {
    /// Text field `i`, trimmed.
    pub fn text(&self, i: usize) -> &str {
        self.texts.get(i).map_or("", |s| s.trim())
    }

    pub fn flag(&self, i: usize) -> u8 {
        self.flags.get(i).copied().unwrap_or(0)
    }

    /// Text field `i` as a whole number from `low` to `high`; `rule` is said otherwise.
    fn whole(&self, i: usize, low: u32, high: u32, rule: &str) -> Result<u32, String> {
        self.text(i)
            .parse::<u32>()
            .ok()
            .filter(|n| (low..=high).contains(n))
            .ok_or_else(|| rule.to_string())
    }
}

/// A value an editor edits through a [`Draft`].
pub trait Setting: Clone + PartialEq + 'static {
    fn draft(&self) -> Draft;
    /// The value a draft stands for, or the rule it breaks.
    fn of(d: &Draft) -> Result<Self, String>;
}

/// A switch of three: the device's default, on, off.
pub fn tri(v: Option<bool>) -> u8 {
    match v {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    }
}

pub fn of_tri(flag: u8) -> Option<bool> {
    match flag {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    }
}

fn on(v: bool) -> &'static str {
    if v { "On" } else { "Off" }
}

/// Which elements take the keyboard, and whether the pointer follows a key's focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    pub click: bool,
    pub pointer_follow: bool,
    pub warp: bool,
}

impl Default for Focus {
    fn default() -> Self {
        Focus {
            click: true,
            pointer_follow: false,
            warp: false,
        }
    }
}

impl Focus {
    pub fn summary(&self) -> String {
        format!(
            "Click: {} · pointer focus: {} · cursor warp: {}",
            on(self.click),
            on(self.pointer_follow),
            on(self.warp)
        )
    }
}

impl Setting for Focus {
    fn draft(&self) -> Draft {
        Draft {
            texts: Vec::new(),
            flags: vec![
                u8::from(self.click),
                u8::from(self.pointer_follow),
                u8::from(self.warp),
            ],
        }
    }

    fn of(d: &Draft) -> Result<Self, String> {
        Ok(Focus {
            click: d.flag(0) == 1,
            pointer_follow: d.flag(1) == 1,
            warp: d.flag(2) == 1,
        })
    }
}

/// The keyboard: XKB names (empty: the system's keymap) and the repeat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keyboard {
    pub layout: String,
    pub variant: String,
    pub options: String,
    /// Keys a second; 0: no repeat.
    pub repeat_rate: u32,
    pub repeat_delay_ms: u32,
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard {
            layout: String::new(),
            variant: String::new(),
            options: String::new(),
            repeat_rate: 25,
            repeat_delay_ms: 500,
        }
    }
}

impl Keyboard {
    pub fn summary(&self) -> String {
        let layout = if self.layout.is_empty() {
            "the system's"
        } else {
            self.layout.as_str()
        };
        let variant = if self.variant.is_empty() {
            String::new()
        } else {
            format!(" ({})", self.variant)
        };
        let options = if self.options.is_empty() {
            String::new()
        } else {
            format!(" · options: {}", self.options)
        };
        let repeat = if self.repeat_rate == 0 {
            "off".to_string()
        } else {
            format!(
                "{} keys/s after {} ms",
                self.repeat_rate, self.repeat_delay_ms
            )
        };
        format!("Layout: {layout}{variant}{options} · repeat: {repeat}")
    }
}

impl Setting for Keyboard {
    fn draft(&self) -> Draft {
        Draft {
            texts: vec![
                self.layout.clone(),
                self.variant.clone(),
                self.options.clone(),
                self.repeat_rate.to_string(),
                self.repeat_delay_ms.to_string(),
            ],
            flags: Vec::new(),
        }
    }

    fn of(d: &Draft) -> Result<Self, String> {
        const RULE: &str = "Keyboard repeat needs a rate of 0–100 and a delay of 0–5000 ms.";
        Ok(Keyboard {
            layout: d.text(0).to_string(),
            variant: d.text(1).to_string(),
            options: d.text(2).to_string(),
            repeat_rate: d.whole(3, 0, 100, RULE)?,
            repeat_delay_ms: d.whole(4, 0, 5000, RULE)?,
        })
    }
}

/// The pointer and the touchpad; `None` keeps each device's own default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pointer {
    pub tap: Option<bool>,
    pub natural_scroll: Option<bool>,
    pub left_handed: Option<bool>,
    /// −1 to 1.
    pub acceleration: Option<f64>,
}

impl Pointer {
    pub fn summary(&self) -> String {
        let choice = |v: Option<bool>| v.map_or("device default", on);
        let speed = self
            .acceleration
            .map_or_else(|| "device default".to_string(), |s| s.to_string());
        format!(
            "Tap to click: {} · natural scrolling: {} · left-handed: {} · acceleration: {speed}",
            choice(self.tap),
            choice(self.natural_scroll),
            choice(self.left_handed)
        )
    }
}

impl Setting for Pointer {
    fn draft(&self) -> Draft {
        Draft {
            texts: vec![self.acceleration.map(|s| s.to_string()).unwrap_or_default()],
            flags: vec![
                tri(self.tap),
                tri(self.natural_scroll),
                tri(self.left_handed),
            ],
        }
    }

    fn of(d: &Draft) -> Result<Self, String> {
        let acceleration = match d.text(0) {
            "" => None,
            text => Some(text.parse::<f64>().ok().filter(|s| s.is_finite() && (-1.0..=1.0).contains(s)).ok_or("Pointer acceleration must be a finite number from -1 to 1, or empty for the device default.")?),
        };
        Ok(Pointer {
            tap: of_tri(d.flag(0)),
            natural_scroll: of_tri(d.flag(1)),
            left_handed: of_tri(d.flag(2)),
            acceleration,
        })
    }
}

/// Overview while something is dragged over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overview {
    /// How long a drag rests over a workspace before it opens, ms (100 to 2,000).
    pub hover_delay_ms: u32,
    /// How fast a drag at the edge scrolls, percent of the viewport a second (0 to 100).
    pub edge_scroll: u32,
}

impl Default for Overview {
    fn default() -> Self {
        Overview {
            hover_delay_ms: 400,
            edge_scroll: 50,
        }
    }
}

impl Overview {
    pub fn summary(&self) -> String {
        format!(
            "File hover: {} ms · edge scroll: {}% of viewport/s",
            self.hover_delay_ms, self.edge_scroll
        )
    }
}

impl Setting for Overview {
    fn draft(&self) -> Draft {
        Draft {
            texts: vec![
                self.hover_delay_ms.to_string(),
                self.edge_scroll.to_string(),
            ],
            flags: Vec::new(),
        }
    }

    fn of(d: &Draft) -> Result<Self, String> {
        Ok(Overview {
            hover_delay_ms: d.whole(
                0,
                100,
                2000,
                "The file drag hover delay is a whole number from 100 to 2000 ms.",
            )?,
            edge_scroll: d.whole(
                1,
                0,
                100,
                "The edge scroll speed is a whole number from 0 to 100.",
            )?,
        })
    }
}

/// The touchpad's desktop gestures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gestures {
    pub enabled: bool,
    /// Percent of the fingers' travel (10 to 800; 100 is normal).
    pub sensitivity: u32,
    /// The travel after which a workspace or Overview gesture commits (16 to 400).
    pub threshold: u32,
}

impl Default for Gestures {
    fn default() -> Self {
        Gestures {
            enabled: true,
            sensitivity: 100,
            threshold: 96,
        }
    }
}

impl Gestures {
    pub fn summary(&self) -> String {
        format!(
            "{} · sensitivity: {}% · threshold: {}",
            if self.enabled { "Enabled" } else { "Disabled" },
            self.sensitivity,
            self.threshold
        )
    }
}

impl Setting for Gestures {
    fn draft(&self) -> Draft {
        Draft {
            texts: vec![self.sensitivity.to_string(), self.threshold.to_string()],
            flags: vec![u8::from(self.enabled)],
        }
    }

    fn of(d: &Draft) -> Result<Self, String> {
        Ok(Gestures {
            enabled: d.flag(0) == 1,
            sensitivity: d.whole(
                0,
                10,
                800,
                "Gesture sensitivity is a whole number from 10 to 800.",
            )?,
            threshold: d.whole(
                1,
                16,
                400,
                "The gesture threshold is a whole number from 16 to 400.",
            )?,
        })
    }
}

/// What the user chose for one touch screen or tablet, by its identity (its name with its vendor
/// and product ids).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tablet {
    pub device: String,
    /// The output it is mapped to, by connector name; none: the output it belongs to.
    pub output: Option<String>,
    /// libinput's matrix `a b c d e f` on the device's 0–1 coordinates.
    pub calibration: Option<[f32; 6]>,
    /// A tool's Linux button code sent as another.
    pub buttons: Vec<(u32, u32)>,
}

impl Tablet {
    pub fn summary(&self) -> String {
        let output = self.output.as_deref().unwrap_or("its own output");
        let calibration = if self.calibration.is_some() {
            "calibrated"
        } else {
            "not calibrated"
        };
        format!(
            "{}: mapped to {output} · {calibration} · {} tool button mappings",
            self.device,
            self.buttons.len()
        )
    }
}

impl Setting for Tablet {
    fn draft(&self) -> Draft {
        let calibration = self
            .calibration
            .map(|c| c.iter().map(f32::to_string).collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        let buttons = self
            .buttons
            .iter()
            .map(|(from, to)| format!("{from}={to}"))
            .collect::<Vec<_>>()
            .join(", ");
        Draft {
            texts: vec![
                self.device.clone(),
                self.output.clone().unwrap_or_default(),
                calibration,
                buttons,
            ],
            flags: Vec::new(),
        }
    }

    fn of(d: &Draft) -> Result<Self, String> {
        let device = d.text(0).to_string();
        if device.is_empty() {
            return Err("Name the device: its name followed by its vendor and product ids, as the list of devices shows it.".into());
        }
        let calibration = match d.text(2) {
            "" => None,
            text => {
                let values: Vec<f32> = text
                    .split([' ', ','])
                    .filter(|s| !s.is_empty())
                    .map(str::parse::<f32>)
                    .collect::<Result<_, _>>()
                    .map_err(|_| "Calibration is six numbers: a b c d e f.".to_string())?;
                Some(
                    <[f32; 6]>::try_from(values)
                        .map_err(|_| "Calibration is six numbers: a b c d e f.".to_string())?,
                )
            }
        };
        let mut buttons = Vec::new();
        for pair in d
            .text(3)
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let parsed = pair.split_once('=').and_then(|(from, to)| {
                Some((
                    from.trim().parse::<u32>().ok()?,
                    to.trim().parse::<u32>().ok()?,
                ))
            });
            buttons.push(parsed.ok_or_else(|| "Tool buttons are pairs of Linux button codes, such as 331=332, separated by commas.".to_string())?);
        }
        Ok(Tablet {
            device,
            output: Some(d.text(1).to_string()).filter(|s| !s.is_empty()),
            calibration,
            buttons,
        })
    }
}

/// A touch screen or tablet connected now, as the host names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Its identity: its name with its vendor and product ids, the key of its preference.
    pub identity: Arc<str>,
    /// It is a touch screen.
    pub touch: bool,
    /// It is a tablet (a tool or a pad).
    pub tablet: bool,
}

impl Device {
    /// What it is, in words.
    pub fn kind(&self) -> &'static str {
        match (self.touch, self.tablet) {
            (true, true) => "touch screen and tablet",
            (true, false) => "touch screen",
            _ => "tablet",
        }
    }
}

/// A program to start: an executable, literal arguments (never a shell line) and a working
/// directory. An empty program is "none chosen".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    pub arguments: Vec<String>,
    /// Absolute, or empty.
    pub directory: String,
    /// An external command only: it may run while the session is locked.
    pub allow_when_locked: bool,
}

impl Command {
    pub fn chosen(&self) -> bool {
        !self.program.is_empty()
    }

    /// The command as one line to read: the program and its arguments, each argument quoted
    /// when it holds a space.
    pub fn line(&self) -> String {
        let mut line = self.program.clone();
        for argument in &self.arguments {
            line.push(' ');
            if argument.is_empty() || argument.contains(char::is_whitespace) {
                line.push('"');
                line.push_str(argument);
                line.push('"');
            } else {
                line.push_str(argument);
            }
        }
        line
    }
}

impl Setting for Command {
    fn draft(&self) -> Draft {
        Draft {
            texts: vec![
                self.program.clone(),
                self.arguments.join("\n"),
                self.directory.clone(),
            ],
            flags: vec![u8::from(self.allow_when_locked)],
        }
    }

    fn of(d: &Draft) -> Result<Self, String> {
        let program = d.text(0).to_string();
        let arguments: Vec<String> = match d.texts.get(1).map(String::as_str).unwrap_or("") {
            "" => Vec::new(),
            text => text.split('\n').map(str::to_string).collect(),
        };
        if program.is_empty() && (!arguments.is_empty() || !d.text(2).is_empty()) {
            return Err("Name the program to run, or clear its arguments and working directory to choose none.".into());
        }
        Ok(Command {
            program,
            arguments,
            directory: d.text(2).to_string(),
            allow_when_locked: d.flag(0) == 1,
        })
    }
}

/// An external command of the desktop, as the editor lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalRow {
    /// The action's key in the settings file ("volume-up").
    pub id: Arc<str>,
    pub label: Arc<str>,
    /// Whether it may be allowed while the session is locked.
    pub lockable: bool,
    /// Whether Lince has a command of its own when none is chosen (the screenshots).
    pub built_in: bool,
    pub command: Command,
}

/// A session program, as the editor lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramRow {
    /// Its key in the settings file ("terminal").
    pub id: Arc<str>,
    pub label: Arc<str>,
    /// What runs when none is chosen, in words.
    pub fallback: Arc<str>,
    pub command: Command,
}

/// What the user chose for a display, by its connector name. Position and scale are logical.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayChoice {
    /// Device pixels per logical pixel, 0.5 to 4.
    pub scale: Option<f32>,
    /// Its top-left corner in the arrangement.
    pub position: Option<[i32; 2]>,
    /// None: on where the display and the card can.
    pub adaptive_sync: Option<bool>,
    /// How much the display's picture is enlarged, 1 to 4 in steps of 0.25; none: not enlarged.
    pub magnification: Option<f32>,
}

impl Setting for DisplayChoice {
    fn draft(&self) -> Draft {
        Draft {
            texts: vec![
                self.scale.map(|s| s.to_string()).unwrap_or_default(),
                self.position
                    .map(|[x, y]| format!("{x}, {y}"))
                    .unwrap_or_default(),
                self.magnification
                    .map(|m| m.to_string())
                    .unwrap_or_default(),
            ],
            flags: vec![tri(self.adaptive_sync)],
        }
    }

    fn of(d: &Draft) -> Result<Self, String> {
        let scale = match d.text(0) {
            "" => None,
            text => Some(
                text.parse::<f32>()
                    .ok()
                    .filter(|s| (0.5..=4.0).contains(s))
                    .ok_or(
                        "The scale is a number from 0.5 to 4, or empty for the display's own.",
                    )?,
            ),
        };
        let position = match d.text(1) {
            "" => None,
            text => {
                let point = text.split_once(',').and_then(|(x, y)| {
                    Some([x.trim().parse::<i32>().ok()?, y.trim().parse::<i32>().ok()?])
                });
                Some(point.ok_or("The position is two whole numbers, such as 1920, 0, or empty for side by side.")?)
            }
        };
        let magnification = match d.text(2) {
            "" => None,
            text => Some(text.parse::<f32>().ok().filter(|m| (1.0..=4.0).contains(m) && (m * 4.0).fract() == 0.0).ok_or("The magnification is a number from 1 to 4 in steps of 0.25, or empty for none.")?),
        };
        Ok(DisplayChoice {
            scale,
            position,
            adaptive_sync: of_tri(d.flag(0)),
            magnification,
        })
    }
}

/// A connected display with what the user chose for it.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayRow {
    pub name: Arc<str>,
    /// What it shows now: device pixels, the refresh rate in mHz and its scale. None for a
    /// display that has a saved choice and is not connected.
    pub live: Option<(u32, u32, u32, f32)>,
    pub choice: DisplayChoice,
}

impl DisplayRow {
    pub fn summary(&self) -> String {
        match self.live {
            Some((w, h, mhz, scale)) => format!(
                "{}: {w} × {h} at {}.{:03} Hz · scale {scale}",
                self.name,
                mhz / 1000,
                mhz % 1000
            ),
            None => format!("{}: not connected", self.name),
        }
    }
}

/// What the display editor asks about a display's mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModeAsk {
    /// Which modes the display offers.
    List,
    /// Show this mode ("1920x1080", or "1920x1080@60" with a rate) for a while; it goes back by
    /// itself unless kept.
    Try(String),
    /// Keep the mode being tried.
    Keep,
    /// Put the mode before the trial back now.
    Revert,
}

/// A mode as the user types it: "1920x1080" or "1920x1080@59.94" (width, height, and the rate
/// in mHz when one is given).
pub fn parse_mode(text: &str) -> Result<(u32, u32, Option<u32>), String> {
    const WHY: &str = "A mode is a width and a height, such as 1920x1080, with a rate after @ if you like: 1920x1080@60.";
    let (size, rate) = match text.trim().split_once('@') {
        Some((size, rate)) => (size, Some(rate)),
        None => (text.trim(), None),
    };
    let (width, height) = size.trim().split_once(['x', 'X', '×']).ok_or(WHY)?;
    let side = |s: &str| {
        s.trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (1..=16_384).contains(v))
            .ok_or(WHY)
    };
    let rate = match rate {
        None => None,
        Some(rate) => Some(
            rate.trim()
                .trim_end_matches("Hz")
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|hz| hz.is_finite() && (1.0..=1000.0).contains(hz))
                .map(|hz| (hz * 1000.0).round() as u32)
                .ok_or(WHY)?,
        ),
    };
    Ok((side(width)?, side(height)?, rate))
}

/// How a display's picture shows turned, clockwise, for a display mounted on its side or upside
/// down (the old display page's rotation).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turn {
    #[default]
    Upright,
    /// A quarter turn: 90° clockwise. The picture has the display's sides exchanged.
    Quarter,
    /// Half a turn: upside down.
    Half,
    /// Three quarter turns: 270° clockwise.
    ThreeQuarters,
}

impl Turn {
    /// The turns in the order the editor's choice goes through them, each with its caption.
    pub const CAPTIONS: [&'static str; 4] = [
        "Picture: upright",
        "Picture: turned 90° clockwise",
        "Picture: upside down (half a turn)",
        "Picture: turned 270° clockwise",
    ];

    /// Its place in [`Turn::CAPTIONS`].
    pub fn index(self) -> u8 {
        match self {
            Turn::Upright => 0,
            Turn::Quarter => 1,
            Turn::Half => 2,
            Turn::ThreeQuarters => 3,
        }
    }

    /// The turn at a place of [`Turn::CAPTIONS`]; any other number is upright.
    pub fn at(index: u8) -> Turn {
        match index {
            1 => Turn::Quarter,
            2 => Turn::Half,
            3 => Turn::ThreeQuarters,
            _ => Turn::Upright,
        }
    }
}

/// What is tried for a display beyond what is saved for it: a mode, the display turned off, its
/// picture turned. None of it is ever saved: it is shown with the Stage's deadline and, once
/// kept, lasts until the session ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trial {
    /// A mode as typed ("1920x1080@60"); empty: the mode the display shows.
    pub mode: String,
    /// The display is turned off.
    pub off: bool,
    /// The picture is turned, for a display mounted on its side or upside down.
    pub turn: Turn,
}

impl Setting for Trial {
    fn draft(&self) -> Draft {
        Draft {
            texts: vec![self.mode.clone()],
            flags: vec![u8::from(self.off), self.turn.index()],
        }
    }

    fn of(d: &Draft) -> Result<Self, String> {
        let mode = d.text(0).to_string();
        if !mode.is_empty() {
            parse_mode(&mode)?;
        }
        Ok(Trial {
            mode,
            off: d.flag(0) == 1,
            turn: Turn::at(d.flag(1)),
        })
    }
}

/// One display of an arrangement (the old display page's `OutputSettings`): the draft of what
/// is saved for it — scale, position, adaptive sync — and what is only tried.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    pub name: Arc<str>,
    pub choice: DisplayChoice,
    pub trial: Trial,
}

/// What the display editor asks about the displays together (the old display page's
/// `DisplayAction`).
#[derive(Clone, Debug, PartialEq)]
pub enum DisplayAction {
    /// Every display shows its number and name for a few seconds. No display changes.
    Identify,
    /// Whether the arrangement could be shown: the same checks as a preview's, and no display
    /// changes.
    Test(Vec<Head>),
    /// Shows the arrangement on every display at once, with one deadline that puts all of them
    /// back as they were unless it is kept.
    Preview(Vec<Head>),
    /// Keeps the arrangement being previewed, and saves what of it is saved.
    Keep,
    /// Puts every display back as it was before the preview, now.
    Revert,
}

/// What an editor asks the Program to save and apply.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Focus(Focus),
    Keyboard(Keyboard),
    Pointer(Pointer),
    Overview(Overview),
    Gestures(Gestures),
    /// One device's preference, added or replaced.
    Tablet(Tablet),
    /// The preference of the device with this identity, removed.
    ForgetTablet(String),
    /// The external command of action `id`; one not chosen removes it.
    External {
        id: Arc<str>,
        command: Command,
    },
    /// Session program `id`; one not chosen removes it.
    Program {
        id: Arc<str>,
        command: Command,
    },
    Display {
        name: Arc<str>,
        choice: DisplayChoice,
    },
    /// What the display editor asks about the mode of the display of this name. Nothing of it
    /// is saved: a mode is tried, then kept for the session or put back.
    Mode {
        name: Arc<str>,
        ask: ModeAsk,
    },
    /// What the display editor asks about the displays together: Identify, and an arrangement
    /// tested, previewed with a deadline, kept or put back.
    Arrangement(DisplayAction),
    /// What the opening rules' list and editor ask ([`crate::opening`]).
    Opening(crate::opening::model::Ask),
    /// Read both settings files again.
    Reload,
}

impl Change {
    /// The section whose status line answers it; none for a reload, which every section follows.
    pub fn section(&self) -> Option<Section> {
        Some(match self {
            Change::Focus(_) => Section::Focus,
            Change::Keyboard(_) => Section::Keyboard,
            Change::Pointer(_) => Section::Pointer,
            Change::Overview(_) => Section::Overview,
            Change::Gestures(_) => Section::Gestures,
            Change::Tablet(_) | Change::ForgetTablet(_) => Section::Tablets,
            Change::External { .. } => Section::External,
            Change::Program { .. } => Section::Programs,
            Change::Display { .. } | Change::Mode { .. } | Change::Arrangement(_) => {
                Section::Displays
            }
            Change::Opening(_) => Section::Opening,
            Change::Reload => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_value_reads_back_from_its_own_draft() {
        let focus = Focus {
            click: false,
            pointer_follow: true,
            warp: true,
        };
        assert_eq!(Focus::of(&focus.draft()), Ok(focus));
        let keyboard = Keyboard {
            layout: "us,br".into(),
            variant: ",abnt2".into(),
            options: "caps:escape".into(),
            repeat_rate: 35,
            repeat_delay_ms: 300,
        };
        assert_eq!(Keyboard::of(&keyboard.draft()), Ok(keyboard));
        let pointer = Pointer {
            tap: Some(false),
            natural_scroll: Some(true),
            left_handed: None,
            acceleration: Some(-0.25),
        };
        assert_eq!(Pointer::of(&pointer.draft()), Ok(pointer));
        assert_eq!(
            Pointer::of(&Pointer::default().draft()),
            Ok(Pointer::default())
        );
        let overview = Overview {
            hover_delay_ms: 900,
            edge_scroll: 30,
        };
        assert_eq!(Overview::of(&overview.draft()), Ok(overview));
        let gestures = Gestures {
            enabled: false,
            sensitivity: 250,
            threshold: 40,
        };
        assert_eq!(Gestures::of(&gestures.draft()), Ok(gestures));
        let tablet = Tablet {
            device: "Wacom One 056a:037a".into(),
            output: Some("DP-1".into()),
            calibration: Some([1.0, 0.0, 0.0, 0.0, 1.0, 0.5]),
            buttons: vec![(331, 332), (332, 331)],
        };
        assert_eq!(Tablet::of(&tablet.draft()), Ok(tablet));
        let command = Command {
            program: "wpctl".into(),
            arguments: vec![
                "set-volume".into(),
                "@DEFAULT_AUDIO_SINK@".into(),
                "5% +".into(),
                String::new(),
            ],
            directory: "/tmp".into(),
            allow_when_locked: true,
        };
        assert_eq!(Command::of(&command.draft()), Ok(command));
        assert_eq!(
            Command::of(&Command::default().draft()),
            Ok(Command::default())
        );
        let display = DisplayChoice {
            scale: Some(1.5),
            position: Some([-1920, 0]),
            adaptive_sync: Some(false),
            magnification: Some(2.25),
        };
        assert_eq!(DisplayChoice::of(&display.draft()), Ok(display));
        for turn in [
            Turn::Upright,
            Turn::Quarter,
            Turn::Half,
            Turn::ThreeQuarters,
        ] {
            let trial = Trial {
                mode: "1920x1080@60".into(),
                off: true,
                turn,
            };
            assert_eq!(Trial::of(&trial.draft()), Ok(trial));
            assert_eq!(Turn::at(turn.index()), turn);
        }
        assert_eq!(Trial::of(&Trial::default().draft()), Ok(Trial::default()));
    }

    #[test]
    fn a_tried_mode_that_does_not_read_is_refused_before_anything_is_asked() {
        let mut d = Trial::default().draft();
        d.texts[0] = "wide".into();
        assert!(Trial::of(&d).is_err());
    }

    #[test]
    fn a_field_that_does_not_read_names_its_rule() {
        let mut d = Keyboard::default().draft();
        d.texts[3] = "101".into();
        assert!(Keyboard::of(&d).is_err());
        let mut d = Overview::default().draft();
        d.texts[0] = "50".into();
        assert!(Overview::of(&d).is_err());
        let mut d = Gestures::default().draft();
        d.texts[0] = "9".into();
        assert!(Gestures::of(&d).is_err());
        let mut d = Pointer::default().draft();
        d.texts[0] = "2".into();
        assert!(Pointer::of(&d).is_err());
        let mut d = Tablet {
            device: "pen".into(),
            ..Tablet::default()
        }
        .draft();
        d.texts[2] = "1 0 0 0 1".into();
        assert!(Tablet::of(&d).is_err());
        d.texts[2].clear();
        d.texts[3] = "331".into();
        assert!(Tablet::of(&d).is_err());
        assert!(
            Tablet::of(&Tablet::default().draft()).is_err(),
            "a preference names its device"
        );
        let mut d = Command::default().draft();
        d.texts[1] = "--flag".into();
        assert!(Command::of(&d).is_err(), "arguments need a program");
        let mut d = DisplayChoice::default().draft();
        d.texts[0] = "5".into();
        assert!(DisplayChoice::of(&d).is_err());
        d.texts[0].clear();
        d.texts[2] = "1.1".into();
        assert!(DisplayChoice::of(&d).is_err(), "steps of 0.25");
    }

    #[test]
    fn a_command_reads_as_one_line() {
        let c = Command {
            program: "grim".into(),
            arguments: vec!["-o".into(), "my file.png".into()],
            ..Command::default()
        };
        assert_eq!(c.line(), "grim -o \"my file.png\"");
    }
}
