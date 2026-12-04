//! The import of the previous interface's saved workspaces, once, on the product's first start.
//!
//! The previous interface (its `src/native/workspace*`, removed in commit `d3edac64`) kept
//! everything it restored in one JSON document. Its writer saved a stream of snapshots, `interface.snapshots/<20 digits>.json`
//! beside `interface.json` (the digits a time in µs; the newest that reads is the state), and its
//! loader read `interface.json` itself only when there was no snapshot. The document has no
//! version field. Its shape, as far as this import reads it:
//!
//! ```text
//! {
//!   "active": 1,                                  // the workspace shown (not carried)
//!   "workspaces": [{ "id": 1, "name": "Home", "center": [x, y], "zoom": 0.0001–3,
//!                    "desktop": { "mode": "free"|"tiled"|"row"|"column"|"grid"|"scrolling-columns",
//!                                 "items": [{ "id": [16 bytes], "free": { "origin": [x, y], "size": [w, h] }, "floating": bool }],
//!                                 "minimized": [[16 bytes]], "maximized": [[16 bytes]], … },
//!                    "topology": {…}, "colors": {…} }],
//!   "deleted_workspaces": { "<id>": <Unix seconds> },   // the trash
//!   "sands":   [{ "kind": "Square"|"Text"|…, "texts": [{ "area": { "editable", "offset", "size", "overflow" }, "text" }],
//!                 "todo": { "protein", "show_ids", "draft" }, …frame }],
//!   "records": [{ "uid", …frame }],              // free Record cards (unreachable since September)
//!   "areas":   [{ "workspace", "placement", "area": { "id", "name", "center", "size", "shape", "reach", … } }],
//!   "proteins" | "karma_castles" | "simulations" | "frequency_castles" | "transfer_castles" | "recorders"
//!   | "documents" | "source_views" | "demeters" | "media" | "drawings" | "extension_sands" | "editors"
//!   | "explorers" | "calendars" | "maps" | "kanbans" | "instincts" | "imports": [{ …state, …frame }],
//!   "assertions" | "shaders": [{ "frame": { …frame }, … }],
//!   "theme", "controls", "layouts", "workspace_focus", "physical_workspaces", "shader_editors",
//!   "shader_settings", "terrain_effects", "canvas_id", "canvas_state", "hidden_records", …
//! }
//! frame: "workspace": id, "position": [x, y] (the box's centre, y down), "size": [w, h],
//!        "placement": { "order": i32, "pinned": { "anchor": [fx, fy], "scale" } | null,
//!                       "group": [16 bytes] | null, "layout": { "id": [16 bytes], … } | null,
//!                       "spatial": { "world_pinned", … }, "follow_slope", … }
//! ```
//!
//! [`first_start`] runs when the product starts on a data directory whose new scene has no
//! workspace and that holds such a document: it reads the document (never writes, moves or
//! deletes it), makes the equivalent operations ([`plan`]), applies them to the scene, records
//! under [`DONE`] that it ran, writes the list of what was not carried to [`LIST_FILE`] beside the
//! scene, and gives the operations and one notice back. What has no counterpart is left out and
//! counted by kind and reason, never guessed; a document that does not read imports nothing.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lince_content::vocab::Immunity;
use lince_presentation_models::queries::ProteinDraft;
use lince_sands::sand::{self, TextArea, TextOverflow};
use lince_scene::{
    Area, Arrangement, Cameras, Content, FlatCamera, Group, HeightSpec, MAX_SIZE, NewPlacement,
    NewWorkspace, Pid, Pin, Placement, PlacementFlags, Scene, SceneOp, Text, Tile, TileColumn,
    TileMode, Value, WidthSpec, Workspace, WorkspaceValue, WorldPos, ZAt,
};
use lince_workspace::areas as ui;
use nucleus::property_rule::{Property, PropertyRule};
use serde_json::{Value as Json, json};

/// The global setting that says the import ran: what it did, in a sentence.
pub const DONE: &str = "import.previous-interface";
/// The list of what was not carried over, in the data directory beside the scene.
pub const LIST_FILE: &str = "previous-interface-import.txt";

const OLD_FILE: &str = "interface.json";
const OLD_SNAPSHOTS: &str = "interface.snapshots";
/// The largest document read, the newest snapshots tried, and the directory entries looked at.
const MAX_FILE_BYTES: u64 = 64 << 20;
const MAX_SNAPSHOTS_TRIED: usize = 8;
const MAX_ENTRIES: usize = 100_000;
const MAX_WORKSPACES: usize = 256;
const MAX_NAME_CHARS: usize = 80;
/// The most items imported, the longest text carried into one setting, and all of them together
/// (the import is one journal batch).
const MAX_ITEMS: usize = 8_192;
const MAX_TEXT_BYTES: usize = 256 << 10;
const TEXT_BUDGET: usize = 16 << 20;
/// The farthest a position may be from the origin, in units.
const MAX_COORD: f64 = 1.0e12;

/// What the import counted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub workspaces: usize,
    pub items: usize,
    /// (kind, reason) → how many were not carried over.
    skipped: BTreeMap<(String, String), usize>,
    /// (kind, what) → how many were carried over without it.
    left_out: BTreeMap<(String, String), usize>,
}

impl Report {
    fn skip(&mut self, kind: &str, why: &str) {
        *self
            .skipped
            .entry((kind.to_owned(), why.to_owned()))
            .or_default() += 1;
    }

    fn left(&mut self, kind: &str, what: &str) {
        *self
            .left_out
            .entry((kind.to_owned(), what.to_owned()))
            .or_default() += 1;
    }

    /// How many items (and workspaces) were not carried over.
    pub fn skipped(&self) -> usize {
        self.skipped.values().sum()
    }

    /// How many of `kind` were not carried over, whatever the reason.
    #[cfg(test)]
    pub fn skipped_of(&self, kind: &str) -> usize {
        self.skipped
            .iter()
            .filter(|((k, _), _)| k == kind)
            .map(|(_, n)| n)
            .sum()
    }

    /// The one line the user is shown.
    pub fn notice(&self) -> String {
        let plural =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let mut line = format!(
            "Imported {} and {} from the previous interface",
            plural(self.workspaces, "workspace", "workspaces"),
            plural(self.items, "item", "items")
        );
        match self.skipped() {
            0 => {}
            1 => line.push_str("; 1 item was not carried over"),
            k => line.push_str(&format!("; {k} items were not carried over")),
        }
        if self.skipped() > 0 || !self.left_out.is_empty() {
            line.push_str(&format!(
                ". The list is in {LIST_FILE}, in Lince's data directory"
            ));
        }
        line.push('.');
        line
    }

    /// The full list, as the text of [`LIST_FILE`].
    pub fn list(&self, source: &Path) -> String {
        let mut out = format!(
            "Import of the previous interface's workspaces\nRead from: {}\n(that file was only read; it is still where it was)\n\n{}\n",
            source.display(),
            self.notice()
        );
        if !self.skipped.is_empty() {
            out.push_str("\nNot carried over:\n");
            for ((kind, why), n) in &self.skipped {
                out.push_str(&format!("  {n} × {kind}: {why}\n"));
            }
        }
        if !self.left_out.is_empty() {
            out.push_str("\nCarried over without:\n");
            for ((kind, what), n) in &self.left_out {
                out.push_str(&format!("  {n} × {kind}: {what}\n"));
            }
        }
        out.push_str(NEVER);
        out
    }
}

/// What no import carries, said once at the end of the list.
const NEVER: &str = "\nNever carried over: which workspace was shown (the first one opens), a tiled workspace's scroll and focus, its 3D view, its background colours, the theme, the controls' settings, the shortcuts, per-item appearance, an item's elevation and rotation in 3D, and physical workspaces.\n";

/// What [`first_start`] gives the window: the operations it applied, to be saved as the journal's
/// first batch, and the line to show.
#[derive(Debug)]
pub struct Imported {
    pub ops: Vec<SceneOp>,
    pub notice: Arc<str>,
}

/// The import, when `scene` has no workspace, never saw an import, and `data_dir` holds the
/// previous interface's document: `None` otherwise. The document is only read. On a document
/// that does not read the scene stays without a workspace (the caller makes "Workspace 1") and
/// the notice says so.
pub fn first_start(data_dir: &Path, scene: &mut Scene) -> Option<Imported> {
    if !scene.workspaces.is_empty() || scene.settings.contains_key(&(Pid::NIL, Text::from(DONE))) {
        return None;
    }
    let candidates = sources(data_dir)?;
    let mut failure: Option<String> = None;
    let mut read = None;
    for path in &candidates {
        match read_bounded(path).and_then(|bytes| plan(&bytes)) {
            Ok(planned) => {
                read = Some((planned, path));
                break;
            }
            Err(why) => {
                if failure.is_none() {
                    failure = Some(why);
                }
            }
        }
    }
    let mut ops = Vec::new();
    let (state, notice) = match read {
        Some((planned, path)) => {
            let report = apply(scene, planned, &mut ops);
            if report.workspaces == 0 {
                ("nothing: no workspace of the document could be made".to_owned(), "The previous interface's workspaces could not be imported: none of them could be made. Lince starts with a new workspace.".to_owned())
            } else {
                if let Err(e) = std::fs::write(data_dir.join(LIST_FILE), report.list(path)) {
                    eprintln!("lince: the import's list could not be written: {e}");
                }
                (
                    format!(
                        "imported {} workspaces and {} items; {} not carried over",
                        report.workspaces,
                        report.items,
                        report.skipped()
                    ),
                    report.notice(),
                )
            }
        }
        None => {
            let why = failure.unwrap_or_else(|| "it could not be read".to_owned());
            (
                format!("nothing: {why}"),
                format!(
                    "The previous interface's workspaces could not be imported: {why}. Lince starts with a new workspace."
                ),
            )
        }
    };
    let done = SceneOp::Setting {
        pid: Pid::NIL,
        key: Text::from(DONE),
        value: Some(Value::Text(Text::from(state.as_str()))),
    };
    if scene.apply(&done).is_ok() {
        ops.push(done);
    }
    Some(Imported {
        ops,
        notice: Arc::from(notice),
    })
}

/// The previous interface's saved states in `data_dir`, the one its loader would open first: its
/// snapshots, newest first, else `interface.json`; `None` when there is neither.
fn sources(data_dir: &Path) -> Option<Vec<PathBuf>> {
    let dir = data_dir.join(OLD_SNAPSHOTS);
    let mut snapshots: Vec<PathBuf> = Vec::new();
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir())
        && let Ok(entries) = std::fs::read_dir(&dir)
    {
        for entry in entries.flatten().take(MAX_ENTRIES) {
            let name = entry.file_name();
            let dated = name
                .to_str()
                .and_then(|n| n.strip_suffix(".json"))
                .is_some_and(|d| d.len() == 20 && d.bytes().all(|b| b.is_ascii_digit()));
            if dated && entry.file_type().is_ok_and(|t| t.is_file()) {
                snapshots.push(entry.path());
            }
        }
    }
    if !snapshots.is_empty() {
        snapshots.sort();
        snapshots.reverse();
        snapshots.truncate(MAX_SNAPSHOTS_TRIED);
        return Some(snapshots);
    }
    let file = data_dir.join(OLD_FILE);
    file.is_file().then(|| vec![file])
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("it could not be opened ({e})"))?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("it could not be read ({e})"))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("it is larger than 64 MiB".to_owned());
    }
    Ok(bytes)
}

/// One workspace to make, with what goes into it.
#[derive(Debug)]
struct PlannedWorkspace {
    workspace: Workspace,
    /// When it went to the trash, Unix ms.
    trashed: Option<i64>,
    groups: Vec<Pid>,
    /// Bottom to top.
    items: Vec<(&'static str, NewPlacement)>,
    /// Its tiling, set once its items are there (its columns name them).
    arrangement: Option<Arrangement>,
}

/// The operations a document asks for, not yet applied.
#[derive(Debug)]
pub struct Plan {
    workspaces: Vec<PlannedWorkspace>,
    report: Report,
}

/// Applies `planned` to `scene`, keeping in `ops` each operation the scene took; one it refuses
/// is counted as not carried over. Workspaces first: an item never outlives its workspace.
fn apply(scene: &mut Scene, planned: Plan, ops: &mut Vec<SceneOp>) -> Report {
    let mut report = planned.report;
    for w in planned.workspaces {
        let pid = w.workspace.pid;
        let add = SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: w.workspace,
            settings: Vec::new(),
        }));
        if let Err(e) = scene.apply(&add) {
            report.skip("Workspace", &format!("the new scene refused it ({e})"));
            for (name, _) in &w.items {
                report.skip(name, "its workspace was not imported");
            }
            continue;
        }
        ops.push(add);
        report.workspaces += 1;
        if let Some(at) = w.trashed {
            let op = SceneOp::Setting {
                pid,
                key: Text::from(crate::workspace::TRASHED),
                value: Some(Value::Int(at)),
            };
            if scene.apply(&op).is_ok() {
                ops.push(op);
            }
        }
        for group in w.groups {
            let op = SceneOp::AddGroup {
                group: Box::new(Group {
                    pid: group,
                    parent: None,
                    name: None,
                    orientation: None,
                }),
                settings: Vec::new(),
            };
            if scene.apply(&op).is_ok() {
                ops.push(op);
            }
        }
        for (name, mut new) in w.items {
            if new
                .placement
                .group
                .is_some_and(|g| !scene.groups.contains_key(&g))
            {
                new.placement.group = None;
            }
            let op = SceneOp::AddPlacement(Box::new(new));
            match scene.apply(&op) {
                Ok(_) => {
                    ops.push(op);
                    report.items += 1;
                }
                Err(e) => report.skip(name, &format!("the new scene refused it ({e})")),
            }
        }
        if let Some(mut arrangement) = w.arrangement {
            for column in &mut arrangement.columns {
                for tile in &mut column.tiles {
                    tile.members.retain(|m| scene.placements.contains_key(m));
                }
                column.tiles.retain(|t| !t.members.is_empty());
            }
            arrangement.columns.retain(|c| !c.tiles.is_empty());
            let op = SceneOp::SetWorkspace {
                pid,
                value: WorkspaceValue::Arrangement(Box::new(arrangement)),
            };
            match scene.apply(&op) {
                Ok(_) => ops.push(op),
                Err(e) => report.left(
                    "Workspace",
                    &format!("its tiling arrangement (the new scene refused it: {e})"),
                ),
            }
        }
    }
    report
}

/// `N` finite numbers.
fn numbers<const N: usize>(v: Option<&Json>) -> Option<[f64; N]> {
    let list = v?.as_array().filter(|l| l.len() == N)?;
    let mut out = [0.0; N];
    for (slot, value) in out.iter_mut().zip(list) {
        *slot = value.as_f64().filter(|x| x.is_finite())?;
    }
    Some(out)
}

/// A 16-byte identity, saved as a list of numbers.
fn id16(v: Option<&Json>) -> Option<[u8; 16]> {
    let list = v?.as_array().filter(|l| l.len() == 16)?;
    let mut out = [0u8; 16];
    for (slot, value) in out.iter_mut().zip(list) {
        *slot = u8::try_from(value.as_u64()?).ok()?;
    }
    Some(out)
}

fn flag(v: Option<&Json>) -> bool {
    v.and_then(Json::as_bool).unwrap_or(false)
}

/// Where an item was, as every saved item says it.
#[derive(Clone, Copy, Debug)]
struct Frame {
    workspace: u64,
    centre: [f64; 2],
    size: [f32; 2],
    order: i32,
    /// The fraction of the screen its centre sat at, and its scale; `Some(None)`: a pin that
    /// does not read.
    pin: Option<Option<([f64; 2], f64)>>,
    group: Option<[u8; 16]>,
    layout: Option<[u8; 16]>,
    world_pinned: bool,
    follow_slope: bool,
}

fn frame_at(
    workspace: Option<&Json>,
    position: Option<&Json>,
    size: Option<&Json>,
    placement: Option<&Json>,
) -> Result<Frame, &'static str> {
    let workspace = workspace
        .and_then(Json::as_u64)
        .ok_or("its workspace does not read")?;
    let centre = numbers::<2>(position)
        .filter(|c| c.iter().all(|x| x.abs() <= MAX_COORD))
        .ok_or("its position does not read or is out of range")?;
    let size = numbers::<2>(size)
        .map(|s| [s[0] as f32, s[1] as f32])
        .filter(|s| {
            s.iter()
                .all(|x| x.is_finite() && *x > 0.0 && *x <= MAX_SIZE)
        })
        .ok_or("its size does not read or is out of range")?;
    let p = placement.filter(|p| p.is_object());
    let get = |key: &str| p.and_then(|p| p.get(key)).filter(|v| !v.is_null());
    let pin = get("pinned").map(|pinned| {
        match (
            numbers::<2>(pinned.get("anchor")),
            pinned
                .get("scale")
                .and_then(Json::as_f64)
                .filter(|s| s.is_finite()),
        ) {
            (Some(anchor), Some(scale)) => Some((anchor, scale)),
            _ => None,
        }
    });
    Ok(Frame {
        workspace,
        centre,
        size,
        order: get("order").and_then(Json::as_i64).map_or(0, |o| {
            o.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        }),
        pin,
        group: id16(get("group")),
        layout: id16(get("layout").and_then(|l| l.get("id"))),
        world_pinned: flag(get("spatial").and_then(|s| s.get("world_pinned"))),
        follow_slope: flag(get("follow_slope")),
    })
}

