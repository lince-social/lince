//! The case file: what a case needs and its steps, one per line.
//!
//! ```text
//! # A comment. Blank lines are skipped. Text is in double quotes (`\"` and `\\` inside).
//! case protein_area_filter_visible_and_selectable
//! covers protein-laboratory protein-readable-text
//! output 1600x900 scale 1
//! record plain "Visible filter fixture"
//!
//! place "Protein Castle"
//! wait for button "Add a condition"
//! click button "Add a condition"
//! key Tab
//! type "plain"
//! expect field "Record kind" value "plain"
//! ```
//!
//! **The head** (before the first step): `case NAME` (the file's stem otherwise), `covers ID…`
//! (the requirements of `Lince.lingua` and `Ailuros.lingua` the case checks), `open "…"` (a part
//! of its journey the case does not establish yet: while one is written, a pass credits none of
//! the requirements it covers, `super::requirements::report`), `tags WORD…` (the
//! selections of the suite it belongs to), `output WxH [scale S]`, `timeout SECONDS`
//! (how long a wait or an expectation polls; 5 by default), `patience SECONDS` (a wait ends
//! early, failed, once nothing in the program changed for this long: the accessible tree, the
//! labels' values, the jobs and the Stage's transactions; 5 by default, `patience 0`: every wait
//! polls its whole timeout), `record KIND "Title" ["Body"]` (a
//! Record made in the case's own Cell before the program starts), `rule "slug" "Name" "Condition"
//! "Threshold" "Consequence"` and `frequency "slug" "Name" "Cadence"` (a Karma rule and a
//! frequency made there after the Records), `folder "relative/path"` (a folder made in the run's
//! scratch HOME before the program starts, where a case saves what the next one opens), `data
//! "relative/path"` (the case's Cell and saved scene kept in that folder of the run's scratch HOME
//! instead of its own directory, so a later case naming the same folder reopens, in a new
//! process, the canvas this one saved), `provider scripted` (a model provider of the case's own on
//! 127.0.0.1, started before the program and kept for the case's lifetime, with addresses
//! `{provider}` and `{ollama}` in `type` steps, see `super::provider`), `limit SECONDS`
//! (the seconds the case's process may take when that is more than the run's `--limit`: a long
//! case) and `continue` (read and kept for the cases that say it: every case now goes on after a
//! failed step to the next one, and reports every failure, `super::run`).
//!
//! **The head of a journey** (the same place, for the cases that walk a project through its
//! phases): `clock virtual` (time moves only when an `advance` step moves it, so a sixty-second
//! schedule is checked exactly and at once; `clock real` is the default), `grant read|write|create
//! "relative/path"` (a bounded test grant on one prepared file of the run's scratch HOME, so a
//! case opens an archive the case before it saved without a picker: `super::suite::prepare` makes
//! and checks the place before the program starts) and `recipient` (this case is the receiving
//! installation: its HOME and XDG folders are its own, empty, and hold only what its grants name —
//! no Cell, journal or cache of the case that saved the archive, so a transfer is never proved by
//! the sender's own leftovers) and `after "producer_case"` (the bundled case whose saved files
//! this one opens: a selection without it runs it first in the same fresh run, only to supply the
//! input, and a producer that did not pass refuses this case by name, `super::suite::supplied`)
//! and `library "folder" [upstream]` (the Lince parts sample placed in that folder of the scratch
//! HOME before the program starts, with `upstream` as its next release, `super::parts::samples`).
//!
//! **A control** is `ROLE "Name"` (each `*` in a name stands for any run of characters:
//! `button "Placement *"`, `label "Store: revision * · 0 entries"`), then optionally `#N` (the N-th of several, in
//! tree order) and `in "Item title"`. Roles: `button`, `field`, `combo`, `label`, `group` (an item by its title
//! too), `check`, `list`, `row`, `image`, `slider`, `dialog`, `tabs`, `tab`, `window`, `any`.
//!
//! **Steps:** see [`Step`].

use std::fmt;
use std::path::Path;

use lince_content::rows::Role;

/// A control by its accessible role and name.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// `None`: any role.
    pub role: Option<Role>,
    pub name: String,
    /// The N-th match in tree order, from 1; `None`: the one on the output (the last of several).
    pub nth: Option<usize>,
    /// Only inside the item with this title.
    pub within: Option<String>,
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} “{}”",
            self.role.map_or("control", role_word),
            self.name
        )?;
        if let Some(n) = self.nth {
            write!(f, " #{n}")?;
        }
        if let Some(item) = &self.within {
            write!(f, " in “{item}”")?;
        }
        Ok(())
    }
}

/// The word a case file uses for a role.
pub fn role_word(role: Role) -> &'static str {
    match role {
        Role::Group => "group",
        Role::Label => "label",
        Role::Button => "button",
        Role::TextInput => "field",
        Role::CheckBox => "check",
        Role::List => "list",
        Role::ListItem => "row",
        Role::Window => "window",
        Role::Image => "image",
        Role::Slider => "slider",
        Role::ComboBox => "combo",
        Role::Dialog => "dialog",
        Role::TabList => "tabs",
        Role::Tab => "tab",
    }
}

fn role_of(word: &str) -> Option<Option<Role>> {
    Some(Some(match word {
        "group" => Role::Group,
        "label" => Role::Label,
        "button" => Role::Button,
        "field" => Role::TextInput,
        "check" => Role::CheckBox,
        "list" => Role::List,
        "row" => Role::ListItem,
        "window" => Role::Window,
        "image" => Role::Image,
        "slider" => Role::Slider,
        "combo" => Role::ComboBox,
        "dialog" => Role::Dialog,
        "tabs" => Role::TabList,
        "tab" => Role::Tab,
        "any" => return Some(None),
        _ => return None,
    }))
}

/// A state a control is expected to be in.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// On the output (built, not hidden, its box meeting the output).
    Shown,
    /// Not on the output: no such control, or hidden, or off the output.
    Absent,
    /// A field's text, a value control's value, else the first text it shows (a value ending in
    /// `*`: one that begins with what precedes it).
    Value(String),
    /// `other "…"`: it shows some text, and not this one — a status line that moved on from a
    /// line the case knows to an answer it cannot know (`other ""`: it shows anything at all).
    Other(String),
    /// Save nonempty displayed text, then require byte-for-byte equality
    /// after an operation. Wildcards in the saved text remain literal.
    Remember(String),
    Same(String),
    Focused,
    /// `ringed`: it has the keyboard and its focus is visible, the ring drawn around it.
    Ringed,
    Checked(bool),
    Expanded(bool),
    Selected(bool),
    Enabled(bool),
    /// Its box on the output, logical px, each side within the tolerance.
    Box([f32; 4], f32),
    /// One of its box's measures on the output — 0 left, 1 top, 2 width, 3 height — logical px,
    /// within the tolerance.
    Measure(usize, f32, f32),
    /// Its bottom edge this far above the top edge of another control, within the tolerance.
    Above(Target, f32, f32),
    LeftOf(Target),
    /// Both controls must be on the output without overlapping.
    ClearOf(Target),
    /// Its box inside the output's usable rectangle (the last `usable` step's, else the output).
    Inside,
    /// Its text on the frame: pixels inside its box that stand out from the box's background
    /// (`05am` §5). Needs a host that gives its picture.
    Painted,
    /// `number N [within T]`: the number its value reads as, within the tolerance (exactly `N`
    /// without one). The first number of the text, its thousands' commas removed and its unit
    /// ignored, so `30,720` and `2.500 V` both read: a count and a measured quantity are checked
    /// against the figure the specification states, not against its spelling.
    Number(f64, f64),
    /// How many controls match.
    Count(usize),
    /// How many controls match on the output (built, not hidden, meeting it).
    Showing(usize),
    /// Its box does not change over this many seconds (nothing moves it).
    Still(f64),
    /// Its box changes (something moves it).
    Moving,
}

/// What an `emit` step carries.
#[derive(Clone, Debug, PartialEq)]
pub enum Payload {
    None,
    /// The item with this title (an `ItemId`).
    Item(String),
    Text(String),
    Number(u64),
}

