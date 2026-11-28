//! The import of the previous interface's saved workspaces, once, on the product's first start.
//!
//! The previous interface (`crates/interface/src/native/workspace*`) kept everything it restored in
//! one JSON document. Its writer saved a stream of snapshots, `interface.snapshots/<20 digits>.json`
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
use lince_scene::{Area, Cameras, Content, FlatCamera, Group, MAX_SIZE, NewPlacement, NewWorkspace, Pid, Pin, Placement, PlacementFlags, Scene, SceneOp, Text, Value, Workspace, WorldPos, ZAt};
use lince_tools_sands::sand::{self, TextArea, TextOverflow};
use lince_tools_workspace::areas as ui;
use serde_json::Value as Json;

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
        *self.skipped.entry((kind.to_owned(), why.to_owned())).or_default() += 1;
    }

    fn left(&mut self, kind: &str, what: &str) {
        *self.left_out.entry((kind.to_owned(), what.to_owned())).or_default() += 1;
    }

    /// How many items (and workspaces) were not carried over.
    pub fn skipped(&self) -> usize {
        self.skipped.values().sum()
    }

    /// How many of `kind` were not carried over, whatever the reason.
    #[cfg(test)]
    pub fn skipped_of(&self, kind: &str) -> usize {
        self.skipped.iter().filter(|((k, _), _)| k == kind).map(|(_, n)| n).sum()
    }

    /// The one line the user is shown.
    pub fn notice(&self) -> String {
        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let mut line = format!("Imported {} and {} from the previous interface", plural(self.workspaces, "workspace", "workspaces"), plural(self.items, "item", "items"));
        match self.skipped() {
            0 => {}
            1 => line.push_str("; 1 item was not carried over"),
            k => line.push_str(&format!("; {k} items were not carried over")),
        }
        if self.skipped() > 0 || !self.left_out.is_empty() {
            line.push_str(&format!(". The list is in {LIST_FILE}, in Lince's data directory"));
        }
        line.push('.');
        line
    }

    /// The full list, as the text of [`LIST_FILE`].
    pub fn list(&self, source: &Path) -> String {
        let mut out = format!("Import of the previous interface's workspaces\nRead from: {}\n(that file was only read; it is still where it was)\n\n{}\n", source.display(), self.notice());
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
const NEVER: &str = "\nNever carried over: which workspace was shown (the first one opens), a workspace's tiling arrangement (its items come back at their free places), its 3D view, its background colours, the theme, the controls' settings, the shortcuts, per-item appearance, an item's elevation and rotation in 3D, physical workspaces, and an Area's filter rules, Record changes, creation defaults, sound and graph layout.\n";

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
            // The newest one's reason is the one said.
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
                (format!("imported {} workspaces and {} items; {} not carried over", report.workspaces, report.items, report.skipped()), report.notice())
            }
        }
        None => {
            let why = failure.unwrap_or_else(|| "it could not be read".to_owned());
            (format!("nothing: {why}"), format!("The previous interface's workspaces could not be imported: {why}. Lince starts with a new workspace."))
        }
    };
    let done = SceneOp::Setting { pid: Pid::NIL, key: Text::from(DONE), value: Some(Value::Text(Text::from(state.as_str()))) };
    if scene.apply(&done).is_ok() {
        ops.push(done);
    }
    Some(Imported { ops, notice: Arc::from(notice) })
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
            let dated = name.to_str().and_then(|n| n.strip_suffix(".json")).is_some_and(|d| d.len() == 20 && d.bytes().all(|b| b.is_ascii_digit()));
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
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("it could not be read ({e})"))?;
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
        let add = SceneOp::AddWorkspace(Box::new(NewWorkspace { workspace: w.workspace, settings: Vec::new() }));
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
            let op = SceneOp::Setting { pid, key: Text::from(crate::workspace::TRASHED), value: Some(Value::Int(at)) };
            if scene.apply(&op).is_ok() {
                ops.push(op);
            }
        }
        for group in w.groups {
            let op = SceneOp::AddGroup { group: Box::new(Group { pid: group, parent: None, name: None, orientation: None }), settings: Vec::new() };
            if scene.apply(&op).is_ok() {
                ops.push(op);
            }
        }
        for (name, mut new) in w.items {
            // A group the scene did not take: the item comes alone.
            if new.placement.group.is_some_and(|g| !scene.groups.contains_key(&g)) {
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

fn frame_at(workspace: Option<&Json>, position: Option<&Json>, size: Option<&Json>, placement: Option<&Json>) -> Result<Frame, &'static str> {
    let workspace = workspace.and_then(Json::as_u64).ok_or("its workspace does not read")?;
    let centre = numbers::<2>(position).filter(|c| c.iter().all(|x| x.abs() <= MAX_COORD)).ok_or("its position does not read or is out of range")?;
    let size = numbers::<2>(size).map(|s| [s[0] as f32, s[1] as f32]).filter(|s| s.iter().all(|x| x.is_finite() && *x > 0.0 && *x <= MAX_SIZE)).ok_or("its size does not read or is out of range")?;
    let p = placement.filter(|p| p.is_object());
    let get = |key: &str| p.and_then(|p| p.get(key)).filter(|v| !v.is_null());
    let pin = get("pinned").map(|pinned| match (numbers::<2>(pinned.get("anchor")), pinned.get("scale").and_then(Json::as_f64).filter(|s| s.is_finite())) {
        (Some(anchor), Some(scale)) => Some((anchor, scale)),
        _ => None,
    });
    Ok(Frame {
        workspace,
        centre,
        size,
        order: get("order").and_then(Json::as_i64).map_or(0, |o| o.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32),
        pin,
        group: id16(get("group")),
        layout: id16(get("layout").and_then(|l| l.get("id"))),
        world_pinned: flag(get("spatial").and_then(|s| s.get("world_pinned"))),
        follow_slope: flag(get("follow_slope")),
    })
}

/// The frame of an item that keeps it beside its state.
fn frame(v: &Json) -> Result<Frame, &'static str> {
    frame_at(v.get("workspace"), v.get("position"), v.get("size"), v.get("placement"))
}