/// The frame of an item that keeps it beside its state.
fn frame(v: &Json) -> Result<Frame, &'static str> {
    frame_at(
        v.get("workspace"),
        v.get("position"),
        v.get("size"),
        v.get("placement"),
    )
}

/// The new pin of an item whose centre sat at fraction `anchor` of the screen at `scale`: the
/// same fraction as the new anchor (kept inside the screen), with the offset that puts the box's
/// centre, not its anchor point, there.
fn pin_of(anchor: [f64; 2], scale: f64, size: [f32; 2]) -> Option<Pin> {
    let a = [
        anchor[0].clamp(0.0, 1.0) as f32,
        anchor[1].clamp(0.0, 1.0) as f32,
    ];
    let scale = scale as f32;
    let pin = Pin {
        anchor: a,
        offset: [
            (a[0] - 0.5) * size[0] * scale,
            (a[1] - 0.5) * size[1] * scale,
        ],
        scale,
    };
    pin.is_valid().then_some(pin)
}

/// The new kind that stands for a Sand of the previous store, or why there is none.
fn sand_kind(old: &str) -> Result<&'static str, &'static str> {
    Ok(match old {
        "Square" | "Kamalie" => crate::sands::SQUARE,
        "Text" => crate::sands::TEXT,
        "EditableText" => crate::sands::EDITABLE,
        "Operation" => crate::files::OPERATION,
        "WorkTimer" => crate::life::TIME_CASTLE,
        "AccessControl" => crate::sync::ACCESS.kind,
        "Visibility" => crate::spaces::components::VISIBILITY,
        "Trust" => crate::trust::CASTLE,
        "HandCamera" => crate::media::hand::KIND,
        "Video" => crate::media::VIDEO_ENTRY.kind,
        "Sync" => crate::sync::SYNC.kind,
        "Freedoom" => crate::spaces::components::FREEDOOM,
        "Terminal" => crate::terminal::KIND,
        "Configuration" => crate::spaces::components::CONFIGURATION,
        "Organ" => crate::sync::ORGAN.kind,
        "Todo" => "todo",
        "Ontology" => crate::boards::ONTOLOGY,
        "Overview" => return Err("the overview is a command of the interface, not an item"),
        _ => return Err("a kind this import does not know"),
    })
}

/// A saved list of the previous document: its key, what its items were called, where each keeps
/// its frame (`Some`: under that key), and the new kind that stands for them or why none does.
struct List {
    key: &'static str,
    name: &'static str,
    frame: Option<&'static str>,
    kind: Result<&'static str, &'static str>,
}

const fn list(
    key: &'static str,
    name: &'static str,
    kind: Result<&'static str, &'static str>,
) -> List {
    List {
        key,
        name,
        frame: None,
        kind,
    }
}

/// The Castles' lists (the Sands, the media Sands and the Areas are read apart).
const LISTS: &[List] = &[
    list("proteins", "Protein Castle", Ok(crate::records::PROTEIN)),
    list("karma_castles", "Karma Castle", Ok(crate::life::KARMA)),
    list(
        "simulations",
        "Simulation Castle",
        Ok(crate::spaces::components::SIMULATION),
    ),
    list(
        "frequency_castles",
        "Frequency Castle",
        Ok(crate::life::FREQUENCY),
    ),
    list(
        "transfer_castles",
        "Transfer Castle",
        Ok(crate::sync::TRANSFERS.kind),
    ),
    list(
        "recorders",
        "Recorder Castle",
        Ok(crate::media::RECORDER_ENTRY.kind),
    ),
    list(
        "documents",
        "Document Viewer Castle",
        Ok(crate::files::DOCUMENT),
    ),
    list("demeters", "Demeter Castle", Ok(crate::demeter::KIND)),
    list(
        "drawings",
        "Drawing",
        Ok(crate::spaces::components::DRAWING),
    ),
    list(
        "extension_sands",
        "Extension Editor",
        Ok(crate::records::EXTENSIONS),
    ),
    list("editors", "IDE Castle", Ok(crate::ide::KIND)),
    list(
        "explorers",
        "File Explorer Castle",
        Ok(crate::files::EXPLORER),
    ),
    list("calendars", "Calendar", Ok(crate::boards::CALENDAR)),
    list("maps", "Map Castle", Ok(crate::spaces::components::MAP)),
    list("kanbans", "Kanban", Ok("kanban")),
    list("instincts", "Instinct", Ok(crate::instinct::READER)),
    List {
        key: "assertions",
        name: "Assertion Castle",
        frame: Some("frame"),
        kind: Ok(crate::boards::ASSERTIONS),
    },
    List {
        key: "shaders",
        name: "Shader Castle",
        frame: Some("frame"),
        kind: Ok(crate::spaces::components::SHADER),
    },
    list(
        "source_views",
        "Source view",
        Err(
            "a source view is opened from a reference in the interface: open it again from its Record",
        ),
    ),
    list(
        "imports",
        "Imported 3D model",
        Err("its file stays with the previous interface: drop the model on the canvas again"),
    ),
    list(
        "shader_editors",
        "WGSL extension editor",
        Err("an effect's editor is opened from its Record in the interface"),
    ),
    list(
        "terrain_effects",
        "Topology effect",
        Err("the 3D terrain of a workspace is not imported"),
    ),
    list(
        "records",
        "Record card",
        Err(
            "a free Record card has no kind in the interface: Records are shown by an Area or a Castle",
        ),
    ),
];

/// The name the store gives `kind`: the item's title.
fn title_of(kind: &str) -> &'static str {
    crate::store::KINDS
        .iter()
        .find(|e| e.kind == kind)
        .map_or("Item", |e| e.name)
}

/// A workspace of the document while its items are gathered.
struct Gathered {
    pid: Pid,
    /// Whether its layout was a tiled one.
    tiled: bool,
    /// By layout identity: the free box (top-left corner, size) and whether it floated.
    free: HashMap<[u8; 16], ([f64; 2], [f64; 2], bool)>,
    minimised: BTreeSet<[u8; 16]>,
    maximised: BTreeSet<[u8; 16]>,
    groups: BTreeMap<[u8; 16], Pid>,
    /// (saved order, new placement, what it was called).
    items: Vec<(i32, &'static str, NewPlacement)>,
    /// The new placement of each layout identity.
    by_layout: HashMap<[u8; 16], Pid>,
    /// Its tiled layout: the mode, the gap, and the columns of scrolling columns (each a width and
    /// its items' layout identities, top to bottom).
    tiling: Option<(TileMode, f32, Vec<(WidthSpec, Vec<[u8; 16]>)>)>,
}

struct Builder {
    report: Report,
    by_id: HashMap<u64, usize>,
    workspaces: Vec<(Workspace, Option<i64>, Gathered)>,
    count: usize,
    budget: usize,
}

impl Builder {
    /// Whether `text` is carried: it and the import stay within their sizes.
    fn fits(&mut self, text: &str) -> bool {
        if text.len() > MAX_TEXT_BYTES || text.len() > self.budget || text.contains('\0') {
            return false;
        }
        self.budget -= text.len();
        true
    }

    /// `text` as a setting's value, while it and the import stay within their sizes.
    fn text(&mut self, text: &str) -> Option<Value> {
        self.fits(text).then(|| Value::Text(Text::from(text)))
    }

    /// Plans one item: `content` in the box of `f`, with `settings` over its kind's starting ones.
    fn place(
        &mut self,
        name: &'static str,
        f: Frame,
        content: Content,
        title: &str,
        area: Option<(ui::Spec, bool)>,
        settings: Vec<(Text, Value)>,
    ) {
        let Some(&index) = self.by_id.get(&f.workspace) else {
            self.report
                .skip(name, "its workspace is not in the document");
            return;
        };
        if self.count >= MAX_ITEMS {
            self.report
                .skip(name, "more than 8,192 items: the rest is left out");
            return;
        }
        self.count += 1;
        let ws = &mut self.workspaces[index].2;
        let (mut centre, mut size) = (f.centre, f.size);
        let mut flags = PlacementFlags::default()
            .with(PlacementFlags::WORLD_PINNED, f.world_pinned)
            .with(PlacementFlags::FOLLOW_SLOPE, f.follow_slope);
        if let Some(id) = f.layout {
            let maximised = ws.maximised.contains(&id);
            if let Some((origin, free, floating)) = ws.free.get(&id).copied() {
                let free_size = [free[0] as f32, free[1] as f32];
                let free_centre = [origin[0] + free[0] * 0.5, origin[1] + free[1] * 0.5];
                if (ws.tiled || maximised)
                    && free_size
                        .iter()
                        .all(|x| x.is_finite() && *x > 0.0 && *x <= MAX_SIZE)
                    && free_centre.iter().all(|x| x.abs() <= MAX_COORD)
                {
                    centre = free_centre;
                    size = free_size;
                }
                flags = flags.with(PlacementFlags::FLOATING, floating);
            }
            flags = flags
                .with(PlacementFlags::MINIMISED, ws.minimised.contains(&id))
                .with(PlacementFlags::MAXIMISED, maximised);
        }
        let pid = Pid::generate();
        if let Some(id) = f.layout {
            ws.by_layout.entry(id).or_insert(pid);
        }
        let mut placement = Placement::new(
            pid,
            ws.pid,
            content,
            WorldPos::from_units([centre[0], centre[1], 0.0]),
            size,
        );
        placement.summary.title = Text::from(title);
        placement.flags = flags;
        if let Some(pinned) = f.pin {
            placement.pin = pinned.and_then(|(anchor, scale)| pin_of(anchor, scale, size));
            if placement.pin.is_none() {
                self.report
                    .left(name, "its pin to the screen (it did not read)");
            }
        }
        placement.group = f
            .group
            .map(|g| *ws.groups.entry(g).or_insert_with(Pid::generate));
        let area = area.map(|(spec, right_edge_outside)| Area {
            right_edge_outside,
            ..crate::areas::record_of(pid, &spec, size)
        });
        ws.items.push((
            f.order,
            name,
            NewPlacement {
                placement,
                at: ZAt::Top,
                area,
                settings,
            },
        ));
    }

    /// An item of native `kind`: its kind's starting settings, `carried` over them.
    fn native(
        &mut self,
        name: &'static str,
        kind: &'static str,
        f: Frame,
        carried: Vec<(Text, Value)>,
    ) {
        self.native_titled(name, kind, f, title_of(kind), carried);
    }

    /// [`Builder::native`] for an item with a title of its own.
    fn native_titled(
        &mut self,
        name: &'static str,
        kind: &'static str,
        f: Frame,
        title: &str,
        carried: Vec<(Text, Value)>,
    ) {
        let mut settings = crate::store::starting_settings(kind);
        for (key, value) in carried {
            match settings.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value,
                None => settings.push((key, value)),
            }
        }
        self.place(
            name,
            f,
            Content::Native {
                kind: Text::from(kind),
            },
            title,
            None,
            settings,
        );
    }

    /// A Sand's text areas as the new Sands save them.
    fn text_areas(&mut self, name: &'static str, v: &Json) -> Option<(Text, Value)> {
        let texts = v.get("texts")?.as_array().filter(|t| !t.is_empty())?;
        let areas: Vec<TextArea> = texts
            .iter()
            .take(sand::MAX_AREAS)
            .filter_map(|t| {
                let area = t.get("area")?;
                let (offset, size) = (
                    numbers::<2>(area.get("offset"))?,
                    numbers::<2>(area.get("size"))?,
                );
                let text = t
                    .get("text")?
                    .as_str()
                    .filter(|s| s.len() <= MAX_TEXT_BYTES)?;
                let a = TextArea {
                    editable: flag(area.get("editable")),
                    rect: Some([
                        offset[0] as f32,
                        offset[1] as f32,
                        size[0] as f32,
                        size[1] as f32,
                    ]),
                    wrap: true,
                    overflow: if area.get("overflow").and_then(Json::as_str) == Some("Grow") {
                        TextOverflow::Grow
                    } else {
                        TextOverflow::Scroll
                    },
                    text_size: None,
                    text: Arc::from(text),
                };
                a.valid().then_some(a)
            })
            .collect();
        if areas.len() < texts.len() {
            self.report.left(name, "a text area that did not read");
        }
        if areas.is_empty() {
            return None;
        }
        let value = self.text(&sand::areas_json(&areas));
        if value.is_none() {
            self.report
                .left(name, "its text (larger than the import carries)");
        }
        Some((Text::from(crate::sands::key::AREAS), value?))
    }

    /// The Sands of the previous store.
    fn sands(&mut self, root: &serde_json::Map<String, Json>) {
        let Some(Json::Array(sands)) = root.get("sands") else {
            return;
        };
        for v in sands {
            let old = v.get("kind").and_then(Json::as_str).unwrap_or("");
            let name = sand_name(old);
            let kind = match sand_kind(old) {
                Ok(kind) => kind,
                Err(why) => {
                    self.report.skip(name, why);
                    continue;
                }
            };
            let f = match frame(v) {
                Ok(f) => f,
                Err(why) => {
                    self.report.skip(name, why);
                    continue;
                }
            };
            let mut carried = Vec::new();
            match old {
                "Square" | "Kamalie" | "Text" | "EditableText" => {
                    carried.extend(self.text_areas(name, v));
                    if v.get("properties")
                        .and_then(Json::as_object)
                        .is_some_and(|p| !p.is_empty())
                    {
                        self.report
                            .left(name, "its name, event and other properties");
                    }
                }
                "Todo" => {
                    if let Some(todo) = v.get("todo").filter(|t| t.is_object()) {
                        if let Some(protein) = todo
                            .get("protein")
                            .and_then(Json::as_str)
                            .and_then(|p| self.text(p))
                        {
                            carried.push((
                                Text::from(crate::component_settings::key::TODO_PROTEIN),
                                protein,
                            ));
                        }
                        if flag(todo.get("show_ids")) {
                            carried.push((
                                Text::from(crate::component_settings::key::TODO_SHOW_IDS),
                                Value::Bool(true),
                            ));
                        }
                        if let Some(draft) = todo
                            .get("draft")
                            .and_then(Json::as_str)
                            .filter(|d| !d.is_empty())
                            .and_then(|d| self.text(d))
                        {
                            carried.push((
                                Text::from(crate::component_settings::key::TODO_NEW_TASK),
                                draft,
                            ));
                        }
                    }
                }
                _ => self
                    .report
                    .left(name, "its saved state (it opens as a new one)"),
            }
            self.native(name, kind, f, carried);
        }
    }

    /// The Castles' lists.
    fn castles(&mut self, root: &serde_json::Map<String, Json>) {
        for l in LISTS {
            let Some(Json::Array(items)) = root.get(l.key) else {
                continue;
            };
            for v in items {
                let kind = match l.kind {
                    Ok(kind) => kind,
                    Err(why) => {
                        self.report.skip(l.name, why);
                        continue;
                    }
                };
                let f = match l.frame.map_or(Some(v), |key| v.get(key)).map(frame) {
                    Some(Ok(f)) => f,
                    Some(Err(why)) => {
                        self.report.skip(l.name, why);
                        continue;
                    }
                    None => {
                        self.report.skip(l.name, "its frame does not read");
                        continue;
                    }
                };
                let mut carried = Vec::new();
                if l.key == "proteins" {
                    let draft = v.get("draft");
                    let part = |key: &str| {
                        draft
                            .and_then(|d| d.get(key))
                            .and_then(Json::as_str)
                            .map(str::to_owned)
                    };
                    let query = draft
                        .and_then(|d| d.get("query"))
                        .filter(|q| q.is_object())
                        .map(Json::to_string);
                    for (key, text) in [
                        (crate::records::PROTEIN_NAME, part("name")),
                        (crate::records::PROTEIN_SLUG, part("slug")),
                        (crate::records::PROTEIN_QUERY, query),
                    ] {
                        match text.as_deref().map(|t| self.text(t)) {
                            Some(Some(value)) => carried.push((Text::from(key), value)),
                            Some(None) => self.report.left(
                                l.name,
                                "a part of its draft (larger than the import carries)",
                            ),
                            None => {}
                        }
                    }
                } else {
                    carried = self.castle_state(root, l, v);
                }
                self.native(l.name, kind, f, carried);
            }
        }
    }

    /// `text` as a setting's value up to `max` bytes (more than one setting usually carries),
    /// while the import stays within its size.
    fn big_text(&mut self, text: &str, max: usize) -> Option<Value> {
        if text.len() > max || text.len() > self.budget || text.contains('\0') {
            return None;
        }
        self.budget -= text.len();
        Some(Value::Text(Text::from(text)))
    }