/// One step of a case.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// `click T`, `right-click T`: a real click at the control's centre, through the Stage's hit test.
    Click(Target, bool),
    /// `hover T`: the pointer over the control.
    Hover(Target),
    /// `drag T [from X Y] to X Y [to X Y …]`: the left button pressed on the control (at its
    /// centre, or `from` X Y), the pointer moved through every `to` point in small steps, then
    /// released. Points are logical px from the control's top-left corner. `right-drag`: with the
    /// right button (which moves an item wherever it is pressed, in both modes).
    Drag(Target, Option<[f32; 2]>, Vec<[f32; 2]>, bool),
    /// Append `over SECONDS` to either drag to give each segment equal time,
    /// without pauses at waypoints. Records counters during motion.
    TimedDrag(Target, Option<[f32; 2]>, Vec<[f32; 2]>, bool, f64),
    /// `wheel T [at X Y] STEPS`: the pointer over the control (its centre, or X Y logical px from
    /// its top-left corner), then the wheel turned STEPS notches (positive: down the page).
    Wheel(Target, Option<[f32; 2]>, f32),
    /// `key CHORD`: a key with its modifiers (`Tab`, `Enter`, `Escape`, `Ctrl+Z`, `Shift+Tab`).
    Key(String),
    /// `press CHORD`: the key pressed and held (no release); `release CHORD`: released. A held
    /// control whose release comes after other steps (a click elsewhere, focus lost meanwhile).
    Hold(String, bool),
    /// `type "text"`: typed into whatever has the keyboard; `{home}` in the text types the case's
    /// scratch HOME (a new file named there: `type "{home}/candidate.gltf"`), and `{provider}` the
    /// address of the case's scripted provider, `http://127.0.0.1:PORT/v1/`. Use `{ollama}`
    /// for its native address without `v1/`. Both require `provider scripted`.
    Type(String),
    /// `choose T "Choice"`: a dropdown opened by a click, its choice clicked.
    Choose(Target, String),
    /// `wait for T [STATE]`, `expect T [STATE]`: polls until the control is in the state.
    Expect(Target, State),
    /// `wait gone T`.
    Gone(Target),
    /// `wait rest`: every output idle, text quiet, the layout at rest, no frame for 250 ms.
    Rest,
    /// `settle [SECONDS]`: `wait rest` for at most SECONDS (3 by default), and never a failure: a
    /// component that keeps drawing (a clock, a caret, a video) is photographed as it is then.
    Settle(f64),
    /// `sleep SECONDS`.
    Sleep(f64),
    /// `sample SECONDS`: observe without forcing frames or querying Content.
    Sample(f64),
    /// `sample frames COUNT`: request full redraws and time their submissions.
    SampleFrames(usize),
    /// `idle SECONDS`: `sample SECONDS`, failed when the program was not idle all along: a frame
    /// drawn beyond a clock hand's steps, or a run that asked the Cell or reported progress (a
    /// view polling what it follows).
    Idle(f64),
    /// `place "Name"`: a kind of the store, by its name or its kind, at the centre of the view.
    Place(String),
    /// `front group "Title" #N`: select the matching placement and run
    /// Bring to front before interacting with an overlapping view.
    Front(Target),
    /// `emit "event" [item "Title" | text "…" | number N]`: a named event from the root scope.
    Emit(String, Payload),
    /// `retitle "Title" "New title"`: the Record with this title gets another, as an edit made in
    /// another component's field reaches the store (a change the case's own controls did not make).
    Retitle(String, String),
    /// `create "Title" ["Body"] [quantity N]`: a plain Record made while the program runs, as a
    /// creation in another component reaches the store (a component's "empty" picture, then its data).
    Create(String, String, Option<f64>),
    /// `command "/path"`: a command of the Program's table, as the palette runs it.
    Command(String),
    /// `drop "mime/type" "text"`: data another program dropped on the bare canvas (a link, a
    /// text), as the Stage's side hands it to the Program.
    Drop(String, String),
    /// `usable X Y W H` / `usable all`: the output's usable rectangle, logical px.
    Usable(Option<[f32; 4]>),
    /// `edit on|off`: edit mode.
    Edit(bool),
    /// `camera X Y [zoom Z]`.
    Camera([f64; 2], f64),
    /// `snapshot "name"`: the output's picture as `name.png` in the run's report directory (or
    /// the directory `drive --pictures` names).
    Snapshot(String),
    /// `tree`: the accessible tree with each control's box, into the record.
    Tree,
    /// `resources`: the memory audit, into the record (skipped without `--features measure`).
    Resources,
    /// `cost "phase"`: the process's CPU time, resident memory and resident peak since the mark
    /// before, into the record, the peak then reset (`super::cost`). Any build takes it; the run
    /// credits the figures only on the recorded reference installation.
    Cost(String),
    /// `workload begin "id"` and `workload end "id"`: an Ailuros workload's interval, accounted as
    /// a recorded workflow is, with its owner's event and job counts
    /// (`super::ailuros_project::workload`). `true` begins.
    Workload(String, bool),
    /// `stress "Name" [budget MS] [limit N]`: items of a store kind added until a frame takes
    /// longer than the budget or the limit is reached.
    Stress(String, f64, usize),
    /// `components`: every kind of the store placed in turn; each must show something.
    Components,
    /// `advance SECONDS`: the virtual clock moved forward (`clock virtual`), then the program let
    /// run until the edges that fell due have been delivered. Real time does not pass, so a
    /// minute of a lamp's schedule is checked in a case's ordinary timeout.
    Advance(f64),
    /// `wait committed "Name"`: the named live counter or status of the program commits once
    /// more — its value changes and nothing is in flight — so the case reaches the event itself
    /// instead of sleeping for about as long as the event should take.
    /// With `number N [within T]` wait for that committed value, even if
    /// the triggering input completed synchronously before the first poll.
    Committed(String, Option<(f64, f64)>),
    /// `digest "path"`: the BLAKE3 digest (64 hexadecimal characters) of a file of the run's
    /// scratch HOME, typed into the focused field: the reference a builder states for an
    /// installation they obtained separately ([`Case::providers`]). Computed by the driver, outside
    /// the edit path; the program under test is told nothing but the typed text.
    Digest(String),
    /// `revoke "path"`: write permission is withdrawn from one prepared place of the run's scratch
    /// HOME — a folder becomes `r-xr-xr-x`, a file `r--r--r--` — as a builder's storage refusing
    /// a write would. A fault injected outside the edit path: the program is told nothing, and
    /// the place's own permissions come back when the case ends.
    Revoke(String),
    /// `alter "file"`: one line is appended to a file of the run's scratch HOME, as another
    /// program saving there while the case has it open would: a concurrent external edit. A fault
    /// injected outside the edit path: the program is told nothing, and the change stays.
    Alter(String),
    /// `rewrite "file" replace "old" with "new"`: the first `old` in a file of the run's scratch
    /// HOME becomes `new`, as another program editing it (KiCad saving a sheet in an unpacked
    /// folder): an outside edit that keeps the file readable.
    Rewrite(String, String, String),
    /// `detach "place"`: one place of the run's scratch HOME is moved out of reach, as a storage
    /// device unplugged would take it. A fault injected outside the edit path: the program is told
    /// nothing, and the place comes back where it was when the case ends.
    Detach(String),
    /// `archive "file" [holds "member" value "…"]`: a saved `.ailuros` of the run's scratch HOME
    /// read by the driver's own reader, which shares nothing with the app's package code
    /// (`super::archive`): its ZIP structure, every member's CRC-32 and every SHA-256 the
    /// inventory declares. With `holds`, one member's text must also read as the value says.
    Archive(String, Option<(String, String)>),
    /// Validate the entire archive before confirming a withheld member is absent.
    ArchiveOmits(String, String),
    /// `interrupt "point"`: the program is interrupted at one of the package writer's named
    /// points ([`INTERRUPTIONS`]), as an injected fault outside the edit path: nothing of the
    /// document is written by the step itself.
    Interrupt(String),
    /// `background room`: the driver's background Castle (`drive --temperature mixed`) is placed
    /// under its own title, so a case's lookups in "Ailuros Project" never reach it.
    BackgroundRoom,
    CompareRoom,
    /// Verify the bounded edge traces directly, including offscreen lamps.
    ObserveRoom(u64, bool),
    CompareEdits,
    CompareBoards { warm: bool },
    /// `relaunch`: this process must be a new one over the data folder a preceding case saved —
    /// not a second window of the same process, which proves neither a reopen nor a transfer.
    Relaunch,
}

/// The points at which `interrupt` may stop the package writer: after the sources are staged,
/// after the candidate archive is verified, immediately before it replaces the destination and
/// after the replacement but before the receipt is recorded (`Package.lingua`).
pub const INTERRUPTIONS: [&str; 4] = [
    "after-staging",
    "after-verification",
    "before-replacement",
    "after-replacement",
];

/// Which clock the program reads while the case runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Clock {
    /// `CLOCK_MONOTONIC`: time passes as it does for a person.
    #[default]
    Real,
    /// A clock that stands still until an `advance` step moves it.
    Virtual,
}

/// What a bounded test grant allows on its one prepared path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantMode {
    /// `grant read "…"`: the file or folder may be read, never written.
    Read,
    /// `grant write "…"`: it may be read and replaced.
    Write,
    /// `grant create "…"`: one new file of that name, which must not exist yet.
    Create,
    /// `grant unpacked "…"`: one fresh folder for an unpacked project output.
    Unpacked,
}

impl GrantMode {
    pub fn word(self) -> &'static str {
        match self {
            GrantMode::Read => "read",
            GrantMode::Write => "write",
            GrantMode::Create => "create",
            GrantMode::Unpacked => "unpacked",
        }
    }
}

/// One bounded grant a case asks for: a single prepared place of the run's scratch HOME and what
/// may be done there. A case names no path of the machine; the driver resolves it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestGrant {
    pub mode: GrantMode,
    /// Relative to the run's scratch HOME, without `..` or a leading `/`.
    pub path: String,
}

/// A Record the case's Cell holds before the program starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    pub kind: String,
    pub title: String,
    pub body: String,
    /// `slug "…"` after the title and body: what a Karma rule's `@slug` names.
    pub slug: Option<String>,
    /// `quantity N` after them (0 otherwise).
    pub quantity: f64,
}

/// A Karma rule or a frequency the case's Cell holds before the program starts.
#[derive(Clone, Debug, PartialEq)]
pub enum KarmaFixture {
    /// `rule "slug" "Name" "Condition" "Threshold" "Consequence"`.
    Rule {
        slug: String,
        name: String,
        fields: [String; 3],
    },
    /// `frequency "slug" "Name" "Cadence"`: beating from the program's start (a cadence such as
    /// `1 day`, as the Frequency Castle's form takes it).
    Frequency {
        slug: String,
        name: String,
        cadence: String,
    },
}

/// A step with where it is written.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub line: usize,
    pub text: String,
    pub step: Step,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InstrumentArchive {
    Inventory,
    Campaign,
    Pixels,
    PixelsWithProcess,
}