/// The new pin of an item whose centre sat at fraction `anchor` of the screen at `scale`: the
/// same fraction as the new anchor (kept inside the screen), with the offset that puts the box's
/// centre, not its anchor point, there.
fn pin_of(anchor: [f64; 2], scale: f64, size: [f32; 2]) -> Option<Pin> {
    let a = [anchor[0].clamp(0.0, 1.0) as f32, anchor[1].clamp(0.0, 1.0) as f32];
    let scale = scale as f32;
    let pin = Pin { anchor: a, offset: [(a[0] - 0.5) * size[0] * scale, (a[1] - 0.5) * size[1] * scale], scale };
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
        "Visibility" => crate::spaces::tools::VISIBILITY,
        "Trust" => crate::trust::CASTLE,
        "HandCamera" => crate::media::hand::KIND,
        "Video" => crate::media::VIDEO_ENTRY.kind,
        "Sync" => crate::sync::SYNC.kind,
        "Freedoom" => crate::spaces::tools::FREEDOOM,
        "Terminal" => crate::terminal::KIND,
        "Configuration" => crate::spaces::tools::CONFIGURATION,
        "Organ" => crate::sync::ORGAN.kind,
        "Todo" => "todo",
        "Ontology" => crate::boards::ONTOLOGY,
        "Overview" => return Err("the overview is a command of the new interface, not an item"),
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

const fn list(key: &'static str, name: &'static str, kind: Result<&'static str, &'static str>) -> List {
    List { key, name, frame: None, kind }
}

/// The Castles' lists (the Sands, the media Sands and the Areas are read apart).
const LISTS: &[List] = &[
    list("proteins", "Protein Castle", Ok(crate::records::PROTEIN)),
    list("karma_castles", "Karma Castle", Ok(crate::life::KARMA)),
    list("simulations", "Simulation Castle", Ok(crate::spaces::tools::SIMULATION)),
    list("frequency_castles", "Frequency Castle", Ok(crate::life::FREQUENCY)),
    list("transfer_castles", "Transfer Castle", Ok(crate::sync::TRANSFERS.kind)),
    list("recorders", "Recorder Castle", Ok(crate::media::RECORDER_ENTRY.kind)),
    list("documents", "Document Viewer Castle", Ok(crate::files::DOCUMENT)),
    list("demeters", "Demeter Castle", Ok(crate::demeter::KIND)),
    list("drawings", "Drawing", Ok(crate::spaces::tools::DRAWING)),
    list("extension_sands", "Extension Editor", Ok(crate::records::EXTENSIONS)),
    list("editors", "IDE Castle", Ok(crate::ide::KIND)),
    list("explorers", "File Explorer Castle", Ok(crate::files::EXPLORER)),
    list("calendars", "Calendar", Ok(crate::boards::CALENDAR)),
    list("maps", "Map Castle", Ok(crate::spaces::tools::MAP)),
    list("kanbans", "Kanban", Ok("kanban")),
    list("instincts", "Instinct", Ok(crate::instinct::READER)),
    List { key: "assertions", name: "Assertion Castle", frame: Some("frame"), kind: Ok(crate::boards::ASSERTIONS) },
    List { key: "shaders", name: "Shader Castle", frame: Some("frame"), kind: Ok(crate::spaces::tools::SHADER) },
    list("source_views", "Source view", Err("a source view is opened from a reference in the new interface: open it again from its Record")),
    list("imports", "Imported 3D model", Err("its file stays with the previous interface: drop the model on the canvas again")),
    list("shader_editors", "WGSL extension editor", Err("an effect's editor is opened from its Record in the new interface")),
    list("terrain_effects", "Topology effect", Err("the 3D terrain of a workspace is not imported")),
    list("records", "Record card", Err("a free Record card has no kind in the new interface: Records are shown by an Area or a Castle")),
];

/// The name the store gives `kind`: the item's title.
fn title_of(kind: &str) -> &'static str {
    crate::store::KINDS.iter().find(|e| e.kind == kind).map_or("Item", |e| e.name)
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
}

struct Builder {
    report: Report,
    by_id: HashMap<u64, usize>,
    workspaces: Vec<(Workspace, Option<i64>, Gathered)>,
    count: usize,
    budget: usize,
}