    /// What a Castle of list `l` saved, as the settings its new component saves the same thing under;
    /// what has no such setting is listed.
    fn castle_state(
        &mut self,
        root: &serde_json::Map<String, Json>,
        l: &List,
        v: &Json,
    ) -> Vec<(Text, Value)> {
        let name = l.name;
        let mut carried: Vec<(Text, Value)> = Vec::new();
        let set = |v: Option<&Json>| {
            v.is_some_and(|x| {
                !x.is_null()
                    && x != &Json::Bool(false)
                    && x.as_str() != Some("")
                    && x.as_array().is_none_or(|a| !a.is_empty())
            })
        };
        fn word(v: Option<&Json>) -> Option<&str> {
            v.and_then(Json::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        }
        match l.key {
            "karma_castles" | "frequency_castles" => {
                let castle = v.get("castle");
                let key = if l.key == "karma_castles" {
                    crate::life::key::KARMA_FILTER
                } else {
                    crate::life::key::FREQUENCY_FILTER
                };
                let max = if l.key == "karma_castles" {
                    lince_life::karma::MAX_FILTER_CHARS
                } else {
                    lince_life::frequency::MAX_FILTER_CHARS
                };
                if let Some(search) =
                    word(castle.and_then(|c| c.get("search"))).filter(|s| s.chars().count() <= max)
                    && let Some(value) = self.text(search)
                {
                    carried.push((Text::from(key), value));
                }
                if ["draft", "edits", "schedule"]
                    .iter()
                    .any(|k| set(castle.and_then(|c| c.get(*k))))
                {
                    self.report.left(
                        name,
                        "its unsaved drafts (they are kept in another form now)",
                    );
                }
                if l.key == "karma_castles" {
                    self.report.left(name, "its Simulation form");
                }
            }
            "calendars" => {
                let Some(c) = v.get("calendar").filter(|c| c.is_object()) else {
                    return carried;
                };
                let int = |key: &str| c.get(key).and_then(Json::as_i64);
                if let (Some(y), Some(m)) = (int("year"), int("month"))
                    && (1..=9_999).contains(&y)
                    && (1..=12).contains(&m)
                {
                    carried.push((Text::from(crate::boards::key::YEAR), Value::Int(y)));
                    carried.push((Text::from(crate::boards::key::MONTH), Value::Int(m)));
                }
                let day = |key: &str| word(c.get(key)).and_then(days_since_1970);
                let (start, end) = (day("start"), day("end"));
                if !matches!((start, end), (Some(s), Some(e)) if s > e) {
                    carried.extend(
                        start.map(|d| (Text::from(crate::boards::key::START), Value::Int(d))),
                    );
                    carried
                        .extend(end.map(|d| (Text::from(crate::boards::key::END), Value::Int(d))));
                }
                if flag(c.get("selecting_end")) {
                    carried.push((
                        Text::from(crate::boards::key::SETTING_END),
                        Value::Bool(true),
                    ));
                }
                if let Some(zone) = word(c.get("timezone")).filter(|z| z.len() <= 64)
                    && let Some(value) = self.text(zone)
                {
                    carried.push((Text::from(crate::boards::key::ZONE), value));
                }
                if set(c.get("area")) {
                    self.report.left(name, "its linked Area (link it again)");
                }
            }
            "kanbans" => {
                let source = v
                    .get("board")
                    .and_then(|b| b.get("source"))
                    .and_then(Json::as_str);
                let protein = root
                    .get("areas")
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.get("area"))
                    .find(|a| source.is_some() && a.get("id").and_then(Json::as_str) == source)
                    .and_then(|a| a.get("protein"))
                    .filter(|p| !p.is_null());
                let query = protein.map(old_protein).map(|q| {
                    q.and_then(|mut q| {
                        q.fields = None;
                        query_text(&q)
                            .filter(|t| t.len() <= lince_components::kanban::MAX_QUERY_BYTES)
                            .ok_or("its query is longer than the new Kanban takes")
                    })
                });
                match query {
                    Some(Ok(text)) => {
                        if let Some(value) = self.text(&text) {
                            carried.push((
                                Text::from(crate::component_settings::key::KANBAN_QUERY),
                                value,
                            ));
                        }
                    }
                    Some(Err(why)) => self.report.left(
                        name,
                        &format!("its Protein ({why}: it shows a new Kanban's)"),
                    ),
                    None => self.report.left(
                        name,
                        "its Protein (its source Area did not read: it shows a new Kanban's)",
                    ),
                }
            }
            "instincts" => {
                if let Some(page) = word(v.get("instinct").and_then(|i| i.get("page")))
                    .filter(|p| lince_instinct::book::valid_page(p))
                    && let Some(value) = self.text(page)
                {
                    carried.push((Text::from(crate::instinct::PAGE), value));
                }
            }
            "assertions" => {
                let selection = v.get("castle").and_then(|c| c.get("selection"));
                let part = |key: &str| {
                    word(selection.and_then(|s| s.get(key))).filter(|p| p.len() <= 4_096)
                };
                if let (Some(predicate), Some(chosen)) = (part("predicate"), part("name"))
                    && let (Some(a), Some(b)) = (self.text(predicate), self.text(chosen))
                {
                    carried.push((
                        Text::from(crate::boards::key::CHOSEN),
                        Value::List(Arc::from(vec![a, b])),
                    ));
                }
            }
            "drawings" => {
                let drawing = v
                    .get("drawing")
                    .cloned()
                    .and_then(|d| serde_json::from_value::<lince_spaces::drawing::Drawing>(d).ok())
                    .filter(|d| d.validate().is_ok());
                match drawing
                    .and_then(|d| serde_json::to_string(&d).ok())
                    .map(|text| self.big_text(&text, 4 << 20))
                {
                    Some(Some(value)) => carried.push((Text::from("drawing.strokes"), value)),
                    Some(None) => self
                        .report
                        .left(name, "its strokes (larger than the import carries)"),
                    None => self.report.left(name, "its strokes (they did not read)"),
                }
            }
            "explorers" => {
                let castle = v.get("castle");
                for (old, key) in [
                    ("grid", crate::files::key::GRID),
                    ("ignored", crate::files::key::IGNORED),
                ] {
                    carried.push((
                        Text::from(key),
                        Value::Bool(flag(castle.and_then(|c| c.get(old)))),
                    ));
                }
                if set(castle.and_then(|c| c.get("roots"))) {
                    self.report.left(
                        name,
                        "its folders (add them again: the new explorer reads folders you grant)",
                    );
                }
            }
            "editors" => {
                let castle = v.get("castle");
                carried.push((
                    Text::from(crate::ide::key::IGNORED),
                    Value::Bool(flag(
                        castle
                            .and_then(|c| c.get("explorer"))
                            .and_then(|e| e.get("ignored")),
                    )),
                ));
                if let Some(seconds) = castle
                    .and_then(|c| c.get("settings"))
                    .and_then(|s| s.get("autosave_seconds"))
                    .and_then(Json::as_i64)
                    .filter(|s| matches!(s, 2 | 5))
                {
                    carried.push((Text::from(crate::ide::key::AUTOSAVE), Value::Int(seconds)));
                }
                if let Some(tools) = castle
                    .and_then(|c| c.get("language_tools"))
                    .and_then(Json::as_object)
                    .filter(|t| !t.is_empty() && t.len() <= 32)
                    && let Some(value) = self.text(&Json::Object(tools.clone()).to_string())
                {
                    carried.push((Text::from(crate::ide::key::TOOLS), value));
                }
                if set(castle
                    .and_then(|c| c.get("explorer"))
                    .and_then(|e| e.get("roots")))
                    || set(castle.and_then(|c| c.get("paths")))
                {
                    self.report.left(name, "its folders and open files (add them again: the new IDE reads files you grant)");
                }
            }
            "documents" => {
                let castle = v.get("castle");
                if let Some(zoom) = castle
                    .and_then(|c| c.get("zoom"))
                    .and_then(Json::as_f64)
                    .filter(|z| {
                        (f64::from(lince_files::document::ZOOM[0])
                            ..=f64::from(lince_files::document::ZOOM[1]))
                            .contains(z)
                    })
                {
                    carried.push((Text::from(crate::files::key::DOC_ZOOM), Value::Float(zoom)));
                }
                if set(castle.and_then(|c| c.get("path")))
                    || set(castle.and_then(|c| c.get("resource")))
                {
                    self.report.left(name, "its document and reading places (open it again: the new viewer reads a file you grant)");
                }
            }
            "demeters" => match v
                .get("castle")
                .filter(|c| !c.is_null())
                .map(crate::demeter::import_state)
            {
                Some(Ok(text)) => match self.big_text(&text, 8 << 20) {
                    Some(value) => carried.push((Text::from(crate::demeter::STATE_KEY), value)),
                    None => self
                        .report
                        .left(name, "its plan editor (larger than the import carries)"),
                },
                Some(Err(_)) => self.report.left(name, "its plan editor (it did not read)"),
                None => {}
            },
            "extension_sands" => {
                let s = v.get("settings");
                let local = s
                    .and_then(|s| s.get("source"))
                    .is_none_or(|x| x.is_null() || x.as_str() == Some("Local"));
                match word(s.and_then(|s| s.get("record")))
                    .filter(|r| local && nucleus::valid_uid(r, "r"))
                {
                    Some(uid) => carried.extend(
                        self.text(uid)
                            .map(|value| (Text::from(crate::records::UID), value)),
                    ),
                    None if set(s.and_then(|s| s.get("record"))) => self
                        .report
                        .left(name, "its Record (another Organ's, or it did not read)"),
                    None => {}
                }
                if s.and_then(|s| s.get("mode"))
                    .and_then(Json::as_str)
                    .is_some_and(|m| m != "Editor")
                {
                    self.report.left(
                        name,
                        "its Dropdown or column mode (it opens as the Extension Editor)",
                    );
                }
                if set(s.and_then(|s| s.get("schema"))) {
                    self.report.left(name, "its chosen schema");
                }
            }
            _ => self
                .report
                .left(name, "its saved state (it opens as a new one)"),
        }
        carried
    }

    /// The media Sands: a link keeps its address; an image comes back without its source, which
    /// the new Sand reads through a grant.
    fn media(&mut self, root: &serde_json::Map<String, Json>) {
        let Some(Json::Array(items)) = root.get("media") else {
            return;
        };
        for v in items {
            let sand = v.get("sand");
            let link = sand.and_then(|s| s.get("Link"));
            let image =
                sand.is_some_and(|s| s.get("Image").is_some() || s.get("ImageSource").is_some());
            let (name, kind) = if link.is_some() {
                ("Link Sand", crate::sands::LINK)
            } else if image {
                ("Image Sand", crate::sands::IMAGE)
            } else {
                self.report
                    .skip("Media Sand", "a kind this import does not know");
                continue;
            };
            let f = match frame(v) {
                Ok(f) => f,
                Err(why) => {
                    self.report.skip(name, why);
                    continue;
                }
            };
            let mut carried = Vec::new();
            match link
                .and_then(|l| l.get("url"))
                .and_then(Json::as_str)
                .and_then(|url| self.text(url))
            {
                Some(url) => carried.push((Text::from(crate::sands::key::LINK_URL), url)),
                None if image => self.report.left(
                    name,
                    "its image (choose it again: the new Sand reads a file you grant)",
                ),
                None => self.report.left(name, "its address (it did not read)"),
            }
            self.native(name, kind, f, carried);
        }
    }

    /// A castle of one Record — an Area whose Protein asked for that one Record, shown as its
    /// Record card: the full Record view, the Fiote Castle, the Command Castle and a window's
    /// Record view are components of their own in the interface, bound to the Record's identity.
    fn castle(&mut self, name: &'static str, a: &Json, c: &Json, uid: &str, f: Frame) {
        if !nucleus::valid_uid(uid, "r") {
            self.report.skip(name, "its Record was not made yet");
            return;
        }
        let Some(record) = self.text(uid) else {
            self.report.skip(name, "more text than the import carries");
            return;
        };
        let word = |v: Option<&Json>| v.and_then(Json::as_str).unwrap_or("").to_owned();
        let mut carried = Vec::new();
        let kind = if let Some(window) = c.get("window_record").filter(|w| w.is_object()) {
            let key = if flag(window.get("creating")) {
                crate::records::WINDOW_IDENTITY
            } else {
                crate::records::UID
            };
            carried.push((Text::from(key), record));
            for (key, text) in [
                (crate::records::WINDOW_TITLE, word(window.get("title"))),
                (crate::records::WINDOW_APP, word(window.get("app_id"))),
            ] {
                if !text.is_empty()
                    && let Some(value) = self.text(&text)
                {
                    carried.push((Text::from(key), value));
                }
            }
            crate::records::WINDOW
        } else if let Some(command) = c.get("command").filter(|s| s.is_object()) {
            carried.push((Text::from(crate::files::key::UID), record));
            let cwd = word(command.get("cwd"));
            if !cwd.is_empty()
                && cwd.len() <= lince_files::command::MAX_CWD_BYTES
                && let Some(value) = self.text(&cwd)
            {
                carried.push((Text::from(crate::files::key::CWD), value));
            }
            if command.get("show_output").and_then(Json::as_bool) == Some(false) {
                carried.push((
                    Text::from(crate::files::key::SHOW_OUTPUT),
                    Value::Bool(false),
                ));
            }
            crate::files::COMMAND
        } else {
            carried.push((Text::from(crate::records::UID), record));
            if flag(c.get("fiote")) {
                carried.push((Text::from(crate::records::FIOTE), Value::Bool(true)));
            }
            if flag(c.get("delete_button")) {
                carried.push((Text::from(crate::records::DELETE), Value::Bool(true)));
            }
            crate::records::RECORD_VIEW
        };
        if c.get("enabled").and_then(Json::as_bool) == Some(false) {
            self.report.left(name, "that it was stopped");
        }
        if acts(a) {
            self.report.left(
                name,
                "its Area's force, filter and Record changes (the new view is not an Area)",
            );
        }
        let title: String = word(a.get("name"))
            .trim()
            .chars()
            .take(ui::MAX_NAME)
            .collect();
        self.native_titled(
            name,
            kind,
            f,
            if title.is_empty() { name } else { &title },
            carried,
        );
    }

    /// The filter, the Record changes and the creation defaults of an Area, into `spec`.
    fn behaviour(&mut self, name: &'static str, a: &Json, spec: &mut ui::Spec) {
        let (filter, left) = filter_of(a, spec);
        for what in left {
            self.report.left(name, &what);
        }
        if let Some(filter) = filter {
            if self.fits(&filter) {
                spec.filter = Arc::from(filter);
            } else {
                self.report
                    .left(name, "its filter (larger than the import carries)");
            }
        }
        spec.changes_on = a
            .get("changes_enabled")
            .and_then(Json::as_bool)
            .unwrap_or(true);
        if let Some(changes) = a.get("changes").filter(|c| c.is_object()) {
            match (
                crossing_of(changes.get("enter")),
                crossing_of(changes.get("leave")),
            ) {
                (Some(enter), Some(leave))
                    if (ui::changes::Changes {
                        enter: enter.clone(),
                        leave: leave.clone(),
                    })
                    .valid() =>
                {
                    spec.changes = ui::changes::Changes { enter, leave }
                }
                _ => self.report.left(
                    name,
                    "its Record changes (they do not read in the interface)",
                ),
            }
        }
        if let Some(creation) = a.get("creation").filter(|c| c.is_object()) {
            let origin = creation
                .get("file_origin")
                .and_then(Json::as_str)
                .unwrap_or("");
            let assertions: Option<Vec<Text>> = match creation.get("assertions") {
                None | Some(Json::Null) => Some(Vec::new()),
                Some(Json::Array(list)) if list.len() <= ui::creation::MAX_ASSERTIONS => {
                    list.iter().map(assertion_entry).collect()
                }
                _ => None,
            };
            let defaults = assertions
                .map(|assertions| ui::creation::Defaults {
                    origin: Arc::from(origin),
                    assertions,
                    everywhere: false,
                })
                .filter(ui::creation::Defaults::valid);
            match defaults {
                Some(defaults) if self.fits(&defaults.assertions.concat()) => {
                    spec.creation = defaults
                }
                _ => self.report.left(
                    name,
                    "its defaults for new Records (they do not read in the interface)",
                ),
            }
        }
        if a.get("sound").is_some_and(|s| !s.is_null()) {
            self.report.left(name, "its sound");
        }
    }

