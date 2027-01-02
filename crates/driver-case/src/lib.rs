use std::fmt;
use std::path::Path;

use lince_content::rows::Role;

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub role: Option<Role>,
    pub name: String,
    pub nth: Option<usize>,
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

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Shown,
    Absent,
    Value(String),
    Other(String),
    Remember(String),
    Same(String),
    Focused,
    Ringed,
    Checked(bool),
    Expanded(bool),
    Selected(bool),
    Enabled(bool),
    Box([f32; 4], f32),
    Measure(usize, f32, f32),
    Above(Target, f32, f32),
    LeftOf(Target),
    ClearOf(Target),
    Inside,
    Painted,
    Number(f64, f64),
    Count(usize),
    Showing(usize),
    Still(f64),
    Moving,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Payload {
    None,
    Item(String),
    Text(String),
    Number(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Click(Target, bool),
    Hover(Target),
    Drag(Target, Option<[f32; 2]>, Vec<[f32; 2]>, bool),
    TimedDrag(Target, Option<[f32; 2]>, Vec<[f32; 2]>, bool, f64),
    Wheel(Target, Option<[f32; 2]>, f32),
    Key(String),
    Hold(String, bool),
    Type(String),
    Choose(Target, String),
    Expect(Target, State),
    Gone(Target),
    Rest,
    Settle(f64),
    Sleep(f64),
    Sample(f64),
    SampleFrames(usize),
    Idle(f64),
    Place(String),
    Front(Target),
    Emit(String, Payload),
    Retitle(String, String),
    Create(String, String, Option<f64>),
    Command(String),
    Drop(String, String),
    Usable(Option<[f32; 4]>),
    Edit(bool),
    Camera([f64; 2], f64),
    Check2d,
    Check3d,
    Snapshot(String),
    Tree,
    Resources,
    Cost(String),
    Workload(String, bool),
    Stress(String, f64, usize),
    StressGrid(String, u16, u16),
    StressInstances(usize),
    Components,
    Advance(f64),
    Committed(String, Option<(f64, f64)>),
    Digest(String),
    Revoke(String),
    Alter(String),
    Rewrite(String, String, String),
    Detach(String),
    Archive(String, Option<(String, String)>),
    ArchiveOmits(String, String),
    Interrupt(String),
    BackgroundRoom,
    CompareRoom,
    ObserveRoom(u64, bool),
    CompareEdits,
    CompareBoards { warm: bool },
    Relaunch,
}

pub const INTERRUPTIONS: [&str; 4] = [
    "after-staging",
    "after-verification",
    "before-replacement",
    "after-replacement",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Clock {
    #[default]
    Real,
    Virtual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantMode {
    Read,
    Write,
    Create,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestGrant {
    pub mode: GrantMode,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    pub kind: String,
    pub title: String,
    pub body: String,
    pub slug: Option<String>,
    pub quantity: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum KarmaFixture {
    Rule {
        slug: String,
        name: String,
        fields: [String; 3],
    },
    Frequency {
        slug: String,
        name: String,
        cadence: String,
    },
}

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

#[derive(Clone, Debug, PartialEq)]
pub struct Case {
    pub name: String,
    pub path: String,
    pub source_sha256: String,
    pub covers: Vec<String>,
    pub open: Vec<String>,
    pub tags: Vec<String>,
    pub size: [u32; 2],
    pub scale: f32,
    pub timeout: f64,
    pub patience: f64,
    pub records: Vec<Fixture>,
    pub karma: Vec<KarmaFixture>,
    pub steps: Vec<Line>,
    pub folders: Vec<String>,
    pub data: Option<String>,
    pub scripted_provider: bool,
    pub fiote_workspace: bool,
    pub limit: Option<u64>,
    pub clock: Clock,
    pub grants: Vec<TestGrant>,
    pub library: Option<(String, bool)>,
    pub kicad: Option<String>,
    pub schema1: Option<String>,
    pub synthetic_campaign: Option<InstrumentArchive>,
    pub after: Vec<String>,
    pub recipient: bool,
    pub offline: bool,
    pub providers: Vec<String>,
}

impl Case {
    pub fn input_grants(&self) -> impl Iterator<Item = &TestGrant> {
        self.grants.iter().filter(|g| matches!(g.mode, GrantMode::Read | GrantMode::Write))
    }
}

pub const PROVIDERS: &str = "tools";

pub fn is_program_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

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

pub const DEFAULT_PATIENCE: f64 = 5.0;

fn inside_home(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

pub fn parse(path: &str, source: &str) -> Result<Case, String> {
    let stem = Path::new(path)
        .file_stem()
        .map_or_else(|| "case".to_string(), |s| s.to_string_lossy().into_owned());
    let mut case = Case {
        name: stem,
        path: path.to_string(),
        source_sha256: lince_ailuros_project::session::sha256_hex(source.as_bytes()),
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
        fiote_workspace: false,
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
            "fiote" if r.word("workspace") => {
                head(&case).map_err(at)?;
                case.fiote_workspace = true;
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
            "check-2d" => Some(Step::Check2d),
            "check-3d" => Some(Step::Check3d),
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
            "stress" if r.word("instances") => {
                let count = r.number::<usize>("instance count").map_err(at)?;
                if !(1..=4096).contains(&count) {
                    return Err(at("A stress scene needs 1 to 4096 instances".into()));
                }
                Some(Step::StressInstances(count))
            }
            "stress" if r.word("grid") => {
                let name = r.text("the store's name of a kind").map_err(at)?;
                let cols = r.number::<u16>("columns").map_err(at)?;
                let rows = r.number::<u16>("rows").map_err(at)?;
                if !(1..=512).contains(&(u32::from(cols) * u32::from(rows))) {
                    return Err(at("A stress grid needs 1 to 512 components".into()));
                }
                Some(Step::StressGrid(name, cols, rows))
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
            if !WORKLOADS.contains(&id.as_str()) {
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

pub fn read(path: &Path) -> Result<Case, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&path.to_string_lossy(), &source)
}

pub const WORKLOADS: [&str; 7] = [
    "ailuros.workspace-interaction",
    "ailuros.meter-response",
    "ailuros.open-and-edit",
    "ailuros.board-and-assembly",
    "ailuros.study",
    "ailuros.stop",
    "ailuros.room",
];