impl Builder {
    /// `text` as a setting's value, while it and the import stay within their sizes.
    fn text(&mut self, text: &str) -> Option<Value> {
        if text.len() > MAX_TEXT_BYTES || text.len() > self.budget || text.contains('\0') {
            return None;
        }
        self.budget -= text.len();
        Some(Value::Text(Text::from(text)))
    }

    /// Plans one item: `content` in the box of `f`, with `settings` over its kind's starting ones.
    fn place(&mut self, name: &'static str, f: Frame, content: Content, title: &str, area: Option<(ui::Spec, bool)>, settings: Vec<(Text, Value)>) {
        let Some(&index) = self.by_id.get(&f.workspace) else {
            self.report.skip(name, "its workspace is not in the document");
            return;
        };
        if self.count >= MAX_ITEMS {
            self.report.skip(name, "more than 8,192 items: the rest is left out");
            return;
        }
        self.count += 1;
        let ws = &mut self.workspaces[index].2;
        let (mut centre, mut size) = (f.centre, f.size);
        let mut flags = PlacementFlags::default().with(PlacementFlags::WORLD_PINNED, f.world_pinned).with(PlacementFlags::FOLLOW_SLOPE, f.follow_slope);
        if let Some(id) = f.layout {
            let maximised = ws.maximised.contains(&id);
            if let Some((origin, free, floating)) = ws.free.get(&id).copied() {
                // A tile's or a maximised item's saved box is where the layout put it: its own
                // place is the free one.
                let free_size = [free[0] as f32, free[1] as f32];
                let free_centre = [origin[0] + free[0] * 0.5, origin[1] + free[1] * 0.5];
                if (ws.tiled || maximised) && free_size.iter().all(|x| x.is_finite() && *x > 0.0 && *x <= MAX_SIZE) && free_centre.iter().all(|x| x.abs() <= MAX_COORD) {
                    centre = free_centre;
                    size = free_size;
                }
                flags = flags.with(PlacementFlags::FLOATING, floating);
            }
            flags = flags.with(PlacementFlags::MINIMISED, ws.minimised.contains(&id)).with(PlacementFlags::MAXIMISED, maximised);
        }
        let pid = Pid::generate();
        let mut placement = Placement::new(pid, ws.pid, content, WorldPos::from_units([centre[0], centre[1], 0.0]), size);
        placement.summary.title = Text::from(title);
        placement.flags = flags;
        if let Some(pinned) = f.pin {
            placement.pin = pinned.and_then(|(anchor, scale)| pin_of(anchor, scale, size));
            if placement.pin.is_none() {
                self.report.left(name, "its pin to the screen (it did not read)");
            }
        }
        placement.group = f.group.map(|g| *ws.groups.entry(g).or_insert_with(Pid::generate));
        let area = area.map(|(spec, right_edge_outside)| Area { right_edge_outside, ..crate::areas::record_of(pid, &spec, size) });
        ws.items.push((f.order, name, NewPlacement { placement, at: ZAt::Top, area, settings }));
    }