/// A case as its file states it.
#[derive(Clone, Debug, PartialEq)]
pub struct Case {
    pub name: String,
    pub path: String,
    /// The bytes parsed before substituting installation-specific values.
    pub source_sha256: String,
    /// Requirement ids of `Lince.lingua`.
    pub covers: Vec<String>,
    /// `open "…"` lines: what of its journey the case does not establish. A case that states one
    /// is a partial journey, so passing it credits no requirement it covers.
    pub open: Vec<String>,
    /// The suite's selections the case belongs to (`interface`, `protein`, `edit`, `input`, …).
    pub tags: Vec<String>,
    /// The output: device px and scale.
    pub size: [u32; 2],
    pub scale: f32,
    /// Seconds a wait or an expectation polls.
    pub timeout: f64,
    /// Seconds without any change in the program after which a wait fails before its timeout
    /// (the "no progress" rule of `run`); 0: never, every wait polls its whole timeout.
    pub patience: f64,
    pub records: Vec<Fixture>,
    /// Karma rules and frequencies, made after the Records.
    pub karma: Vec<KarmaFixture>,
    pub steps: Vec<Line>,
    /// `folder "…"` lines: folders made in the run's scratch HOME, relative to it.
    pub folders: Vec<String>,
    /// `data "…"`: the folder of the run's scratch HOME, relative to it, that holds the case's Cell
    /// and saved scene (its own directory otherwise), for a later case to reopen.
    pub data: Option<String>,
    /// `provider scripted`: the case's own model provider runs while it does
    /// (`super::provider`).
    pub scripted_provider: bool,
    /// `limit SECONDS`: the seconds its process may take, when more than the run's `--limit`.
    pub limit: Option<u64>,
    /// `clock virtual`: the program's time stands still between `advance` steps.
    pub clock: Clock,
    /// `grant …` lines: the bounded places this case may open, in the order written.
    pub grants: Vec<TestGrant>,
    /// `library "<folder>" [upstream]`: the Lince parts sample placed in that folder of the run's
    /// scratch HOME before the program starts; with `upstream`, as its next release.
    pub library: Option<(String, bool)>,
    /// `kicad "<folder>"`: a KiCad project placed in that folder of the run's scratch HOME before
    /// the program starts (the example divider's, with a `.kicad_prl` and an autosave beside it).
    pub kicad: Option<String>,
    /// `schema1 "<file>"`: the B43 schema 1 design placed at that path of the run's scratch HOME
    /// before the program starts.
    pub schema1: Option<String>,
    /// Explicit synthetic instrument archive for offline acceptance and duty studies.
    pub synthetic_campaign: Option<InstrumentArchive>,
    /// `after "producer_case"` lines: the bundled cases whose saved files this one opens, each run
    /// before it in the same run (added when the selection lacks it) and passed, or it is refused.
    pub after: Vec<String>,
    /// `recipient`: the case runs on a clean installation of its own — an empty Cell and a fresh
    /// HOME and XDG folders holding only what its grants name.
    pub recipient: bool,
    /// "offline" pins the running binary for the transfer and limits
    /// the clean installation to local IPC before the editor starts.
    pub offline: bool,
    /// `provider "program"` lines: an external tool installed outside Lince, as a builder installs
    /// it, which the case configures through the Tools view. Before the program starts the driver
    /// copies the program it finds on its own `PATH` into the run's scratch HOME under
    /// [`PROVIDERS`], in its installation layout, where the picker reaches it. Absence stops the case
    /// by name. Lince itself never looks on `PATH`.
    pub providers: Vec<String>,
}

impl Case {
    /// Create and unpacked grants reserve outputs. A read or write grant
    /// requires an existing input, both at transfer and at relaunch.
    pub(super) fn input_grants(&self) -> impl Iterator<Item = &TestGrant> {
        self.grants.iter().filter(|g| matches!(g.mode, GrantMode::Read | GrantMode::Write))
    }
}

/// The folder of the run's scratch HOME a `provider` line's program is placed in.
pub const PROVIDERS: &str = "tools";

/// Whether `name` is a bare program name: letters, digits and `._+-`, not starting with a dot.
pub fn is_program_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// The words of a line: bare words and quoted texts (marked).
fn words(line: &str) -> Result<Vec<(String, bool)>, String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '#' && out.is_empty() {
            break;
        } else if c == '"' {
            chars.next();
            let mut text = String::new();
            loop {
                match chars.next() {
                    Some('"') => break,
                    Some('\\') => match chars.next() {
                        Some('n') => text.push('\n'),
                        Some(other) => text.push(other),
                        None => return Err("a text ends after a backslash".into()),
                    },
                    Some(other) => text.push(other),
                    None => return Err("a text is not closed with \"".into()),
                }
            }
            out.push((text, true));
        } else {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                word.push(c);
                chars.next();
            }
            out.push((word, false));
        }
    }
    Ok(out)
}

/// The words of one line, read from the left.
struct Reader {
    words: std::collections::VecDeque<(String, bool)>,
}

impl Reader {
    fn bare(&mut self, what: &str) -> Result<String, String> {
        match self.words.pop_front() {
            Some((w, false)) => Ok(w),
            Some((w, true)) => Err(format!("{what} expected, not the text \"{w}\"")),
            None => Err(format!("{what} expected")),
        }
    }

    fn text(&mut self, what: &str) -> Result<String, String> {
        match self.words.pop_front() {
            Some((w, true)) => Ok(w),
            Some((w, false)) => Err(format!("{what} expected in double quotes, not {w}")),
            None => Err(format!("{what} expected in double quotes")),
        }
    }

    fn number<T: std::str::FromStr>(&mut self, what: &str) -> Result<T, String> {
        let w = self.bare(what)?;
        w.parse()
            .map_err(|_| format!("{what}: {w} is not a number"))
    }

    fn sample_seconds(&mut self) -> Result<f64, String> {
        let seconds = self.number::<f64>("seconds")?;
        if !(0.001..=600.).contains(&seconds) {
            return Err("a sample must last between 0.001 and 600 seconds".into());
        }
        Ok(seconds)
    }

    /// Takes the next word when it is this bare word.
    fn word(&mut self, word: &str) -> bool {
        let is = self
            .words
            .front()
            .is_some_and(|(w, quoted)| !quoted && w == word);
        if is {
            self.words.pop_front();
        }
        is
    }

    fn done(&self) -> Result<(), String> {
        match self.words.front() {
            None => Ok(()),
            Some((w, _)) => Err(format!("unexpected “{w}” at the end of the line")),
        }
    }

    fn target(&mut self) -> Result<Target, String> {
        let word = self.bare("a role (button, field, combo, label, …)")?;
        let role = role_of(&word).ok_or_else(|| format!("{word} is not a role: use button, field, combo, label, group, check, list, row, image, slider, dialog, tabs, tab, window or any"))?;
        let name = self.text("the control's name")?;
        let mut target = Target {
            role,
            name,
            nth: None,
            within: None,
        };
        if let Some((w, false)) = self.words.front()
            && let Some(n) = w.strip_prefix('#')
        {
            let n: usize = n.parse().map_err(|_| format!("{w}: a number follows #"))?;
            if n == 0 {
                return Err("#N counts from 1".into());
            }
            target.nth = Some(n);
            self.words.pop_front();
        }
        if self.word("in") {
            target.within = Some(self.text("the item's title")?);
        }
        Ok(target)
    }

    fn state(&mut self) -> Result<State, String> {
        let Some((word, false)) = self.words.front().cloned() else {
            return Ok(State::Shown);
        };
        self.words.pop_front();
        Ok(match word.as_str() {
            "shown" => State::Shown,
            "absent" => State::Absent,
            "value" => State::Value(self.text("the value")?),
            "other" => State::Other(self.text("the text it must no longer show")?),
            "remember" => State::Remember(self.text("the name for this value")?),
            "same" => State::Same(self.text("a remembered value")?),
            "focused" => State::Focused,
            "ringed" => State::Ringed,
            "checked" => State::Checked(true),
            "unchecked" => State::Checked(false),
            "expanded" => State::Expanded(true),
            "collapsed" => State::Expanded(false),
            "selected" => State::Selected(true),
            "unselected" => State::Selected(false),
            "enabled" => State::Enabled(true),
            "disabled" => State::Enabled(false),
            "inside" => State::Inside,
            "clear-of" => State::ClearOf(self.target()?),
            "painted" => State::Painted,
            "count" => State::Count(self.number("a count")?),
            "number" => {
                let value: f64 = self.number("the number it must read")?;
                let within = if self.word("within") {
                    self.number("the tolerance")?
                } else {
                    0.0
                };
                if !value.is_finite() || !(0.0..=1e12).contains(&within) {
                    return Err("number: use a finite value and a tolerance of 0 or more".into());
                }
                State::Number(value, within)
            }
            "showing" => State::Showing(self.number("a count")?),
            "still" => State::Still(self.number("seconds")?),
            "moving" => State::Moving,
            "box" => {
                let b = [
                    self.number("x")?,
                    self.number("y")?,
                    self.number("the width")?,
                    self.number("the height")?,
                ];
                let within = if self.word("within") {
                    self.number("the tolerance")?
                } else {
                    0.5
                };
                State::Box(b, within)
            }
            "left" | "top" | "width" | "height" => {
                let which = ["left", "top", "width", "height"]
                    .iter()
                    .position(|w| *w == word)
                    .unwrap_or(0);
                let value = self.number("logical px")?;
                let within = if self.word("within") {
                    self.number("the tolerance")?
                } else {
                    0.5
                };
                State::Measure(which, value, within)
            }
            "left-of" => State::LeftOf(self.target()?),
            "above" => {
                let other = self.target()?;
                let gap = if self.word("gap") {
                    self.number("the gap")?
                } else {
                    0.0
                };
                let within = if self.word("within") {
                    self.number("the tolerance")?
                } else {
                    0.5
                };
                State::Above(other, gap, within)
            }
            other => {
                return Err(format!(
                    "{other} is not a state: use shown, absent, value \"…\", focused, ringed, checked, unchecked, expanded, collapsed, selected, unselected, enabled, disabled, inside, clear-of ROLE \"Name\", painted, count N, number N within T, left N, top N, width N, height N, box X Y W H left-of ROLE \"Name\", or above ROLE \"Name\" gap N"
                ));
            }
        })
    }
}