    /// The Protein of an Area as the new Protein Area saves it: its query, its own settings (the
    /// view, the cards, the order by date, whether it runs), its relation colour rules and its
    /// extension columns. `None`: more text than the import carries.
    fn protein(
        &mut self,
        name: &'static str,
        a: &Json,
        c: &Json,
        mut query: protein::Protein,
    ) -> Option<Vec<(Text, Value)>> {
        let on = |key: &str| flag(c.get(key));
        let number = |key: &str| c.get(key).and_then(Json::as_f64).filter(|x| x.is_finite());
        let relations = on("relations");
        let grouping = c.get("grouping");
        let axis = |key: &str| grouping.and_then(|g| g.get(key)).filter(|x| x.is_object());
        let group = |key: &str| {
            axis(key)
                .and_then(|x| x.get("property"))
                .and_then(Json::as_str)
                .filter(|p| crate::fields::id(p).is_some())
        };
        let grouped =
            on("group_with_source") || axis("horizontal").is_some() || axis("vertical").is_some();
        let graph = a
            .get("graph_layout")
            .filter(|g| g.is_object())
            .or_else(|| c.get("motion").filter(|g| g.is_object()))
            .filter(|g| flag(g.get("enabled")) && !grouped);
        let relation_view = relations && graph.is_some();
        if let Some(graph) = graph {
            if !relations {
                self.report.left(
                    name,
                    "its graph layout (the new one arranges a relation view only)",
                );
            } else if [
                ("center", 1.6),
                ("repulsion", 3200.0),
                ("link_spacing", 110.0),
                ("clearance", 24.0),
                ("cooling", 0.48),
            ]
            .iter()
            .any(|(key, default)| {
                graph
                    .get(*key)
                    .and_then(Json::as_f64)
                    .is_some_and(|v| (v - default).abs() > 1e-9)
            }) {
                self.report.left(
                    name,
                    "its graph layout's five settings (the relation view takes the new ones)",
                );
            }
        }
        query.fields = None;
        if relations {
            query.include.links.get_or_insert(protein::LinksInclude {
                kinds: vec!["*".into()],
                direction: protein::LinkDirection::Both,
                depth: 1,
            });
        }
        let query = query_text(&query).and_then(|q| self.text(&q))?;
        let presentation = c.get("presentation").filter(|p| p.is_object());
        let bindings: Vec<&Json> = c
            .get("bindings")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .take(32)
            .collect();
        let property = |b: &Json| b.get("property").and_then(Json::as_str).map(str::to_owned);
        let fields: Vec<String> = match presentation
            .and_then(|p| p.get("fields"))
            .and_then(Json::as_array)
        {
            Some(list) => list
                .iter()
                .take(32)
                .filter_map(|f| f.as_str().map(str::to_owned))
                .collect(),
            None => bindings.iter().filter_map(|b| property(b)).collect(),
        };
        let fills = presentation
            .and_then(|p| p.get("fills"))
            .and_then(Json::as_object);
        let (mut properties, mut columns): (Vec<Json>, Vec<Json>) = (Vec::new(), Vec::new());
        for field in &fields {
            if field.starts_with("schema:") {
                if lince_records::columns::parts(field).is_some()
                    && columns.len() < lince_records::columns::MAX
                    && !columns.iter().any(|c| c.as_str() == Some(field.as_str()))
                {
                    columns.push(Json::from(field.as_str()));
                } else {
                    self.report.left(
                        name,
                        "an extension column (it does not read in the interface)",
                    );
                }
                continue;
            }
            if crate::fields::id(field).is_none() {
                self.report
                    .left(name, "a card field the new cards do not have");
                continue;
            }
            let binding = bindings
                .iter()
                .find(|b| property(b).as_deref() == Some(field.as_str()));
            let side = |key: &str, default: f64| {
                binding
                    .and_then(|b| b.get(key))
                    .and_then(Json::as_f64)
                    .filter(|x| x.is_finite())
                    .unwrap_or(default)
                    .clamp(24.0, 4_000.0)
            };
            let fit = match binding
                .and_then(|b| b.get("overflow"))
                .and_then(Json::as_str)
            {
                Some("Clip") => "clip",
                Some("ScrollRight") => "scroll-right",
                Some("GrowDown") => "grow-down",
                Some("GrowRight") => "grow-right",
                _ => "scroll-down",
            };
            let local = fills
                .and_then(|f| f.get(field.as_str()))
                .and_then(Json::as_str)
                .filter(|l| l.chars().count() <= 4_096);
            properties.push(json!({
                "field": field,
                "show": if binding.is_some_and(|b| flag(b.get("square"))) { "square" } else { "text" },
                "mode": if binding.is_some_and(|b| flag(b.get("editable"))) { "edit" } else { "display" },
                "size": [side("width", 280.0), side("height", if field == "body" { 100.0 } else { 40.0 })],
                "fit": fit,
                "local": local,
            }));
        }
        let record_cards = on("record_cards") && presentation.is_none();
        if !record_cards && properties.is_empty() {
            self.report.left(
                name,
                "its card's fields (none is one the new cards have: they show the new ones)",
            );
        }
        let mut own = json!({
            "view": if relation_view { "relation" } else { "cards" },
            "arrows": relations,
            "listen": on("listen_record_selection"),
            "columns": number("columns").unwrap_or(1.0).clamp(1.0, 32.0) as u16,
            "gap": number("gap").unwrap_or(16.0).clamp(0.0, 400.0),
            "group": [group("horizontal"), group("vertical")],
            "record": record_cards,
            "nearest": on("closest_end_date"),
            "effects": on("shader_effects"),
            "enabled": c.get("enabled").and_then(Json::as_bool).unwrap_or(true),
            "width": number("width").unwrap_or(320.0).clamp(80.0, 8_000.0),
            "delete": on("delete_button"),
        });
        if !properties.is_empty() {
            own["properties"] = Json::Array(properties);
        }
        let mut settings = vec![
            (Text::from(crate::records::AREA_PROTEIN), query),
            (
                Text::from(crate::records::AREA_PRESENTATION),
                self.text(&own.to_string())?,
            ),
        ];
        if relations {
            let rules = c.get("relation_styles").filter(|s| !s.is_null());
            let saved = match rules.map(colour_rules) {
                Some(None) => {
                    self.report
                        .left(name, "its colour rules (they do not read in the interface)");
                    None
                }
                Some(Some(text)) => self.text(&text),
                None => None,
            };
            settings.push((
                Text::from(crate::records::AREA_RULES),
                saved.unwrap_or_else(|| Value::Text(Text::from("[]"))),
            ));
        }
        if !columns.is_empty()
            && let Some(saved) = self.text(&Json::Array(columns).to_string())
        {
            settings.push((Text::from(crate::records::AREA_COLUMNS), saved));
        }
        let direction = |key: &str| {
            axis(key).is_some_and(|x| flag(x.get("descending")) || flag(x.get("reverse")))
        };
        let unknown_group = |key: &str| axis(key).is_some() && group(key).is_none();
        for (there, what) in [
            (
                c.get("placement")
                    .and_then(Json::as_str)
                    .is_some_and(|p| p != "Source")
                    || c.get("spawn_targets")
                        .and_then(Json::as_array)
                        .is_some_and(|t| !t.is_empty()),
                "where its cards appear (in matching Areas, or by physics: they appear in the Area)",
            ),
            (
                direction("horizontal") || direction("vertical"),
                "the direction of its groups",
            ),
            (
                unknown_group("horizontal") || unknown_group("vertical"),
                "a grouping by a property the new cards do not have",
            ),
            (
                on("group_with_source"),
                "its cards held in one group with the Area",
            ),
            (on("calendar_dates"), "its Records' dates on the calendar"),
            (
                on("hide_filled") && record_cards,
                "its Record cards' filled properties hidden",
            ),
            (on("show_labels") && !record_cards, "its fields' labels"),
            (
                number("max_height").is_some() || number("viewport_height").is_some(),
                "its cards' height limit",
            ),
            (
                presentation
                    .and_then(|p| p.get("settings"))
                    .and_then(Json::as_object)
                    .is_some_and(|s| !s.is_empty()),
                "its presentation's spacing and labels",
            ),
            (
                on("shader_effects") && c.get("shader_placement").is_some_and(|p| !p.is_null()),
                "where its Records' effects float",
            ),
            (
                on("fiote"),
                "its Fiote conversations (it showed more than one Record: its cards are Record cards)",
            ),
            (
                c.get("command").is_some_and(|s| !s.is_null()),
                "its Command form (it showed more than one Record: its cards are Record cards)",
            ),
            (
                c.get("window_record").is_some_and(|w| !w.is_null()),
                "its window (it showed more than one Record)",
            ),
        ] {
            if there {
                self.report.left(name, what);
            }
        }
        Some(settings)
    }

    /// The Areas of influence the user drew, with their filter, their Record changes and their
    /// creation defaults. A Kanban's columns were Areas of its own: they come with the Kanban. An
    /// Area with a Protein (a query's Records in it) comes as a drawn Area made a Protein Area in
    /// place — the Relation Castle is one —, or, when it showed one Record as its card, as that
    /// Record's view ([`Builder::castle`]).
    fn areas(&mut self, root: &serde_json::Map<String, Json>) {
        let Some(Json::Array(areas)) = root.get("areas") else {
            return;
        };
        let mut owned: BTreeSet<&str> = BTreeSet::new();
        if let Some(Json::Array(kanbans)) = root.get("kanbans") {
            for board in kanbans.iter().filter_map(|k| k.get("board")) {
                owned.extend(board.get("source").and_then(Json::as_str));
                owned.extend(
                    board
                        .get("columns")
                        .and_then(Json::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|c| c.get("area").and_then(Json::as_str)),
                );
            }
        }
        let mut kept = 0usize;
        for v in areas {
            let Some(a) = v.get("area").filter(|a| a.is_object()) else {
                self.report.skip("Area of influence", "it does not read");
                continue;
            };
            if a.get("id")
                .and_then(Json::as_str)
                .is_some_and(|id| owned.contains(id))
            {
                continue;
            }
            let config = a.get("protein").filter(|p| !p.is_null());
            let query = match config.map(old_protein) {
                Some(Ok(query)) => Some(query),
                Some(Err(why)) => {
                    self.report.skip("Protein Area", why);
                    continue;
                }
                None => None,
            };
            let protein = config.zip(query);
            let one = protein
                .as_ref()
                .filter(|(c, _)| flag(c.get("record_cards")))
                .and_then(|(_, q)| one_record(q))
                .map(str::to_owned);
            let name = match &protein {
                Some((c, _)) => protein_name(c, one.is_some()),
                None => "Area of influence",
            };
            let f = match frame_at(
                v.get("workspace"),
                a.get("center"),
                a.get("size"),
                v.get("placement"),
            ) {
                Ok(f) => f,
                Err(why) => {
                    self.report.skip(name, why);
                    continue;
                }
            };
            if let (Some((c, _)), Some(uid)) = (&protein, &one) {
                self.castle(name, a, c, uid, f);
                continue;
            }
            if kept >= ui::MAX_AREAS {
                self.report
                    .skip(name, "more Areas than the interface keeps");
                continue;
            }
            let mut spec = match area_spec(a) {
                Ok((spec, defaults)) => {
                    if defaults {
                        self.report.left(name, "its settings (one was out of the new ranges: it keeps its shape and takes the defaults)");
                    }
                    spec
                }
                Err(why) => {
                    self.report.skip(name, why);
                    continue;
                }
            };
            self.behaviour(name, a, &mut spec);
            let right_edge_outside =
                a.get("include_right_edge").and_then(Json::as_bool) == Some(false);
            let mut settings = crate::areas::settings_of(&spec);
            if let Some((c, query)) = protein {
                match self.protein(name, a, c, query) {
                    Some(more) => settings.extend(more),
                    None => {
                        self.report.skip(
                            name,
                            "its query or its cards hold more text than the import carries",
                        );
                        continue;
                    }
                }
            }
            let title = spec.name.clone();
            kept += 1;
            self.place(
                name,
                f,
                Content::Area,
                &title,
                Some((spec, right_edge_outside)),
                settings,
            );
        }
    }
}

/// Every Record, as the Areas' panel sets it: what the adapter's matcher of property rules reads.
const EVERY_RECORD: &str = r#"{"source":"record","limit":null}"#;
/// The previous interface's colour tokens, in the order of the new rules' theme colours
/// (`lince_records::relation::TOKENS`).
const COLOUR_TOKENS: [&str; 19] = [
    "Surface",
    "Ink",
    "Accent",
    "Warning",
    "Error",
    "CanvasBackground",
    "CanvasGrid",
    "TableGrid",
    "SandBackground",
    "SandBorder",
    "SandInk",
    "ClockTrack",
    "ClockEvent",
    "ClockOverlap",
    "ClockPresent",
    "ClockMuted",
    "Connections",
    "ConnectionFill",
    "ControlsCornerColor",
];

/// Whether a Protein's settings name another Organ as the source of its Records.
fn remote(c: &Json) -> bool {
    c.get("source")
        .is_some_and(|s| !s.is_null() && s.as_str() != Some("Local"))
}

/// The query a Protein's settings hold, as the backend takes it: the draft as typed, read and
/// checked as the previous interface did before it ran it.
fn old_query(c: &Json) -> Result<protein::Protein, &'static str> {
    let draft = c
        .get("draft")
        .filter(|d| d.is_object())
        .ok_or("its query does not read")?;
    let query = draft
        .get("query")
        .filter(|q| q.is_object())
        .ok_or("its query does not read")?;
    let word = |key: &str| {
        draft
            .get(key)
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_owned()
    };
    ProteinDraft {
        name: word("name"),
        slug: word("slug"),
        query: query.clone().into(),
    }
    .compile()
    .map_err(|_| "its query is incomplete or is not one the backend takes")
}

/// The Protein of an Area's settings: a local query of Records, one by one.
fn old_protein(c: &Json) -> Result<protein::Protein, &'static str> {
    if !c.is_object() {
        return Err("it does not read");
    }
    if remote(c) {
        return Err(
            "it showed another Organ's Records: the new Protein Area reads the local Organ only",
        );
    }
    let query = old_query(c)?;
    if query.source != protein::Source::Record || query.aggregate.is_some() {
        return Err("its query does not give Records, which a Protein Area shows");
    }
    Ok(query)
}

/// A date the previous calendar saved ("2026-09-20") as days since 1970-01-01, the new
/// calendar's count; years 1–9999 only.
fn days_since_1970(date: &str) -> Option<i64> {
    let date = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)?;
    let days = date.signed_duration_since(epoch).num_days();
    (-719_162..=2_932_896).contains(&days).then_some(days)
}

/// A query as the text an Area saves: the backend's JSON without what is at its default.
fn query_text(query: &protein::Protein) -> Option<String> {
    let mut value = serde_json::to_value(query).ok()?;
    let empty = |v: &Json| {
        v.is_null()
            || v == &Json::Bool(false)
            || v.as_array().is_some_and(Vec::is_empty)
            || v.as_object().is_some_and(serde_json::Map::is_empty)
    };
    let object = value.as_object_mut()?;
    if let Some(Json::Object(include)) = object.get_mut("include") {
        include.retain(|_, v| !empty(v));
    }
    object.retain(|key, v| key == "source" || !empty(v));
    Some(value.to_string())
}

/// The Record a query asks for, when it asks for exactly one by its identity.
fn one_record(query: &protein::Protein) -> Option<&str> {
    fn only(predicates: &[protein::Predicate]) -> Option<&str> {
        match predicates {
            [protein::Predicate::UidEq(uid) | protein::Predicate::RecordEq(uid)] => Some(uid),
            [protein::Predicate::All(children)] => only(children),
            _ => None,
        }
    }
    if query.limit != Some(1) {
        return None;
    }
    only(&query.filter)
}

/// What an Area with the Protein settings `c` was called; `one`: it showed one Record as its card.
fn protein_name(c: &Json, one: bool) -> &'static str {
    let on = |key: &str| {
        c.get(key)
            .is_some_and(|v| !v.is_null() && v != &Json::Bool(false))
    };
    match one {
        true if on("window_record") => "Window Record view",
        true if on("command") => "Command Castle",
        true if on("fiote") => "Fiote Castle",
        true => "Record Castle",
        false if on("relations") => "Relation Castle",
        false => "Protein Area",
    }
}

/// Whether an Area did something to the items in it: a force, a sorting, a size, an immunity, a
/// filter or Record changes.
fn acts(a: &Json) -> bool {
    let set = |key: &str| a.get(key).is_some_and(|v| !v.is_null());
    let filled = |key: &str| {
        a.get(key)
            .and_then(Json::as_array)
            .is_some_and(|l| !l.is_empty())
    };
    let crossing = |key: &str| {
        a.get("changes")
            .and_then(|c| c.get(key))
            .and_then(crossing_of_ref)
            .is_some_and(|c| !c.is_empty())
    };
    a.get("strength")
        .and_then(Json::as_f64)
        .is_some_and(|s| s > 0.0)
        || set("sorting")
        || set("filter")
        || set("change_filter")
        || filled("rules")
        || a.get("immunity")
            .and_then(Json::as_str)
            .is_some_and(|i| i != "None")
        || a.get("scale")
            .and_then(Json::as_f64)
            .is_some_and(|s| (s - 1.0).abs() > 1e-6)
        || crossing("enter")
        || crossing("leave")
}

fn crossing_of_ref(v: &Json) -> Option<ui::changes::Crossing> {
    crossing_of(Some(v))
}