    /// An item of native `kind`: its kind's starting settings, `carried` over them.
    fn native(&mut self, name: &'static str, kind: &'static str, f: Frame, carried: Vec<(Text, Value)>) {
        let mut settings = crate::store::starting_settings(kind);
        for (key, value) in carried {
            match settings.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value,
                None => settings.push((key, value)),
            }
        }
        self.place(name, f, Content::Native { kind: Text::from(kind) }, title_of(kind), None, settings);
    }

    /// A Sand's text areas as the new Sands save them.
    fn text_areas(&mut self, name: &'static str, v: &Json) -> Option<(Text, Value)> {
        let texts = v.get("texts")?.as_array().filter(|t| !t.is_empty())?;
        let areas: Vec<TextArea> = texts
            .iter()
            .take(sand::MAX_AREAS)
            .filter_map(|t| {
                let area = t.get("area")?;
                let (offset, size) = (numbers::<2>(area.get("offset"))?, numbers::<2>(area.get("size"))?);
                let text = t.get("text")?.as_str().filter(|s| s.len() <= MAX_TEXT_BYTES)?;
                let a = TextArea {
                    editable: flag(area.get("editable")),
                    rect: Some([offset[0] as f32, offset[1] as f32, size[0] as f32, size[1] as f32]),
                    wrap: true,
                    overflow: if area.get("overflow").and_then(Json::as_str) == Some("Grow") { TextOverflow::Grow } else { TextOverflow::Scroll },
                    text: Arc::from(text),
                };
                a.valid().then_some(a)
            })
            .collect();
        if areas.len() < texts.len() {
            self.report.left(name, "a text area that did not read");
        }
        // None that reads: the Sand keeps what a new one of its kind starts with.
        if areas.is_empty() {
            return None;
        }
        let value = self.text(&sand::areas_json(&areas));
        if value.is_none() {
            self.report.left(name, "its text (larger than the import carries)");
        }
        Some((Text::from(crate::sands::key::AREAS), value?))
    }

    /// The Sands of the previous store.
    fn sands(&mut self, root: &serde_json::Map<String, Json>) {
        let Some(Json::Array(sands)) = root.get("sands") else { return };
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
                    if v.get("properties").and_then(Json::as_object).is_some_and(|p| !p.is_empty()) {
                        self.report.left(name, "its name, event and other properties");
                    }
                }
                "Todo" => {
                    if let Some(todo) = v.get("todo").filter(|t| t.is_object()) {
                        if let Some(protein) = todo.get("protein").and_then(Json::as_str).and_then(|p| self.text(p)) {
                            carried.push((Text::from(crate::tool_settings::key::TODO_PROTEIN), protein));
                        }
                        if flag(todo.get("show_ids")) {
                            carried.push((Text::from(crate::tool_settings::key::TODO_SHOW_IDS), Value::Bool(true)));
                        }
                        if let Some(draft) = todo.get("draft").and_then(Json::as_str).filter(|d| !d.is_empty()).and_then(|d| self.text(d)) {
                            carried.push((Text::from(crate::tool_settings::key::TODO_NEW_TASK), draft));
                        }
                    }
                }
                _ => self.report.left(name, "its saved state (it opens as a new one)"),
            }
            self.native(name, kind, f, carried);
        }
    }

    /// The Castles' lists.
    fn castles(&mut self, root: &serde_json::Map<String, Json>) {
        for l in LISTS {
            let Some(Json::Array(items)) = root.get(l.key) else { continue };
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
                    // The draft as typed: its name, its slug, and its query in the backend's JSON.
                    let draft = v.get("draft");
                    let part = |key: &str| draft.and_then(|d| d.get(key)).and_then(Json::as_str).map(str::to_owned);
                    let query = draft.and_then(|d| d.get("query")).filter(|q| q.is_object()).map(Json::to_string);
                    for (key, text) in [(crate::records::PROTEIN_NAME, part("name")), (crate::records::PROTEIN_SLUG, part("slug")), (crate::records::PROTEIN_QUERY, query)] {
                        match text.as_deref().map(|t| self.text(t)) {
                            Some(Some(value)) => carried.push((Text::from(key), value)),
                            Some(None) => self.report.left(l.name, "a part of its draft (larger than the import carries)"),
                            None => {}
                        }
                    }
                } else {
                    self.report.left(l.name, "its saved state (it opens as a new one)");
                }
                self.native(l.name, kind, f, carried);
            }
        }
    }

    /// The media Sands: a link keeps its address; an image comes back without its source, which
    /// the new Sand reads through a grant.
    fn media(&mut self, root: &serde_json::Map<String, Json>) {
        let Some(Json::Array(items)) = root.get("media") else { return };
        for v in items {
            let sand = v.get("sand");
            let link = sand.and_then(|s| s.get("Link"));
            let image = sand.is_some_and(|s| s.get("Image").is_some() || s.get("ImageSource").is_some());
            let (name, kind) = if link.is_some() {
                ("Link Sand", crate::sands::LINK)
            } else if image {
                ("Image Sand", crate::sands::IMAGE)
            } else {
                self.report.skip("Media Sand", "a kind this import does not know");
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
            match link.and_then(|l| l.get("url")).and_then(Json::as_str).and_then(|url| self.text(url)) {
                Some(url) => carried.push((Text::from(crate::sands::key::LINK_URL), url)),
                None if image => self.report.left(name, "its image (choose it again: the new Sand reads a file you grant)"),
                None => self.report.left(name, "its address (it did not read)"),
            }
            self.native(name, kind, f, carried);
        }
    }

    /// The Areas of influence the user drew. A Kanban's columns were Areas of its own: they come
    /// with the Kanban. A Protein Area (a query's Records in an Area) is not carried.
    fn areas(&mut self, root: &serde_json::Map<String, Json>) {
        let Some(Json::Array(areas)) = root.get("areas") else { return };
        let mut owned: BTreeSet<&str> = BTreeSet::new();
        if let Some(Json::Array(kanbans)) = root.get("kanbans") {
            for board in kanbans.iter().filter_map(|k| k.get("board")) {
                owned.extend(board.get("source").and_then(Json::as_str));
                owned.extend(board.get("columns").and_then(Json::as_array).into_iter().flatten().filter_map(|c| c.get("area").and_then(Json::as_str)));
            }
        }
        for (n, v) in areas.iter().enumerate() {
            let name = "Area of influence";
            if n >= ui::MAX_AREAS {
                self.report.skip(name, "more Areas than the new interface keeps");
                continue;
            }
            let Some(a) = v.get("area").filter(|a| a.is_object()) else {
                self.report.skip(name, "it does not read");
                continue;
            };
            if a.get("id").and_then(Json::as_str).is_some_and(|id| owned.contains(id)) {
                continue;
            }
            if a.get("protein").is_some_and(|p| !p.is_null()) {
                self.report.skip("Protein Area", "its query and its Record template are saved in another way: add it again from the store");
                continue;
            }
            let f = match frame_at(v.get("workspace"), a.get("center"), a.get("size"), v.get("placement")) {
                Ok(f) => f,
                Err(why) => {
                    self.report.skip(name, why);
                    continue;
                }
            };
            let spec = match area_spec(a) {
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
            if a.get("rules").and_then(Json::as_array).is_some_and(|r| !r.is_empty()) || a.get("filter").is_some_and(|x| !x.is_null()) || a.get("change_filter").is_some_and(|x| !x.is_null()) {
                self.report.left(name, "its filter (the force moves nothing until a filter is set)");
            }
            let right_edge_outside = a.get("include_right_edge").and_then(Json::as_bool) == Some(false);
            let settings = crate::areas::settings_of(&spec);
            let title = spec.name.clone();
            self.place(name, f, Content::Area, &title, Some((spec, right_edge_outside)), settings);
        }
    }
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

/// An Area as the new tools hold it, from the previous interface's; true when a value was out of
/// the new ranges and the Area keeps only its name and shape. `Err`: its shape cannot be kept.
fn area_spec(a: &Json) -> Result<(ui::Spec, bool), &'static str> {
    let outline = match a.get("shape") {
        Some(Json::String(s)) if s == "Square" => ui::Outline::Square,
        Some(Json::String(s)) if s == "Circle" => ui::Outline::Circle,
        Some(Json::Object(shape)) => {
            let Some(Json::Array(points)) = shape.get("Polygon") else { return Err("its shape does not read") };
            if points.len() > ui::MAX_POINTS + 1 {
                return Err("its outline has more points than the new interface keeps");
            }
            // Fractions of the box from its centre, on both sides.
            let mut outline: Vec<[f32; 2]> = Vec::with_capacity(points.len());
            for p in points {
                let p = numbers::<2>(Some(p)).ok_or("its outline does not read")?;
                outline.push([p[0].clamp(-0.5, 0.5) as f32, p[1].clamp(-0.5, 0.5) as f32]);
            }
            if outline.len() > 3 && outline.first() == outline.last() {
                outline.pop();
            }
            if !ui::outline_ok(&outline) {
                return Err("its outline is not one the new interface keeps");
            }
            ui::Outline::Drawn(outline.into())
        }
        _ => return Err("its shape does not read"),
    };
    let number = |key: &str| a.get(key).and_then(Json::as_f64).filter(|x| x.is_finite());
    let word = |v: Option<&Json>| v.and_then(Json::as_str).unwrap_or("").to_owned();
    let mut plain = ui::Spec::new(outline);
    let name: String = word(a.get("name")).trim().chars().take(ui::MAX_NAME).collect();
    if !name.trim().is_empty() {
        plain.name = Arc::from(name.trim());
    }
    plain.enabled = a.get("enabled").and_then(Json::as_bool).unwrap_or(true) && !flag(a.get("paused"));
    let mut spec = plain.clone();
    // A reach the document does not say is the previous default: the shape itself.
    let reach = a.get("reach");
    let radius = reach.and_then(|r| r.get("radius")).and_then(Json::as_f64).unwrap_or(0.0) as f32;
    spec.reach = match (word(reach.and_then(|r| r.get("mode"))).as_str(), word(reach.and_then(|r| r.get("shape"))).as_str()) {
        ("Unlimited", _) => ui::Reach::Unlimited,
        (_, "Square") => ui::Reach::Square(radius),
        _ => ui::Reach::Shape(radius),
    };
    spec.depth = number("depth").map(|d| d as f32).filter(|d| ui::DEPTH.contains(d));
    let strength = number("strength").unwrap_or(0.0) as f32;
    if a.get("attraction_enabled").and_then(Json::as_bool).unwrap_or(true) && strength > 0.0 {
        spec.pull = Some(ui::Pull { repel: word(a.get("direction")) == "Repel", newtonian: word(a.get("force_mode")) == "Newtonian", strength });
    }
    if let Some([x, y]) = numbers::<2>(a.get("target").and_then(|t| t.get("Point"))) {
        spec.target = Some([x as f32, y as f32]);
    }
    if let Some(sorting) = a.get("sorting").filter(|s| s.is_object()) {
        spec.sort = Some(ui::Sorting { vertical: !flag(sorting.get("horizontal")), reversed: flag(sorting.get("reverse")), strength: sorting.get("strength").and_then(Json::as_f64).unwrap_or(100.0) as f32 });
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
        && let [Some(r), Some(g), Some(b)] = [0, 1, 2].map(|i| colour.get(i).and_then(Json::as_u64).and_then(|c| u8::try_from(c).ok()))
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
        Err("it does not fit the new interface's limits")
    }
}

/// The operations that make the scene's equivalent of the previous interface's document
/// `bytes`, with what they leave out. `Err`: the document is not one this import reads (not
/// JSON, not the document's shape, a version marked that it does not know, no workspace that
/// reads); nothing of it is imported.
pub fn plan(bytes: &[u8]) -> Result<Plan, String> {
    let root: Json = serde_json::from_slice(bytes).map_err(|e| format!("it is not readable JSON ({e})"))?;
    let Json::Object(root) = root else { return Err("it is not a saved workspace document".to_owned()) };
    // No version of the previous interface wrote a version: one that does is a later format.
    if root.contains_key("version") || root.contains_key("format") {
        return Err("it is of a version this import does not know".to_owned());
    }
    let (Some(Json::Array(spaces)), Some(Json::Array(_)), Some(Json::Array(_))) = (root.get("workspaces"), root.get("sands"), root.get("records")) else {
        return Err("it is not of the format this import knows".to_owned());
    };
    let trash = root.get("deleted_workspaces").and_then(Json::as_object);
    let mut b = Builder { report: Report::default(), by_id: HashMap::new(), workspaces: Vec::new(), count: 0, budget: TEXT_BUDGET };
    for w in spaces {
        let id = w.get("id").and_then(Json::as_u64);
        let name = w.get("name").and_then(Json::as_str).map(str::trim).filter(|n| !n.is_empty() && n.chars().count() <= MAX_NAME_CHARS);
        let centre = numbers::<2>(w.get("center")).filter(|c| c.iter().all(|x| x.abs() <= MAX_COORD));
        let zoom = w.get("zoom").and_then(Json::as_f64).filter(|z| (0.0001..=3.0).contains(z));
        let (Some(id), Some(name), Some(centre), Some(zoom)) = (id, name, centre, zoom) else {
            b.report.skip("Workspace", "its id, name or camera does not read");
            continue;
        };
        if b.by_id.contains_key(&id) {
            b.report.skip("Workspace", "another workspace has its id");
            continue;
        }
        if b.workspaces.len() >= MAX_WORKSPACES {
            b.report.skip("Workspace", "more than 256 workspaces: the rest is left out");
            continue;
        }
        let pid = Pid::generate();
        let mut workspace = Workspace::new(pid, name, b.workspaces.len() as i32);
        workspace.cameras = Cameras { flat: FlatCamera { centre: WorldPos::from_units([centre[0], centre[1], 0.0]), zoom, rot: 0.0 }, ..Cameras::default() };
        let desktop = w.get("desktop").filter(|d| d.is_object());
        let ids = |key: &str| -> BTreeSet<[u8; 16]> { desktop.and_then(|d| d.get(key)).and_then(Json::as_array).into_iter().flatten().take(MAX_ITEMS).filter_map(|v| id16(Some(v))).collect() };
        let free = desktop
            .and_then(|d| d.get("items"))
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .take(MAX_ITEMS)
            .filter_map(|item| {
                let free = item.get("free")?;
                Some((id16(item.get("id"))?, (numbers::<2>(free.get("origin"))?, numbers::<2>(free.get("size"))?, flag(item.get("floating")))))
            })
            .collect();
        let tiled = desktop.and_then(|d| d.get("mode")).and_then(Json::as_str).is_some_and(|mode| mode != "free");
        if tiled {
            b.report.left("Workspace", "its tiling arrangement (its items are at their free places)");
        }
        let trashed = trash.and_then(|t| t.get(&id.to_string())).and_then(Json::as_u64).map(|s| i64::try_from(s.min(u64::MAX / 1_000) * 1_000).unwrap_or(i64::MAX));
        b.by_id.insert(id, b.workspaces.len());
        b.workspaces.push((workspace, trashed, Gathered { pid, tiled, free, minimised: ids("minimized"), maximised: ids("maximized"), groups: BTreeMap::new(), items: Vec::new() }));
    }
    if b.workspaces.is_empty() {
        return Err("it holds no workspace that reads".to_owned());
    }
    // The previous interface never had every workspace in the trash; a document that says so
    // keeps its first one out of it, so that there is one to show.
    if b.workspaces.iter().all(|(_, trashed, _)| trashed.is_some()) {
        b.workspaces[0].1 = None;
    }
    // Areas lie under what stands on them when the saved orders are equal.
    b.areas(&root);
    b.sands(&root);
    b.castles(&root);
    b.media(&root);
    if root.get("physical_workspaces").and_then(Json::as_array).is_some_and(|p| !p.is_empty()) {
        b.report.left("Workspace", "its physical surfaces");
    }
    let workspaces = b
        .workspaces
        .into_iter()
        .map(|(workspace, trashed, mut gathered)| {
            // Bottom to top by the saved order; equal orders keep the order they were read in.
            gathered.items.sort_by_key(|(order, _, _)| *order);
            PlannedWorkspace { workspace, trashed, groups: gathered.groups.into_values().collect(), items: gathered.items.into_iter().map(|(_, name, new)| (name, new)).collect() }
        })
        .collect();
    Ok(Plan { workspaces, report: b.report })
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
        // The operations alone make the same scene: they are what the journal keeps.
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
        assert_eq!(spaces.iter().map(|w| &*w.name).collect::<Vec<_>>(), ["Home", "Old plans"]);
        assert_eq!(report.workspaces, 2);
        let home = spaces[0];
        assert_eq!(home.cameras.flat.centre.to_units(), [100.0, -50.0, 0.0]);
        assert_eq!(home.cameras.flat.zoom, 0.5);
        assert_eq!(crate::trash::trashed_at(&scene, home.pid), None);
        assert_eq!(crate::trash::trashed_at(&scene, spaces[1].pid), Some(1_700_000_000_000));
        assert_eq!(spaces[1].z_order.len(), 1, "the trashed workspace keeps its Terminal");
    }

    #[test]
    fn items_come_as_their_new_kinds_in_their_layer_order() {
        let (scene, report) = imported(&document());
        let home = scene.workspaces_in_order()[0];
        let kinds: Vec<&str> = home.z_order.iter().map(|pid| kind_of(&scene.placements[pid])).collect();
        // Saved orders −5, 1, 2, 3.
        assert_eq!(kinds, ["area", "todo", crate::records::PROTEIN, crate::sands::SQUARE]);
        assert_eq!(report.items, 5);
        let square = &scene.placements[&home.z_order[3]];
        assert_eq!((square.pos.to_units(), square.natural), ([10.0, 20.0, 0.0], [200.0, 100.0]));
        assert_eq!(&*square.summary.title, "Square");
        let Some(Value::Text(areas)) = setting(&scene, square.pid, crate::sands::key::AREAS) else { panic!("the Square's text areas") };
        let areas = sand::areas_from_json(areas);
        assert_eq!(areas.len(), 1);
        assert_eq!((&*areas[0].text, areas[0].editable, areas[0].rect, areas[0].overflow), ("hello", true, Some([16.0, 16.0, 100.0, 40.0]), TextOverflow::Grow));
    }

    #[test]
    fn a_pin_keeps_the_items_centre_where_it_sat() {
        let (scene, _) = imported(&document());
        let home = scene.workspaces_in_order()[0];
        let todo = &scene.placements[&home.z_order[1]];
        // Its centre sat at the right edge, half-way down, at twice its size: the anchor is the
        // same fraction, the offset moves the box half its drawn width back.
        assert_eq!(todo.pin, Some(Pin { anchor: [1.0, 0.5], offset: [520.0, 0.0], scale: 2.0 }));
        assert_eq!(setting(&scene, todo.pid, crate::tool_settings::key::TODO_PROTEIN), Some(&Value::Text("focus".into())));
        assert_eq!(setting(&scene, todo.pid, crate::tool_settings::key::TODO_SHOW_IDS), Some(&Value::Bool(true)));
        assert_eq!(setting(&scene, todo.pid, crate::tool_settings::key::TODO_NEW_TASK), Some(&Value::Text("buy milk".into())));
    }

    #[test]
    fn a_protein_castle_keeps_its_draft() {
        let (scene, _) = imported(&document());
        let home = scene.workspaces_in_order()[0];
        let castle = home.z_order[2];
        assert_eq!(setting(&scene, castle, crate::records::PROTEIN_NAME), Some(&Value::Text("Tasks".into())));
        assert_eq!(setting(&scene, castle, crate::records::PROTEIN_SLUG), Some(&Value::Text("tasks".into())));
        let Some(Value::Text(query)) = setting(&scene, castle, crate::records::PROTEIN_QUERY) else { panic!("the query") };
        assert_eq!(serde_json::from_str::<Json>(query).expect("JSON")["source"], "record");
    }

    #[test]
    fn an_area_comes_with_its_shape_and_settings() {
        let (scene, _) = imported(&document());
        let home = scene.workspaces_in_order()[0];
        let pid = home.z_order[0];
        let (p, area) = (&scene.placements[&pid], &scene.areas[&pid]);
        assert_eq!((p.pos.to_units(), p.natural), ([0.0, 400.0, 0.0], [400.0, 300.0]));
        assert!(area.right_edge_outside && area.enabled);
        assert_eq!(area.reach, lince_scene::Reach::Square { radius: 12.0 });
        // The closing point is dropped; fractions of the box become units from its centre.
        assert_eq!(area.shape, lince_scene::Shape::Polygon(Arc::from(vec![[-200.0, -150.0], [200.0, -150.0], [0.0, 150.0]])));
        let settings: Vec<(Text, Value)> = scene.settings_of(pid).map(|(k, v)| (k.clone(), v.clone())).collect();
        let spec = crate::areas::from_saved(&p.summary.title, p.natural, Some(area), &settings);
        assert_eq!(&*spec.name, "Inbox");
        assert_eq!(spec.pull, Some(ui::Pull { repel: true, newtonian: true, strength: 800.0 }));
        assert_eq!(spec.target, Some([5.0, -5.0]));
        assert_eq!(spec.sort, Some(ui::Sorting { vertical: false, reversed: false, strength: 50.0 }));
        assert_eq!((spec.scale, spec.immunity, spec.hole), (1.5, Immunity::Containment, true));
        assert_eq!(spec.background, Some([10, 20, 30, 128]));
        assert!(crate::areas::is_drawn(&settings), "restored with its workspace");
    }

    #[test]
    fn what_has_no_counterpart_is_counted_not_guessed() {
        let (_, report) = imported(&document());
        assert_eq!(report.skipped(), 3);
        assert_eq!((report.skipped_of("Record card"), report.skipped_of("Overview"), report.skipped_of("Sand of an unknown kind")), (1, 1, 1));
        assert_eq!(report.notice(), format!("Imported 2 workspaces and 5 items from the previous interface; 3 items were not carried over. The list is in {LIST_FILE}, in Lince's data directory."));
        let list = report.list(Path::new("/somewhere/interface.json"));
        assert!(list.contains("1 × Record card: a free Record card has no kind"), "{list}");
        assert!(list.contains("1 × Terminal: its saved state"), "{list}");
    }

    #[test]
    fn every_new_kind_is_one_the_store_adds() {
        let known = |kind: &str| crate::store::KINDS.iter().any(|e| e.kind == kind);
        for old in ["Square", "Kamalie", "Text", "EditableText", "Operation", "WorkTimer", "AccessControl", "Visibility", "Trust", "HandCamera", "Video", "Sync", "Freedoom", "Terminal", "Configuration", "Organ", "Todo", "Ontology"] {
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
        assert_eq!((square.pos.to_units(), square.natural), ([1150.0, 2100.0, 0.0], [300.0, 200.0]));
        assert!(square.flags.has(PlacementFlags::FLOATING | PlacementFlags::MINIMISED) && !square.flags.has(PlacementFlags::MAXIMISED));
        assert_eq!(home.arrangement, lince_scene::Arrangement::default(), "the arrangement itself is not carried");
        assert!(report.list(Path::new("x")).contains("1 × Workspace: its tiling arrangement"));
    }

    #[test]
    fn grouped_items_stay_one_group() {
        let group: Vec<u8> = vec![9; 16];
        let mut doc = document();
        doc["sands"][0]["placement"]["group"] = serde_json::json!(group);
        doc["sands"][1]["placement"]["group"] = serde_json::json!(group);
        let (scene, _) = imported(&doc);
        let home = scene.workspaces_in_order()[0];
        let (todo, square) = (&scene.placements[&home.z_order[1]], &scene.placements[&home.z_order[3]]);
        assert!(todo.group.is_some() && todo.group == square.group);
        assert_eq!(scene.groups.len(), 1);
    }

    #[test]
    fn a_kanbans_columns_and_a_protein_area_are_not_plain_areas() {
        let mut doc = document();
        doc["kanbans"] = serde_json::json!([{ "workspace": 1, "position": [0.0, 0.0], "size": [4760.0, 720.0], "board": { "source": "src", "columns": [{ "area": "aa" }] } }]);
        let mut protein = doc["areas"][0].clone();
        protein["area"]["id"] = "bb".into();
        protein["area"]["protein"] = serde_json::json!({ "record_cards": true });
        doc["areas"].as_array_mut().expect("the Areas").push(protein);
        let (scene, report) = imported(&doc);
        assert!(scene.areas.is_empty(), "the column comes with its Kanban; the Protein Area is left out");
        assert_eq!(report.skipped_of("Protein Area"), 1);
        assert!(scene.placements.values().any(|p| kind_of(p) == "kanban"));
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
        // Nesting deeper than a document goes is refused by the reader, not walked.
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
        // The one Square that reads (unpinned), the Area with defaults, the link without address.
        assert_eq!(report.items, 3);
        assert!(scene.placements.values().all(|p| p.pin.is_none() && p.group.is_none()));
        let area = scene.areas.keys().next().expect("the Area that kept its shape");
        assert_eq!(scene.placements[area].summary.title.chars().count(), ui::MAX_NAME);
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
        assert_eq!(planned.workspaces.iter().map(|w| w.items.len()).sum::<usize>(), MAX_ITEMS);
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
        assert!(imported.notice.starts_with("Imported 2 workspaces and 5 items"));
        assert!(matches!(setting(&scene, Pid::NIL, DONE), Some(Value::Text(t)) if t.starts_with("imported 2 workspaces")));
        assert_eq!(std::fs::read(&old).expect("still there"), bytes, "the old file is as it was");
        let list = std::fs::read_to_string(dir.path().join(LIST_FILE)).expect("the list");
        assert!(list.contains("Not carried over:") && list.contains("interface.json"));
        // The operations are the scene: what the journal replays.
        let mut again = Scene::new();
        for op in &imported.ops {
            again.apply(op).expect("an operation");
        }
        assert_eq!(again, scene);
        // Never twice: not on a scene with workspaces, and not on one that says it was done.
        assert!(first_start(dir.path(), &mut scene).is_none());
        let mut marked = Scene::new();
        marked.apply(&SceneOp::Setting { pid: Pid::NIL, key: Text::from(DONE), value: Some(Value::Text("imported".into())) }).expect("the mark");
        assert!(first_start(dir.path(), &mut marked).is_none());
        // Nothing of the previous interface: nothing to do, nothing recorded.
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
        assert!(scene.workspaces.is_empty() && scene.placements.is_empty(), "the caller makes Workspace 1");
        assert!(imported.notice.starts_with("The previous interface's workspaces could not be imported"));
        assert_eq!(imported.ops.len(), 1, "only the mark");
        assert!(!dir.path().join(LIST_FILE).exists());
        assert!(first_start(dir.path(), &mut scene).is_none(), "not tried again");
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
        std::fs::write(snapshots.join("00000000000001000000.json"), named("Older")).expect("a snapshot");
        std::fs::write(snapshots.join("00000000000002000000.json"), named("Newer")).expect("a snapshot");
        std::fs::write(snapshots.join("00000000000003000000.json"), b"broken").expect("a snapshot");
        std::fs::write(snapshots.join("notes.json"), named("Not a snapshot")).expect("a file");
        let mut scene = Scene::new();
        first_start(dir.path(), &mut scene).expect("an import");
        assert_eq!(&*scene.workspaces_in_order()[0].name, "Newer");
    }
}