fn size(text: &str) -> Result<[u32; 2], String> {
    let (w, h) = text.split_once('x').ok_or("the output is written WxH")?;
    let n = |s: &str| {
        s.parse::<u32>()
            .ok()
            .filter(|n| (64..=16_384).contains(n))
            .ok_or_else(|| format!("{s} is not an output size (64 to 16384)"))
    };
    Ok([n(w)?, n(h)?])
}

/// Seconds without a change in the program before a wait fails early, unless the case says
/// otherwise (`patience SECONDS`).
pub const DEFAULT_PATIENCE: f64 = 5.0;

/// Whether a path a case names stays inside the run's scratch HOME: relative, without `..`, a
/// leading `/` or any other name of this machine. What `folder`, `data` and `grant` all take, so
/// no case can reach the user's files however it is written.
fn inside_home(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Reads a case from its text; `path` is what its errors and its report name.
pub fn parse(path: &str, source: &str) -> Result<Case, String> {
    let stem = Path::new(path)
        .file_stem()
        .map_or_else(|| "case".to_string(), |s| s.to_string_lossy().into_owned());
    let mut case = Case {
        name: stem,
        path: path.to_string(),
        source_sha256: super::verification::sha256(source.as_bytes()),
        covers: Vec::new(),
        open: Vec::new(),
        tags: Vec::new(),
        size: [1_600, 900],
        scale: 1.0,
        timeout: 5.0,
        patience: DEFAULT_PATIENCE,
        records: Vec::new(),
        karma: Vec::new(),
        steps: Vec::new(),
        folders: Vec::new(),
        data: None,
        scripted_provider: false,
        limit: None,
        clock: Clock::Real,
        grants: Vec::new(),
        library: None,
        kicad: None,
        schema1: None,
        synthetic_campaign: None,
        after: Vec::new(),
        recipient: false,
        offline: false,
        providers: Vec::new(),
    };
    // Expand a bounded workload at parse time, retaining the source line
    // of every action. The driver still accounts and reports every step.
    let mut repeated: Option<(usize, usize, usize)> = None;
    for (i, raw) in source.lines().enumerate() {
        let line = i + 1;
        let at = |e: String| format!("{path}:{line}: {e}");
        let mut r = Reader {
            words: words(raw).map_err(at)?.into(),
        };
        let Some((verb, quoted)) = r.words.pop_front() else {
            continue;
        };
        if quoted {
            return Err(at(format!(
                "a line starts with a step's word, not the text \"{verb}\""
            )));
        }
        match verb.as_str() {
            "repeat" => {
                let count = r.number::<usize>("a repetition count").map_err(at)?;
                r.done().map_err(at)?;
                if repeated.is_some() || !(1..=100).contains(&count) {
                    return Err(at("repeat needs 1 to 100 iterations and cannot nest".into()));
                }
                repeated = Some((line, case.steps.len(), count));
                continue;
            }
            "end-repeat" => {
                r.done().map_err(at)?;
                let Some((_, start, count)) = repeated.take() else {
                    return Err(at("end-repeat needs a repeat".into()));
                };
                let end = case.steps.len();
                if start == end || (end - start) > 16_384usize.saturating_sub(start) / count {
                    return Err(at("repeat needs steps and may expand to at most 16384 steps".into()));
                }
                for _ in 1..count {
                    case.steps.extend_from_within(start..end);
                }
                continue;
            }
            _ => {}
        }
        let head = |case: &Case| {
            if case.steps.is_empty() && repeated.is_none() {
                Ok(())
            } else {
                Err(format!("{verb} belongs before the first step"))
            }
        };
        let step = match verb.as_str() {
            "case" => {
                head(&case).map_err(at)?;
                case.name = r.bare("the case's name").map_err(at)?;
                None
            }
            "covers" => {
                head(&case).map_err(at)?;
                while let Some((id, _)) = r.words.pop_front() {
                    case.covers.push(id);
                }
                None
            }
            "open" => {
                head(&case).map_err(at)?;
                let part = r
                    .text("what the case does not establish")
                    .map_err(at)?;
                case.open.push(part);
                None
            }
            "tags" => {
                head(&case).map_err(at)?;
                while let Some((tag, _)) = r.words.pop_front() {
                    case.tags.push(tag);
                }
                None
            }
            "output" => {
                head(&case).map_err(at)?;
                case.size = r.bare("WxH").and_then(|s| size(&s)).map_err(at)?;
                if r.word("scale") {
                    case.scale = r.number::<f32>("the scale").map_err(at)?;
                    if !(0.5..=4.0).contains(&case.scale) {
                        return Err(at("the scale is between 0.5 and 4".into()));
                    }
                }
                None
            }
            "timeout" => {
                head(&case).map_err(at)?;
                case.timeout = r.number::<f64>("seconds").map_err(at)?.clamp(0.1, 600.0);
                None
            }
            "patience" => {
                head(&case).map_err(at)?;
                case.patience = r.number::<f64>("seconds").map_err(at)?.clamp(0.0, 600.0);
                None
            }
            // Every case goes on after a failed step now; the word stays valid in a head.
            "continue" => {
                head(&case).map_err(at)?;
                None
            }
            "folder" => {
                head(&case).map_err(at)?;
                let folder = r.text("the folder, relative to HOME").map_err(at)?;
                if !inside_home(&folder) {
                    return Err(at(
                        "a folder is a relative path inside HOME, without .. or /".into(),
                    ));
                }
                case.folders.push(folder);
                None
            }
            "provider" if r.word("scripted") => {
                head(&case).map_err(at)?;
                case.scripted_provider = true;
                None
            }
            "provider" => {
                head(&case).map_err(at)?;
                let program = r.text("the program's name, such as \"ngspice\"").map_err(at)?;
                if !is_program_name(&program) {
                    return Err(at(format!(
                        "provider \"{program}\": name a program, without a path"
                    )));
                }
                case.providers.push(program);
                None
            }
            "data" => {
                head(&case).map_err(at)?;
                let folder = r.text("the data folder, relative to HOME").map_err(at)?;
                if !inside_home(&folder) {
                    return Err(at(
                        "a data folder is a relative path inside HOME, without .. or /".into(),
                    ));
                }
                case.data = Some(folder);
                None
            }
            "limit" => {
                head(&case).map_err(at)?;
                let seconds = r.number::<u64>("seconds").map_err(at)?;
                if !(1..=86_400).contains(&seconds) {
                    return Err(at("a case's limit is 1 to 86400 seconds".into()));
                }
                case.limit = Some(seconds);
                None
            }
            "clock" => {
                head(&case).map_err(at)?;
                case.clock = match r.bare("virtual or real").map_err(at)?.as_str() {
                    "virtual" => Clock::Virtual,
                    "real" => Clock::Real,
                    other => {
                        return Err(at(format!(
                            "clock {other}: use clock virtual or clock real"
                        )));
                    }
                };
                None
            }
            "grant" => {
                head(&case).map_err(at)?;
                let mode = match r.bare("read, write, create or unpacked").map_err(at)?.as_str() {
                    "read" => GrantMode::Read,
                    "write" => GrantMode::Write,
                    "create" => GrantMode::Create,
                    "unpacked" => GrantMode::Unpacked,
                    other => {
                        return Err(at(format!(
                            "grant {other}: use grant read, grant write, grant create or grant unpacked"
                        )));
                    }
                };
                let path = r.text("the granted path, relative to HOME").map_err(at)?;
                if !inside_home(&path) {
                    return Err(at(
                        "a grant is a relative path inside HOME, without .. or /".into(),
                    ));
                }
                case.grants.push(TestGrant { mode, path });
                None
            }
            "after" => {
                head(&case).map_err(at)?;
                let producer = r.text("the producing case's name").map_err(at)?;
                if producer.is_empty() || producer == case.name {
                    return Err(at("after names another case, by its name".into()));
                }
                case.after.push(producer);
                None
            }
            "offline" => {
                head(&case).map_err(at)?;
                case.offline = true;
                None
            }
            "recipient" => {
                head(&case).map_err(at)?;
                case.recipient = true;
                None
            }
            "synthetic-campaign"
            | "synthetic-pixels"
            | "synthetic-pixel-process"
            | "synthetic-inventory" => {
                head(&case).map_err(at)?;
                if case.synthetic_campaign.is_some() {
                    return Err(at("a case can request one instrument archive".into()));
                }
                case.synthetic_campaign = Some(match verb.as_str() {
                    "synthetic-inventory" => InstrumentArchive::Inventory,
                    "synthetic-pixels" => InstrumentArchive::Pixels,
                    "synthetic-pixel-process" => InstrumentArchive::PixelsWithProcess,
                    _ => InstrumentArchive::Campaign,
                });
                None
            }
            "schema1" => {
                head(&case).map_err(at)?;
                let file = r.text("the design's file, relative to HOME").map_err(at)?;
                if !inside_home(&file) {
                    return Err(at(
                        "a schema 1 file is a relative path inside HOME, without .. or /".into(),
                    ));
                }
                if case.schema1.replace(file).is_some() {
                    return Err(at("a case places one schema 1 design".into()));
                }
                None
            }
            "kicad" => {
                head(&case).map_err(at)?;
                let folder = r.text("the KiCad project's folder, relative to HOME").map_err(at)?;
                if !inside_home(&folder) {
                    return Err(at(
                        "a KiCad folder is a relative path inside HOME, without .. or /".into(),
                    ));
                }
                if case.kicad.replace(folder).is_some() {
                    return Err(at("a case places one KiCad project".into()));
                }
                None
            }
            "library" => {
                head(&case).map_err(at)?;
                let folder = r.text("the library folder, relative to HOME").map_err(at)?;
                if !inside_home(&folder) {
                    return Err(at(
                        "a library folder is a relative path inside HOME, without .. or /".into(),
                    ));
                }
                if case.library.is_some() {
                    return Err(at("a case places one library".into()));
                }
                let upstream = r.word("upstream");
                case.library = Some((folder, upstream));
                None
            }
            "record" => {
                head(&case).map_err(at)?;
                let kind = r.bare("the Record's kind").map_err(at)?;
                let title = r.text("the Record's title").map_err(at)?;
                let body = match r.words.front() {
                    Some((_, true)) => r.text("the Record's body").map_err(at)?,
                    _ => String::new(),
                };
                let slug = if r.word("slug") {
                    Some(r.text("the Record's slug").map_err(at)?)
                } else {
                    None
                };
                let quantity = if r.word("quantity") {
                    r.number::<f64>("the quantity").map_err(at)?
                } else {
                    0.0
                };
                case.records.push(Fixture {
                    kind,
                    title,
                    body,
                    slug,
                    quantity,
                });
                None
            }
            "rule" => {
                head(&case).map_err(at)?;
                let slug = r.text("the rule's slug").map_err(at)?;
                let name = r.text("the rule's name").map_err(at)?;
                let fields = [
                    r.text("its condition").map_err(at)?,
                    r.text("its threshold").map_err(at)?,
                    r.text("its consequence").map_err(at)?,
                ];
                case.karma.push(KarmaFixture::Rule { slug, name, fields });
                None
            }
            "frequency" => {
                head(&case).map_err(at)?;
                let slug = r.text("the frequency's slug").map_err(at)?;
                let name = r.text("the frequency's name").map_err(at)?;
                let cadence = r.text("its cadence, such as \"1 day\"").map_err(at)?;
                case.karma.push(KarmaFixture::Frequency {
                    slug,
                    name,
                    cadence,
                });
                None
            }
            "front" => Some(Step::Front(r.target().map_err(at)?)),
            "click" => Some(Step::Click(r.target().map_err(at)?, false)),
            "right-click" => Some(Step::Click(r.target().map_err(at)?, true)),
            "hover" => Some(Step::Hover(r.target().map_err(at)?)),
            "drag" | "right-drag" => {
                let right = verb == "right-drag";
                let target = r.target().map_err(at)?;
                let from = if r.word("from") {
                    Some([r.number("x").map_err(at)?, r.number("y").map_err(at)?])
                } else {
                    None
                };
                let mut path = Vec::new();
                while r.word("to") {
                    path.push([r.number("x").map_err(at)?, r.number("y").map_err(at)?]);
                }
                if path.is_empty() {
                    return Err(at("drag: give at least one point, to X Y".into()));
                }
                if r.word("over") {
                    let seconds = r.sample_seconds().map_err(at)?;
                    if !from
                        .iter()
                        .chain(&path)
                        .flatten()
                        .all(|v: &f32| v.is_finite())
                    {
                        return Err(at("drag: use finite coordinates".into()));
                    }
                    Some(Step::TimedDrag(target, from, path, right, seconds))
                } else {
                    Some(Step::Drag(target, from, path, right))
                }
            }
            "wheel" => {
                let target = r.target().map_err(at)?;
                let point = if r.word("at") {
                    Some([r.number("x").map_err(at)?, r.number("y").map_err(at)?])
                } else {
                    None
                };
                let steps: f32 = r.number("the wheel's steps").map_err(at)?;
                if !steps.is_finite() || steps.abs() > 1_000.0 {
                    return Err(at("wheel: between -1000 and 1000 steps".into()));
                }
                Some(Step::Wheel(target, point, steps))
            }
            "key" => Some(Step::Key(
                r.bare("a key, such as Tab or Ctrl+Z").map_err(at)?,
            )),
            "press" | "release" => Some(Step::Hold(
                r.bare("a key, such as Space or k").map_err(at)?,
                verb == "press",
            )),
            "type" => Some(Step::Type(r.text("the text to type").map_err(at)?)),
            "choose" => Some(Step::Choose(
                r.target().map_err(at)?,
                r.text("the choice").map_err(at)?,
            )),
            "expect" => {
                let target = r.target().map_err(at)?;
                Some(Step::Expect(target, r.state().map_err(at)?))
            }
            "wait" => {
                let what = r.bare("for, gone, rest or committed").map_err(at)?;
                match what.as_str() {
                    "for" => {
                        let target = r.target().map_err(at)?;
                        Some(Step::Expect(target, r.state().map_err(at)?))
                    }
                    "gone" => Some(Step::Gone(r.target().map_err(at)?)),
                    "rest" => Some(Step::Rest),
                    "committed" => {
                        let name = r.text("the name of the counter or status that commits")
                            .map_err(at)?;
                        let expected = if r.words.is_empty() {
                            None
                        } else if let State::Number(value, within) = r.state().map_err(at)? {
                            Some((value, within))
                        } else {
                            return Err(at("wait committed takes an optional number and tolerance".into()));
                        };
                        Some(Step::Committed(name, expected))
                    }
                    other => {
                        return Err(at(format!(
                            "wait {other}: use wait for, wait gone, wait rest or wait committed"
                        )));
                    }
                }
            }
            "advance" => {
                let seconds = r.number::<f64>("seconds").map_err(at)?;
                if !(seconds.is_finite() && (0.0..=86_400.0).contains(&seconds)) {
                    return Err(at(
                        "advance: move the virtual clock by 0 to 86400 seconds".into()
                    ));
                }
                Some(Step::Advance(seconds))
            }
            "interrupt" => {
                let point = r
                    .text("the writer's point, such as \"before-replacement\"")
                    .map_err(at)?;
                if !INTERRUPTIONS.contains(&point.as_str()) {
                    return Err(at(format!(
                        "interrupt \"{point}\": use {}",
                        INTERRUPTIONS.join(", ")
                    )));
                }
                Some(Step::Interrupt(point))
            }
            "relaunch" => Some(Step::Relaunch),
            "background" if r.word("room") => Some(Step::BackgroundRoom),
            "observe" if r.word("room") => {
                let count = r.number("edge count since reset").map_err(at)?;
                if !matches!(count, 0 | 60 | 120) {
                    return Err(at("observe room takes 0, 60 or 120 changes per lamp".into()));
                }
                Some(Step::ObserveRoom(count, r.word("paused")))
            }
            "compare" if r.word("room") => Some(Step::CompareRoom),
            "compare" if r.word("edits") => Some(Step::CompareEdits),
            "compare" if r.word("boards") => Some(Step::CompareBoards { warm: false }),
            "revoke" => {
                let place = r.text("the place, relative to HOME").map_err(at)?;
                if !inside_home(&place) {
                    return Err(at(
                        "revoke names a relative path inside HOME, without .. or /".into(),
                    ));
                }
                Some(Step::Revoke(place))
            }
            "alter" => {
                let file = r.text("the file, relative to HOME").map_err(at)?;
                if !inside_home(&file) {
                    return Err(at(
                        "alter names a relative path inside HOME, without .. or /".into(),
                    ));
                }
                Some(Step::Alter(file))
            }
            "rewrite" => {
                let file = r.text("the file, relative to HOME").map_err(at)?;
                if !inside_home(&file) {
                    return Err(at(
                        "rewrite names a relative path inside HOME, without .. or /".into(),
                    ));
                }
                if !r.word("replace") {
                    return Err(at("rewrite \"file\" needs replace \"old\" with \"new\"".into()));
                }
                let old = r.text("the text to replace").map_err(at)?;
                if !r.word("with") {
                    return Err(at("rewrite … replace \"old\" needs with \"new\"".into()));
                }
                let new = r.text("the text it becomes").map_err(at)?;
                Some(Step::Rewrite(file, old, new))
            }
            "archive" => {
                let file = r.text("the archive, relative to HOME").map_err(at)?;
                if !inside_home(&file) {
                    return Err(at(
                        "archive names a relative path inside HOME, without .. or /".into(),
                    ));
                }
                if r.word("omits") {
                    let path = r.text("the excluded member").map_err(at)?;
                    if !inside_home(&path) {
                        return Err(at("archive omits needs a project-relative member".into()));
                    }
                    Some(Step::ArchiveOmits(file, path))
                } else {
                let member = if r.word("holds") {
                    let member = r.text("the member's path in the archive").map_err(at)?;
                    if !r.word("value") {
                        return Err(at("archive … holds \"member\" needs value \"…\"".into()));
                    }
                    Some((member, r.text("the member's text").map_err(at)?))
                } else {
                    None
                };
                Some(Step::Archive(file, member))
                }
            }
            "detach" => {
                let place = r.text("the place, relative to HOME").map_err(at)?;
                if !inside_home(&place) {
                    return Err(at(
                        "detach names a relative path inside HOME, without .. or /".into(),
                    ));
                }
                Some(Step::Detach(place))
            }
            "digest" => {
                let file = r.text("the file, relative to HOME").map_err(at)?;
                if !inside_home(&file) {
                    return Err(at(
                        "a digest names a relative path inside HOME, without .. or /".into(),
                    ));
                }
                Some(Step::Digest(file))
            }
            "sleep" => Some(Step::Sleep(
                r.number::<f64>("seconds").map_err(at)?.clamp(0.0, 600.0),
            )),
            "sample" if r.word("frames") => {
                let count = r.number::<usize>("a frame count").map_err(at)?;
                if !(1..=10_000).contains(&count) {
                    return Err(at("sample frames: use 1 to 10000 frames".into()));
                }
                Some(Step::SampleFrames(count))
            }
            "sample" => Some(Step::Sample(r.sample_seconds().map_err(at)?)),
            "idle" => Some(Step::Idle(r.sample_seconds().map_err(at)?)),
            "settle" => Some(Step::Settle(if r.words.is_empty() {
                3.0
            } else {
                r.number::<f64>("seconds").map_err(at)?.clamp(0.1, 120.0)
            })),
            "place" => Some(Step::Place(
                r.text("the store's name of a kind").map_err(at)?,
            )),
            "emit" => {
                let name = r.text("the event's name").map_err(at)?;
                let payload = if r.word("item") {
                    Payload::Item(r.text("the item's title").map_err(at)?)
                } else if r.word("text") {
                    Payload::Text(r.text("the text").map_err(at)?)
                } else if r.word("number") {
                    Payload::Number(r.number("the number").map_err(at)?)
                } else {
                    Payload::None
                };
                Some(Step::Emit(name, payload))
            }
            "retitle" => Some(Step::Retitle(
                r.text("the Record's title").map_err(at)?,
                r.text("its new title").map_err(at)?,
            )),
            "create" => {
                let title = r.text("the Record's title").map_err(at)?;
                let body = match r.words.front() {
                    Some((_, true)) => r.text("the Record's body").map_err(at)?,
                    _ => String::new(),
                };
                let quantity = if r.word("quantity") {
                    Some(r.number::<f64>("the quantity").map_err(at)?)
                } else {
                    None
                };
                Some(Step::Create(title, body, quantity))
            }
            "command" => Some(Step::Command(
                r.text("the command's path, such as \"/edit/toggle\"")
                    .map_err(at)?,
            )),
            "drop" => Some(Step::Drop(
                r.text("the data's type, such as \"text/uri-list\"")
                    .map_err(at)?,
                r.text("the data").map_err(at)?,
            )),
            "usable" => {
                if r.word("all") {
                    Some(Step::Usable(None))
                } else {
                    Some(Step::Usable(Some([
                        r.number("x").map_err(at)?,
                        r.number("y").map_err(at)?,
                        r.number("the width").map_err(at)?,
                        r.number("the height").map_err(at)?,
                    ])))
                }
            }
            "edit" => match r.bare("on or off").map_err(at)?.as_str() {
                "on" => Some(Step::Edit(true)),
                "off" => Some(Step::Edit(false)),
                other => return Err(at(format!("edit {other}: use edit on or edit off"))),
            },
            "camera" => {
                let centre = [r.number("x").map_err(at)?, r.number("y").map_err(at)?];
                let zoom = if r.word("zoom") {
                    r.number::<f64>("the zoom").map_err(at)?
                } else {
                    1.0
                };
                if !(zoom > 0.0 && zoom.is_finite()) {
                    return Err(at("the zoom is above 0".into()));
                }
                Some(Step::Camera(centre, zoom))
            }
            "snapshot" => {
                let name = r.text("the picture's name").map_err(at)?;
                if name.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                {
                    return Err(at("a picture's name is letters, digits, - and _".into()));
                }
                Some(Step::Snapshot(name))
            }
            "tree" => Some(Step::Tree),
            "resources" => Some(Step::Resources),
            "cost" => Some(Step::Cost(r.text("the phase's name").map_err(at)?)),
            "workload" => {
                let begins = match r.bare("begin or end").map_err(at)?.as_str() {
                    "begin" => true,
                    "end" => false,
                    other => return Err(at(format!("workload {other}: write workload begin or workload end"))),
                };
                Some(Step::Workload(r.text("the Ailuros workload's identifier").map_err(at)?, begins))
            }
            "stress" => {
                let name = r.text("the store's name of a kind").map_err(at)?;
                let (mut budget, mut limit) = (20.0, 8_192);
                loop {
                    if r.word("budget") {
                        budget = r
                            .number::<f64>("milliseconds")
                            .map_err(at)?
                            .clamp(1.0, 1_000.0);
                    } else if r.word("limit") {
                        limit = r.number::<usize>("a count").map_err(at)?.clamp(1, 32_768);
                    } else {
                        break;
                    }
                }
                Some(Step::Stress(name, budget, limit))
            }
            "components" => Some(Step::Components),
            other => return Err(at(format!("{other} is not a step"))),
        };
        r.done().map_err(at)?;
        if let Some(step) = step {
            case.steps.push(Line {
                line,
                text: raw.trim().to_string(),
                step,
            });
        }
    }
    if let Some((line, _, _)) = repeated {
        return Err(format!("{path}:{line}: repeat needs an end-repeat"));
    }
    let mut active = std::collections::BTreeMap::new();
    for line in &case.steps {
        if let Step::Workload(id, begins) = &line.step {
            if !super::ailuros_project::workload::WORKLOADS.contains(&id.as_str()) {
                return Err(format!("{path}:{}: unknown workload {id}", line.line));
            }
            if *begins {
                if let Some(at) = active.insert(id, line.line) {
                    return Err(format!("{path}:{}: workload {id} already began at {at}", line.line));
                }
            } else if active.remove(id).is_none() {
                return Err(format!("{path}:{}: workload {id} needs a begin", line.line));
            }
        }
    }
    if let Some((id, at)) = active.first_key_value() {
        return Err(format!("{path}:{at}: workload {id} needs an end"));
    }
    if case.steps.is_empty() {
        return Err(format!("{path}: the case has no steps"));
    }
    if !case.scripted_provider
        && let Some((number, address)) = case.steps.iter().find_map(|line| {
            let Step::Type(text) = &line.step else {
                return None;
            };
            ["{provider}", "{ollama}"]
                .into_iter()
                .find(|&address| text.contains(address))
                .map(|address| (line.line, address))
        })
    {
        return Err(format!(
            "{path}:{number}: {address} needs provider scripted in the case's head"
        ));
    }
    if case.offline && (!case.recipient || case.scripted_provider || !case.providers.is_empty()) {
        return Err(format!("{path}: offline requires a clean recipient without providers"));
    }
    // One case is one process: a `relaunch` after the program has been driven would check a
    // reopen in the very process that saved, which proves nothing about a relaunch.
    if let Some(late) = case
        .steps
        .iter()
        .skip_while(|l| l.step == Step::Relaunch)
        .find(|l| l.step == Step::Relaunch)
    {
        return Err(format!(
            "{path}:{}: relaunch comes before every other step: one case is one process, so a \
             reopen after the program has been driven belongs to a case of its own that \
             shares this one's data folder",
            late.line
        ));
    }
    Ok(case)
}

/// Reads a case file.
pub fn read(path: &Path) -> Result<Case, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&path.to_string_lossy(), &source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_data_folder_stays_inside_home() {
        let case = parse("a.case", "data \"studies/argon\"\nkey Tab\n").expect("the case reads");
        assert_eq!(case.data.as_deref(), Some("studies/argon"));
        assert!(parse("b.case", "data \"../elsewhere\"\nkey Tab\n").is_err());
        assert!(parse("c.case", "data \"/abs\"\nkey Tab\n").is_err());
        assert!(parse("d.case", "key Tab\ndata \"late\"\n").is_err());
    }

    #[test]
    fn a_case_reads_its_head_and_its_steps() {
        let case = parse(
            "cases/sample.case",
            "# A sample.\ncase sample\ncovers one two\noutput 360x640 scale 1.25\nrecord plain \"A \\\"quoted\\\" title\"\n\nclick button \"Add a condition\"\nwait for combo \"Condition\" #2 in \"Protein Castle\" value \"Kind\"\nexpect group \"Edit panel\" above group \"Controls\" gap 8 within 0.1\nkey Shift+Tab\nemit \"edit-query\" item \"Relation Castle\"\nwait gone button \"Kind\"\n",
        )
        .expect("the case reads");
        assert_eq!(
            (case.name.as_str(), case.size, case.scale),
            ("sample", [360, 640], 1.25)
        );
        assert_eq!(case.covers, ["one", "two"]);
        assert!(case.open.is_empty());
        let later = parse("d.case", "case d\nafter \"a\"\nafter \"b\"\nkey Tab\n").expect("after");
        assert_eq!(later.after, ["a", "b"]);
        assert!(parse("d.case", "case d\nafter \"d\"\nkey Tab\n").is_err(), "not itself");
        assert!(parse("d.case", "after a\nkey Tab\n").is_err(), "a quoted name");
        assert!(parse("d.case", "key Tab\nafter \"a\"\n").is_err(), "in the head");
        let placed = parse("l.case", "case l\nlibrary \"parts-r2\" upstream\nkey Tab\n")
            .expect("library");
        assert_eq!(placed.library, Some(("parts-r2".to_owned(), true)));
        let plain = parse("l.case", "case l\nlibrary \"parts\"\nkey Tab\n").expect("library");
        assert_eq!(plain.library, Some(("parts".to_owned(), false)));
        let outside = parse("l.case", "case l\nlibrary \"../parts\"\nkey Tab\n");
        assert!(outside.is_err(), "inside HOME");
        assert!(parse("l.case", "case l\nlibrary parts\nkey Tab\n").is_err(), "quoted");
        let marked = parse("c.case", "cost \"timed minute\"\n").expect("a cost mark");
        assert_eq!(marked.steps[0].step, Step::Cost("timed minute".into()));
        assert!(parse("c.case", "cost\n").is_err());
        let partial = parse(
            "p.case",
            "covers one\nopen \"the reopen\"\nopen \"the bench\"\nkey Tab\n",
        )
        .expect("a partial journey reads");
        assert_eq!(partial.open, ["the reopen", "the bench"]);
        assert!(parse("p.case", "open the-reopen\nkey Tab\n").is_err());
        assert!(parse("p.case", "key Tab\nopen \"late\"\n").is_err());
        assert_eq!(
            case.records,
            [Fixture {
                kind: "plain".into(),
                title: "A \"quoted\" title".into(),
                body: String::new(),
                slug: None,
                quantity: 0.0
            }]
        );
        let button = |name: &str| Target {
            role: Some(Role::Button),
            name: name.into(),
            nth: None,
            within: None,
        };
        assert_eq!(
            case.steps[0].step,
            Step::Click(button("Add a condition"), false)
        );
        assert_eq!(case.steps[0].line, 7);
        assert_eq!(
            case.steps[1].step,
            Step::Expect(
                Target {
                    role: Some(Role::ComboBox),
                    name: "Condition".into(),
                    nth: Some(2),
                    within: Some("Protein Castle".into())
                },
                State::Value("Kind".into())
            )
        );
        let group = |name: &str| Target {
            role: Some(Role::Group),
            name: name.into(),
            nth: None,
            within: None,
        };
        assert_eq!(
            case.steps[2].step,
            Step::Expect(
                group("Edit panel"),
                State::Above(group("Controls"), 8.0, 0.1)
            )
        );
        assert_eq!(case.steps[3].step, Step::Key("Shift+Tab".into()));
        assert_eq!(
            case.steps[4].step,
            Step::Emit("edit-query".into(), Payload::Item("Relation Castle".into()))
        );
        assert_eq!(case.steps[5].step, Step::Gone(button("Kind")));
        let renamed = parse(
            "r.case",
            "retitle \"Lifecycle cedar\" \"Lifecycle cedar updated\"\n",
        )
        .expect("a retitle");
        assert_eq!(
            renamed.steps[0].step,
            Step::Retitle("Lifecycle cedar".into(), "Lifecycle cedar updated".into())
        );
        let measured = parse(
            "m.case",
            "expect group \"Edit panel\" width 420 within 0.1\n",
        )
        .expect("a measure");
        assert_eq!(
            measured.steps[0].step,
            Step::Expect(group("Edit panel"), State::Measure(2, 420.0, 0.1))
        );
        let moved = parse(
            "o.case",
            "wait for label \"Assistant request status\" in \"Fiotes\" other \"\"\n",
        )
        .expect("another text");
        assert_eq!(
            moved.steps[0].step,
            Step::Expect(
                Target {
                    role: Some(Role::Label),
                    name: "Assistant request status".into(),
                    nth: None,
                    within: Some("Fiotes".into())
                },
                State::Other(String::new())
            )
        );
        let dragged = parse(
            "d.case",
            "drag group \"Drawing surface\" from 68 80 to 128 130 to 568 100\n",
        )
        .expect("a drag");
        assert_eq!(
            dragged.steps[0].step,
            Step::Drag(
                group("Drawing surface"),
                Some([68.0, 80.0]),
                vec![[128.0, 130.0], [568.0, 100.0]],
                false
            )
        );
        let right = parse("d.case", "right-drag group \"Physics 2\" to 10 -20\n").expect("a drag");
        assert_eq!(
            right.steps[0].step,
            Step::Drag(group("Physics 2"), None, vec![[10.0, -20.0]], true)
        );
        let measured = parse("d.case",
            "sample 60\nright-drag group \"Card\" from 4 5 to 90 5 to 15 5 over 10\nsample frames 120\n",
        ).unwrap();
        assert_eq!(measured.steps[0].step, Step::Sample(60.));
        assert_eq!(
            measured.steps[1].step,
            Step::TimedDrag(
                group("Card"),
                Some([4., 5.]),
                vec![[90., 5.], [15., 5.]],
                true,
                10.
            )
        );
        assert_eq!(measured.steps[2].step, Step::SampleFrames(120));
        let idle = parse("d.case", "idle 3\n").unwrap();
        assert_eq!(idle.steps[0].step, Step::Idle(3.));
        for invalid in [
            "sample frames 0",
            "sample NaN",
            "sample 601",
            "idle 0",
            "drag group \"Card\" to 2 3 over 0",
            "drag group \"Card\" to 1 inf over 2",
        ] {
            assert!(parse("d.case", invalid).is_err(), "{invalid}");
        }
        assert!(
            parse("d.case", "drag group \"Drawing surface\"\n").is_err(),
            "a drag goes somewhere"
        );
        let wheeled = parse(
            "w.case",
            "wheel group \"Edit panel\" 12\nwheel group \"Edit panel\" at 410 600 -3\n",
        )
        .expect("a wheel");
        assert_eq!(
            wheeled.steps[0].step,
            Step::Wheel(group("Edit panel"), None, 12.0)
        );
        assert_eq!(
            wheeled.steps[1].step,
            Step::Wheel(group("Edit panel"), Some([410.0, 600.0]), -3.0)
        );
        let room = parse(
            "s.case",
            "record plain \"Room\" slug \"room\" quantity 3\nkey Tab\n",
        )
        .expect("a slug and a quantity");
        assert_eq!(
            room.records,
            [Fixture {
                kind: "plain".into(),
                title: "Room".into(),
                body: String::new(),
                slug: Some("room".into()),
                quantity: 3.0
            }]
        );
        let karma = parse("k.case", "rule \"tidy\" \"Tidy\" \"@room\" \">0\" \"@room = -1\"\nfrequency \"daily\" \"Daily\" \"1 day\"\nkey Tab\n").expect("a rule and a frequency");
        assert_eq!(
            karma.karma,
            [
                KarmaFixture::Rule {
                    slug: "tidy".into(),
                    name: "Tidy".into(),
                    fields: ["@room".into(), ">0".into(), "@room = -1".into()]
                },
                KarmaFixture::Frequency {
                    slug: "daily".into(),
                    name: "Daily".into(),
                    cadence: "1 day".into()
                }
            ]
        );
    }

    #[test]
    fn a_wrong_line_is_named_with_its_file_and_line() {
        let e = parse("x.case", "click button \"A\"\nsqueeze button \"B\"\n")
            .expect_err("an unknown step");
        assert!(e.starts_with("x.case:2: squeeze is not a step"), "{e}");
        let held = parse("x.case", "press k\nrelease k\n").expect("a held key");
        assert_eq!(held.steps[0].step, Step::Hold("k".into(), true));
        assert_eq!(held.steps[1].step, Step::Hold("k".into(), false));
        let e = parse("x.case", "click knob \"A\"\n").expect_err("an unknown role");
        assert!(e.starts_with("x.case:1: knob is not a role"), "{e}");
        let e = parse("x.case", "click button \"A\nkey Tab\n").expect_err("an open text");
        assert!(e.contains("not closed"), "{e}");
        let e = parse("x.case", "click button \"A\"\noutput 10x10\n")
            .expect_err("the head after a step");
        assert!(e.contains("before the first step"), "{e}");
        assert!(
            parse("x.case", "# nothing\n").is_err(),
            "a case without steps"
        );
    }

    #[test]
    fn a_case_names_its_separately_installed_providers_and_types_their_digest() {
        let case = parse(
            "p.case",
            "case tools\nprovider \"ngspice\"\nprovider \"iverilog\"\nclick field \"Reference digest\"\ndigest \"tools/ngspice\"\n",
        )
        .expect("the case reads");
        assert_eq!(case.providers, ["ngspice", "iverilog"]);
        assert_eq!(
            case.steps[1].step,
            Step::Digest(format!("{PROVIDERS}/ngspice"))
        );
        for bad in ["/usr/bin/ngspice", "../ngspice", ".hidden", "a b"] {
            let e = parse("b.case", &format!("provider \"{bad}\"\nkey Tab\n"))
                .expect_err("not a program name");
            assert!(e.contains("name a program, without a path"), "{bad}: {e}");
        }
        assert!(parse("d.case", "digest \"/etc/passwd\"\n").is_err());
        assert!(parse("d.case", "digest \"../x\"\n").is_err());
        // `revoke` names a place inside HOME, never a path of the machine.
        let revoked = parse("r.case", "revoke \"ailuros-blank-site\"\n").expect("a revoke");
        assert_eq!(revoked.steps[0].step, Step::Revoke("ailuros-blank-site".into()));
        assert!(parse("r.case", "revoke \"/etc\"\n").is_err());
        assert!(parse("r.case", "revoke \"../x\"\n").is_err());
        // Visible focus is its own state: the keyboard is there and its ring is drawn.
        let ringed = parse("f.case", "expect button \"Inspector\" ringed\n").expect("ringed");
        assert!(
            matches!(&ringed.steps[0].step, Step::Expect(_, State::Ringed)),
            "{:?}",
            ringed.steps[0].step
        );
        // `archive` reads one archive, and may name one member's text.
        let read = parse("z.case", "archive \"site/Head.ailuros\"\n").expect("an archive");
        assert_eq!(read.steps[0].step, Step::Archive("site/Head.ailuros".into(), None));
        let held = parse(
            "z.case",
            "archive \"site/Head.ailuros\" holds \"bench/contacts.csv\" value \"*A2*\"\n",
        )
        .expect("an archive member");
        assert_eq!(
            held.steps[0].step,
            Step::Archive(
                "site/Head.ailuros".into(),
                Some(("bench/contacts.csv".into(), "*A2*".into()))
            )
        );
        assert!(parse("z.case", "archive \"a\" holds \"b\"\n").is_err());
        assert!(parse("z.case", "archive \"a\" omits \"../b\"\n").is_err());
        assert!(parse("z.case", "archive \"/etc/x\"\n").is_err());
        // `alter` and `detach` name places inside HOME too.
        let altered = parse("a.case", "alter \"site/Head.ailuros\"\n").expect("an alter");
        assert_eq!(altered.steps[0].step, Step::Alter("site/Head.ailuros".into()));
        let repeat = parse("keys.case", "repeat 25\nkey Tab\nkey Enter\nend-repeat").unwrap();
        assert_eq!(repeat.steps.len(), 50);
        assert_eq!(repeat.steps[48].line, 2);
        assert_eq!(repeat.steps[49], repeat.steps[1]);
        for invalid in [
            "repeat 0\nkey Tab\nend-repeat", "repeat 2\nend-repeat",
            "repeat 2\nrepeat 2\nkey Tab\nend-repeat\nend-repeat",
            "key Tab\nend-repeat", "repeat 2\nkey Tab",
        ] {
            assert!(parse("keys.case", invalid).is_err(), "{invalid}");
        }

        // An Ailuros workload's two boundaries, and nothing else after `workload`.
        let bounded = parse("w.case", "workload begin \"ailuros.room\"\nworkload end \"ailuros.room\"\n")
            .expect("a workload");
        assert_eq!(bounded.steps[0].step, Step::Workload("ailuros.room".into(), true));
        assert_eq!(bounded.steps[1].step, Step::Workload("ailuros.room".into(), false));
        assert!(parse("w.case", "workload pause \"ailuros.room\"\n").is_err());
        for invalid in [
            "workload begin \"ailuros.room\"",
            "workload end \"ailuros.room\"",
            "workload begin \"ailuros.room\"\nworkload end \"ailuros.study\"",
            "workload begin \"unknown\"\nworkload end \"unknown\"",
            "repeat 2\nworkload begin \"ailuros.room\"\nend-repeat\nworkload end \"ailuros.room\"",
        ] {
            assert!(parse("w.case", invalid).is_err(), "{invalid}");
        }
        let rewritten = parse("r.case", "rewrite \"f\" replace \"a\" with \"b\"\n").expect("a rewrite");
        assert_eq!(rewritten.steps[0].step, Step::Rewrite("f".into(), "a".into(), "b".into()));
        let detached = parse("d.case", "detach \"other\"\n").expect("a detach");
        assert_eq!(detached.steps[0].step, Step::Detach("other".into()));
        for bad in ["alter \"/etc/passwd\"\n", "alter \"../x\"\n", "detach \"/mnt\"\n"] {
            assert!(parse("x.case", bad).is_err(), "{bad}");
        }
        // A provider is a head line: it comes before the steps.
        assert!(parse("l.case", "key Tab\nprovider \"ngspice\"\n").is_err());
    }

    #[test]
    fn a_journey_reads_its_clock_its_grants_and_its_clean_installation() {
        let case = parse(
            "j.case",
            "case ailuros_commodity\nclock virtual\nrecipient\ngrant read \"handoff/Head.ailuros\"\ngrant create \"out/Next.ailuros\"\nrelaunch\nadvance 60\nwait committed \"Edge count\"\ninterrupt \"before-replacement\"\nexpect label \"Edge count\" number 30720\nexpect label \"Meter reading\" number 2.5 within 0.001\n",
        )
        .expect("the case reads");
        assert_eq!((case.clock, case.recipient), (Clock::Virtual, true));
        assert_eq!(
            case.grants,
            [
                TestGrant {
                    mode: GrantMode::Read,
                    path: "handoff/Head.ailuros".into()
                },
                TestGrant {
                    mode: GrantMode::Create,
                    path: "out/Next.ailuros".into()
                }
            ]
        );
        let steps: Vec<&Step> = case.steps.iter().map(|l| &l.step).collect();
        let label = |name: &str| Target {
            role: Some(Role::Label),
            name: name.into(),
            nth: None,
            within: None,
        };
        assert_eq!(steps[0], &Step::Relaunch);
        assert_eq!(steps[1], &Step::Advance(60.0));
        assert_eq!(steps[2], &Step::Committed("Edge count".into(), None));
        let meter = parse("meter.case", r#"wait committed "Meter reading" number 2.5 within 0.001"#)
            .expect("a committed target");
        assert_eq!(meter.steps[0].step, Step::Committed("Meter reading".into(), Some((2.5, 0.001))));
        assert!(parse("bad.case", r#"wait committed "Meter reading" number 1 within -1"#).is_err());
        assert_eq!(steps[3], &Step::Interrupt("before-replacement".into()));
        assert_eq!(
            steps[4],
            &Step::Expect(label("Edge count"), State::Number(30_720.0, 0.0))
        );
        assert_eq!(
            steps[5],
            &Step::Expect(label("Meter reading"), State::Number(2.5, 0.001))
        );
        // A relaunch after the program was driven would reopen in the process that saved.
        let e = parse("late.case", "relaunch\nkey Tab\nrelaunch\n").expect_err("a late relaunch");
        assert!(
            e.starts_with("late.case:3: relaunch comes before every other step"),
            "{e}"
        );
        // A real clock is the default, and a case is no recipient unless it says so.
        let plain = parse("p.case", "key Tab\n").expect("a case");
        assert_eq!((plain.clock, plain.recipient), (Clock::Real, false));
        assert!(plain.grants.is_empty());
        assert_eq!(
            parse("r.case", "clock real\nkey Tab\n")
                .expect("real")
                .clock,
            Clock::Real
        );
    }

    #[test]
    fn a_journey_refuses_a_grant_outside_home_and_an_unnamed_interruption() {
        for invalid in [
            "grant read \"../elsewhere/Head.ailuros\"\nkey Tab\n",
            "grant read \"/abs/Head.ailuros\"\nkey Tab\n",
            "grant read \"\"\nkey Tab\n",
            "grant peek \"Head.ailuros\"\nkey Tab\n",
            "grant read Head.ailuros\nkey Tab\n",
            "key Tab\ngrant read \"Head.ailuros\"\n",
            "clock fast\nkey Tab\n",
            "key Tab\nclock virtual\n",
            "key Tab\nrecipient\n",
            "interrupt \"halfway\"\n",
            "interrupt before-replacement\n",
            "advance -1\n",
            "advance 86401\n",
            "advance soon\n",
            "wait landed \"Edge count\"\n",
            "wait committed Edge\n",
            "expect label \"Edge count\" number\n",
            "expect label \"Edge count\" number inf\n",
        ] {
            assert!(parse("x.case", invalid).is_err(), "{invalid}");
        }
        // Each of the writer's four points is named, and only those.
        for point in INTERRUPTIONS {
            let case = parse("i.case", &format!("interrupt \"{point}\"\n")).expect("a point");
            assert_eq!(case.steps[0].step, Step::Interrupt(point.into()));
        }
        let e = parse("x.case", "interrupt \"later\"\n").expect_err("an unnamed point");
        assert!(
            e.contains("after-staging") && e.contains("after-replacement"),
            "{e}"
        );
    }

    #[test]
    fn a_case_sets_how_long_a_wait_may_see_nothing_change() {
        let plain = parse("x.case", "key Tab\n").expect("a case");
        assert_eq!(plain.patience, DEFAULT_PATIENCE);
        let patient = parse("x.case", "timeout 60\npatience 20\nkey Tab\n").expect("a case");
        assert_eq!((patient.timeout, patient.patience), (60.0, 20.0));
        let never = parse("x.case", "patience 0\nkey Tab\n").expect("a case");
        assert_eq!(never.patience, 0.0);
        let e = parse("x.case", "key Tab\npatience 3\n").expect_err("the head after a step");
        assert!(e.contains("before the first step"), "{e}");
    }

    #[test]
    fn a_case_asks_for_its_scripted_provider_and_a_longer_limit() {
        let plain = parse("x.case", "type \"{home}\"\n").expect("a case");
        assert!(!plain.scripted_provider && plain.limit.is_none());
        let long = parse(
            "x.case",
            "provider scripted\nlimit 1200\ntype \"{provider}\"\n",
        )
        .expect("a case with its provider");
        assert!(long.scripted_provider);
        assert_eq!(long.limit, Some(1200));
        let e = parse("x.case", "key Tab\ntype \"{provider}\"\n").expect_err("no provider");
        assert!(
            e.starts_with("x.case:2: {provider} needs provider scripted"),
            "{e}"
        );
        assert!(parse("x.case", "type \"{ollama}\"\n").is_err());
        assert!(parse("x.case", "provider real\nkey Tab\n").is_err());
        assert!(parse("x.case", "limit 0\nkey Tab\n").is_err());
        assert!(parse("x.case", "key Tab\nprovider scripted\n").is_err());
    }
}