/// What a crossing changed, as the new Area holds it; `None` when it does not read.
fn crossing_of(v: Option<&Json>) -> Option<ui::changes::Crossing> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Some(ui::changes::Crossing::default());
    };
    let names = |key: &str| -> Option<Vec<String>> {
        match v.get(key) {
            None | Some(Json::Null) => Some(Vec::new()),
            Some(Json::Array(list)) if list.len() <= ui::changes::MAX_NAMES => list
                .iter()
                .map(|n| {
                    n.as_str()
                        .filter(|n| n.len() <= ui::changes::MAX_NAME)
                        .map(str::to_owned)
                })
                .collect(),
            _ => None,
        }
    };
    let quantity = match v.get("quantity") {
        None | Some(Json::Null) => String::new(),
        Some(Json::String(q)) if q.len() <= ui::changes::MAX_NAME => q.clone(),
        _ => return None,
    };
    Some(ui::changes::Crossing {
        quantity,
        assert: names("assert")?,
        retract: names("retract")?,
        assign: names("assign")?,
        unassign: names("unassign")?,
    })
}

/// An Assertion of an Area's creation defaults as the entry the draft assertion editor gives
/// (`{"concept","pinned","target","address","amount","unit"}`): the predicate is the concept;
/// the object is another Record when it reads as a slug or an identity, else an address.
fn assertion_entry(v: &Json) -> Option<Text> {
    let text = |key: &str| -> Option<Option<&str>> {
        match v.get(key) {
            None | Some(Json::Null) => Some(None),
            Some(Json::String(s)) if s.len() <= 4_096 => Some(Some(s.as_str())),
            _ => None,
        }
    };
    let predicate = text("predicate")?.filter(|p| !p.trim().is_empty())?;
    let plain = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    let (target, address) = match text("object")? {
        Some(object) if plain(object) => (Some(object), None),
        other => (None, other),
    };
    Some(Text::from(json!({ "concept": predicate, "pinned": null, "target": target, "address": address, "amount": text("quantity")?, "unit": text("unit")? }).to_string().as_str()))
}

/// A Protein filter's query: its Records' identities, every one of them, as the previous
/// interface asked for a filter.
fn filter_query(c: &Json) -> Result<String, &'static str> {
    if remote(c) {
        return Err("it reads another Organ");
    }
    let mut query = old_query(c)?;
    if query.source != protein::Source::Record {
        return Err("it is not a query of Records");
    }
    query.include = Default::default();
    query.fields = None;
    query.aggregate = None;
    query.limit = None;
    query_text(&query).ok_or("it does not read")
}

/// An Area's matching rules as its filter: a Protein when each rule is one of its conditions,
/// else the adapter's own matcher of these rules over every Record (a rule on the title has no
/// condition of a Protein). `None`: they do not read.
fn rules_query(rules: &[Json], all: bool) -> Option<String> {
    if rules.len() > 16 {
        return None;
    }
    let rules: Vec<PropertyRule> = rules
        .iter()
        .map(|r| serde_json::from_value(r.clone()).ok())
        .collect::<Option<_>>()?;
    if !rules.iter().all(PropertyRule::validate) {
        return None;
    }
    let conditions: Option<Vec<Json>> = rules
        .iter()
        .map(|r| match r.property {
            Property::Slug => Some(json!({ "slug_eq": r.value })),
            Property::Kind => Some(json!({ "kind_eq": r.value })),
            Property::Quantity => Some(json!({ "quantity_eq": r.value })),
            Property::Identity => Some(json!({ "uid_eq": r.value })),
            Property::Title | Property::ApplicationId => None,
        })
        .collect();
    if let Some(conditions) = conditions {
        let mut group = serde_json::Map::new();
        group.insert(
            if all { "all" } else { "any" }.to_owned(),
            Json::Array(conditions),
        );
        let text = json!({ "source": "record", "where": [group] }).to_string();
        if serde_json::from_str::<protein::Protein>(&text).is_ok() {
            return Some(text);
        }
    }
    Some(crate::adapter::kanban::spec(EVERY_RECORD, all, &rules))
}

/// The filter of the Records an Area acts on — its Protein filter, else its matching rules —
/// as the text the new Area saves, and what of its matching is not carried. The new Area has one
/// filter, for what it moves and what it changes: a filter of the Record changes alone is taken
/// only when it is the same, or when the Area does nothing else.
fn filter_of(a: &Json, spec: &ui::Spec) -> (Option<String>, Vec<String>) {
    let mut left = Vec::new();
    let config = |key: &str| a.get(key).filter(|c| !c.is_null());
    let rules = a
        .get("rules")
        .and_then(Json::as_array)
        .filter(|r| !r.is_empty());
    let mut filter = None;
    if let Some(c) = config("filter") {
        if c.get("enabled").and_then(Json::as_bool) == Some(false) {
            left.push("its Protein filter (it was stopped)".to_owned());
        } else {
            match filter_query(c) {
                Ok(text) => {
                    if flag(c.get("closest_end_date")) {
                        left.push("its filter's order by the nearest date".to_owned());
                    }
                    filter = Some(text);
                }
                Err(why) => left.push(format!("its Protein filter ({why})")),
            }
        }
    } else if let Some(rules) = rules {
        match rules_query(
            rules,
            a.get("match_all").and_then(Json::as_bool).unwrap_or(true),
        ) {
            Some(text) => filter = Some(text),
            None => left.push("its matching rules (they do not read)".to_owned()),
        }
    }
    if let Some(c) = config("change_filter") {
        let alone = config("filter").is_none()
            && rules.is_none()
            && spec.pull.is_none()
            && spec.sort.is_none()
            && (spec.scale - 1.0).abs() < 1e-6
            && spec.immunity == Immunity::None;
        match filter_query(c) {
            Ok(text) if filter.as_deref() == Some(text.as_str()) => {}
            Ok(text) if alone => filter = Some(text),
            _ => left.push("the filter of its Record changes alone (the new Area has one filter, for what it moves and what it changes)".to_owned()),
        }
    }
    (filter, left)
}

/// A relation view's colour rules in the form the new rules are saved in
/// (`lince_records::relation::to_json`); `None` when they do not read or the new rules
/// refuse them.
fn colour_rules(old: &Json) -> Option<String> {
    let rules = old.get("rules")?.as_array()?;
    let text = Json::Array(rules.iter().map(colour_rule).collect::<Option<Vec<_>>>()?).to_string();
    lince_records::relation::from_json(&text).map(|_| text)
}

fn colour_rule(r: &Json) -> Option<Json> {
    let colours = r.get("colors")?;
    let colour = |key: &str| -> Option<Json> {
        match colours.get(key) {
            None | Some(Json::Null) => Some(Json::Null),
            Some(c) => match c.get("Token").and_then(Json::as_str) {
                Some(token) => {
                    Some(json!({ "token": COLOUR_TOKENS.iter().position(|t| *t == token)? }))
                }
                None => Some(json!({ "rgba": c.get("Specific")?.as_array()? })),
            },
        }
    };
    Some(json!({
        "name": r.get("name")?.as_str()?,
        "enabled": r.get("enabled")?.as_bool()?,
        "target": if r.get("target")?.as_str()? == "Link" { "link" } else { "card" },
        "mode": if r.get("mode")?.as_str()? == "Any" { "any" } else { "all" },
        "conditions": r.get("conditions")?.as_array()?.iter().map(colour_condition).collect::<Option<Vec<_>>>()?,
        "colours": { "background": colour("background")?, "text": colour("text")?, "border": colour("border")?, "link": colour("link")? },
    }))
}

fn colour_condition(c: &Json) -> Option<Json> {
    let (key, v) = c.as_object()?.iter().next()?;
    let side = |v: Option<&Json>| match v.and_then(Json::as_str) {
        Some("Source") => "source",
        Some("Destination") => "destination",
        _ => "record",
    };
    let unit = |v: Option<&Json>| -> Option<Json> {
        match v {
            Some(Json::Object(exact)) => Some(json!({ "exact": exact.get("Exact")?.as_str()? })),
            Some(Json::String(s)) if s == "Unitless" => Some(json!("unitless")),
            _ => Some(json!("any")),
        }
    };
    let comparison = |v: &Json| -> Option<Json> {
        let operator = match v.get("operator")?.as_str()? {
            "Equal" => "equal",
            "NotEqual" => "not_equal",
            "Greater" => "greater",
            "AtLeast" => "at_least",
            "Less" => "less",
            "AtMost" => "at_most",
            "Between" => "between",
            _ => return None,
        };
        Some(
            json!({ "operator": operator, "value": v.get("value")?.as_str()?, "upper": v.get("upper")?.as_str()?, "include_lower": v.get("include_lower")?.as_bool()?, "include_upper": v.get("include_upper")?.as_bool()? }),
        )
    };
    let quantity = |v: Option<&Json>| -> Option<Json> {
        match v {
            None | Some(Json::Null) => Some(Json::Null),
            Some(q) => comparison(q),
        }
    };
    let predicate = || v.get("predicate").and_then(Json::as_str);
    Some(match key.as_str() {
        "Quantity" => {
            json!({ "quantity": { "record": side(v.get("record")), "comparison": comparison(v.get("comparison")?)?, "unit": unit(v.get("unit"))? } })
        }
        "Assertion" => {
            let direction = match v.get("direction").and_then(Json::as_str) {
                Some("Outgoing") => "outgoing",
                Some("Incoming") => "incoming",
                _ => "either",
            };
            json!({ "assertion": { "record": side(v.get("record")), "predicate": predicate()?, "family": flag(v.get("family")), "direction": direction, "present": v.get("present").and_then(Json::as_bool).unwrap_or(true), "quantity": quantity(v.get("quantity"))?, "unit": unit(v.get("unit"))? } })
        }
        "Link" => {
            json!({ "link": { "predicate": predicate()?, "family": flag(v.get("family")), "quantity": quantity(v.get("quantity"))?, "unit": unit(v.get("unit"))? } })
        }
        _ => return None,
    })
}

/// What a Sand of the previous store was called.
fn sand_name(old: &str) -> &'static str {
    match old {
        "Square" | "Kamalie" => "Square",
        "Text" => "Plain text",
        "EditableText" => "Editable text",
        "Operation" => "Operation",
        "Overview" => "Overview",
        "WorkTimer" => "Time Castle",
        "AccessControl" => "Access Control",
        "Visibility" => "Visibility",
        "Trust" => "Trust",
        "HandCamera" => "Hand camera",
        "Video" => "Video",
        "Sync" => "Sync",
        "Freedoom" => "Freedoom",
        "Terminal" => "Terminal",
        "Configuration" => "Configuration",
        "Organ" => "Organ",
        "Todo" => "Todo",
        "Ontology" => "Ontology",
        _ => "Sand of an unknown kind",
    }
}

/// A workspace's tiled layout as the Stage arranges it: the mode (`row`, `column`, `grid` and
/// `scrolling-columns`; `free` and the old `tiled` have none), its gap, and for scrolling columns
/// each column's width and items. `None`: not tiled, or a layout with no counterpart.
fn tiling_of(desktop: &Json) -> Option<(TileMode, f32, Vec<(WidthSpec, Vec<[u8; 16]>)>)> {
    let mode = match desktop.get("mode")?.as_str()? {
        "row" => TileMode::Row,
        "column" => TileMode::Column,
        "grid" => TileMode::Grid,
        "scrolling-columns" => TileMode::Columns,
        _ => return None,
    };
    let gap = desktop
        .get("gap")
        .and_then(Json::as_f64)
        .filter(|g| g.is_finite())
        .unwrap_or(0.0)
        .clamp(0.0, 256.0) as f32;
    let mut columns = Vec::new();
    if mode == TileMode::Columns {
        for c in desktop
            .get("columns")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .take(MAX_ITEMS)
        {
            let width = match c.get("width") {
                Some(Json::String(w)) if w == "third" => WidthSpec::Third,
                Some(Json::String(w)) if w == "half" => WidthSpec::Half,
                Some(Json::String(w)) if w == "two-thirds" => WidthSpec::TwoThirds,
                Some(Json::String(w)) if w == "full" => WidthSpec::Full,
                Some(Json::Object(w)) => match (
                    numbers::<2>(w.get("fraction")),
                    w.get("pixels").and_then(Json::as_f64),
                ) {
                    (Some([a, b]), _) if b > 0.0 && a > 0.0 && a <= b => {
                        WidthSpec::Fraction((a / b) as f32)
                    }
                    (_, Some(px))
                        if px.is_finite() && (1.0..=f64::from(MAX_SIZE)).contains(&px) =>
                    {
                        WidthSpec::Px(px as f32)
                    }
                    _ => WidthSpec::Half,
                },
                _ => WidthSpec::Half,
            };
            let ids: Vec<[u8; 16]> = c
                .get("items")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .take(64)
                .filter_map(|id| id16(Some(id)))
                .collect();
            if !ids.is_empty() {
                columns.push((width, ids));
            }
        }
    }
    Some((mode, gap, columns))
}

/// An Area as the components hold it, from the previous interface's; true when a value was out of
/// the new ranges and the Area keeps only its name and shape. `Err`: its shape cannot be kept.
fn area_spec(a: &Json) -> Result<(ui::Spec, bool), &'static str> {
    let outline = match a.get("shape") {
        Some(Json::String(s)) if s == "Square" => ui::Outline::Square,
        Some(Json::String(s)) if s == "Circle" => ui::Outline::Circle,
        Some(Json::Object(shape)) => {
            let Some(Json::Array(points)) = shape.get("Polygon") else {
                return Err("its shape does not read");
            };
            if points.len() > ui::MAX_POINTS + 1 {
                return Err("its outline has more points than the interface keeps");
            }
            let mut outline: Vec<[f32; 2]> = Vec::with_capacity(points.len());
            for p in points {
                let p = numbers::<2>(Some(p)).ok_or("its outline does not read")?;
                outline.push([p[0].clamp(-0.5, 0.5) as f32, p[1].clamp(-0.5, 0.5) as f32]);
            }
            if outline.len() > 3 && outline.first() == outline.last() {
                outline.pop();
            }
            if !ui::outline_ok(&outline) {
                return Err("its outline is not one the interface keeps");
            }
            ui::Outline::Drawn(outline.into())
        }
        _ => return Err("its shape does not read"),
    };
    let number = |key: &str| a.get(key).and_then(Json::as_f64).filter(|x| x.is_finite());
    let word = |v: Option<&Json>| v.and_then(Json::as_str).unwrap_or("").to_owned();
    let mut plain = ui::Spec::new(outline);
    let name: String = word(a.get("name"))
        .trim()
        .chars()
        .take(ui::MAX_NAME)
        .collect();
    if !name.trim().is_empty() {
        plain.name = Arc::from(name.trim());
    }
    plain.enabled =
        a.get("enabled").and_then(Json::as_bool).unwrap_or(true) && !flag(a.get("paused"));
    let mut spec = plain.clone();
    let reach = a.get("reach");
    let radius = reach
        .and_then(|r| r.get("radius"))
        .and_then(Json::as_f64)
        .unwrap_or(0.0) as f32;
    spec.reach = match (
        word(reach.and_then(|r| r.get("mode"))).as_str(),
        word(reach.and_then(|r| r.get("shape"))).as_str(),
    ) {
        ("Unlimited", _) => ui::Reach::Unlimited,
        (_, "Square") => ui::Reach::Square(radius),
        _ => ui::Reach::Shape(radius),
    };
    spec.depth = number("depth")
        .map(|d| d as f32)
        .filter(|d| ui::DEPTH.contains(d));
    let strength = number("strength").unwrap_or(0.0) as f32;
    if a.get("attraction_enabled")
        .and_then(Json::as_bool)
        .unwrap_or(true)
        && strength > 0.0
    {
        spec.pull = Some(ui::Pull {
            repel: word(a.get("direction")) == "Repel",
            newtonian: word(a.get("force_mode")) == "Newtonian",
            strength,
        });
    }
    if let Some([x, y]) = numbers::<2>(a.get("target").and_then(|t| t.get("Point"))) {
        spec.target = Some([x as f32, y as f32]);
    }
    if let Some(sorting) = a.get("sorting").filter(|s| s.is_object()) {
        spec.sort = Some(ui::Sorting {
            vertical: !flag(sorting.get("horizontal")),
            reversed: flag(sorting.get("reverse")),
            strength: sorting
                .get("strength")
                .and_then(Json::as_f64)
                .unwrap_or(100.0) as f32,
        });
    }
    spec.scale = number("scale").unwrap_or(1.0) as f32;
    spec.immunity = match word(a.get("immunity")).as_str() {
        "External" => Immunity::External,
        "Internal" => Immunity::Internal,
        "All" => Immunity::All,
        "Containment" => Immunity::Containment,
        "Isolation" => Immunity::Isolation,
        _ => Immunity::None,
    };
    if let (Some(Json::Array(colour)), Some(opacity)) = (a.get("color"), number("opacity"))
        && let [Some(r), Some(g), Some(b)] = [0, 1, 2].map(|i| {
            colour
                .get(i)
                .and_then(Json::as_u64)
                .and_then(|c| u8::try_from(c).ok())
        })
        && colour.len() == 3
    {
        spec.background = Some([r, g, b, (opacity.clamp(0.0, 1.0) * 255.0).round() as u8]);
    }
    spec.hole = flag(a.get("hole"));
    if spec.valid() {
        Ok((spec, false))
    } else if plain.valid() {
        Ok((plain, true))
    } else {
        Err("it does not fit the interface's limits")
    }
}

/// The operations that make the scene's equivalent of the previous interface's document
/// `bytes`, with what they leave out. `Err`: the document is not one this import reads (not
/// JSON, not the document's shape, a version marked that it does not know, no workspace that
/// reads); nothing of it is imported.
pub fn plan(bytes: &[u8]) -> Result<Plan, String> {
    let root: Json =
        serde_json::from_slice(bytes).map_err(|e| format!("it is not readable JSON ({e})"))?;
    let Json::Object(root) = root else {
        return Err("it is not a saved workspace document".to_owned());
    };
    if root.contains_key("version") || root.contains_key("format") {
        return Err("it is of a version this import does not know".to_owned());
    }
    let (Some(Json::Array(spaces)), Some(Json::Array(_)), Some(Json::Array(_))) = (
        root.get("workspaces"),
        root.get("sands"),
        root.get("records"),
    ) else {
        return Err("it is not of the format this import knows".to_owned());
    };
    let trash = root.get("deleted_workspaces").and_then(Json::as_object);
    let mut b = Builder {
        report: Report::default(),
        by_id: HashMap::new(),
        workspaces: Vec::new(),
        count: 0,
        budget: TEXT_BUDGET,
    };
    for w in spaces {
        let id = w.get("id").and_then(Json::as_u64);
        let name = w
            .get("name")
            .and_then(Json::as_str)
            .map(str::trim)
            .filter(|n| !n.is_empty() && n.chars().count() <= MAX_NAME_CHARS);
        let centre =
            numbers::<2>(w.get("center")).filter(|c| c.iter().all(|x| x.abs() <= MAX_COORD));
        let zoom = w
            .get("zoom")
            .and_then(Json::as_f64)
            .filter(|z| (0.0001..=3.0).contains(z));
        let (Some(id), Some(name), Some(centre), Some(zoom)) = (id, name, centre, zoom) else {
            b.report
                .skip("Workspace", "its id, name or camera does not read");
            continue;
        };
        if b.by_id.contains_key(&id) {
            b.report.skip("Workspace", "another workspace has its id");
            continue;
        }
        if b.workspaces.len() >= MAX_WORKSPACES {
            b.report.skip(
                "Workspace",
                "more than 256 workspaces: the rest is left out",
            );
            continue;
        }
        let pid = Pid::generate();
        let mut workspace = Workspace::new(pid, name, b.workspaces.len() as i32);
        workspace.cameras = Cameras {
            flat: FlatCamera {
                centre: WorldPos::from_units([centre[0], centre[1], 0.0]),
                zoom,
                rot: 0.0,
            },
            ..Cameras::default()
        };
        let desktop = w.get("desktop").filter(|d| d.is_object());
        let ids = |key: &str| -> BTreeSet<[u8; 16]> {
            desktop
                .and_then(|d| d.get(key))
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .take(MAX_ITEMS)
                .filter_map(|v| id16(Some(v)))
                .collect()
        };
        let free = desktop
            .and_then(|d| d.get("items"))
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .take(MAX_ITEMS)
            .filter_map(|item| {
                let free = item.get("free")?;
                Some((
                    id16(item.get("id"))?,
                    (
                        numbers::<2>(free.get("origin"))?,
                        numbers::<2>(free.get("size"))?,
                        flag(item.get("floating")),
                    ),
                ))
            })
            .collect();
        let tiled = desktop
            .and_then(|d| d.get("mode"))
            .and_then(Json::as_str)
            .is_some_and(|mode| mode != "free");
        let tiling = desktop.and_then(tiling_of);
        if tiled && tiling.is_none() {
            b.report.left("Workspace", "its tiling arrangement (the tiled layout has no counterpart: its items are at their free places on a free canvas)");
        }
        let trashed = trash
            .and_then(|t| t.get(&id.to_string()))
            .and_then(Json::as_u64)
            .map(|s| i64::try_from(s.min(u64::MAX / 1_000) * 1_000).unwrap_or(i64::MAX));
        b.by_id.insert(id, b.workspaces.len());
        b.workspaces.push((
            workspace,
            trashed,
            Gathered {
                pid,
                tiled,
                free,
                minimised: ids("minimized"),
                maximised: ids("maximized"),
                groups: BTreeMap::new(),
                items: Vec::new(),
                by_layout: HashMap::new(),
                tiling,
            },
        ));
    }
    if b.workspaces.is_empty() {
        return Err("it holds no workspace that reads".to_owned());
    }
    if b.workspaces.iter().all(|(_, trashed, _)| trashed.is_some()) {
        b.workspaces[0].1 = None;
    }
    b.areas(&root);
    b.sands(&root);
    b.castles(&root);
    b.media(&root);
    if root
        .get("physical_workspaces")
        .and_then(Json::as_array)
        .is_some_and(|p| !p.is_empty())
    {
        b.report.left("Workspace", "its physical surfaces");
    }
    let workspaces = b
        .workspaces
        .into_iter()
        .map(|(workspace, trashed, mut gathered)| {
            gathered.items.sort_by_key(|(order, _, _)| *order);
            let arrangement = gathered.tiling.map(|(mode, gap, columns)| Arrangement {
                mode,
                gap,
                columns: columns
                    .into_iter()
                    .map(|(width, ids)| TileColumn {
                        width,
                        tiles: ids
                            .iter()
                            .filter_map(|id| gathered.by_layout.get(id))
                            .map(|pid| Tile {
                                members: vec![*pid],
                                active: 0,
                                height: HeightSpec::Auto(1.0),
                            })
                            .collect(),
                    })
                    .filter(|c| !c.tiles.is_empty())
                    .collect(),
                saved_camera: Some(workspace.cameras.flat),
                ..Arrangement::default()
            });
            PlannedWorkspace {
                workspace,
                trashed,
                groups: gathered.groups.into_values().collect(),
                items: gathered
                    .items
                    .into_iter()
                    .map(|(_, name, new)| (name, new))
                    .collect(),
                arrangement,
            }
        })
        .collect();
    Ok(Plan {
        workspaces,
        report: b.report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placement(order: i32) -> Json {
        serde_json::json!({ "order": order, "pinned": null })
    }

    /// A small document: two workspaces (the second in the trash), a Square with a text, a pinned
    /// Todo, a Protein Castle, a drawn Area, a free Record card, an Overview and a Sand of a kind
    /// nobody knows.
    fn document() -> Json {
        serde_json::json!({
            "active": 1,
            "workspaces": [
                { "id": 1, "name": "Home", "center": [100.0, -50.0], "zoom": 0.5 },
                { "id": 7, "name": "Old plans", "center": [0.0, 0.0], "zoom": 1.0 }
            ],
            "deleted_workspaces": { "7": 1_700_000_000u64 },
            "sands": [
                { "kind": "Square", "workspace": 1, "position": [10.0, 20.0], "size": [200.0, 100.0], "placement": placement(3),
                  "texts": [{ "area": { "editable": true, "offset": [16.0, 16.0], "size": [100.0, 40.0], "overflow": "Grow" }, "text": "hello" }] },
                { "kind": "Todo", "workspace": 1, "position": [500.0, 0.0], "size": [520.0, 540.0],
                  "placement": { "order": 1, "pinned": { "anchor": [1.0, 0.5], "scale": 2.0 } },
                  "todo": { "protein": "focus", "show_ids": true, "draft": "buy milk" } },
                { "kind": "Overview", "workspace": 1, "position": [0.0, 0.0], "size": [10.0, 10.0], "placement": placement(0) },
                { "kind": "Hologram", "workspace": 1, "position": [0.0, 0.0], "size": [10.0, 10.0], "placement": placement(0) },
                { "kind": "Terminal", "workspace": 7, "position": [1.0, 2.0], "size": [640.0, 400.0], "placement": placement(0) }
            ],
            "records": [{ "uid": "r_1", "workspace": 1, "position": [0.0, 0.0], "size": [320.0, 120.0] }],
            "proteins": [{ "workspace": 1, "position": [-300.0, 0.0], "size": [700.0, 500.0], "placement": placement(2),
                           "draft": { "name": "Tasks", "slug": "tasks", "query": { "source": "record", "where": [{ "all": [] }] } } }],
            "areas": [{ "workspace": 1, "placement": placement(-5), "area": {
                "id": "aa", "name": "Inbox", "enabled": true, "include_right_edge": false, "attraction_enabled": true, "changes_enabled": true,
                "change_filter": null, "color": [10, 20, 30], "opacity": 0.5, "center": [0.0, 400.0], "size": [400.0, 300.0], "depth": 10.0,
                "target": { "Point": [5.0, -5.0] }, "shape": { "Polygon": [[-0.5, -0.5], [0.5, -0.5], [0.0, 0.5], [-0.5, -0.5]] },
                "direction": "Repel", "strength": 800.0, "reach": { "mode": "Limited", "shape": "Square", "radius": 12.0 },
                "rules": [], "match_all": true, "sorting": { "horizontal": true, "reverse": false, "strength": 50.0 },
                "immunity": "Containment", "scale": 1.5, "force_mode": "Newtonian", "hole": true } }]
        })
    }

    fn imported(doc: &Json) -> (Scene, Report) {
        let planned = plan(&serde_json::to_vec(doc).expect("JSON")).expect("a document that reads");
        let mut scene = Scene::new();
        let mut ops = Vec::new();
        let report = apply(&mut scene, planned, &mut ops);
        scene.check().expect("a scene that holds together");
        let mut again = Scene::new();
        for op in &ops {
            again.apply(op).expect("an operation that applies again");
        }
        assert_eq!(again, scene);
        (scene, report)
    }

    fn kind_of(p: &Placement) -> &str {
        match &p.content {
            Content::Native { kind } => kind,
            Content::Area => "area",
            _ => "other",
        }
    }

    fn setting<'a>(scene: &'a Scene, pid: Pid, key: &str) -> Option<&'a Value> {
        scene.settings.get(&(pid, Text::from(key)))
    }

    #[test]
    fn workspaces_come_with_their_names_order_camera_and_trash() {
        let (scene, report) = imported(&document());
        let spaces = scene.workspaces_in_order();
        assert_eq!(
            spaces.iter().map(|w| &*w.name).collect::<Vec<_>>(),
            ["Home", "Old plans"]
        );
        assert_eq!(report.workspaces, 2);
        let home = spaces[0];
        assert_eq!(home.cameras.flat.centre.to_units(), [100.0, -50.0, 0.0]);
        assert_eq!(home.cameras.flat.zoom, 0.5);
        assert_eq!(crate::trash::trashed_at(&scene, home.pid), None);
        assert_eq!(
            crate::trash::trashed_at(&scene, spaces[1].pid),
            Some(1_700_000_000_000)
        );
        assert_eq!(
            spaces[1].z_order.len(),
            1,
            "the trashed workspace keeps its Terminal"
        );
    }

    #[test]
    fn items_come_as_their_new_kinds_in_their_layer_order() {
        let (scene, report) = imported(&document());
        let home = scene.workspaces_in_order()[0];
        let kinds: Vec<&str> = home
            .z_order
            .iter()
            .map(|pid| kind_of(&scene.placements[pid]))
            .collect();
        assert_eq!(
            kinds,
            [
                "area",
                "todo",
                crate::records::PROTEIN,
                crate::sands::SQUARE
            ]
        );
        assert_eq!(report.items, 5);
        let square = &scene.placements[&home.z_order[3]];
        assert_eq!(
            (square.pos.to_units(), square.natural),
            ([10.0, 20.0, 0.0], [200.0, 100.0])
        );
        assert_eq!(&*square.summary.title, "Square");
        let Some(Value::Text(areas)) = setting(&scene, square.pid, crate::sands::key::AREAS) else {
            panic!("the Square's text areas")
        };
        let areas = sand::areas_from_json(areas);
        assert_eq!(areas.len(), 1);
        assert_eq!(
            (
                &*areas[0].text,
                areas[0].editable,
                areas[0].rect,
                areas[0].overflow
            ),
            (
                "hello",
                true,
                Some([16.0, 16.0, 100.0, 40.0]),
                TextOverflow::Grow
            )
        );
    }

    #[test]
    fn a_pin_keeps_the_items_centre_where_it_sat() {
        let (scene, _) = imported(&document());
        let home = scene.workspaces_in_order()[0];
        let todo = &scene.placements[&home.z_order[1]];
        assert_eq!(
            todo.pin,
            Some(Pin {
                anchor: [1.0, 0.5],
                offset: [520.0, 0.0],
                scale: 2.0
            })
        );
        assert_eq!(
            setting(
                &scene,
                todo.pid,
                crate::component_settings::key::TODO_PROTEIN
            ),
            Some(&Value::Text("focus".into()))
        );
        assert_eq!(
            setting(
                &scene,
                todo.pid,
                crate::component_settings::key::TODO_SHOW_IDS
            ),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            setting(
                &scene,
                todo.pid,
                crate::component_settings::key::TODO_NEW_TASK
            ),
            Some(&Value::Text("buy milk".into()))
        );
    }

    #[test]
    fn a_protein_castle_keeps_its_draft() {
        let (scene, _) = imported(&document());
        let home = scene.workspaces_in_order()[0];
        let castle = home.z_order[2];
        assert_eq!(
            setting(&scene, castle, crate::records::PROTEIN_NAME),
            Some(&Value::Text("Tasks".into()))
        );
        assert_eq!(
            setting(&scene, castle, crate::records::PROTEIN_SLUG),
            Some(&Value::Text("tasks".into()))
        );
        let Some(Value::Text(query)) = setting(&scene, castle, crate::records::PROTEIN_QUERY)
        else {
            panic!("the query")
        };
        assert_eq!(
            serde_json::from_str::<Json>(query).expect("JSON")["source"],
            "record"
        );
    }

    #[test]
    fn an_area_comes_with_its_shape_and_settings() {
        let (scene, _) = imported(&document());
        let home = scene.workspaces_in_order()[0];
        let pid = home.z_order[0];
        let (p, area) = (&scene.placements[&pid], &scene.areas[&pid]);
        assert_eq!(
            (p.pos.to_units(), p.natural),
            ([0.0, 400.0, 0.0], [400.0, 300.0])
        );
        assert!(area.right_edge_outside && area.enabled);
        assert_eq!(area.reach, lince_scene::Reach::Square { radius: 12.0 });
        assert_eq!(
            area.shape,
            lince_scene::Shape::Polygon(Arc::from(vec![
                [-200.0, -150.0],
                [200.0, -150.0],
                [0.0, 150.0]
            ]))
        );
        let settings: Vec<(Text, Value)> = scene
            .settings_of(pid)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let spec = crate::areas::from_saved(&p.summary.title, p.natural, Some(area), &settings);
        assert_eq!(&*spec.name, "Inbox");
        assert_eq!(
            spec.pull,
            Some(ui::Pull {
                repel: true,
                newtonian: true,
                strength: 800.0
            })
        );
        assert_eq!(spec.target, Some([5.0, -5.0]));
        assert_eq!(
            spec.sort,
            Some(ui::Sorting {
                vertical: false,
                reversed: false,
                strength: 50.0
            })
        );
        assert_eq!(
            (spec.scale, spec.immunity, spec.hole),
            (1.5, Immunity::Containment, true)
        );
        assert_eq!(spec.background, Some([10, 20, 30, 128]));
        assert!(
            crate::areas::is_drawn(&settings),
            "restored with its workspace"
        );
    }

    #[test]
    fn what_has_no_counterpart_is_counted_not_guessed() {
        let (_, report) = imported(&document());
        assert_eq!(report.skipped(), 3);
        assert_eq!(
            (
                report.skipped_of("Record card"),
                report.skipped_of("Overview"),
                report.skipped_of("Sand of an unknown kind")
            ),
            (1, 1, 1)
        );
        assert_eq!(
            report.notice(),
            format!(
                "Imported 2 workspaces and 5 items from the previous interface; 3 items were not carried over. The list is in {LIST_FILE}, in Lince's data directory."
            )
        );
        let list = report.list(Path::new("/somewhere/interface.json"));
        assert!(
            list.contains("1 × Record card: a free Record card has no kind"),
            "{list}"
        );
        assert!(list.contains("1 × Terminal: its saved state"), "{list}");
    }

    #[test]
    fn every_new_kind_is_one_the_store_adds() {
        let known = |kind: &str| crate::store::KINDS.iter().any(|e| e.kind == kind);
        for old in [
            "Square",
            "Kamalie",
            "Text",
            "EditableText",
            "Operation",
            "WorkTimer",
            "AccessControl",
            "Visibility",
            "Trust",
            "HandCamera",
            "Video",
            "Sync",
            "Freedoom",
            "Terminal",
            "Configuration",
            "Organ",
            "Todo",
            "Ontology",
        ] {
            let kind = sand_kind(old).expect("a kind");
            assert!(known(kind), "{old} → {kind}");
            assert_ne!(sand_name(old), "Sand of an unknown kind");
        }
        for l in LISTS {
            if let Ok(kind) = l.kind {
                assert!(known(kind), "{} → {kind}", l.key);
            }
        }
        assert!(known(crate::sands::LINK) && known(crate::sands::IMAGE));
    }

    #[test]
    fn a_tiled_or_maximised_item_comes_back_at_its_free_place() {
        let id: Vec<u8> = (1..=16).collect();
        let mut doc = document();
        doc["workspaces"][0]["desktop"] = serde_json::json!({ "mode": "scrolling-columns", "minimized": [id], "items": [{ "id": id, "free": { "origin": [1000.0, 2000.0], "size": [300.0, 200.0] }, "floating": true }] });
        doc["sands"][0]["placement"]["layout"] = serde_json::json!({ "id": id });
        let (scene, report) = imported(&doc);
        let home = scene.workspaces_in_order()[0];
        let square = &scene.placements[&home.z_order[3]];
        assert_eq!(
            (square.pos.to_units(), square.natural),
            ([1150.0, 2100.0, 0.0], [300.0, 200.0])
        );
        assert!(
            square
                .flags
                .has(PlacementFlags::FLOATING | PlacementFlags::MINIMISED)
                && !square.flags.has(PlacementFlags::MAXIMISED)
        );
        assert_eq!(
            (home.arrangement.mode, home.arrangement.columns.len()),
            (TileMode::Columns, 0),
            "scrolling columns; every member takes a column of its own at load"
        );
        assert_eq!(
            home.arrangement.saved_camera,
            Some(home.cameras.flat),
            "turning tiling off goes back to the workspace's camera"
        );
        assert!(!report.list(Path::new("x")).contains("tiling arrangement"));
    }

    #[test]
    fn scrolling_columns_keep_their_columns_and_the_old_tiled_layout_is_listed() {
        let (square, todo): (Vec<u8>, Vec<u8>) = ((1..=16).collect(), (21..=36).collect());
        let mut doc = document();
        doc["workspaces"][0]["desktop"] = serde_json::json!({ "mode": "scrolling-columns", "gap": 12.0, "columns": [
            { "items": [square.clone(), todo.clone()], "width": { "fraction": [1, 3] }, "maximized": false },
            { "items": [vec![99u8; 16]], "width": "two-thirds", "maximized": false }
        ] });
        doc["workspaces"][1]["desktop"] = serde_json::json!({ "mode": "tiled" });
        doc["sands"][0]["placement"]["layout"] = serde_json::json!({ "id": square });
        doc["sands"][1]["placement"]["layout"] = serde_json::json!({ "id": todo });
        let (scene, report) = imported(&doc);
        let spaces = scene.workspaces_in_order();
        let a = &spaces[0].arrangement;
        assert_eq!((a.mode, a.gap), (TileMode::Columns, 12.0));
        assert_eq!(
            a.columns.len(),
            1,
            "a column of items that are not there goes"
        );
        assert!(
            matches!(a.columns[0].width, WidthSpec::Fraction(f) if (f - 1.0 / 3.0).abs() < 1e-6)
        );
        let members: Vec<&str> = a.columns[0]
            .tiles
            .iter()
            .map(|t| kind_of(&scene.placements[&t.members[0]]))
            .collect();
        assert_eq!(members, [crate::sands::SQUARE, "todo"]);
        assert_eq!(spaces[1].arrangement.mode, TileMode::Off);
        assert!(report.list(Path::new("x")).contains(
            "1 × Workspace: its tiling arrangement (the tiled layout has no counterpart"
        ));
    }

    #[test]
    fn grouped_items_stay_one_group() {
        let group: Vec<u8> = vec![9; 16];
        let mut doc = document();
        doc["sands"][0]["placement"]["group"] = serde_json::json!(group);
        doc["sands"][1]["placement"]["group"] = serde_json::json!(group);
        let (scene, _) = imported(&doc);
        let home = scene.workspaces_in_order()[0];
        let (todo, square) = (
            &scene.placements[&home.z_order[1]],
            &scene.placements[&home.z_order[3]],
        );
        assert!(todo.group.is_some() && todo.group == square.group);
        assert_eq!(scene.groups.len(), 1);
    }

    #[test]
    fn a_kanbans_columns_come_with_it_and_a_protein_that_does_not_read_is_counted() {
        let mut doc = document();
        doc["kanbans"] = serde_json::json!([{ "workspace": 1, "position": [0.0, 0.0], "size": [4760.0, 720.0], "board": { "source": "src", "columns": [{ "area": "aa" }] } }]);
        let mut protein = doc["areas"][0].clone();
        protein["area"]["id"] = "bb".into();
        protein["area"]["protein"] = serde_json::json!({ "record_cards": true });
        doc["areas"]
            .as_array_mut()
            .expect("the Areas")
            .push(protein);
        let (scene, report) = imported(&doc);
        assert!(
            scene.areas.is_empty(),
            "the column comes with its Kanban; the Protein without a query is left out"
        );
        assert_eq!(report.skipped_of("Protein Area"), 1);
        assert!(scene.placements.values().any(|p| kind_of(p) == "kanban"));
    }

    const UID: &str = "r_01JABCDEFGHJKMNPQRSTVWXYZ0";

    /// The document with its one Area given the Protein `protein` over the old defaults.
    fn with_protein(protein: Json) -> Json {
        let mut config = serde_json::json!({
            "record_cards": false, "placement": "Source", "spawn_targets": [], "settling_ticks": 120, "closest_end_date": false,
            "enabled": true, "source": "Local", "bindings": [], "width": 320.0, "gap": 16.0, "columns": 1, "delete_button": false,
            "grouping": { "horizontal": null, "vertical": null },
            "draft": { "name": "Tasks", "slug": "tasks", "query": { "source": "record", "where": [{ "all": [] }], "limit": 50 } }
        });
        for (key, value) in protein.as_object().expect("an object") {
            config[key.as_str()] = value.clone();
        }
        let mut doc = document();
        doc["areas"][0]["area"]["protein"] = config;
        doc
    }

    fn only_area(scene: &Scene) -> (Pid, Vec<(Text, Value)>) {
        let pid = *scene.areas.keys().next().expect("one Area");
        (
            pid,
            scene
                .settings_of(pid)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        )
    }

    fn text_of<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a str> {
        settings
            .iter()
            .find(|(k, _)| &**k == key)
            .and_then(|(_, v)| {
                if let Value::Text(t) = v {
                    Some(&**t)
                } else {
                    None
                }
            })
    }

    #[test]
    fn a_protein_area_comes_as_a_drawn_area_made_a_protein_area() {
        let column = format!("schema:{UID}:due");
        let doc = with_protein(serde_json::json!({
            "columns": 3, "gap": 8.0, "width": 400.0, "closest_end_date": true, "delete_button": true,
            "grouping": { "horizontal": { "property": "kind" }, "vertical": null },
            "bindings": [
                { "property": "head", "square": true, "editable": false, "width": 200.0, "height": 40.0, "overflow": "Clip" },
                { "property": column, "square": false, "editable": false, "width": 280.0, "height": 40.0, "overflow": "ScrollDown" },
                { "property": "nonsense", "square": false, "editable": false, "width": 280.0, "height": 40.0, "overflow": "ScrollDown" }
            ]
        }));
        let (scene, report) = imported(&doc);
        let (pid, settings) = only_area(&scene);
        let p = &scene.placements[&pid];
        assert_eq!(
            (p.pos.to_units(), p.natural, &*p.summary.title),
            ([0.0, 400.0, 0.0], [400.0, 300.0], "Inbox")
        );
        assert!(
            crate::areas::is_drawn(&settings),
            "a drawn Area, with its force and shape"
        );
        let query: protein::Protein = serde_json::from_str(
            text_of(&settings, crate::records::AREA_PROTEIN).expect("its query"),
        )
        .expect("a query the backend takes");
        assert_eq!(
            (query.source, query.limit, query.fields),
            (protein::Source::Record, Some(50), None)
        );
        let def = crate::components::protein_def_of(
            &p.summary.title,
            |key| settings.iter().find(|(k, _)| &**k == key).map(|(_, v)| v),
            7,
            crate::fixtures::CARD,
        )
        .expect("a Protein Area");
        assert_eq!(
            (
                def.columns,
                def.gap,
                def.card.width,
                def.closest_date,
                def.card.delete,
                def.record_cards
            ),
            (3, 8.0, 400.0, true, true, false)
        );
        assert_eq!(
            (def.view, def.group_x.as_deref(), def.group_y),
            (lince_components::protein::View::Cards, Some("kind"), None)
        );
        assert_eq!(
            def.card.properties.len(),
            1,
            "the extension column is the Area's, the unknown field is left out"
        );
        assert_eq!(
            (
                &*def.card.properties[0].field,
                def.card.properties[0].size,
                def.card.properties[0].fit
            ),
            ("head", [200.0, 40.0], lince_components::card::Fit::Clip)
        );
        assert_eq!(
            text_of(&settings, crate::records::AREA_COLUMNS),
            Some(format!("[\"{column}\"]").as_str())
        );
        assert_eq!(
            text_of(&settings, crate::records::AREA_RULES),
            None,
            "not a relation view"
        );
        assert!(
            report
                .list(Path::new("x"))
                .contains("1 × Protein Area: a card field the new cards do not have"),
            "{}",
            report.list(Path::new("x"))
        );
    }

    #[test]
    fn a_relation_castle_keeps_its_view_and_colour_rules() {
        let rules = serde_json::json!({ "rules": [{
            "name": "Heavy", "enabled": true, "target": "Card", "mode": "All",
            "conditions": [{ "Quantity": { "record": "Record", "comparison": { "operator": "AtLeast", "value": "5", "upper": "10", "include_lower": true, "include_upper": true }, "unit": { "Exact": "kg" } } }],
            "colors": { "background": { "Token": "Warning" }, "text": { "Specific": [1, 2, 3, 255] }, "border": null, "link": null }
        }] });
        let mut doc =
            with_protein(serde_json::json!({ "relations": true, "relation_styles": rules }));
        doc["areas"][0]["area"]["graph_layout"] = serde_json::json!({ "enabled": true, "center": 1.6, "repulsion": 3200.0, "link_spacing": 110.0, "clearance": 24.0, "cooling": 0.48 });
        let (scene, report) = imported(&doc);
        let (pid, settings) = only_area(&scene);
        let query: protein::Protein = serde_json::from_str(
            text_of(&settings, crate::records::AREA_PROTEIN).expect("its query"),
        )
        .expect("a query");
        assert!(
            query.include.links.is_some(),
            "a relation view asks for its links"
        );
        let def = crate::components::protein_def_of(
            &scene.placements[&pid].summary.title,
            |key| settings.iter().find(|(k, _)| &**k == key).map(|(_, v)| v),
            7,
            crate::fixtures::CARD,
        )
        .expect("a Protein Area");
        assert_eq!(
            (def.view, def.arrows),
            (lince_components::protein::View::Relation, true)
        );
        let saved = lince_records::relation::from_json(
            text_of(&settings, crate::records::AREA_RULES).expect("its rules"),
        )
        .expect("rules the new view takes");
        assert_eq!(saved.len(), 1);
        assert_eq!(
            saved[0].colours.background,
            Some(lince_records::relation::Colour::Token(3)),
            "Warning is the fourth theme colour"
        );
        assert_eq!(
            saved[0].colours.text,
            Some(lince_records::relation::Colour::Specific([1, 2, 3, 255]))
        );
        assert!(
            !report.list(Path::new("x")).contains("graph layout"),
            "the default layout is the new one's"
        );
    }

    #[test]
    fn a_record_castle_comes_as_its_records_view() {
        let one =
            serde_json::json!({ "source": "record", "where": [{ "uid_eq": UID }], "limit": 1 });
        let mut doc = with_protein(
            serde_json::json!({ "record_cards": true, "fiote": true, "draft": { "name": "", "slug": "", "query": one } }),
        );
        let mut command = doc["areas"][0].clone();
        command["area"]["id"] = "cc".into();
        command["area"]["name"] = "Build".into();
        command["area"]["protein"]["fiote"] = false.into();
        command["area"]["protein"]["command"] =
            serde_json::json!({ "cwd": "/tmp/project", "show_output": false });
        doc["areas"]
            .as_array_mut()
            .expect("the Areas")
            .push(command);
        let (scene, report) = imported(&doc);
        assert!(scene.areas.is_empty(), "a Record's view is not an Area");
        let home = scene.workspaces_in_order()[0];
        let of = |kind: &str| {
            home.z_order
                .iter()
                .map(|pid| &scene.placements[pid])
                .find(|p| kind_of(p) == kind)
                .expect(kind)
        };
        let fiote = of(crate::records::RECORD_VIEW);
        assert_eq!(
            (&*fiote.summary.title, fiote.natural),
            ("Inbox", [400.0, 300.0])
        );
        assert_eq!(
            setting(&scene, fiote.pid, crate::records::UID),
            Some(&Value::Text(UID.into()))
        );
        assert_eq!(
            setting(&scene, fiote.pid, crate::records::FIOTE),
            Some(&Value::Bool(true))
        );
        let command = of(crate::files::COMMAND);
        assert_eq!(&*command.summary.title, "Build");
        assert_eq!(
            setting(&scene, command.pid, crate::files::key::UID),
            Some(&Value::Text(UID.into()))
        );
        assert_eq!(
            setting(&scene, command.pid, crate::files::key::CWD),
            Some(&Value::Text("/tmp/project".into()))
        );
        assert_eq!(
            setting(&scene, command.pid, crate::files::key::SHOW_OUTPUT),
            Some(&Value::Bool(false))
        );
        assert!(
            report
                .list(Path::new("x"))
                .contains("Fiote Castle: its Area's force"),
            "{}",
            report.list(Path::new("x"))
        );
    }

    #[test]
    fn another_organs_protein_area_is_skipped_with_that_reason() {
        let doc = with_protein(serde_json::json!({ "source": { "Organ": "o_far" } }));
        let (scene, report) = imported(&doc);
        assert!(scene.areas.is_empty());
        assert_eq!(report.skipped_of("Protein Area"), 1);
        assert!(
            report
                .list(Path::new("x"))
                .contains("another Organ's Records")
        );
    }

    #[test]
    fn a_drawn_areas_filter_changes_and_creation_defaults_come_with_it() {
        let mut doc = document();
        let a = &mut doc["areas"][0]["area"];
        a["rules"] = serde_json::json!([{ "property": "Slug", "value": "inbox" }, { "property": "Kind", "value": "task" }]);
        a["match_all"] = false.into();
        a["changes_enabled"] = false.into();
        a["changes"] = serde_json::json!({ "enter": { "quantity": "+=1", "assert": ["next"], "retract": [], "assign": ["ana"], "unassign": [] }, "leave": { "quantity": null, "assert": [], "retract": ["next"] } });
        a["creation"] = serde_json::json!({ "file_origin": "personal", "assertions": [{ "predicate": "todo", "object": null, "quantity": "2", "unit": "h" }, { "predicate": "for", "object": "r_x", "quantity": null, "unit": null }] });
        let mut titled = doc["areas"][0].clone();
        titled["area"]["id"] = "dd".into();
        titled["area"]["rules"] =
            serde_json::json!([{ "property": "Title", "value": "Groceries" }]);
        titled["area"]["changes"] = serde_json::json!({ "enter": { "quantity": "/=0", "assert": [], "retract": [] }, "leave": { "quantity": null, "assert": [], "retract": [] } });
        titled["area"]["creation"] =
            serde_json::json!({ "file_origin": "Not An Origin", "assertions": [] });
        doc["areas"].as_array_mut().expect("the Areas").push(titled);
        let (scene, report) = imported(&doc);
        let home = scene.workspaces_in_order()[0];
        let spec_of = |pid: &Pid| {
            let settings: Vec<(Text, Value)> = scene
                .settings_of(*pid)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            crate::areas::from_saved(
                &scene.placements[pid].summary.title,
                scene.placements[pid].natural,
                scene.areas.get(pid),
                &settings,
            )
        };
        let areas: Vec<&Pid> = home
            .z_order
            .iter()
            .filter(|pid| scene.areas.contains_key(pid))
            .collect();
        assert_eq!(areas.len(), 2);
        let first = spec_of(areas[0]);
        let filter: Json = serde_json::from_str(&first.filter).expect("a Protein");
        assert_eq!(
            filter["where"],
            serde_json::json!([{ "any": [{ "slug_eq": "inbox" }, { "kind_eq": "task" }] }])
        );
        assert!(!first.changes_on);
        assert_eq!(
            (
                first.changes.enter.quantity.as_str(),
                &first.changes.enter.assert[..],
                &first.changes.enter.assign[..]
            ),
            ("+=1", &["next".to_owned()][..], &["ana".to_owned()][..])
        );
        assert_eq!(first.changes.leave.retract, ["next"]);
        assert_eq!(&*first.creation.origin, "personal");
        let entries: Vec<Json> = first
            .creation
            .assertions
            .iter()
            .map(|e| serde_json::from_str(e).expect("an entry"))
            .collect();
        assert_eq!(
            (
                &entries[0]["concept"],
                &entries[0]["amount"],
                &entries[0]["unit"]
            ),
            (&Json::from("todo"), &Json::from("2"), &Json::from("h"))
        );
        assert_eq!(
            (&entries[1]["target"], &entries[1]["address"]),
            (&Json::from("r_x"), &Json::Null)
        );
        let second = spec_of(areas[1]);
        assert!(
            second.filter.starts_with("canvas.kanban.properties "),
            "{}",
            second.filter
        );
        assert!(second.changes.is_empty() && second.creation.is_empty());
        let list = report.list(Path::new("x"));
        assert!(
            list.contains("its Record changes (they do not read")
                && list.contains("its defaults for new Records"),
            "{list}"
        );
    }

    #[test]
    fn castles_keep_what_their_new_components_save_the_same_way() {
        let mut doc = document();
        let at = |n: f64| serde_json::json!({ "workspace": 1, "position": [n, 0.0], "size": [400.0, 300.0], "placement": placement(10) });
        let with = |n: f64, key: &str, state: Json| {
            let mut v = at(n);
            v[key] = state;
            v
        };
        doc["karma_castles"] = serde_json::json!([with(
            1.0,
            "castle",
            serde_json::json!({ "draft": null, "search": "daily", "edits": [], "schedule": null })
        )]);
        doc["calendars"] = serde_json::json!([with(
            2.0,
            "calendar",
            serde_json::json!({ "year": 2026, "month": 9, "start": "1970-01-02", "end": "1970-01-11", "selecting_end": true, "area": null, "timezone": "America/Sao_Paulo" })
        )]);
        doc["instincts"] = serde_json::json!([with(
            3.0,
            "instinct",
            serde_json::json!({ "page": "Areas" })
        )]);
        doc["assertions"] = serde_json::json!([{ "frame": at(4.0), "castle": { "selection": { "predicate": "c_needs", "name": "needs" } } }]);
        let strokes = serde_json::json!({ "width": 640, "height": 400, "strokes": [{ "points": [[1.0, 2.0], [30.0, 40.0]], "color": [1, 2, 3, 255], "width": 4.0 }] });
        doc["drawings"] = serde_json::json!([with(5.0, "drawing", strokes.clone())]);
        doc["explorers"] = serde_json::json!([with(
            6.0,
            "castle",
            serde_json::json!({ "roots": ["/home/someone"], "grid": true, "ignored": false })
        )]);
        doc["editors"] = serde_json::json!([with(
            7.0,
            "castle",
            serde_json::json!({ "explorer": { "roots": [], "grid": false, "ignored": true }, "paths": [], "active": null, "settings": { "autosave_seconds": 5 }, "language_tools": { "rust": { "server": ["rust-analyzer"], "formatter": [], "linter": [] } } })
        )]);
        doc["documents"] = serde_json::json!([with(
            8.0,
            "castle",
            serde_json::json!({ "path": "/home/someone/a.pdf", "positions": {}, "zoom": 1.5 })
        )]);
        doc["extension_sands"] = serde_json::json!([with(
            9.0,
            "settings",
            serde_json::json!({ "mode": "Editor", "record": UID, "source": "Local", "schema": null, "field": null })
        )]);
        let mut source = doc["areas"][0].clone();
        source["area"]["id"] = "src".into();
        source["area"]["protein"] = serde_json::json!({ "source": "Local", "draft": { "name": "Tasks", "slug": "", "query": { "source": "record", "where": [{ "kind_eq": "task" }] } } });
        doc["areas"].as_array_mut().expect("the Areas").push(source);
        doc["kanbans"] = serde_json::json!([with(
            10.0,
            "board",
            serde_json::json!({ "source": "src", "columns": [] })
        )]);
        let (scene, report) = imported(&doc);
        let home = scene.workspaces_in_order()[0];
        let of = |kind: &str| {
            home.z_order
                .iter()
                .copied()
                .find(|pid| kind_of(&scene.placements[pid]) == kind)
                .expect(kind)
        };
        let text = |pid: Pid, key: &str| match setting(&scene, pid, key) {
            Some(Value::Text(t)) => Some(t.to_string()),
            _ => None,
        };
        assert_eq!(
            text(of(crate::life::KARMA), crate::life::key::KARMA_FILTER).as_deref(),
            Some("daily")
        );
        let calendar = of(crate::boards::CALENDAR);
        let def = crate::boards::calendar_def(
            &scene
                .settings_of(calendar)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<Vec<_>>(),
            1,
        );
        assert_eq!(
            (def.month, def.start, def.end, def.setting_end, &*def.zone),
            (
                Some((2026, 9)),
                Some(1),
                Some(10),
                true,
                "America/Sao_Paulo"
            )
        );
        assert_eq!(
            text(of(crate::instinct::READER), crate::instinct::PAGE).as_deref(),
            Some("Areas")
        );
        assert_eq!(
            setting(
                &scene,
                of(crate::boards::ASSERTIONS),
                crate::boards::key::CHOSEN
            ),
            Some(&Value::List(Arc::from(vec![
                Value::Text("c_needs".into()),
                Value::Text("needs".into())
            ])))
        );
        let drawn: Json = serde_json::from_str(
            &text(of(crate::spaces::components::DRAWING), "drawing.strokes").expect("its strokes"),
        )
        .expect("JSON");
        assert_eq!(drawn, strokes);
        let explorer = of(crate::files::EXPLORER);
        assert_eq!(
            (
                setting(&scene, explorer, crate::files::key::GRID),
                setting(&scene, explorer, crate::files::key::IGNORED)
            ),
            (Some(&Value::Bool(true)), Some(&Value::Bool(false)))
        );
        let ide = of(crate::ide::KIND);
        assert_eq!(
            (
                setting(&scene, ide, crate::ide::key::IGNORED),
                setting(&scene, ide, crate::ide::key::AUTOSAVE)
            ),
            (Some(&Value::Bool(true)), Some(&Value::Int(5)))
        );
        assert!(text(ide, crate::ide::key::TOOLS).is_some_and(|t| t.contains("rust-analyzer")));
        assert_eq!(
            setting(
                &scene,
                of(crate::files::DOCUMENT),
                crate::files::key::DOC_ZOOM
            ),
            Some(&Value::Float(1.5))
        );
        assert_eq!(
            text(of(crate::records::EXTENSIONS), crate::records::UID).as_deref(),
            Some(UID)
        );
        let kanban: protein::Protein = serde_json::from_str(
            &text(of("kanban"), crate::component_settings::key::KANBAN_QUERY).expect("its query"),
        )
        .expect("a query");
        assert_eq!(kanban.source, protein::Source::Record);
        let list = report.list(Path::new("x"));
        assert!(
            list.contains("File Explorer Castle: its folders")
                && list.contains("Document Viewer Castle: its document"),
            "{list}"
        );
    }

    #[test]
    fn a_protein_filter_is_the_areas_filter() {
        let mut doc = document();
        doc["areas"][0]["area"]["filter"] = serde_json::json!({
            "enabled": true, "source": "Local", "closest_end_date": false,
            "draft": { "name": "Area filter", "slug": "", "query": { "source": "record", "where": [{ "kind_eq": "task" }], "limit": 100 } }
        });
        let (scene, _) = imported(&doc);
        let (pid, settings) = only_area(&scene);
        let spec = crate::areas::from_saved(
            &scene.placements[&pid].summary.title,
            scene.placements[&pid].natural,
            scene.areas.get(&pid),
            &settings,
        );
        let filter: protein::Protein = serde_json::from_str(&spec.filter).expect("a query");
        assert_eq!(filter.limit, None, "a filter asks for every match");
        assert!(
            matches!(&filter.filter[..], [protein::Predicate::KindEq(k)] if k == "task")
                || matches!(&filter.filter[..], [protein::Predicate::All(c)] if matches!(&c[..], [protein::Predicate::KindEq(k)] if k == "task"))
        );
    }

    #[test]
    fn a_document_that_does_not_read_imports_nothing() {
        for (bytes, why) in [
            (&b"not json at all"[..], "not readable JSON"),
            (b"[1, 2, 3]", "not a saved workspace document"),
            (br#"{"version": 9, "workspaces": [], "sands": [], "records": []}"#, "a version this import does not know"),
            (br#"{"workspaces": [{"id": 1, "name": "A", "center": [0, 0], "zoom": 1}]}"#, "not of the format"),
            (br#"{"workspaces": [{"id": 1, "name": "", "center": [0, 0], "zoom": 1}], "sands": [], "records": []}"#, "no workspace that reads"),
            (b"", "not readable JSON"),
        ] {
            let e = plan(bytes).expect_err("a refusal");
            assert!(e.contains(why), "{e}");
        }
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert!(plan(deep.as_bytes()).is_err());
    }

    #[test]
    fn hostile_values_are_left_out_without_a_panic() {
        let doc = serde_json::json!({
            "workspaces": [
                { "id": 1, "name": "A", "center": [0.0, 0.0], "zoom": 1.0, "desktop": { "mode": 7, "items": "x", "minimized": [[1, 2], "y", null] } },
                { "id": 1, "name": "Twin", "center": [0.0, 0.0], "zoom": 1.0 },
                { "id": 2, "name": "B", "center": [1e300, 0.0], "zoom": 1.0 },
                { "id": 3, "name": "C", "center": [0.0, 0.0], "zoom": 99.0 },
                "nonsense"
            ],
            "deleted_workspaces": { "1": 18_446_744_073_709_551_615u64, "x": "y" },
            "sands": [
                { "kind": "Square", "workspace": 1, "position": [1e300, 0.0], "size": [1.0, 1.0] },
                { "kind": "Square", "workspace": 1, "position": [0.0, 0.0], "size": [0.0, 1.0] },
                { "kind": "Square", "workspace": 1, "position": [0.0, 0.0], "size": [1e30, 1.0] },
                { "kind": "Square", "workspace": 1, "position": "here", "size": [1.0, 1.0] },
                { "kind": "Square", "workspace": 99, "position": [0.0, 0.0], "size": [1.0, 1.0] },
                { "kind": "Square", "workspace": -1, "position": [0.0, 0.0], "size": [1.0, 1.0] },
                { "kind": 5 }, 17, null,
                { "kind": "Square", "workspace": 1, "position": [0.0, 0.0], "size": [5.0, 5.0],
                  "placement": { "order": 1e99, "pinned": { "anchor": ["a"], "scale": 0 }, "group": [300], "layout": { "id": "z" }, "spatial": 4 },
                  "texts": [{ "area": { "offset": [-1.0, 0.0], "size": [1.0, 1.0] }, "text": "x" }, 3], "properties": [] }
            ],
            "records": [1, 2, 3],
            "areas": [{ "workspace": 1, "area": { "center": [0.0, 0.0], "size": [10.0, 10.0], "shape": { "Polygon": [[0.0, 0.0], [0.0, 0.0], [0.0, 0.0]] } } },
                      { "workspace": 1, "area": { "center": [0.0, 0.0], "size": [10.0, 10.0], "shape": "Square", "strength": 1e300, "scale": -4.0, "name": "x".repeat(500) } },
                      "area", { "area": 4 }],
            "proteins": { "not": "a list" },
            "media": [{ "sand": { "Sound": {} } }, { "sand": { "Link": { "url": 4 } }, "workspace": 1, "position": [0.0, 0.0], "size": [1.0, 1.0] }],
            "kanbans": [{ "board": { "columns": "x" } }]
        });
        let (scene, report) = imported(&doc);
        assert_eq!(scene.workspaces.len(), 1);
        assert_eq!(report.items, 3);
        assert!(
            scene
                .placements
                .values()
                .all(|p| p.pin.is_none() && p.group.is_none())
        );
        let area = scene
            .areas
            .keys()
            .next()
            .expect("the Area that kept its shape");
        assert_eq!(
            scene.placements[area].summary.title.chars().count(),
            ui::MAX_NAME
        );
        assert!(report.skipped() >= 12, "{}", report.list(Path::new("x")));
    }

    #[test]
    fn more_items_than_the_import_takes_are_counted() {
        let mut doc = document();
        let one = serde_json::json!({ "kind": "Terminal", "workspace": 1, "position": [0.0, 0.0], "size": [10.0, 10.0] });
        doc["sands"] = Json::Array(vec![one; MAX_ITEMS + 10]);
        doc["areas"] = serde_json::json!([]);
        doc["proteins"] = serde_json::json!([]);
        let planned = plan(&serde_json::to_vec(&doc).expect("JSON")).expect("a plan");
        assert_eq!(
            planned
                .workspaces
                .iter()
                .map(|w| w.items.len())
                .sum::<usize>(),
            MAX_ITEMS
        );
        assert_eq!(planned.report.skipped_of("Terminal"), 10);
    }

    #[test]
    fn the_first_start_imports_once_and_only_reads_the_old_file() {
        let dir = tempfile::tempdir().expect("a directory");
        let old = dir.path().join(OLD_FILE);
        let bytes = serde_json::to_vec_pretty(&document()).expect("JSON");
        std::fs::write(&old, &bytes).expect("the old file");
        let mut scene = Scene::new();
        let imported = first_start(dir.path(), &mut scene).expect("an import");
        assert_eq!(scene.workspaces.len(), 2);
        assert!(
            imported
                .notice
                .starts_with("Imported 2 workspaces and 5 items")
        );
        assert!(
            matches!(setting(&scene, Pid::NIL, DONE), Some(Value::Text(t)) if t.starts_with("imported 2 workspaces"))
        );
        assert_eq!(
            std::fs::read(&old).expect("still there"),
            bytes,
            "the old file is as it was"
        );
        let list = std::fs::read_to_string(dir.path().join(LIST_FILE)).expect("the list");
        assert!(list.contains("Not carried over:") && list.contains("interface.json"));
        let mut again = Scene::new();
        for op in &imported.ops {
            again.apply(op).expect("an operation");
        }
        assert_eq!(again, scene);
        assert!(first_start(dir.path(), &mut scene).is_none());
        let mut marked = Scene::new();
        marked
            .apply(&SceneOp::Setting {
                pid: Pid::NIL,
                key: Text::from(DONE),
                value: Some(Value::Text("imported".into())),
            })
            .expect("the mark");
        assert!(first_start(dir.path(), &mut marked).is_none());
        let empty = tempfile::tempdir().expect("a directory");
        let mut fresh = Scene::new();
        assert!(first_start(empty.path(), &mut fresh).is_none());
        assert!(fresh.settings.is_empty());
    }

    #[test]
    fn a_broken_file_says_so_and_leaves_the_scene_without_a_workspace() {
        let dir = tempfile::tempdir().expect("a directory");
        std::fs::write(dir.path().join(OLD_FILE), b"{ broken").expect("the old file");
        let mut scene = Scene::new();
        let imported = first_start(dir.path(), &mut scene).expect("a notice");
        assert!(
            scene.workspaces.is_empty() && scene.placements.is_empty(),
            "the caller makes Workspace 1"
        );
        assert!(
            imported
                .notice
                .starts_with("The previous interface's workspaces could not be imported")
        );
        assert_eq!(imported.ops.len(), 1, "only the mark");
        assert!(!dir.path().join(LIST_FILE).exists());
        assert!(
            first_start(dir.path(), &mut scene).is_none(),
            "not tried again"
        );
    }

    #[test]
    fn the_newest_snapshot_that_reads_is_the_state() {
        let dir = tempfile::tempdir().expect("a directory");
        let named = |name: &str| {
            let mut doc = document();
            doc["workspaces"][0]["name"] = name.into();
            serde_json::to_vec(&doc).expect("JSON")
        };
        std::fs::write(dir.path().join(OLD_FILE), named("Legacy")).expect("the legacy file");
        let snapshots = dir.path().join(OLD_SNAPSHOTS);
        std::fs::create_dir(&snapshots).expect("the snapshots");
        std::fs::write(snapshots.join("00000000000001000000.json"), named("Older"))
            .expect("a snapshot");
        std::fs::write(snapshots.join("00000000000002000000.json"), named("Newer"))
            .expect("a snapshot");
        std::fs::write(snapshots.join("00000000000003000000.json"), b"broken").expect("a snapshot");
        std::fs::write(snapshots.join("notes.json"), named("Not a snapshot")).expect("a file");
        let mut scene = Scene::new();
        first_start(dir.path(), &mut scene).expect("an import");
        assert_eq!(&*scene.workspaces_in_order()[0].name, "Newer");
    }
}
