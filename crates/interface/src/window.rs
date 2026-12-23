//! The first window: the canvas with the relation view from the backend, in a window inside the
//! host compositor (Niri); with `--features measure`, scripted pan, zoom and drag, and the frames
//! measured ([`measure`]).
//!
//! The relation view is the saved scene's relation Area, declared to Content as a Protein Area:
//! its cards are the Stage's graph cards, settled in Dynamics before they are shown, laid out by
//! the graph layout, the links drawn as arrows, as the product shows them (P-27).
//!
//! Threads (`05n` §1): the Stage (the nested host, all GPU submission; with `--compositor` the
//! Compositor in its loop), Content (its own loop over the wire rings and the bus), Dynamics, the
//! Stage's raster worker, the journal (the Stage saves the user's changes through it, J-21), the
//! Cell's runtime with the adapter, and the AccessKit adapter thread. H3's pan, zoom and drag and
//! H1's held card go through the Stage's pointer input (hit testing, gestures).

#[cfg(feature = "measure")]
pub(crate) mod measure;
#[cfg(feature = "measure")]
mod output_trace;

/// The period shared by driven null and GPU outputs and their cost record.
pub(crate) const DRIVE_PERIOD_NS: u64 = 16_666_667;

use std::collections::HashMap;
use std::io;
#[cfg(feature = "measure")]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use lince_content::bus::{BusEnds, FieldCatalogue, access_ring, bus_ring};
use lince_content::content::Content;
use lince_content::reactive::RtExt;
use lince_journal::{Journal, Options};
use lince_scene::{Batch, BatchSink, Pid, SceneOp};
use lince_stage::gpu::{DeviceConfig, Gpu};
use lince_stage::host::nested::{NestedHost, NestedOptions};
#[cfg(feature = "measure")]
use lince_stage::measure::FrameRec;
use lince_stage::shell::placements::{Authority, Pose};
#[cfg(feature = "measure")]
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{Stage, StageConfig, StageLinks, StageStatus};
use lince_stage::standin::raster::{self, RasterLinks};
use lince_stage::text::raster::{RasterDone, RasterRequest};
#[cfg(feature = "measure")]
use lince_wire::Ns;
use lince_wire::{ThreadStats, Wake, mailbox};

use crate::access::Access;
use crate::adapter;
use crate::adapter::rows::Interner;
use crate::backend::Backend;
use crate::bus::Request;
use crate::config::{Config, WindowOptions};
use crate::{fields, programs};
#[cfg(feature = "measure")]
use measure::*;

/// The journal's sender as the Stage's sink (J-21): a member placement the Stage makes names its
/// Record by row key only; the uid comes from the adapter's key → uid map.
struct SceneSink {
    tx: lince_journal::Sender,
    uids: Arc<Mutex<Interner>>,
    /// Batches the Stage handed over (the elements' check waits for its move's).
    #[cfg(feature = "measure")]
    pushed: Arc<AtomicU64>,
}

/// Content's requests for the backend until the adapter runs: held, then sent in order when it
/// starts (P-32: Content starts with the saved scene, before the Cell has opened).
#[derive(Default)]
struct Held {
    tx: Option<tokio::sync::mpsc::UnboundedSender<Request>>,
    queued: Vec<Request>,
}

impl Held {
    fn send(&mut self, r: Request) {
        match &self.tx {
            Some(tx) => {
                let _ = tx.send(r);
            }
            None => self.queued.push(r),
        }
    }

    /// The adapter runs: what waited goes first, in order; from now on requests go straight to it.
    fn connect(&mut self, tx: tokio::sync::mpsc::UnboundedSender<Request>) {
        for r in self.queued.drain(..) {
            let _ = tx.send(r);
        }
        self.tx = Some(tx);
    }
}

/// Fills the Record uid of each new member placement in `batch` that names none, from `uids`.
fn fill_member_records(batch: &mut Batch, uids: &Mutex<Interner>) {
    for op in &mut batch.ops {
        if let SceneOp::AddPlacement(np) = op
            && let lince_scene::Content::Member { key, record, .. } = &mut np.placement.content
            && record.is_empty()
            && let Some(uid) = uids.lock().ok().and_then(|i| i.uid(*key).cloned())
        {
            *record = uid;
        }
    }
}

impl BatchSink for SceneSink {
    fn push(&mut self, mut batch: Batch) {
        fill_member_records(&mut batch, &self.uids);
        crate::scene_doc::bridge::saw(&batch);
        self.tx.push(batch);
        #[cfg(feature = "measure")]
        self.pushed.fetch_add(1, Ordering::Relaxed);
    }

    fn pump(&mut self) -> bool {
        self.tx.pump()
    }

    fn read_scene(&mut self) -> Option<mpsc::Receiver<lince_scene::Scene>> {
        Some(self.tx.read_scene())
    }

    fn query(&mut self, query: lince_scene::op::Query) -> bool {
        self.tx.query(query);
        true
    }

    fn scene_copies(&self) -> Option<u64> {
        Some(self.tx.scene_copies())
    }

    fn undo(&mut self, redo: bool) -> Option<mpsc::Receiver<Option<lince_scene::Undone>>> {
        Some(self.tx.undo(redo))
    }
    fn undo_at(&mut self,redo:bool,version:u64,live:Box<dyn FnOnce()->bool+Send>)
        ->Option<mpsc::Receiver<Option<lince_scene::Undone>>> {
        Some(self.tx.undo_at(redo,version,live))
    }
}

/// A colour of the saved scene (`0xRRGGBBAA`) in the wire's literal form (`r | g << 8 | b << 16
/// | a << 24`), as the Stage takes it.
pub(crate) fn literal_colour(scene: u32) -> u32 {
    u32::from_le_bytes(scene.to_be_bytes())
}

/// What the Stage thread hands back once it has started: Content's grants, the relation Area's
/// and the echo card's items and rows, the programs' socket.
struct Started {
    grants: lince_wire::ContentGrants,
    area_item: Option<u32>,
    area_row: Option<u32>,
    #[cfg(feature = "measure")]
    echo_item: Option<u32>,
    #[cfg(feature = "measure")]
    echo_row: Option<u32>,
    socket: Option<String>,
    /// Xwayland's display, when it runs.
    x_display: Option<u32>,
    /// The first output's size in device px and its scale.
    output: ([u32; 2], f32),
    /// The default elements as the Stage placed them (P-31), and the Stage workspace of their
    /// canvas.
    elements: Vec<crate::elements::Placed>,
    canvas: u8,
    /// The terminal of `--terminal`.
    #[cfg(feature = "measure")]
    terminal_item: Option<u32>,
    /// The code editor of `--editor`.
    #[cfg(feature = "measure")]
    editor_item: Option<u32>,
    /// The pictures of `--images`, in grid order.
    #[cfg(feature = "measure")]
    image_items: Vec<u32>,
    /// The way into the Stage thread's additions (P-36).
    adder: crate::adding::Adder,
    /// The items of the restored additions, in their order (`None`: not placed).
    restored: Vec<Option<u32>>,
    /// Where the Compositor's glue finds the engine's file grants (DS-43), when it runs.
    file_grants: Option<programs::FileGrantsSlot>,
    /// Where the user's file gestures are minted (DS-42).
    minter: crate::grants::Grants,
    /// The program windows and their titles, when the Compositor runs (the workspace components'
    /// `Model::windows`).
    window_list: Option<programs::WindowList>,
    /// The session owner's hold on desktop automation, when the Compositor runs (the Park page's
    /// status and revoke, `--helper`).
    automation: Option<programs::AutomationLink>,
    /// The other saved workspaces the Stage holds (P-44): their items, for Content to declare when
    /// each is first shown.
    spaces: Vec<crate::spaces::Placed>,
    /// Each output's name (its record's key) and the Stage workspace its canvas shows at start
    /// (P-45), by the Stage's output number.
    outputs: Vec<(lince_scene::Text, Option<u8>)>,
    /// The empty, unsaved workspace `--switch` goes to.
    #[cfg(feature = "measure")]
    empty: Option<u8>,
}

/// What the terminal of a measured run starts: a shell without the user's start-up files, so that
/// runs compare.
const TERM_COMMAND: &str = "exec bash --noprofile --norc";

/// The monospace face, face 1 of [`font_db`] (terminals and code).
pub(crate) const MONO_FACE: u16 = 1;
const MONO_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/DejaVuSans/DejaVuSansMono.ttf"
));

/// The UI family's other faces (faces 2–4 of [`font_db`]): Content sets bold and italic text in
/// them, found by family, weight and slant (content C-101).
const UI_FAMILY_FACES: [&[u8]; 3] = [
    include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/Lato/Lato-Bold.ttf"
    )),
    include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/Lato/Lato-Italic.ttf"
    )),
    include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/Lato/Lato-BoldItalic.ttf"
    )),
];

/// The fallback faces (faces 5 through 7 of [`font_db`], P-93): Noto Sans Symbols 2, DejaVu Sans and Noto Emoji,
/// for the symbols and arrows no UI face has. Content's text names them as fallbacks by their
/// families (`lince_content::text`, `FALLBACK_FAMILIES`); no text is set in them directly.
const FALLBACK_FACES: [&[u8]; 3] = [
    include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/NotoSansSymbols2/NotoSansSymbols2-Regular.ttf"
    )),
    include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/DejaVuSans/DejaVuSans.ttf"
    )),
    include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/NotoEmoji/NotoEmoji.ttf"
    )),
];

/// The faces Content shapes with and the raster worker scales: the UI face (0), a monospace face
/// (1) for terminals and code, the UI family's bold, italic and bold italic (2–4), then the
/// fallback faces (5–7). Faces 0 and 1 keep their indices: they are named by index elsewhere
/// ([`MONO_FACE`], the Stage's D-13).
pub(crate) fn font_db() -> Result<Arc<lince_stage::text::font::FontDb>, String> {
    use lince_stage::text::font::{FontDb, UI_FACE_BYTES, face_from_bytes};
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(UI_FACE_BYTES.to_vec()), 0)?);
    db.push(face_from_bytes(Arc::new(MONO_BYTES.to_vec()), 0)?);
    for bytes in UI_FAMILY_FACES {
        db.push(face_from_bytes(Arc::new(bytes.to_vec()), 0)?);
    }
    for bytes in FALLBACK_FACES {
        db.push(face_from_bytes(Arc::new(bytes.to_vec()), 0)?);
    }
    db.push(face_from_bytes(
        Arc::new(lince_ithkuil::FONT_BYTES.to_vec()),
        0,
    )?);
    Ok(Arc::new(db))
}

/// The face of the Ithkuil script, face 8 of [`font_db`]: after the UI face, the monospace face,
/// the UI family's three and the three fallback faces.
pub(crate) const SCRIPT_FACE: u16 = 2 + UI_FAMILY_FACES.len() as u16 + FALLBACK_FACES.len() as u16;

/// The echo card for local echo: one editable field bound to a Record's title, just below the
/// relation Area (20,000 units square around the origin), where no graph card goes.
pub(crate) const ECHO_AT: [f64; 2] = [0.0, 10_400.0];
pub(crate) const ECHO_SIZE: [f32; 2] = [320.0, 64.0];

/// A saved member of the relation Area (R27): its row key, persistent id, centre, natural size,
/// colour (the wire's literal) and flags (floating, minimised, maximised, fullscreen).
type SavedMember = (
    u64,
    Pid,
    [f64; 2],
    [f32; 2],
    u32,
    lince_scene::PlacementFlags,
);

/// The relation Area as saved: centre, natural size, colour (the wire's literal), persistent id
/// and flags.
type RelationArea = ([f64; 2], [f32; 2], u32, Pid, lince_scene::PlacementFlags);

/// What the Stage thread needs to set up and run, on either host.
struct StageSetup {
    #[cfg(feature = "measure")]
    presses: PressTraces,
    centre: [f64; 2],
    zoom: f64,
    /// The relation Area, when the saved scene has one.
    area: Option<RelationArea>,
    /// The persistent id of the Area's workspace.
    workspace: Pid,
    members: Vec<SavedMember>,
    /// The workspace's default elements as saved (P-31).
    elements: Vec<crate::elements::Saved>,
    /// Place the echo card (H3's local echo).
    #[cfg(feature = "measure")]
    echo: bool,
    /// Place the terminal of `--terminal`.
    #[cfg(feature = "measure")]
    terminal: bool,
    /// Place the code editor of `--editor`.
    #[cfg(feature = "measure")]
    editor: bool,
    /// Place this many pictures (`--images`).
    #[cfg(feature = "measure")]
    images: u32,
    /// Placements added at runtime in earlier runs (P-36), at their saved places.
    restored: Vec<crate::adding::NewItem>,
    sink: Option<crate::adding::SharedSink>,
    compositor: bool,
    xwayland: bool,
    /// The shown workspace's saved Program placements (P-45; the others' are in their loads).
    saved_places: Vec<programs::SavedPlace>,
    /// The kept file grants' store and the requesters that may keep one (P-39).
    keeping: crate::grants::Keeping,
    /// The workspace's saved groups: each group's scene id and its placements (DS-50).
    groups: Vec<(Pid, Vec<Pid>)>,
    /// The key chords of the commands the Stage carries out, from the bindings file (P-41).
    chords: Vec<(u32, u32, Option<u32>)>,
    /// The Program's commands a held chord sends again (stage DS-118).
    repeating: Vec<u32>,
    /// The commands whose chord runs whatever element holds the keyboard (`commands::global`).
    global: Vec<u32>,
    /// The interface settings the Stage keeps: the focus policy, the size step, the keyboard
    /// (stage DS-111, DS-113).
    input: crate::input_settings::InputSettings,
    /// The cursor theme's arrow, for hosts with a cursor plane (P-42).
    arrow: Option<lince_stage::host::CursorImage>,
    /// The shown workspace's saved cameras, the other saved workspaces to place (not in the
    /// trash) or to hold (in the trash), and the user's order of those not in the trash (P-44).
    cameras: lince_scene::Cameras,
    /// The shown workspace's arrangement, free or tiled (stage DS-85).
    arrangement: lince_scene::Arrangement,
    view3d: lince_scene::View3d,
    others: Vec<crate::spaces::Load>,
    held: Vec<crate::spaces::Load>,
    order: Vec<Pid>,
    /// The data directory's asset folder (P-47, P-55).
    assets: std::path::PathBuf,
    /// The canvas backgrounds the scene holds (P-89).
    canvas: crate::background::Looks,
    /// Save the cameras that moved when the run ends (not in a measured run: its workloads start
    /// from the saved camera).
    save_cameras: bool,
    /// The outputs' saved records, when each output starts on its saved workspace (P-45: not in a
    /// run of the workloads, which start on the relation Area's).
    outputs: Option<std::collections::BTreeMap<lince_scene::Text, lince_scene::Output>>,
    /// The workspace a run names to start on (`--room`: the spatial room, P-47), shown on the first
    /// output's canvas before the first frame.
    start: Option<Pid>,
    /// Add an empty, unsaved Stage workspace for `--switch`.
    #[cfg(feature = "measure")]
    switch: bool,
    started_tx: mpsc::Sender<Started>,
}

/// The size a new program window without a saved placement is configured to, logical px (P-19).
const NEW_WINDOW: [f32; 2] = [900.0, 600.0];

/// Tells a session's wait that the Stage thread ended, however it ended (its closure returning,
/// an early error, a panic unwinding).
struct Ended(mpsc::Sender<()>);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

/// The relation Area, a saved placement, and its saved members (R27) on the Stage: the Area's
/// item, with every one placed added to `placed` by its persistent id.
/// - Content declares the Area a Protein Area; its graph arrangement makes the workspace's
///   Dynamics world and its cards bodies (P-27).
/// - Members stand where the user left them, bound before their rows arrive, so they show with
///   the saved scene and stay pinned in the layout.
/// - Each gets its whole flags after its id, as every saved placement does (stage DS-86, P-80):
///   the Stage applies them, and saves the user's changes to them from then on.
fn place_relation<H: lince_stage::host::Host>(
    stage: &mut Stage<H>,
    ws: u8,
    area: RelationArea,
    members: Vec<SavedMember>,
    placed: &mut HashMap<Pid, u32>,
) -> Option<u32> {
    let (p, n, colour, area_pid, area_flags) = area;
    let area = stage.add_item(
        ws,
        Pose::flat(p[0], p[1]),
        [n[0] / 2.0, n[1] / 2.0, 0.0],
        colour,
        Authority::Authored,
    )?;
    stage.set_item_pid(area, area_pid);
    stage.set_item_flags(area, area_flags);
    placed.insert(area_pid, area);
    for (key, pid, p, n, colour, flags) in members {
        if let Some(item) = stage.add_item(
            ws,
            Pose::flat(p[0], p[1]),
            [n[0] / 2.0, n[1] / 2.0, 0.0],
            colour,
            Authority::Authored,
        ) {
            stage.bind_member(area, key, item);
            stage.set_item_pid(item, pid);
            stage.set_item_flags(item, flags);
            placed.insert(pid, item);
        }
    }
    Some(area)
}

/// Give every output a canvas before restoring workspaces by connector name. Outputs without
/// a saved workspace keep the start workspace, with their own camera and viewport.
pub(crate) fn start_canvas<H: lince_stage::host::Host>(
    stage: &mut Stage<H>,
    centre: [f64; 2],
    zoom: f64,
) -> u8 {
    let ws = stage.add_workspace();
    for output in 0..stage.output_count() {
        let view = stage.add_view(output, ws);
        stage.set_camera(view, centre, zoom);
    }
    ws
}

/// The Stage thread's body: the workspace, the camera, the relation Area and its saved members,
/// the echo card, the journal's sink, the Compositor when asked for; then the loop until stopped.
fn run_stage<H: lince_stage::host::Host>(
    mut stage: Stage<H>,
    grants: lince_wire::ContentGrants,
    s: StageSetup,
) -> Result<
    (
        lince_stage::stage::StageReport,
        Option<programs::ProgramStats>,
    ),
    String,
> {
    let ws = start_canvas(&mut stage, s.centre, s.zoom);
    let mut placed: HashMap<Pid, u32> = HashMap::new();
    let area = s
        .area
        .and_then(|area| place_relation(&mut stage, ws, area, s.members, &mut placed));
    let area_row = area.and_then(|i| stage.item_row(i));
    #[cfg(feature = "measure")]
    let echo = if s.echo {
        stage.add_item(
            ws,
            Pose::flat(ECHO_AT[0], ECHO_AT[1]),
            [ECHO_SIZE[0] / 2.0, ECHO_SIZE[1] / 2.0, 0.0],
            literal_colour(0x2A2A_2EFF),
            Authority::Authored,
        )
    } else {
        None
    };
    #[cfg(feature = "measure")]
    let echo_row = echo.and_then(|i| stage.item_row(i));
    #[cfg(feature = "measure")]
    let terminal_item = if s.terminal {
        stage.add_item(
            ws,
            Pose::flat(TERM_AT[0], TERM_AT[1]),
            [TERM_SIZE[0] / 2.0, TERM_SIZE[1] / 2.0, 0.0],
            literal_colour(0x1010_10FF),
            Authority::Authored,
        )
    } else {
        None
    };
    #[cfg(feature = "measure")]
    let editor_item = if s.editor {
        stage.add_item(
            ws,
            Pose::flat(EDITOR_AT[0], EDITOR_AT[1]),
            [EDITOR_SIZE[0] / 2.0, EDITOR_SIZE[1] / 2.0, 0.0],
            literal_colour(0x1A1A_1EFF),
            Authority::Authored,
        )
    } else {
        None
    };
    #[cfg(feature = "measure")]
    let image_items: Vec<u32> = (0..s.images)
        .filter_map(|i| {
            let c = image_centre(i);
            stage.add_item(
                ws,
                Pose::flat(c[0], c[1]),
                [IMAGE_SIZE[0] / 2.0, IMAGE_SIZE[1] / 2.0, 0.0],
                literal_colour(0x3030_36FF),
                Authority::Authored,
            )
        })
        .collect();
    let elements = crate::elements::place(&mut stage, ws, &s.elements);
    placed.extend(elements.iter().map(|e| (e.pid, e.item)));
    let restored =
        crate::adding::place_with(&mut stage, ws, [0.0, 0.0], &s.restored, false, &placed);
    placed.extend(
        s.restored
            .iter()
            .zip(&restored)
            .filter_map(|(n, i)| i.map(|i| (n.placement.pid, i))),
    );
    crate::adding::regroup(&mut stage, &s.groups, &placed);
    stage.set_workspace_view3d(ws, s.view3d);
    stage.set_arrangement(ws, &s.arrangement);
    for (mods, keysym, cmd) in s.chords {
        stage.set_binding(lince_wire::Mods(mods), keysym, cmd);
    }
    stage.set_repeating_commands(&s.repeating);
    stage.set_global_commands(&s.global);
    crate::input_settings::apply(&mut stage, &s.input);
    if s.arrow.is_some() {
        stage.set_cursor_image(lince_wire::CursorShape::Default, s.arrow);
    }
    stage.set_workspace_pid(ws, s.workspace);
    if let Some(sink) = &s.sink {
        stage.set_batch_sink(Box::new(sink.clone()));
    }
    let mut places = programs::Places::new(NEW_WINDOW);
    places.set_saved(ws, s.saved_places);
    let programs = if s.compositor {
        Some(programs::Programs::new(&stage, ws, places, s.xwayland)?)
    } else {
        None
    };
    let socket = programs.as_ref().and_then(programs::Programs::socket);
    let x_display = programs.as_ref().and_then(programs::Programs::x_display);
    let file_grants = programs.as_ref().map(programs::Programs::file_grants);
    let window_list = programs.as_ref().map(programs::Programs::window_list);
    let automation = programs.as_ref().map(programs::Programs::automation_link);
    let output = stage
        .output_descs()
        .first()
        .map_or(([1_600, 900], 1.0), |o| ([o.width, o.height], o.scale));
    let (mut ext, adder) = crate::adding::Ext::new(programs, ws, s.workspace, s.sink)
        .map_err(|e| format!("the additions' wake-up: {e}"))?;
    ext.spaces_mut().placed(s.workspace, ws, s.cameras);
    ext.set_assets(s.assets.clone());
    let spaces = ext.place_saved(&mut stage, s.others, s.held, &s.order);
    ext.set_canvas(&mut stage, s.canvas);
    let mut outputs = ext.show_saved_outputs(&mut stage, s.outputs.as_ref());
    if let Some(pid) = s.start
        && ext.spaces_mut().show(&mut stage, pid, None)
        && let Some(first) = outputs.first_mut()
    {
        first.1 = stage.shown_workspace(0);
    }
    let save_cameras = s.save_cameras;
    let minter = crate::grants::Grants::spawn(adder.clone(), Box::new(|| {}), Some(s.keeping))
        .map_err(|e| format!("the file grants' thread: {e}"))?;
    ext.set_grants(minter.clone());
    #[cfg(feature = "measure")]
    let empty = s.switch.then(|| stage.add_workspace());
    let _ = s.started_tx.send(Started {
        grants,
        area_item: area,
        area_row,
        #[cfg(feature = "measure")]
        echo_item: echo,
        #[cfg(feature = "measure")]
        echo_row,
        socket,
        x_display,
        output,
        elements,
        canvas: ws,
        #[cfg(feature = "measure")]
        terminal_item,
        #[cfg(feature = "measure")]
        editor_item,
        #[cfg(feature = "measure")]
        image_items,
        adder,
        restored,
        file_grants,
        minter,
        window_list,
        automation,
        spaces,
        outputs,
        #[cfg(feature = "measure")]
        empty,
    });
    let report = stage.run_with(&mut ext);
    #[cfg(feature = "measure")]
    s.presses.capture(&stage);
    if save_cameras {
        ext.save_cameras(&stage);
    }
    stage.shutdown();
    Ok((report, ext.programs.map(|p| p.stats)))
}

/// Runs the first window and returns its record.
pub fn run(config: &Config, opts: &WindowOptions) -> io::Result<serde_json::Value> {
    let (record, after) = run_on(config, opts, None)?;
    if let Some(request) = after.backup {
        return Err(crate::sync::capture_and_reopen(&config.cell_dir(), request));
    }
    if let Some(program) = after.restart {
        return Err(crate::insight::start_again(&program));
    }
    Ok(record)
}

/// What the product hands a window run (`product`): its open Cell, its claim of the data
/// directory, and whether it keeps a tray icon.
pub struct Lent<'a> {
    /// The product's Cell, opened once by the product ([`Backend::lent`]).
    pub backend: Backend,
    /// The product's claim, made before it opened its Cell: its listener reaches this run's
    /// Stage, so a second launch shows this Lince.
    pub instance: Option<&'a crate::tray::Instance>,
    /// A tray icon and the window closed to it, in a window inside another desktop.
    pub tray: bool,
}

impl std::fmt::Debug for Lent<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lent")
            .field("backend", &self.backend)
            .field("tray", &self.tray)
            .finish_non_exhaustive()
    }
}

/// What a run leaves for its caller to do once everything has stopped and saved and the Cell is
/// closed.
#[derive(Default)]
pub struct After {
    /// The owner backup the user asked for (the Sync components): taken with the Cell stopped, then
    /// Lince starts again.
    pub backup: Option<cell::owner_backup::BackupRequest>,
    /// A local hardware transfer starts only when the Cell is drained.
    pub exchange: Option<cell::module_transfer::Request>,
    /// "Save and restart" (insight, IF18–IF21): the new program file, when the update service
    /// has installed one.
    pub restart: Option<std::path::PathBuf>,
}

/// The window run: [`run`] on the Cell this program opens, or on the product's (`lent`).
pub fn run_on(
    config: &Config,
    opts: &WindowOptions,
    lent: Option<Lent<'_>>,
) -> io::Result<(serde_json::Value, After)> {
    #[cfg(feature = "measure")]
    let t_start = Instant::now();
    #[cfg(feature = "measure")]
    let t_start_ns = lince_wire::now_ns();
    let start_unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1e3);
    #[cfg(feature = "measure")]
    let since = || t_start.elapsed().as_secs_f64() * 1e3;
    #[cfg(feature = "measure")]
    let after_start = |t: Ns| t.saturating_sub(t_start_ns) as f64 / 1e6;
    #[cfg(feature = "measure")]
    let (scripted, recorded, headless) = (opts.script, opts.record.is_some(), opts.back_to_back);
    #[cfg(not(feature = "measure"))]
    let (scripted, recorded, headless) = (false, false, false);
    let interactive = opts.host == crate::config::Host::Nested
        && !scripted
        && !recorded
        && opts.drive.is_none()
        && !headless;
    let (lent_backend, lent_instance, lent_tray) = match lent {
        Some(lent) => (Some(lent.backend), lent.instance, Some(lent.tray)),
        None => (None, None, None),
    };
    let own_instance = match (interactive && lent_tray.is_none())
        .then(|| crate::tray::claim(&config.data_dir))
        .transpose()?
    {
        Some(crate::tray::Claim::Shown) => {
            return Ok((
                serde_json::json!({ "already_running": true, "shown": true }),
                After::default(),
            ));
        }
        Some(crate::tray::Claim::Owned(instance)) => Some(instance),
        None => None,
    };
    let instance = lent_instance.or(own_instance.as_ref());
    let tray = interactive && lent_tray.unwrap_or(true);
    let (journal, recovered, mut senders) = Journal::open(
        &config.scene_dir(),
        Options {
            senders: 3,
            ..Options::default()
        },
    )?;
    let mut scene = recovered.scene;
    #[cfg(feature = "measure")]
    let needs_relation = scripted || recorded || opts.backend_load > 0;
    #[cfg(not(feature = "measure"))]
    let needs_relation = false;
    let rel = match crate::e2e::relation(&scene) {
        Ok(rel) => Some(rel),
        Err(e) if needs_relation => return Err(e),
        Err(_) => None,
    };
    let mut first_ops: Vec<SceneOp> = Vec::new();
    let mut import_notice: Option<Arc<str>> = None;
    if lent_tray.is_some()
        && let Some(imported) = crate::import_old::first_start(&config.data_dir, &mut scene)
    {
        first_ops.extend(imported.ops);
        import_notice = Some(imported.notice);
    }
    if scene.workspaces.is_empty() {
        let op = SceneOp::AddWorkspace(Box::new(lince_scene::NewWorkspace {
            workspace: lince_scene::Workspace::new(Pid::generate(), "Workspace 1", 0),
            settings: Vec::new(),
        }));
        scene
            .apply(&op)
            .map_err(|e| io::Error::other(format!("the first workspace: {e}")))?;
        first_ops.push(op);
    }
    for op in crate::elements::upgrade_corner_controls(&scene) {
        scene
            .apply(&op)
            .map_err(|e| io::Error::other(format!("updating saved workspace controls: {e}")))?;
        first_ops.push(op);
    }
    let mut purged = crate::trash::purge_expired(&mut scene, start_unix_ms as i64);
    for name in &purged.names {
        eprintln!("lince-interface: “{name}” was in the trash longer than its retention: purged");
    }
    for why in &purged.failed {
        eprintln!("lince-interface: a workspace stays in the trash: {why}");
    }
    let purge_ops = std::mem::take(&mut purged.ops);
    let def = rel
        .as_ref()
        .map(|rel| crate::e2e::relation_def(&scene, rel))
        .transpose()?;
    let relation_rules = rel
        .as_ref()
        .and_then(|rel| crate::records::area_rules(&scene, rel.area));
    let initial_appearance: Vec<_> = rel
        .as_ref()
        .map(|rel| {
            scene
                .settings_of(rel.area)
                .filter(|(key, _)| key.starts_with("shader.appearance"))
                .map(|(key, v)| (key.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    let workspace = match &rel {
        Some(rel) => scene
            .placements
            .get(&rel.area)
            .map_or(Pid::NIL, |p| p.workspace),
        None => {
            let in_order = scene.workspaces_in_order();
            let kept =
                |w: &&&lince_scene::Workspace| crate::trash::trashed_at(&scene, w.pid).is_none();
            let flat = in_order
                .iter()
                .find(|w| kept(w) && !crate::world3d::is_spatial(&scene, w.pid));
            flat.or_else(|| in_order.iter().find(kept))
                .or(in_order.first())
                .map_or(Pid::NIL, |w| w.pid)
        }
    };
    let saved_places = programs::saved_places(&scene, workspace);
    let seeded = crate::elements::seed(&scene, workspace);
    for op in seeded.iter().flatten() {
        scene
            .apply(op)
            .map_err(|e| io::Error::other(format!("seeding the default elements: {e}")))?;
    }
    let mut seeded_others: Vec<SceneOp> = Vec::new();
    let all: Vec<Pid> = scene
        .workspaces_in_order()
        .into_iter()
        .map(|w| w.pid)
        .filter(|&p| p != workspace)
        .collect();
    for ws in all {
        for op in crate::elements::seed(&scene, ws).into_iter().flatten() {
            scene
                .apply(&op)
                .map_err(|e| io::Error::other(format!("seeding the default elements: {e}")))?;
            seeded_others.push(op);
        }
    }
    let every: Vec<Pid> = scene
        .workspaces_in_order()
        .into_iter()
        .map(|w| w.pid)
        .collect();
    for ws in every {
        for op in crate::store::seed_components(&scene, ws) {
            scene.apply(&op).map_err(|e| {
                io::Error::other(format!("seeding the components' default elements: {e}"))
            })?;
            seeded_others.push(op);
        }
    }
    let (others, held, order) = crate::spaces::loads(
        &scene,
        workspace,
        &crate::world3d::assets_dir(&config.data_dir),
    );
    let shown_cameras = scene
        .workspaces
        .get(&workspace)
        .map(|w| w.cameras)
        .unwrap_or_default();
    let elements = crate::elements::saved(&scene, workspace);
    #[cfg(feature = "measure")]
    let elements_saved: Vec<crate::elements::Saved> = elements.clone();
    let mut feed = crate::workspace::Feed::from_scene(
        &scene,
        workspace,
        crate::commands::table(),
        crate::commands::bindings_path(&config.data_dir),
    );
    feed.config_files = Some(crate::workspace::config::Files::open(&config.data_dir)?);
    let folders_file = config.data_dir.join(crate::folders::KEPT_FILE);
    feed.folders = crate::folders::Kept::read(&folders_file);
    feed.undo = Some(journal.undo_labels());
    let drafts_file = config.data_dir.join(crate::drafts::FILE);
    crate::adapter::ide::keep_drafts(config.data_dir.join(crate::adapter::ide::DRAFTS_DIR));
    let saved_drafts = crate::drafts::read(&drafts_file);
    let saved_theme = crate::theme::saved(&scene);
    let stage_chords = crate::commands::rebind(
        &crate::commands::stage_bindings(&feed.table, &Default::default(), opts.session),
        &crate::commands::stage_bindings(&feed.table, &feed.bindings, opts.session),
    );
    let members: Vec<SavedMember> = rel
        .iter()
        .flat_map(|rel| scene.members_of(rel.area))
        .map(|(key, p)| {
            let c = p.pos.to_units();
            (
                key,
                p.pid,
                [c[0], c[1]],
                p.natural,
                literal_colour(p.summary.colour),
                p.flags,
            )
        })
        .collect();
    #[cfg(feature = "measure")]
    let saved_members = members.len();
    let practice_workspaces = crate::practice::saved(&scene);
    #[cfg(feature = "measure")]
    let scene_restored_ms = since();

    let fonts = crate::heap_audit::scope("fonts", font_db).map_err(io::Error::other)?;
    let (stage_ends, content_ends, dynamics_ends) = lince_wire::channels()?;
    let plan = opts.priorities.then(crate::priority::Plan::probe);
    feed.folders_writer = crate::folders::KeptWriter::spawn(
        folders_file,
        Box::new(move || {
            if let Some(plan) = plan {
                let _ = plan.apply(crate::priority::Class::Lowered);
            }
        }),
    )
    .ok();
    let drafts_writer = crate::drafts::Writer::spawn(
        drafts_file,
        Box::new(move || {
            if let Some(plan) = plan {
                let _ = plan.apply(crate::priority::Class::Lowered);
            }
        }),
    )
    .ok();
    let dynamics = lince_dynamics::spawn(
        lince_dynamics::Config::default(),
        lince_dynamics::Links::from_wire(dynamics_ends),
    );
    if let Some(plan) = plan {
        plan.apply_named("dynamics", crate::priority::Class::Raised);
    }
    #[cfg(feature = "measure")]
    let h1 = opts.physics;
    let interner = Arc::new(Mutex::new(Interner::default()));
    #[cfg(feature = "measure")]
    let pushed = Arc::new(AtomicU64::new(0));
    let sink = senders.pop().map(|mut tx| {
        if !first_ops.is_empty() {
            tx.push(Batch {
                group: 0,
                ops: first_ops,
            });
        }
        if !purge_ops.is_empty() {
            tx.push(Batch {
                group: 0,
                ops: purge_ops,
            });
        }
        let mut seeds = seeded.clone().unwrap_or_default();
        seeds.extend(seeded_others.iter().cloned());
        if !seeds.is_empty() {
            tx.push(Batch {
                group: 0,
                ops: seeds,
            });
        }
        crate::adding::SharedSink::new(Box::new(SceneSink {
            tx,
            uids: Arc::clone(&interner),
            #[cfg(feature = "measure")]
            pushed: Arc::clone(&pushed),
        }))
    });
    let castle_reader = senders.pop();
    let canvas_writer = senders.pop();
    let (topology_ui, topology_jobs) = tokio::sync::mpsc::channel(16);
    let restored_items = crate::store::restorable(
        &scene,
        workspace,
        rel.as_ref().map_or(Pid::NIL, |rel| rel.area),
    );
    let backend_nice = plan
        .filter(|p| !p.raised)
        .map(|p| p.nice(crate::priority::Class::Lowered));
    let (cell_dir, backend_threads) = (config.cell_dir(), config.backend_threads);
    let opening = thread::Builder::new()
        .name("cell-open".into())
        .spawn(move || {
            let opened = match lent_backend {
                Some(backend) => Ok(backend),
                None => Backend::open_at(&cell_dir, backend_threads, backend_nice),
            };
            let backend = opened.and_then(|backend| {
                let saved = backend
                    .block_on(store::config::get(&backend.cell().store.pool))
                    .map_err(io::Error::other)?;
                let language = saved
                    .as_ref()
                    .and_then(|cfg| lince_i18n::Language::from_tag(&cfg.language))
                    .unwrap_or_default();
                lince_i18n::initialize(language).map_err(io::Error::other)?;
                Ok(backend)
            });
            #[cfg(feature = "measure")]
            let backend = (backend, Instant::now());
            backend
        })?;

    let stage_wake = stage_ends.wake.clone();
    let raster_wake = Wake::parked();
    let (raster_tx, raster_req_rx) = mailbox::<RasterRequest>(64, Some(raster_wake.clone()));
    let (raster_done_tx, raster_rx) = mailbox::<RasterDone>(64, Some(stage_wake.clone()));
    let (mut ctl, ctl_rx) = mailbox::<StageCtl>(4_096, Some(stage_wake));
    let links = StageLinks::new(stage_ends, raster_tx, raster_rx, ctl_rx);
    let raster_fonts = Arc::clone(&fonts);
    let raster_stats = ThreadStats::new();
    let raster_join = thread::Builder::new()
        .name("raster".into())
        .spawn(move || {
            raster::run(
                raster_fonts,
                RasterLinks {
                    wake: raster_wake,
                    rx: raster_req_rx,
                    tx: raster_done_tx,
                },
                raster_stats,
            )
        })?;

    let status = Arc::new(StageStatus::default());
    let stage_status = Arc::clone(&status);
    let saved_flat = shown_cameras.flat;
    let saved_centre = saved_flat.centre.to_units();
    let centre = opts.centre.unwrap_or_else(|| {
        rel.as_ref()
            .map_or([saved_centre[0], saved_centre[1]], |rel| rel.camera)
    });
    let zoom =
        if (rel.is_none() || opts.until_end) && opts.centre.is_none() && saved_flat.zoom > 0.0 {
            saved_flat.zoom
        } else {
            opts.zoom
        };
    let nested = NestedOptions {
        outputs: opts.outputs.max(1),
        fullscreen: opts.fullscreen,
        size: (opts.width, opts.height),
        ..NestedOptions::default()
    };
    let compositor = opts.compositor
        || opts.xwayland
        || !opts.programs.is_empty()
        || !opts.helpers.is_empty()
        || !opts.applications.is_empty();
    let xwayland = opts.xwayland;
    let restore_outputs = !recorded && !scripted;
    let saved_outputs = scene.outputs.clone();
    #[cfg(not(feature = "measure"))]
    let start = None;
    #[cfg(feature = "measure")]
    let start = match opts.room {
        true => Some(
            scene
                .workspaces
                .values()
                .find(|w| {
                    &*w.name == crate::fixtures::ROOM && crate::world3d::is_spatial(&scene, w.pid)
                })
                .map(|w| w.pid)
                .ok_or_else(|| {
                    io::Error::other(
                        "no spatial Room in the saved scene: run `lince-interface fixtures` first",
                    )
                })?,
        ),
        false => None,
    };
    let (started_tx, started_rx) = mpsc::channel();
    #[cfg(feature = "measure")]
    let presses = PressTraces::default();
    let setup = StageSetup {
        #[cfg(feature = "measure")]
        presses: presses.clone(),
        centre,
        zoom,
        area: rel.as_ref().map(|rel| {
            (
                rel.pos,
                rel.size,
                literal_colour(rel.colour),
                rel.area,
                scene
                    .placements
                    .get(&rel.area)
                    .map(|p| p.flags)
                    .unwrap_or_default(),
            )
        }),
        workspace,
        members,
        elements,
        #[cfg(feature = "measure")]
        echo: !h1 && opts.script,
        #[cfg(feature = "measure")]
        terminal: opts.terminal,
        #[cfg(feature = "measure")]
        editor: opts.editor,
        #[cfg(feature = "measure")]
        images: opts.images,
        restored: restored_items.clone(),
        sink,
        compositor,
        xwayland,
        saved_places,
        keeping: crate::grants::Keeping {
            store: crate::grants::KeptStore::new(&config.data_dir),
            pinned: scene
                .placements
                .values()
                .filter(|p| p.pin.is_some())
                .map(|p| p.pid)
                .collect(),
        },
        groups: crate::adding::saved_groups(&scene, workspace),
        chords: stage_chords,
        repeating: crate::commands::repeating(&feed.table, opts.session),
        global: crate::commands::global(&feed.table, opts.session),
        input: crate::desktop::with_park_input(
            crate::input_settings::read(&crate::commands::bindings_path(&config.data_dir)),
            &config.data_dir,
        ),
        arrow: crate::cursor::default_arrow(1.0),
        cameras: shown_cameras,
        view3d: scene
            .workspaces
            .get(&workspace)
            .map(|w| w.view3d)
            .unwrap_or_default(),
        arrangement: scene
            .workspaces
            .get(&workspace)
            .map(|w| w.arrangement.clone())
            .unwrap_or_default(),
        others,
        held,
        order,
        assets: crate::world3d::assets_dir(&config.data_dir),
        canvas: crate::background::Looks::of(&scene),
        save_cameras: !recorded,
        outputs: restore_outputs.then(|| scene.outputs.clone()),
        start,
        #[cfg(feature = "measure")]
        switch: opts.switch,
        started_tx,
    };
    #[cfg(feature = "measure")]
    let back_to_back = opts.back_to_back.then_some((opts.width, opts.height));
    let driven = opts
        .drive
        .as_ref()
        .map(|d| (d.picture, d.case.size, d.case.scale));
    let on_displays = opts.host == crate::config::Host::Drm;
    let (desktop_settings, desktop_problem) = crate::desktop::Settings::read(&config.data_dir);
    let display_choices = crate::desktop_settings::display_choices(&config.data_dir);
    let saved_magnifications = crate::desktop_settings::magnifications(&display_choices);
    let canvas_looks = crate::background::Looks::of(&scene);
    let opening_order =
        crate::opening::read_order(&crate::commands::bindings_path(&config.data_dir));
    let pointer_settings = desktop_settings.pointer.clone();
    let (session_end, session_ended) = mpsc::channel::<()>();
    let stage_ended = session_end.clone();
    let window_end = session_end.clone();
    let restart = crate::insight::Restart::new(session_end.clone());
    let content_restart = restart.clone();
    let backup = crate::sync::Backup::new(session_end.clone()).in_product(interactive && lent_tray.is_some() && !opts.session);
    let content_backup = backup.clone();
    if opts.session {
        feed.logout = Some(session_end);
    }
    let stage_join = thread::Builder::new().name("stage".into()).spawn(move || -> Result<(lince_stage::stage::StageReport, Option<programs::ProgramStats>), String> {
        if let Some(plan) = plan {
            let _ = plan.apply(crate::priority::Class::Stage);
        }
        let _ended = Ended(stage_ended);
        if let Some((picture, [width, height], scale)) = driven {
            let out = lince_stage::host::headless::HeadlessOutput { name: "driven".into(), width, height, period_ns: DRIVE_PERIOD_NS, scale, phase_offset_ns: 0 };
            if picture {
                let gpu = Gpu::new(DeviceConfig { wsi: false, validation: false }).map_err(|e| e.to_string())?;
                let host = lince_stage::host::headless::HeadlessHost::new(&gpu, &[out]).map_err(|e| e.to_string())?;
                let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| e.to_string())?;
                return run_stage(stage, grants, setup);
            }
            let host = lince_stage::host::null::NullHost::new(&[out]).map_err(|e| e.to_string())?;
            let (stage, grants) = Stage::new_null(host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| e.to_string())?;
            return run_stage(stage, grants, setup);
        }
        #[cfg(feature = "measure")]
        if let Some((width, height)) = back_to_back {
            let gpu = Gpu::new(DeviceConfig { wsi: false, validation: false }).map_err(|e| e.to_string())?;
            let out = lince_stage::host::headless::HeadlessOutput { name: "back-to-back".into(), width, height, period_ns: 1_000_000, scale: 1.0, phase_offset_ns: 0 };
            let host = lince_stage::host::headless::HeadlessHost::new(&gpu, &[out]).map_err(|e| e.to_string())?;
            let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| e.to_string())?;
            return run_stage(stage, grants, setup);
        }
        if on_displays {
            let said = |e: String| {
                eprintln!("lince-interface: the displays: {e}");
                e
            };
            let mut cfg = lince_host_drm::DrmConfig::from_env().map_err(|e| said(format!("LINCE_DRM_*: {e}")))?;
            pointer_settings.apply(&mut cfg.input);
            crate::desktop_settings::apply_displays(&display_choices, &mut cfg);
            let (gpu, host) = lince_host_drm::open(cfg, DeviceConfig { wsi: false, validation: false }).map_err(|e| said(e.to_string()))?;
            let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| said(e.to_string()))?;
            run_stage(stage, grants, setup)
        } else {
            let gpu = Gpu::new(DeviceConfig { wsi: true, validation: false }).map_err(|e| e.to_string())?;
            let host = NestedHost::new(&gpu, nested).map_err(|e| e.to_string())?;
            let (stage, grants) = Stage::new(gpu, host, links, StageConfig::default(), ThreadStats::new(), stage_status).map_err(|e| e.to_string())?;
            run_stage(stage, grants, setup)
        }
    })?;
    let started = match started_rx.recv_timeout(Duration::from_secs(60)) {
        Ok(started) => started,
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let why = match stage_join.join() {
                Ok(Err(e)) => e,
                Ok(Ok(_)) => "it ended".into(),
                Err(_) => "its thread panicked".into(),
            };
            return Err(io::Error::other(format!("the Stage did not start: {why}")));
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            return Err(io::Error::other(
                "the Stage did not start: is a Wayland compositor running?",
            ));
        }
    };
    #[cfg(feature = "measure")]
    let stage_started_ms = since();
    let _ = started.adder.window(crate::tray::Message::Start {
        end: window_end,
        tray,
    });
    let _tray = tray
        .then(|| crate::tray::start(started.adder.clone()))
        .flatten();
    if let Some(instance) = instance {
        crate::tray::attach(instance, started.adder.clone());
    }
    crate::desktop_settings::magnify_at_start(&started.adder, saved_magnifications);
    #[cfg(feature = "measure")]
    let rest = RestWatch::start(Arc::clone(&status))?;

    let (bus_tx, bus_rx) = bus_ring(&content_ends.wake, 4_096);
    let (actions_tx, actions_rx) = access_ring(&content_ends.wake, 64);
    let access = opts
        .access
        .then(|| Access::start(true, Some(actions_tx)))
        .transpose()?;
    let held: Arc<Mutex<Held>> = Arc::default();
    let acks: Arc<OnceLock<Arc<adapter::Acks>>> = Arc::default();
    let content_held = Arc::clone(&held);
    let content_acks = Arc::clone(&acks);
    let combined_bus = crate::practice::route::Output::new(bus_tx);
    let (practice, practice_server) = crate::practice::channel(
        config.data_dir.clone(),
        interner.clone(),
        combined_bus.clone(),
    );
    let content_practice = practice.clone();
    let practice_acks = practice.clone();
    let access_sink = access.as_ref().map(Access::sink);
    let grants = started.grants;
    let area_item = started.area_item;
    #[cfg(feature = "measure")]
    let echo_item = started.echo_item;
    let area_title = rel
        .as_ref()
        .map(|rel| rel.title.clone())
        .unwrap_or_default();
    let map_area_pid = rel.as_ref().map_or(Pid::NIL, |rel| rel.area);
    let placed_elements = started.elements.clone();
    let canvas = started.canvas;
    #[cfg(feature = "measure")]
    let terminal_item = started.terminal_item;
    #[cfg(feature = "measure")]
    let editor_item = started.editor_item;
    #[cfg(feature = "measure")]
    let image_items = started.image_items.clone();
    let adder = started.adder.clone();
    let restored_ids = started.restored.clone();
    let window_list = started.window_list.clone();
    let automation = started.automation.clone();
    let other_spaces = started.spaces;
    let start_outputs = started.outputs.clone();
    let first_shown = start_outputs
        .first()
        .and_then(|(_, w)| *w)
        .unwrap_or(canvas);
    let start_shown = first_shown == canvas;
    let start_visible = start_outputs.iter().any(|(_, ws)| *ws == Some(canvas));
    let castles_dir = config.data_dir.clone();
    let lesson_dir = config.data_dir.clone();
    let term_env: Vec<(String, String)> = started
        .socket
        .iter()
        .map(|s| ("WAYLAND_DISPLAY".to_string(), s.clone()))
        .collect();
    let (desktop_socket, desktop_x_display, desktop_session) =
        (started.socket.clone(), started.x_display, opts.session);
    let term_nice = plan.map(|p| p.nice(crate::priority::Class::Normal));
    let trimmer = match opts.trim {
        true => Some(crate::memory::Trimmer::spawn(Box::new(move || {
            if let Some(plan) = plan {
                let _ = plan.apply(crate::priority::Class::Lowered);
            }
        }))?),
        false => None,
    };
    let content_trimmer = trimmer.clone();
    let content_uids = Arc::clone(&interner);
    let carry_grants = crate::carry::GrantsSlot::default();
    let lamp_connection = crate::driver::action_binding::Connection::default();
    let content_lamp_connection = lamp_connection.clone();
    let document_cell = crate::scene_doc::network::Backend::default();
    let content_document_cell = document_cell.clone();
    let content_carry_grants = Arc::clone(&carry_grants);
    let park_session = opts.session;
    let effect_uids = Arc::clone(&interner);
    #[cfg(feature = "measure")]
    let tracing_outputs = recorded || opts.park_trace;
    #[cfg(feature = "measure")]
    let (markers, intervals) = tracing_outputs
        .then(crate::driver::workflow_record::MeasureMarkers::channel)
        .unzip();
    let (poster_tx, poster_rx) = mpsc::channel::<lince_content::jobs::Poster>();
    let content_join =
        thread::Builder::new()
            .name("content".into())
            .spawn(move || -> Result<u64, String> {
                if let Some(plan) = plan {
                    let _ = plan.apply(crate::priority::Class::Raised);
                }
                let mut c = Content::new(grants, fonts)?;
                #[cfg(feature = "measure")]
                if let Some(markers) = markers {
                    c.w.set_ext(std::rc::Rc::new(markers));
                }
                crate::geist::install(&mut c.w);
                let _ = poster_tx.send(c.w.poster());
                crate::practice::install(&mut c.w, content_practice, practice_workspaces);
                adder.content(c.w.poster());
                c.w.mono_face = MONO_FACE;
                crate::local_time::install(&mut c.w);
                c.w.set_script_face(Some(SCRIPT_FACE));
                crate::cjk::install(&mut c.w);
                let catalogue: Vec<(&str, u32)> = fields::FIELDS
                    .iter()
                    .map(|(id, name)| (*name, *id))
                    .collect();
                c.w.schema = FieldCatalogue::new(&catalogue);
                crate::boards::install(&mut c.w, first_shown);
                crate::life::install(&mut c.w);
                crate::trust::install(&mut c.w, content_uids.clone());
                crate::instinct::install(&mut c.w);
                crate::insight::install(&mut c.w, park_session, content_uids.clone());
                crate::insight::hear_restart(&mut c.w, park_session, content_restart);
                crate::rendering::install(&mut c.w);
                crate::representations::install(&mut c.w);
                crate::shared_geometry::install(&mut c.w);
                crate::scale_route::install(&mut c.w);
                crate::offline_package::install(&mut c.w, &lesson_dir);
                crate::area_influence::install(&mut c.w);
                crate::orbit_fly_walk::install(&mut c.w);
                crate::room_content::install(&mut c.w);
                crate::room_wall::install(&mut c.w, &lesson_dir);
                crate::observe_follow::install(&mut c.w, &lesson_dir);
                crate::item_properties::install(&mut c.w, content_uids.clone());
                crate::spaces::components::install(&mut c.w, content_uids.clone());
                crate::sync::install(
                    &mut c.w,
                    content_backup,
                    park_session,
                    content_carry_grants.clone(),
                    content_uids.clone(),
                );
                c.w.set_ext(std::rc::Rc::new(content_lamp_connection.clone()));
                crate::scene_doc::network::install(
                    &mut c.w,
                    content_document_cell.clone(),
                    &lesson_dir,
                );
                if desktop_session && let Some(socket) = &desktop_socket {
                    c.w.set_ext(std::rc::Rc::new(crate::fiote::BrowserDisplay(
                        socket.clone(),
                        desktop_x_display,
                    )));
                }
                crate::fiote::install(&mut c.w, content_uids.clone(), &lesson_dir);
                let opening_uids = content_uids.clone();
                crate::records::install(&mut c.w, content_uids.clone());
                crate::areas::install(&mut c.w);
                crate::files::install(&mut c.w, effect_uids.clone());
                crate::canvas_host::topology::install(&mut c.w, topology_ui);
                crate::sands::install(&mut c.w, crate::world3d::assets_dir(&lesson_dir));
                crate::media::install(&mut c.w, content_uids.clone());
                crate::scene_doc::install(
                    &mut c.w,
                    content_carry_grants.clone(),
                    Some(adder.clone()),
                    &lesson_dir,
                );
                crate::driver::bench_castle::install(&mut c.w, &lesson_dir);
                crate::character_appearance::install(&mut c.w, &lesson_dir);
                // Ailuros 13: the reference ngspice run names its program through the builder's
                // file grant, and is confined by this program's own `bounded-tool`.
                crate::driver::experiment::worker::install_program_grants(
                    &mut c.w,
                    content_carry_grants.clone(),
                );
                // Ailuros 01: a revision is unpacked into, and opened from, a granted folder.
                crate::driver::ailuros_project::unpack::install_grants(
                    &mut c.w,
                    content_carry_grants.clone(),
                );
                if let Ok(shim) = std::env::current_exe() {
                    crate::driver::experiment::worker::install_confining_shim(&mut c.w, shim);
                }
                crate::carry::install(&mut c.w, content_carry_grants);
                crate::driver::ailuros_project::karma::install(&mut c.w);
                crate::desktop::install(
                    &mut c.w,
                    desktop_settings,
                    desktop_problem,
                    desktop_socket,
                    desktop_x_display,
                    desktop_session,
                );
                crate::desktop_settings::install(
                    &mut c.w,
                    Some(adder.clone()),
                    &lesson_dir,
                    on_displays,
                );
                crate::background::install(&mut c.w, canvas_looks, Some(adder.clone()));
                crate::opening::install(&mut c.w, opening_uids, opening_order, Some(adder.clone()));
                crate::theme::install(&mut c.w, saved_theme, Some(adder.clone()));
                if let Some(flag) = crate::desktop::lock_flag(&c.w) {
                    adder.locked(flag);
                }
                crate::drafts::keep(&mut c.w, saved_drafts, drafts_writer);
                crate::saving::install(&mut c.w, Some(adder.clone()));
                if crate::effects::mesh::shown() {
                    let bodies = adder.clone();
                    c.w.set_ext(std::rc::Rc::new(crate::effects::mesh::ToStage(
                        std::rc::Rc::new(move |b| {
                            bodies.bodies(b);
                        }),
                    )));
                }
                let floating = adder.clone();
                c.w.set_ext(std::rc::Rc::new(crate::effects::floating::ToStage(
                    std::rc::Rc::new(move |changes| {
                        floating.floating(changes);
                    }),
                )));
                let readings = adder.clone();
                c.w.set_ext(std::rc::Rc::new(crate::effects::LightReadings(
                    std::rc::Rc::new(move |r| {
                        readings.light_readings(r);
                    }),
                )));
                let effects = adder.clone();
                crate::effects::install(
                    &mut c.w,
                    std::rc::Rc::new(move |changes| {
                        effects.effects(changes);
                    }),
                );
                crate::effect_text::install(&mut c.w);
                let workspace_elements = crate::elements::declare(
                    &mut c.w,
                    if start_visible { &placed_elements } else { &[] },
                    canvas,
                );
                crate::notice::install(&mut c.w, &workspace_elements);
                if let Some(line) = import_notice.clone() {
                    c.w.notices.push(line);
                }
                let model = workspace_elements.model();
                let components = if start_visible {
                    if let (Some(item), Some(def)) = (area_item, &def) {
                        crate::spaces::components::surface::register(
                            &mut c.w,
                            item,
                            map_area_pid,
                            workspace,
                            &initial_appearance,
                        );
                        crate::boards::note_area(
                            &mut c.w,
                            canvas,
                            item,
                            map_area_pid,
                            &area_title,
                            &def.query,
                        );
                    }
                    let components = match &def {
                        Some(def) => crate::components::install_relation(
                            &mut c,
                            def,
                            area_item.map(|i| (i, area_title.as_str())),
                            &[],
                        ),
                        None => lince_components::Components::install(&mut c.w),
                    };
                    if let (Some(item), Some(rules)) = (area_item, &relation_rules) {
                        crate::records::restore_rules(&mut c.w, item, rules);
                    }
                    components
                } else {
                    let components = lince_components::Components::install(&mut c.w);
                    if let (Some(item), Some(def)) = (area_item, &def) {
                        let (t, d, title, rules) = (
                            components.clone(),
                            def.clone(),
                            area_title.clone(),
                            relation_rules.clone(),
                        );
                        crate::spaces::later(
                            &mut c.w,
                            canvas,
                            Box::new(move |w: &mut lince_content::world::World| {
                                crate::spaces::components::surface::register(
                                    w,
                                    item,
                                    map_area_pid,
                                    workspace,
                                    &initial_appearance,
                                );
                                crate::boards::note_area(
                                    w,
                                    canvas,
                                    item,
                                    map_area_pid,
                                    &title,
                                    &d.query,
                                );
                                t.declare(w, item, &title, lince_components::Kind::ProteinArea(d));
                                if let Some(rules) = &rules {
                                    crate::records::restore_rules(w, item, rules);
                                }
                            }),
                        );
                    }
                    components
                };
                crate::effect_editor::install(&mut c.w, components.docs.clone(), effect_uids);
                components
                    .sessions
                    .set_on_open(Box::new(move |key, def, io| {
                        let program = crate::adapter::terminal::Program {
                            cols: def.cols,
                            rows: def.rows,
                            env: term_env.clone(),
                            nice: term_nice,
                            command: crate::terminal::command(key, TERM_COMMAND),
                            ..Default::default()
                        };
                        let _ = crate::adapter::terminal::start(io, program);
                    }));
                c.w.set_ext(std::rc::Rc::new(crate::store::Placing {
                    components: components.clone(),
                    workspace: workspace_elements.clone(),
                    canvas: std::cell::Cell::new(first_shown),
                    adder: Some(adder.clone()),
                    view: 0,
                    sands: Default::default(),
                }));
                c.w.set(model.store, crate::store::catalogue());
                if let Some(link) = &automation {
                    crate::programs::park_page(&mut c.w, link);
                }
                if let Some(list) = &window_list {
                    let poster = c.w.poster();
                    list.connect(Box::new(move |windows| {
                        poster.post(move |w: &mut lince_content::world::World| {
                            if let Some(placing) = w.ext::<crate::store::Placing>() {
                                let m = placing.workspace.model();
                                crate::geist::windows_changed(w, &windows);
                                w.set(m.windows, windows);
                            }
                        });
                    }));
                    let poster = c.w.poster();
                    list.connect_not_responding(Box::new(move |ids| {
                        poster.post(move |w: &mut lince_content::world::World| {
                            if let Some(placing) = w.ext::<crate::store::Placing>() {
                                let m = placing.workspace.model();
                                w.set(m.not_responding, ids);
                            }
                        });
                    }));
                    let poster = c.w.poster();
                    list.connect_shared(Box::new(move |shared| {
                        poster.post(move |w: &mut lince_content::world::World| {
                            if let Some(placing) = w.ext::<crate::store::Placing>() {
                                let m = placing.workspace.model();
                                w.set(m.shared_windows, shared);
                            }
                        });
                    }));
                }
                if start_visible {
                    for (n, id) in restored_items.iter().zip(&restored_ids) {
                        if let Some(item) = *id {
                            crate::store::declare(&mut c.w, item, n);
                        }
                    }
                } else {
                    let restored = restored_items
                        .iter()
                        .cloned()
                        .zip(restored_ids.iter().copied())
                        .collect();
                    crate::spaces::hold(
                        &mut c.w,
                        crate::spaces::Placed {
                            pid: workspace,
                            stage: canvas,
                            elements: placed_elements.clone(),
                            restored,
                            world: None,
                        },
                    );
                }
                crate::store::organ_drain(&mut c.w, components.organ.clone());
                if let Some(reader) = castle_reader {
                    let lower: Box<dyn FnOnce() + Send> = Box::new(move || {
                        if let Some(plan) = plan {
                            let _ = plan.apply(crate::priority::Class::Lowered);
                        }
                    });
                    c.w.set(
                        components.castles.directory,
                        Some(Arc::from(
                            castles_dir.join(crate::castles::DIR).display().to_string(),
                        )),
                    );
                    let worker = crate::castles::Worker::spawn(
                        crate::castles::Library::new(&castles_dir),
                        crate::castles::journal_reader(reader),
                        adder.clone(),
                        c.w.poster(),
                        0,
                        Arc::new(crate::store::declare),
                        lower,
                    )
                    .map_err(|e| e.to_string())?;
                    let resolver = adder.clone();
                    crate::castles::drain(
                        &mut c.w,
                        components.castles.clone(),
                        worker,
                        std::rc::Rc::new(move |items: Vec<u32>, then: crate::adding::Pids| {
                            resolver.pids(items, then);
                        }),
                    );
                }
                #[cfg(feature = "measure")]
                if let Some(item) = terminal_item {
                    let def = lince_components::terminal::TerminalDef {
                        session: "shell".into(),
                        cols: 100,
                        rows: 30,
                        face: MONO_FACE,
                        size: 14.0,
                    };
                    components.declare(
                        &mut c.w,
                        item,
                        "Terminal",
                        lince_components::Kind::Terminal(def),
                    );
                }
                #[cfg(feature = "measure")]
                if let Some(item) = editor_item {
                    let def = lince_components::editor::EditorDef {
                        doc: "bench.rs".into(),
                        text: editor_text(EDITOR_LINES).into(),
                        syntax: lince_components::editor::Syntax::Rust,
                        tab: 4,
                        face: MONO_FACE,
                        size: 14.0,
                    };
                    components.declare(
                        &mut c.w,
                        item,
                        "bench.rs",
                        lince_components::Kind::Editor(def),
                    );
                }
                #[cfg(feature = "measure")]
                for (i, &item) in image_items.iter().enumerate() {
                    let source = format!("files/pictures/pic-{i}.png");
                    c.w.add_item(
                        item,
                        &format!("Picture {i}"),
                        std::rc::Rc::new(move |w: &mut lince_content::world::World, _it, root| {
                            use lince_content::style::{LayoutStyle, Sizing, Visual};
                            w.image_source(
                                root,
                                LayoutStyle::default()
                                    .w(Sizing::Fill(1.0))
                                    .h(Sizing::Fill(1.0)),
                                Visual::NONE,
                                &source,
                                4 << 20,
                                lince_content::image::ImageFit::Fill,
                            );
                        }),
                    );
                    c.w.summary_picture(
                        item,
                        &format!("files/pictures/pic-{i}.png"),
                        4 << 20,
                        lince_content::image::ImageFit::Fill,
                    );
                }
                let mut feed = feed;
                feed.placed(
                    workspace,
                    canvas,
                    crate::workspace::Items::of(&placed_elements),
                );
                let mut spatial: Vec<u8> = Vec::new();
                for p in other_spaces {
                    feed.placed(p.pid, p.stage, p.items());
                    if p.world.is_some() {
                        spatial.push(p.stage);
                    }
                    crate::spaces::hold(&mut c.w, p);
                }
                feed.save_outputs = restore_outputs;
                feed.outputs = start_outputs
                    .iter()
                    .map(|(key, _)| crate::workspace::OutputRec {
                        key: key.clone(),
                        saved: saved_outputs.get(key).cloned().unwrap_or_default(),
                    })
                    .collect();
                feed.show(first_shown);
                let rest =
                    crate::workspace::install(&mut c.w, &workspace_elements, feed, adder.clone());
                crate::appearance::install(
                    &mut c.w,
                    workspace_elements.model().settings,
                    adder.clone(),
                );
                crate::effect_preview::install(&mut c.w, workspace_elements.model().settings);
                for ws in spatial {
                    crate::workspace::mark_spatial(&mut c.w, ws, true);
                }
                let sessions = components.sessions.clone();
                crate::elements::carry_out(
                    &mut c.w,
                    &workspace_elements,
                    std::rc::Rc::new(move |items: &[u32]| {
                        #[cfg(feature = "measure")]
                        if terminal_item.is_some_and(|t| items.contains(&t)) {
                            sessions.close("shell");
                        }
                        crate::terminal::close_removed(&sessions, items);
                    }),
                    Some(rest),
                );
                let lower_lessons: Box<dyn FnOnce() + Send> = Box::new(move || {
                    if let Some(plan) = plan {
                        let _ = plan.apply(crate::priority::Class::Lowered);
                    }
                });
                crate::lesson::install(
                    &mut c.w,
                    &workspace_elements,
                    adder.clone(),
                    crate::lesson::Source::External,
                    &lesson_dir,
                    lower_lessons,
                );
                if let Some(t) = content_trimmer {
                    crate::memory::watch_releases(&mut c.w, t);
                }
                #[cfg(feature = "measure")]
                if let (Some(item), Some(def)) = (echo_item, &def) {
                    let sub = def.sub;
                    let tpl = lince_components::card::compile(
                        &mut c.w,
                        &lince_components::card::CardDef {
                            width: ECHO_SIZE[0],
                            properties: vec![lince_components::card::Property::text("head").edit()],
                            delete: false,
                        },
                        None,
                    );
                    c.w.add_item(
                        item,
                        "Echo",
                        std::rc::Rc::new(move |w: &mut lince_content::world::World, it, root| {
                            let record = w.items.get(&it).and_then(|i| i.record).or_else(|| {
                                w.untrack(|w| {
                                    let first = *w.sub_keys(sub).first()?;
                                    Some(
                                        w.store
                                            .subs
                                            .get(&sub)
                                            .and_then(|s| s.records.get(&first).copied())
                                            .unwrap_or(first),
                                    )
                                })
                            });
                            if let Some(r) = record {
                                if let Some(i) = w.items.get_mut(&it) {
                                    i.record = Some(r);
                                }
                                w.instantiate(tpl, root, r);
                            }
                        }),
                    );
                }
                let bus = BusEnds {
                    rx: bus_rx,
                    req: Box::new(move |r: Request| {
                        if let Ok(mut h) = content_held.lock() {
                            h.send(r);
                        }
                    }),
                    acked: Some(Arc::new(move |sub, rev| {
                        practice_acks.ack(sub, rev, content_acks.get());
                    })),
                    access_actions: access_sink.is_some().then_some(actions_rx),
                    access: access_sink,
                };
                let c = c.run(content_ends, Some(bus));
                Ok(c.turn)
            })?;
    #[cfg(feature = "measure")]
    let content_started_ms = since();
    let content_poster = poster_rx.recv_timeout(Duration::from_secs(10)).ok();

    let probe = |ctl: &mut lince_wire::Sender<StageCtl>| {
        let (reply, answer) = mpsc::channel();
        ctl.send(StageCtl::Probe { view: 0, reply });
        ctl.flush();
        answer.recv_timeout(Duration::from_secs(1)).ok()
    };
    let corner = started
        .elements
        .iter()
        .find(|e| e.kind == lince_workspace::Kind::CornerMark)
        .map(|e| e.item)
        .filter(|_| start_shown);
    let (mut scene_shown, mut elements_live) = (false, false);
    #[cfg(feature = "measure")]
    let (mut first_frame_ms, mut scene_shown_ms, mut elements_live_ms) = (None, None, None);
    let deadline = Instant::now() + Duration::from_secs(20);
    while (!scene_shown || (corner.is_some() && !elements_live)) && Instant::now() < deadline {
        if !scene_shown
            && let Some(p) = probe(&mut ctl)
            && p.frames > 0
        {
            #[cfg(feature = "measure")]
            first_frame_ms.get_or_insert_with(&since);
            if started
                .area_row
                .filter(|_| start_shown)
                .is_none_or(|r| p.visible.iter().any(|(row, _)| *row == r))
            {
                scene_shown = true;
                #[cfg(feature = "measure")]
                {
                    scene_shown_ms = Some(since());
                }
            }
        }
        if !elements_live
            && let Some(item) = corner
            && live_on_screen(&mut ctl, item)
        {
            elements_live = true;
            #[cfg(feature = "measure")]
            {
                elements_live_ms = Some(since());
            }
        }
        thread::sleep(Duration::from_millis(2));
    }
    #[cfg(feature = "measure")]
    let elements_at_start = elements_record(&mut ctl, &started.elements, &elements_saved);
    #[cfg(feature = "measure")]
    let snapshot_to = |suffix: &str| {
        opts.record
            .as_ref()
            .filter(|_| opts.snapshot)
            .map(|r| r.with_extension(format!("{suffix}.ppm")))
    };
    #[cfg(feature = "measure")]
    if let Some(path) = snapshot_to("start")
        && let Err(e) = snapshot(&mut ctl, &status, &path)
    {
        eprintln!("lince-interface: no start snapshot: {e}");
    }

    if opts.session
        && let Some(socket) = &started.socket
        && let Some(uwsm) = crate::launch::uwsm()
    {
        crate::launch::tell_uwsm_ready(uwsm, socket.clone(), started.x_display);
    }
    let mut children = Vec::new();
    if let Some(socket) = &started.socket {
        eprintln!(
            "lince-interface: programs connect to WAYLAND_DISPLAY={socket}{}",
            started
                .x_display
                .map_or_else(String::new, |d| format!(" (X11: DISPLAY=:{d})"))
        );
        for cmd in &opts.programs {
            children.push(crate::launch::at_base(|| {
                crate::launch::program(cmd, socket, started.x_display).spawn()
            })?);
        }
        for application in &opts.applications {
            if let Some((program, arguments)) = application.split_first() {
                children.push(crate::launch::at_base(|| {
                    crate::launch::direct(program, arguments, None, socket, started.x_display)
                        .spawn()
                })?);
            }
        }
        if let Some(link) = &started.automation {
            for spec in &opts.helpers {
                let (grants, cmd) = spec.split_once('=').unwrap_or(("", spec));
                let grants = programs::parse_grants(grants).map_err(std::io::Error::other)?;
                children.push(crate::launch::at_base(|| {
                    programs::spawn_helper(
                        link,
                        grants,
                        crate::launch::program(cmd, socket, started.x_display),
                    )
                })?);
            }
        }
    }

    let opened = opening
        .join()
        .map_err(|_| io::Error::other("the Cell's opening thread panicked"))?;
    #[cfg(feature = "measure")]
    let (backend, cell_opened) = opened;
    #[cfg(not(feature = "measure"))]
    let backend = opened;
    let backend = backend?;
    document_cell.attach(backend.handle(), backend.cell());
    let _design = content_poster
        .clone()
        .map(|poster| {
            crate::geist::design::attach(&backend.cell().engine, &config.data_dir, poster)
        })
        .transpose()
        .map_err(io::Error::other)?;
    let _geist = content_poster
        .clone()
        .map(|poster| {
            let lease=crate::geist::attach(&backend.cell().engine,poster.clone(),park_session)?;
            if let Some(channel)=backend.cell().information.clone() {
                poster.post(move |w|crate::geist::insight::install(w,channel,park_session));
            }
            Ok::<_,String>(lease)
        })
        .transpose()
        .map_err(io::Error::other)?;
    if let Some(host) = backend.cell().fiote.clone() {
        lamp_connection.attach(backend.handle(), host);
    }
    let language = lince_i18n::catalog().language;
    if language != lince_i18n::Language::English
        && let Some(poster) = &content_poster
    {
        poster.post(move |w: &mut lince_content::world::World| w.set_language(language));
    }
    #[cfg(feature = "measure")]
    let cell_open_ms = cell_opened.saturating_duration_since(t_start).as_secs_f64() * 1e3;
    if let Some(slot) = &started.file_grants {
        let _ = slot.set(backend.cell().engine.file_grants.clone());
    }
    started
        .minter
        .engine_ready(backend.cell().engine.file_grants.clone());
    let _ = carry_grants.set(backend.cell().engine.file_grants.clone());
    let practice_worker = content_poster
        .clone()
        .map(|poster| backend.handle().spawn(practice_server.serve(poster)));
    let output_display = if on_displays {
        started
            .socket
            .clone()
            .map(crate::canvas_host::physical::Display::Direct)
    } else if interactive {
        Some(crate::canvas_host::physical::Display::Nested)
    } else {
        None
    };
    let canvas_worker = canvas_writer
        .map(|writer| {
            crate::canvas_host::start(
                &backend.handle(),
                backend.cell().clone(),
                started.adder.clone(),
                workspace,
                writer,
                topology_jobs,
                content_poster.clone(),
                config.data_dir.clone(),
                crate::world3d::assets_dir(&config.data_dir),
                output_display,
            )
        })
        .transpose()
        .map_err(io::Error::other)?;
    let link = adapter::start_at(
        &backend.handle(),
        backend.cell().clone(),
        Box::new(combined_bus),
        Arc::clone(&interner),
        Some(config.data_dir.clone()),
    );
    let _ = acks.set(Arc::clone(&link.acks));
    held.lock()
        .map_err(|_| io::Error::other("the held requests' lock is poisoned"))?
        .connect(link.requests.clone());
    if let Some(poster) = &content_poster {
        if opts.opens.showoff {
            poster.post(|w: &mut lince_content::world::World| crate::driver::showoff::open(w));
        }
        if opts.opens.laboratory {
            poster.post(|w: &mut lince_content::world::World| crate::driver::laboratory::open(w));
        }
    }

    #[cfg(feature = "measure")]
    let not_cards: Vec<u32> = [area_item, echo_item].into_iter().flatten().collect();
    #[cfg(feature = "measure")]
    let own_rows: Vec<u32> = [started.area_row, started.echo_row]
        .into_iter()
        .flatten()
        .collect();
    #[cfg(feature = "measure")]
    let wait = |s: u64| {
        if start_shown && opts.drive.is_none() && !opts.until_end && rel.is_some() {
            Duration::from_secs(s)
        } else {
            Duration::ZERO
        }
    };
    #[cfg(feature = "measure")]
    let deadline = Instant::now() + wait(120);
    #[cfg(feature = "measure")]
    while link.stats.snapshots.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    #[cfg(feature = "measure")]
    let snapshot_ms = since();
    #[cfg(feature = "measure")]
    let (mut shown_ms, mut shown_at, mut first_useful_ms) = (None, None, None);
    #[cfg(feature = "measure")]
    let (mut shown, mut live, mut glyphs, mut edges) = (0, 0, 0, 0);
    #[cfg(feature = "measure")]
    let mut glyphs_base = None;
    #[cfg(feature = "measure")]
    let mut recentred = None;
    #[cfg(feature = "measure")]
    let deadline = Instant::now() + wait(60);
    #[cfg(feature = "measure")]
    while Instant::now() < deadline {
        if let Some(p) = probe(&mut ctl) {
            let cards: Vec<lince_wire::Lod> = p
                .visible
                .iter()
                .filter(|(row, _)| !own_rows.contains(row))
                .map(|(_, l)| *l)
                .collect();
            shown = cards.len();
            live = cards
                .iter()
                .filter(|l| **l == lince_wire::Lod::Live)
                .count();
            glyphs = p
                .prims
                .iter()
                .filter(|q| q.kind_bits() == lince_wire::Kind::Glyph as u32)
                .count();
            edges = p
                .prims
                .iter()
                .filter(|q| q.kind_bits() == lince_wire::Kind::Edge as u32)
                .count();
            if shown > 0 && shown_at.is_none() {
                shown_ms = Some(since());
                shown_at = Some(lince_wire::now_ns());
                glyphs_base = Some(glyphs);
            }
            let built = live > 0 && glyphs_base.is_some_and(|b| glyphs >= b + 20);
            if (built || (h1 && shown > 0)) && p.frames > 0 {
                first_useful_ms = Some(since());
                break;
            }
            if !h1
                && recentred.is_none()
                && shown_at.is_some_and(|t| lince_wire::now_ns().saturating_sub(t) > 3_000_000_000)
                && let Some(c) = {
                    let boxes = strip(&card_boxes(&mut ctl, &not_cards));
                    centroid(&boxes).and_then(|m| nearest(&boxes, m))
                }
            {
                step_camera(&mut ctl, c.0, zoom);
                recentred = Some(c.0);
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    #[cfg(feature = "measure")]
    let shown_at = shown_at.unwrap_or_else(lince_wire::now_ns);
    #[cfg(feature = "measure")]
    let load = rel
        .as_ref()
        .filter(|_| opts.backend_load > 0)
        .map(|rel| backend.load(opts.backend_load, &rel.query));
    if !opts.until_end {
        thread::sleep(Duration::from_millis(1_500));
    }
    #[cfg(feature = "measure")]
    let mut phases = Vec::new();
    #[cfg(feature = "measure")]
    let mut wheel_steps: Vec<Ns> = Vec::new();
    #[cfg(feature = "measure")]
    let mut keystrokes: Vec<Ns> = Vec::new();
    #[cfg(feature = "measure")]
    let mut keystrokes_moving: Vec<Ns> = Vec::new();
    #[cfg(feature = "measure")]
    let mut idle: Option<serde_json::Value> = None;
    #[cfg(feature = "measure")]
    let mut released: Vec<(&'static str, Ns)> = Vec::new();
    #[cfg(feature = "measure")]
    let mut cards_found = 0;
    #[cfg(feature = "measure")]
    let mut script_camera = None;
    #[cfg(feature = "measure")]
    let mut h1_held = None;
    #[cfg(feature = "measure")]
    let mut latency: Vec<(&'static str, lince_stage::input::latency::Traced)> = Vec::new();
    #[cfg(feature = "measure")]
    let now = lince_wire::now_ns;
    let step = |ctl: &mut lince_wire::Sender<StageCtl>, m: StageCtl| {
        ctl.flush();
        ctl.send(m);
    };
    #[cfg(feature = "measure")]
    let screen = Screen {
        size: started.output.0,
        scale: started.output.1,
    };
    #[cfg(feature = "measure")]
    let pointer = |ctl: &mut lince_wire::Sender<StageCtl>, pos: [f64; 2], kind: PointerCtl| {
        step(
            ctl,
            StageCtl::Pointer {
                output: 0,
                pos,
                kind,
            },
        )
    };
    #[cfg(feature = "measure")]
    let mut switches: Vec<(&'static str, Ns, [serde_json::Value; 4])> = Vec::new();
    #[cfg(feature = "measure")]
    let mut audits: Vec<(&'static str, serde_json::Value)> = Vec::new();
    #[cfg(feature = "measure")]
    if started.empty.is_some() {
        rest.wait(shown_at, REST_CAP);
    } else if opts.script && h1 {
        let start = now();
        thread::sleep(Duration::from_nanos(
            (shown_at + 10_000_000_000).saturating_sub(now()),
        ));
        phases.push(Phase {
            name: "layout",
            start,
            end: now(),
        });
        let boxes = card_boxes(&mut ctl, &not_cards);
        cards_found = boxes.len();
        let mid = centroid(&strip(&boxes)).unwrap_or(centre);
        if let Some((item, _)) = boxes.iter().min_by(|(_, a), (_, b)| {
            let d =
                |p: &[f64; 2]| (p[0] - mid[0] + 425.0).powi(2) + (p[1] - mid[1] + 425.0).powi(2);
            d(&a.0).total_cmp(&d(&b.0))
        }) && let Some((card, _)) = item_box(&mut ctl, *item)
        {
            let p0 = screen.to_screen(card, centre, zoom);
            let start = now();
            pointer(&mut ctl, p0, PointerCtl::Motion);
            pointer(
                &mut ctl,
                p0,
                PointerCtl::Press {
                    button: lince_wire::button::RIGHT,
                },
            );
            let (x0, x1, speed) = (centre[0] - 1_500.0, centre[0] + 1_500.0, 750.0);
            step(
                &mut ctl,
                StageCtl::Sweep {
                    view: 0,
                    x0,
                    x1,
                    speed,
                },
            );
            let t0 = Instant::now();
            let mut at = p0;
            for k in 0..=480 {
                let f = k as f64 / 480.0;
                let camera = [
                    sweep_at(x0, x1, speed, centre[0], t0.elapsed().as_secs_f64()),
                    centre[1],
                ];
                at = screen.to_screen([card[0] + f * 850.0, card[1] + f * 850.0], camera, zoom);
                pointer(&mut ctl, at, PointerCtl::Motion);
                if k == 20 {
                    h1_held = item_box(&mut ctl, *item).map(|(p, _)| {
                        ((p[0] - card[0]).powi(2) + (p[1] - card[1]).powi(2)).sqrt() > 20.0
                    });
                }
                thread::sleep(Duration::from_micros(8_333));
            }
            pointer(
                &mut ctl,
                at,
                PointerCtl::Release {
                    button: lince_wire::button::RIGHT,
                },
            );
            released.push(("drag+pan", now()));
            step(&mut ctl, StageCtl::SweepStop { view: 0 });
            phases.push(Phase {
                name: "drag+pan",
                start,
                end: now(),
            });
            latency.push(take_latency(&mut ctl, phases.last()));
            let start = now();
            rest.wait(now(), REST_CAP);
            phases.push(Phase {
                name: "settling",
                start,
                end: now(),
            });
        }
    } else if opts.script {
        rest.wait(shown_at, REST_CAP);
        let boxes = strip(&card_boxes(&mut ctl, &not_cards));
        cards_found = boxes.len();
        let centre = opts
            .centre
            .or(recentred)
            .or_else(|| {
                centroid(&boxes)
                    .and_then(|m| nearest(&boxes, m))
                    .map(|c| c.0)
            })
            .unwrap_or(centre);
        script_camera = Some(centre);
        step_camera(&mut ctl, centre, zoom);
        thread::sleep(Duration::from_millis(1_500));
        let boxes = strip(&card_boxes(&mut ctl, &not_cards));
        let bg = screen
            .background(&boxes, centre, zoom)
            .unwrap_or(screen.centre());
        pointer(&mut ctl, bg, PointerCtl::Motion);
        thread::sleep(Duration::from_millis(100));
        let start = now();
        pointer(
            &mut ctl,
            bg,
            PointerCtl::Press {
                button: lince_wire::button::LEFT,
            },
        );
        let t0 = Instant::now();
        let mut at = bg;
        while t0.elapsed() < Duration::from_secs(4) {
            at = [
                bg[0] + triangle(t0.elapsed().as_secs_f64(), 750.0, 600.0),
                bg[1],
            ];
            pointer(&mut ctl, at, PointerCtl::Motion);
            thread::sleep(Duration::from_micros(8_333));
        }
        pointer(
            &mut ctl,
            at,
            PointerCtl::Release {
                button: lince_wire::button::LEFT,
            },
        );
        phases.push(Phase {
            name: "pan",
            start,
            end: now(),
        });
        thread::sleep(Duration::from_millis(500));
        latency.push(take_latency(&mut ctl, phases.last()));
        step_camera(&mut ctl, centre, 0.164);
        thread::sleep(Duration::from_millis(300));
        let boxes = strip(&card_boxes(&mut ctl, &not_cards));
        let bg = screen
            .background(&boxes, centre, 0.164)
            .unwrap_or(screen.centre());
        pointer(&mut ctl, bg, PointerCtl::Motion);
        thread::sleep(Duration::from_millis(100));
        let start = now();
        for dir in [-1.0f32, 1.0] {
            for _ in 0..16 {
                wheel_steps.push(now());
                pointer(&mut ctl, bg, PointerCtl::Wheel { steps: [0.0, dir] });
                thread::sleep(Duration::from_millis(120));
            }
        }
        phases.push(Phase {
            name: "zoom",
            start,
            end: now(),
        });
        thread::sleep(Duration::from_millis(500));
        latency.push(take_latency(&mut ctl, phases.last()));
        step_camera(&mut ctl, centre, 0.5);
        thread::sleep(Duration::from_millis(300));
        let aim = [screen.centre()[0] - 212.0, screen.centre()[1] - 212.0];
        let boxes = strip(&card_boxes(&mut ctl, &not_cards));
        if let Some(p0) = screen.card_near(&boxes, centre, 0.5, aim) {
            pointer(&mut ctl, p0, PointerCtl::Motion);
            thread::sleep(Duration::from_millis(100));
            let start = now();
            pointer(
                &mut ctl,
                p0,
                PointerCtl::Press {
                    button: lince_wire::button::RIGHT,
                },
            );
            let mut at = p0;
            for k in 0..=480 {
                let f = k as f64 / 480.0;
                at = [p0[0] + f * 425.0, p0[1] + f * 425.0];
                pointer(&mut ctl, at, PointerCtl::Motion);
                thread::sleep(Duration::from_micros(8_333));
            }
            pointer(
                &mut ctl,
                at,
                PointerCtl::Release {
                    button: lince_wire::button::RIGHT,
                },
            );
            released.push(("drag", now()));
            phases.push(Phase {
                name: "drag",
                start,
                end: now(),
            });
        }
        thread::sleep(Duration::from_millis(500));
        latency.push(take_latency(&mut ctl, phases.last()));
        rest.wait(now(), REST_CAP);
        let start = now();
        let before = ProcSample::take();
        thread::sleep(Duration::from_secs(5));
        idle = Some(ProcSample::take().since(&before));
        phases.push(Phase {
            name: "idle",
            start,
            end: now(),
        });
        if echo_item.is_some() {
            step_camera(&mut ctl, ECHO_AT, 1.0);
            thread::sleep(Duration::from_millis(1_000));
            let c = screen.centre();
            let field = [
                c[0] - f64::from(ECHO_SIZE[0]) / 2.0 + 40.0,
                c[1] - f64::from(ECHO_SIZE[1]) / 2.0 + 24.0,
            ];
            pointer(&mut ctl, field, PointerCtl::Motion);
            pointer(
                &mut ctl,
                field,
                PointerCtl::Press {
                    button: lince_wire::button::LEFT,
                },
            );
            pointer(
                &mut ctl,
                field,
                PointerCtl::Release {
                    button: lince_wire::button::LEFT,
                },
            );
            thread::sleep(Duration::from_millis(500));
            let start = now();
            for ch in " lince echo now".chars() {
                let Some(code) = key_code(ch) else { continue };
                let text: Box<str> = ch.to_string().into();
                let t = now();
                keystrokes.push(t);
                step(
                    &mut ctl,
                    StageCtl::KeyEvent {
                        keysym: ch as u32,
                        code,
                        pressed: true,
                        repeat: false,
                        mods: lince_wire::Mods(0),
                        text: Some(text),
                        t_dev: t,
                    },
                );
                step(
                    &mut ctl,
                    StageCtl::KeyEvent {
                        keysym: ch as u32,
                        code,
                        pressed: false,
                        repeat: false,
                        mods: lince_wire::Mods(0),
                        text: None,
                        t_dev: now(),
                    },
                );
                thread::sleep(Duration::from_millis(120));
            }
            thread::sleep(Duration::from_millis(300));
            phases.push(Phase {
                name: "local echo",
                start,
                end: now(),
            });
            latency.push(take_latency(&mut ctl, phases.last()));
            step(
                &mut ctl,
                StageCtl::Sweep {
                    view: 0,
                    x0: ECHO_AT[0] - 200.0,
                    x1: ECHO_AT[0] + 200.0,
                    speed: 400.0,
                },
            );
            thread::sleep(Duration::from_millis(300));
            let start = now();
            for ch in " typing while it moves".chars() {
                let Some(code) = key_code(ch) else { continue };
                let text: Box<str> = ch.to_string().into();
                let t = now();
                keystrokes_moving.push(t);
                step(
                    &mut ctl,
                    StageCtl::KeyEvent {
                        keysym: ch as u32,
                        code,
                        pressed: true,
                        repeat: false,
                        mods: lince_wire::Mods(0),
                        text: Some(text),
                        t_dev: t,
                    },
                );
                step(
                    &mut ctl,
                    StageCtl::KeyEvent {
                        keysym: ch as u32,
                        code,
                        pressed: false,
                        repeat: false,
                        mods: lince_wire::Mods(0),
                        text: None,
                        t_dev: now(),
                    },
                );
                thread::sleep(Duration::from_millis(120));
            }
            thread::sleep(Duration::from_millis(300));
            step(&mut ctl, StageCtl::SweepStop { view: 0 });
            phases.push(Phase {
                name: "typing while moving",
                start,
                end: now(),
            });
            latency.push(take_latency(&mut ctl, phases.last()));
        }
    }
    #[cfg(feature = "measure")]
    let mut elements_moved = None;
    #[cfg(feature = "measure")]
    let toolbar = started
        .elements
        .iter()
        .find(|e| e.kind == lince_workspace::Kind::Toolbar)
        .map(|e| e.item);
    #[cfg(feature = "measure")]
    if opts.elements
        && let (Some(corner), Some(item)) = (corner, toolbar)
        && let (Some((corner_at, _)), Some((from, size))) =
            (item_box(&mut ctl, corner), item_box(&mut ctl, item))
    {
        let offset = elements_saved
            .iter()
            .find(|s| s.kind == lince_workspace::Kind::Toolbar)
            .and_then(|s| s.pin)
            .map_or([0.0, 0.0], |p| p.offset);
        let delta = if offset == [0.0, 0.0] {
            [240.0, -160.0]
        } else {
            [-f64::from(offset[0]), -f64::from(offset[1])]
        };
        let scale = f64::from(screen.scale);
        pointer(
            &mut ctl,
            [corner_at[0] * scale, corner_at[1] * scale],
            PointerCtl::Motion,
        );
        thread::sleep(Duration::from_millis(300));
        let p0 = toggle_at(from, size).map(|c| c * scale);
        let before = pushed.load(Ordering::Relaxed);
        pointer(&mut ctl, p0, PointerCtl::Motion);
        thread::sleep(Duration::from_millis(100));
        let start = now();
        pointer(
            &mut ctl,
            p0,
            PointerCtl::Press {
                button: lince_wire::button::RIGHT,
            },
        );
        let mut at = p0;
        for k in 1..=60 {
            let f = f64::from(k) / 60.0;
            at = [p0[0] + delta[0] * scale * f, p0[1] + delta[1] * scale * f];
            pointer(&mut ctl, at, PointerCtl::Motion);
            thread::sleep(Duration::from_micros(8_333));
        }
        pointer(
            &mut ctl,
            at,
            PointerCtl::Release {
                button: lince_wire::button::RIGHT,
            },
        );
        phases.push(Phase {
            name: "element move",
            start,
            end: now(),
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while pushed.load(Ordering::Relaxed) == before && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        let to = item_box(&mut ctl, item).map(|b| b.0);
        elements_moved = Some(
            serde_json::json!({ "from": from, "delta": delta, "to": to, "batches_saved": pushed.load(Ordering::Relaxed) - before }),
        );
    }
    #[cfg(feature = "measure")]
    let mut terminal = None;
    #[cfg(feature = "measure")]
    if started.terminal_item.is_some() {
        step_camera(&mut ctl, TERM_AT, 1.0);
        thread::sleep(Duration::from_millis(1_500));
        let c = screen.centre();
        pointer(&mut ctl, c, PointerCtl::Motion);
        pointer(
            &mut ctl,
            c,
            PointerCtl::Press {
                button: lince_wire::button::LEFT,
            },
        );
        pointer(
            &mut ctl,
            c,
            PointerCtl::Release {
                button: lince_wire::button::LEFT,
            },
        );
        thread::sleep(Duration::from_millis(300));
        let glyphs = |ctl: &mut lince_wire::Sender<StageCtl>| {
            probe(ctl).map(|p| {
                p.prims
                    .iter()
                    .filter(|q| q.kind_bits() == lince_wire::Kind::Glyph as u32)
                    .count()
            })
        };
        let mut echo = Vec::new();
        let start = now();
        for ch in "echo lince".chars() {
            let before = glyphs(&mut ctl).unwrap_or(0);
            let t = Instant::now();
            type_key(&mut ctl, ch);
            if ch != ' ' {
                let mut seen = None;
                while t.elapsed() < Duration::from_millis(500) {
                    if glyphs(&mut ctl).is_some_and(|g| g > before) {
                        seen = Some(t.elapsed().as_secs_f64() * 1e3);
                        break;
                    }
                    thread::sleep(Duration::from_millis(1));
                }
                echo.push(seen);
            }
            thread::sleep(Duration::from_millis(120));
        }
        type_key(&mut ctl, '\r');
        thread::sleep(Duration::from_millis(500));
        phases.push(Phase {
            name: "terminal typing",
            start,
            end: now(),
        });
        latency.push(take_latency(&mut ctl, phases.last()));
        let before = ProcSample::take();
        let start = now();
        for ch in "seq 1 100000\r".chars() {
            type_key(&mut ctl, ch);
            thread::sleep(Duration::from_millis(10));
        }
        let t0 = Instant::now();
        let mut quiet_since: Option<Instant> = None;
        while t0.elapsed() < Duration::from_secs(60) {
            match (status.idle[0].load(Ordering::Relaxed), quiet_since) {
                (true, None) => quiet_since = Some(Instant::now()),
                (false, _) => quiet_since = None,
                _ => {}
            }
            if quiet_since.is_some_and(|q| q.elapsed() >= Duration::from_millis(500)) {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let rested = quiet_since.filter(|q| q.elapsed() >= Duration::from_millis(500));
        let flood_ms = rested.map(|q| q.duration_since(t0).as_secs_f64() * 1e3);
        let cpu = ProcSample::take().since(&before);
        phases.push(Phase {
            name: "terminal flood",
            start,
            end: rested.map_or_else(now, |q| now().saturating_sub(q.elapsed().as_nanos() as u64)),
        });
        terminal =
            Some(serde_json::json!({ "echo_ms": echo, "flood_ms": flood_ms, "flood_cpu": cpu }));
    }
    #[cfg(feature = "measure")]
    if started.editor_item.is_some() {
        step_camera(&mut ctl, EDITOR_AT, 1.0);
        thread::sleep(Duration::from_millis(1_000));
        let c = screen.centre();
        pointer(&mut ctl, c, PointerCtl::Motion);
        pointer(
            &mut ctl,
            c,
            PointerCtl::Press {
                button: lince_wire::button::LEFT,
            },
        );
        pointer(
            &mut ctl,
            c,
            PointerCtl::Release {
                button: lince_wire::button::LEFT,
            },
        );
        thread::sleep(Duration::from_millis(300));
        let start = now();
        for dir in [1.0f32, -1.0] {
            for _ in 0..30 {
                pointer(&mut ctl, c, PointerCtl::Wheel { steps: [0.0, dir] });
                thread::sleep(Duration::from_millis(120));
            }
        }
        thread::sleep(Duration::from_millis(300));
        phases.push(Phase {
            name: "editor scroll",
            start,
            end: now(),
        });
        latency.push(take_latency(&mut ctl, phases.last()));
        let start = now();
        for ch in "let edited be true ".chars() {
            type_key(&mut ctl, ch);
            thread::sleep(Duration::from_millis(120));
        }
        thread::sleep(Duration::from_millis(300));
        phases.push(Phase {
            name: "editor typing",
            start,
            end: now(),
        });
        latency.push(take_latency(&mut ctl, phases.last()));
    }
    #[cfg(feature = "measure")]
    let mut images = None;
    #[cfg(feature = "measure")]
    if !started.image_items.is_empty() {
        let n = started.image_items.len() as u32;
        let size = logical_output(&mut ctl)
            .map_or([1_920.0, 1_052.0], |s| [f64::from(s[0]), f64::from(s[1])]);
        let (c, z, shown) = images_camera(n, size);
        let (landed0, failed0) = (
            status.images_landed.load(Ordering::Relaxed),
            status.images_failed.load(Ordering::Relaxed),
        );
        let t0 = Instant::now();
        let start = now();
        step_camera(&mut ctl, c, z);
        while status.images_landed.load(Ordering::Relaxed) - landed0 < u64::from(shown)
            && t0.elapsed() < Duration::from_secs(30)
        {
            thread::sleep(Duration::from_millis(2));
        }
        let landed = status.images_landed.load(Ordering::Relaxed) - landed0;
        let landed_ms = (landed >= u64::from(shown)).then(|| t0.elapsed().as_secs_f64() * 1e3);
        phases.push(Phase {
            name: "images landing",
            start,
            end: now(),
        });
        thread::sleep(Duration::from_millis(500));
        step(
            &mut ctl,
            StageCtl::Sweep {
                view: 0,
                x0: c[0] - 400.0,
                x1: c[0] + 400.0,
                speed: 400.0,
            },
        );
        let start = now();
        thread::sleep(Duration::from_secs(4));
        step(&mut ctl, StageCtl::SweepStop { view: 0 });
        phases.push(Phase {
            name: "images pan",
            start,
            end: now(),
        });
        images = Some(
            serde_json::json!({ "pictures": n, "shown": shown, "zoom": z, "landed": landed, "landed_ms": landed_ms, "failed": status.images_failed.load(Ordering::Relaxed) - failed0 }),
        );
    }
    #[cfg(feature = "measure")]
    let mut pan_cpu = None;
    #[cfg(feature = "measure")]
    if opts.pan_seconds > 0 {
        if !opts.programs.is_empty() {
            thread::sleep(Duration::from_secs(6));
        }
        let c = opts.centre.unwrap_or(centre);
        step(
            &mut ctl,
            StageCtl::Sweep {
                view: 0,
                x0: c[0] - 400.0,
                x1: c[0] + 400.0,
                speed: 400.0,
            },
        );
        let before = ProcSample::take();
        let start = now();
        thread::sleep(Duration::from_secs(opts.pan_seconds));
        step(&mut ctl, StageCtl::SweepStop { view: 0 });
        phases.push(Phase {
            name: "pan",
            start,
            end: now(),
        });
        latency.push(take_latency(&mut ctl, phases.last()));
        pan_cpu = Some(ProcSample::take().since(&before));
    }
    #[cfg(feature = "measure")]
    if let Some(empty) = started.empty {
        if !opts.programs.is_empty() {
            thread::sleep(Duration::from_secs(4));
        }
        thread::sleep(Duration::from_millis(500));
        thread::sleep(Duration::from_nanos(
            (t_start_ns + REST_AFTER_START_NS).saturating_sub(now()),
        ));
        audits.push(("rest", crate::memory::audit(content_poster.as_ref())));
        audits.push(("rest_code", crate::memory::code_residency()));
        for (name, to) in [("switch-away", empty), ("switch-back", started.canvas)] {
            let before = crate::memory::brief(content_poster.as_ref());
            let frames0 = probe(&mut ctl).map_or(0, |p| p.frames);
            let start = now();
            step(
                &mut ctl,
                StageCtl::Workspaces(lince_stage::shell::workspaces::WorkspacesCtl::Show {
                    view: 0,
                    workspace: to,
                }),
            );
            let deadline = Instant::now() + Duration::from_secs(2);
            while probe(&mut ctl).is_some_and(|p| p.frames <= frames0) && Instant::now() < deadline
            {
                thread::sleep(Duration::from_millis(2));
            }
            let after = crate::memory::brief(content_poster.as_ref());
            thread::sleep(Duration::from_nanos(
                (start + 3_000_000_000).saturating_sub(now()),
            ));
            let later = crate::memory::brief(content_poster.as_ref());
            audits.push((
                if name == "switch-away" {
                    "hidden_3s"
                } else {
                    "back_3s"
                },
                crate::memory::audit(content_poster.as_ref()),
            ));
            thread::sleep(Duration::from_nanos(
                (start + 4_000_000_000).saturating_sub(now()),
            ));
            let last = crate::memory::brief(content_poster.as_ref());
            thread::sleep(Duration::from_millis(500));
            phases.push(Phase {
                name,
                start,
                end: now(),
            });
            switches.push((name, start, [before, after, later, last]));
        }
        let asked = crate::memory::trim_now();
        audits.push(("trimmed_at_end", serde_json::json!({ "trim": asked.record(t_start_ns), "audit": crate::memory::audit(content_poster.as_ref()) })));
    }
    let hold = Duration::from_secs(opts.seconds);
    #[cfg(feature = "measure")]
    let mut hold_cpu = None;
    #[cfg(feature = "measure")]
    let mut elements_removed = None;
    #[cfg(feature = "measure")]
    if opts.elements_remove
        && let (Some(corner), Some(item)) = (corner, toolbar)
        && let (Some((corner_at, _)), Some((at, size))) =
            (item_box(&mut ctl, corner), item_box(&mut ctl, item))
    {
        let scale = f64::from(screen.scale);
        pointer(
            &mut ctl,
            [corner_at[0] * scale, corner_at[1] * scale],
            PointerCtl::Motion,
        );
        thread::sleep(Duration::from_millis(300));
        let p = toggle_at(at, size).map(|c| c * scale);
        let gap = body_gap(at, size).map(|c| c * scale);
        pointer(&mut ctl, p, PointerCtl::Motion);
        thread::sleep(Duration::from_millis(100));
        let before = pushed.load(Ordering::Relaxed);
        let start = now();
        pointer(
            &mut ctl,
            p,
            PointerCtl::Press {
                button: lince_wire::button::LEFT,
            },
        );
        pointer(
            &mut ctl,
            p,
            PointerCtl::Release {
                button: lince_wire::button::LEFT,
            },
        );
        thread::sleep(Duration::from_millis(300));
        pointer(&mut ctl, gap, PointerCtl::Motion);
        pointer(
            &mut ctl,
            gap,
            PointerCtl::Press {
                button: lince_wire::button::LEFT,
            },
        );
        pointer(
            &mut ctl,
            gap,
            PointerCtl::Release {
                button: lince_wire::button::LEFT,
            },
        );
        thread::sleep(Duration::from_millis(200));
        let element_of = |item: Option<u32>| {
            item.map(|i| {
                started.elements.iter().find(|e| e.item == i).map_or_else(
                    || format!("item {i}"),
                    |e| crate::elements::kind_name(e.kind).to_string(),
                )
            })
        };
        let focus_selected = element_of(keyboard_focus(&mut ctl));
        press_key(&mut ctl, 0xffff, 111);
        thread::sleep(Duration::from_millis(500));
        let dialog = started
            .elements
            .iter()
            .find(|e| e.kind == lince_workspace::Kind::DeleteDialog)
            .map(|e| e.item);
        let by_key = dialog.is_some() && keyboard_focus(&mut ctl) == dialog;
        if !by_key && let Some(poster) = &content_poster {
            poster.post(|w: &mut lince_content::world::World| {
                w.stage_command(lince_wire::screen::command::DELETE_SELECTION)
            });
            thread::sleep(Duration::from_millis(500));
        }
        let dialog_shown = dialog.is_some() && keyboard_focus(&mut ctl) == dialog;
        press_key(&mut ctl, 0xff09, 15);
        thread::sleep(Duration::from_millis(150));
        let mut keys = vec!["Delete", "Tab", "Return"];
        press_key(&mut ctl, 0xff0d, 28);
        let saved = |pushed: &AtomicU64| {
            let deadline = Instant::now() + Duration::from_secs(1);
            while pushed.load(Ordering::Relaxed) == before && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
            pushed.load(Ordering::Relaxed) > before
        };
        if !saved(&pushed) {
            keys.push("space");
            press_key(&mut ctl, 0x20, 57);
            saved(&pushed);
        }
        step(&mut ctl, StageCtl::EditMode { on: false });
        phases.push(Phase {
            name: "element removal",
            start,
            end: now(),
        });
        elements_removed = Some(
            serde_json::json!({ "selected_by": "edit mode, a press on its body between its controls", "keyboard_when_selected": focus_selected, "dialog_by": if by_key { "Delete key" } else { "Delete selection (the Stage command)" }, "dialog_has_keyboard": dialog_shown, "keys": keys, "batches_saved": pushed.load(Ordering::Relaxed) - before }),
        );
    }
    let driven_record = opts.drive.as_ref().map(|d| {
        crate::driver::run::run(
            &d.case,
            crate::driver::run::Reach {
                ctl: &mut ctl,
                status: &status,
                poster: content_poster.clone(),
                adder: started.adder.clone(),
                output: started.output,
                picture: d.picture,
                out_dir: d.out_dir.clone(),
                journal: d.journal.clone(),
                limit: d.limit,
            },
        )
    });
    #[cfg(feature = "measure")]
    let mut interrupted = false;
    if opts.session || opts.until_end {
        #[cfg(feature = "measure")]
        let (before, start) = (ProcSample::take(), now());
        if opts.until_end && !hold.is_zero() {
            let _ended = session_ended.recv_timeout(hold);
            #[cfg(feature = "measure")]
            {
                interrupted = !matches!(_ended, Err(mpsc::RecvTimeoutError::Timeout));
            }
        } else {
            let _ = session_ended.recv();
        }
        #[cfg(feature = "measure")]
        {
            phases.push(Phase {
                name: "session",
                start,
                end: now(),
            });
            hold_cpu = Some(ProcSample::take().since(&before));
        }
    } else if !hold.is_zero() {
        #[cfg(feature = "measure")]
        let (before, start) = (ProcSample::take(), now());
        let _ended = session_ended.recv_timeout(hold);
        #[cfg(feature = "measure")]
        {
            interrupted = !matches!(_ended, Err(mpsc::RecvTimeoutError::Timeout));
            phases.push(Phase {
                name: "hold",
                start,
                end: now(),
            });
            hold_cpu = Some(ProcSample::take().since(&before));
        }
    }
    #[cfg(feature = "measure")]
    if let Some(path) = snapshot_to("end")
        && let Err(e) = snapshot(&mut ctl, &status, &path)
    {
        eprintln!("lince-interface: no end snapshot: {e}");
    }
    #[cfg(feature = "measure")]
    let area_moved = rel.as_ref().is_some_and(|rel| {
        area_item
            .and_then(|i| item_box(&mut ctl, i))
            .is_some_and(|(p, _)| {
                (p[0] - rel.pos[0]).abs() > 0.5 || (p[1] - rel.pos[1]).abs() > 0.5
            })
    });
    #[cfg(feature = "measure")]
    let load_runs = load.as_ref().map(crate::backend::Load::runs);
    #[cfg(feature = "measure")]
    drop(load);
    #[cfg(feature = "measure")]
    let threads = crate::priority::record();
    #[cfg(feature = "measure")]
    let launched = crate::caps::children();
    #[cfg(feature = "measure")]
    let end = now();
    step(&mut ctl, StageCtl::Stop);
    let stage_ran = stage_join
        .join()
        .map_err(|_| io::Error::other("the Stage thread panicked"))?
        .map_err(io::Error::other)?;
    let turns = content_join
        .join()
        .map_err(|_| io::Error::other("the Content thread panicked"))?
        .map_err(io::Error::other)?;
    let _ = raster_join.join();
    let access_stats = access.map(Access::stop);
    for mut child in children {
        let _ = child.kill();
        let _ = child.wait();
    }
    let dyn_report = dynamics
        .join()
        .map_err(|_| io::Error::other("the Dynamics thread panicked"))?;
    #[cfg(not(feature = "measure"))]
    let _ = (stage_ran, turns, access_stats, dyn_report);
    #[cfg(not(feature = "measure"))]
    let record = serde_json::json!({ "drive": driven_record });
    #[cfg(feature = "measure")]
    let (report, program_stats) = stage_ran;
    #[cfg(feature = "measure")]
    let rest_log = rest.stop();
    #[cfg(feature = "measure")]
    let rest_after =
        |t: Ns| rested(&rest_log, t, end, REST_HOLD_NS).map(|r| (r.saturating_sub(t)) as f64 / 1e6);
    #[cfg(feature = "measure")]
    let awake_ms: f64 = {
        let mut total = 0;
        let mut from = None;
        for &(t, a) in rest_log.iter().filter(|(t, _)| *t >= shown_at) {
            match (a, from) {
                (true, None) => from = Some(t),
                (false, Some(f)) => {
                    total += t - f;
                    from = None;
                }
                _ => {}
            }
        }
        (total + from.map_or(0, |f| end.saturating_sub(f))) as f64 / 1e6
    };
    #[cfg(feature = "measure")]
    let frames: &[FrameRec] = report.frames.first().map_or(&[], Vec::as_slice);
    #[cfg(feature = "measure")]
    let period_ns = report.outputs.first().map_or(16_666_667, |o| o.period_ns);
    #[cfg(feature = "measure")]
    let physical_input = tracing_outputs
        && on_displays
        && !interrupted
        && !headless
        && !scripted
        && opts.drive.is_none()
        && !opts.elements
        && !opts.elements_remove
        && !opts.terminal
        && !opts.editor
        && !opts.switch
        && opts.pan_seconds == 0;
    #[cfg(feature = "measure")]
    let workflow_intervals: Vec<_> = intervals.iter().flat_map(|rx| rx.try_iter()).collect();
    // Workflow intervals overlap the session. Include them only in the per-display
    // trace, where their monotonic bounds identify the corresponding accepted row.
    #[cfg(feature = "measure")]
    let traced_phases: Vec<_> = phases
        .iter()
        .copied()
        .chain(workflow_intervals.iter().map(|row| Phase {
            name: "workflow",
            start: row.t0_ns,
            end: row.t1_ns,
        }))
        .collect();
    #[cfg(feature = "measure")]
    let record = serde_json::json!({
        "cards": cards_found,
        "saved_members": saved_members,
        "trash_purged": purged.names.len(),
        "edges_drawn": edges,
        "startup": {
            "scene_restored_ms": scene_restored_ms,
            "stage_started_ms": stage_started_ms,
            "first_frame_ms": first_frame_ms,
            "first_presented_ms": frames.iter().filter(|r| r.t_presented != 0).map(|r| after_start(r.t_presented)).reduce(f64::min),
            "scene_shown_ms": scene_shown_ms,
            "content_started_ms": content_started_ms,
            "elements_live_ms": elements_live_ms,
            "cell_open_ms": cell_open_ms,
            "snapshot_sent_ms": snapshot_ms,
            "cards_shown_ms": shown_ms,
            "first_live_content_ms": first_useful_ms,
        },
        "rest": {
            "after_shown_ms": rest_after(shown_at),
            "after_release_ms": released.iter().map(|(what, t)| serde_json::json!({ "after": what, "ms": rest_after(*t) })).collect::<Vec<_>>(),
            "awake_ms_after_shown": awake_ms,
            "awake_at_end": rest_log.last().is_some_and(|(_, a)| *a),
            "changes": rest_log.iter().take(64).map(|(t, a)| serde_json::json!([after_start(*t), a])).collect::<Vec<_>>(),
        },
        "recentred": recentred,
        "h1_card_held": h1_held,
        "elements": { "seeded_now": seeded.is_some(), "saved": elements_saved.len(), "at_start": elements_at_start, "moved": elements_moved, "removed": elements_removed },
        "terminal": terminal,
        "images": images,
        "priorities": { "on": plan.is_some(), "raised": plan.is_some_and(|p| p.raised), "base_nice": plan.map(|p| p.base), "threads": threads, "queue_priority": report.queue_priority, "capabilities": crate::caps::record(), "children": crate::caps::children_record(&launched) },
        "backend_load": { "tasks": opts.backend_load, "queries": load_runs },
        "area_moved": area_moved,
        "local_echo": echo_record(frames, &keystrokes),
        "typing_while_moving": { "keystrokes": keystrokes_moving.len() },
        "idle": idle,
        "switches": switches.iter().map(|(name, t, samples)| {
            let first = frames.iter().find(|r| r.t_latch >= *t);
            serde_json::json!({
                "switch": name,
                "before": samples[0],
                "after": samples[1],
                "after_3s": samples[2],
                "after_4s": samples[3],
                "first_frame": first.map(|r| serde_json::json!({ "after_switch_ms": ms(r.t_latch - t), "stage_cpu_ms": r.cpu_ns as f64 / 1e6, "gpu_ms": r.gpu_total_ns as f64 / 1e6, "latch_to_presented_ms": (r.t_presented > r.t_latch).then(|| ms(r.t_presented - r.t_latch)), "late": r.late })),
            })
        }).collect::<Vec<_>>(),
        "memory": {
            "trim_after_releases": opts.trim,
            "trim_pokes": trimmer.as_ref().map(crate::memory::Trimmer::pokes),
            "trims": trimmer.as_ref().map(|t| t.log().iter().map(|x| x.record(t_start_ns)).collect::<Vec<_>>()),
            "audits": audits.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<serde_json::Map<_, _>>(),
        },
        "hold_cpu": hold_cpu,
        "drive": driven_record,
        "pan_cpu": pan_cpu,
        "shown_cards": shown,
        "live_cards": live,
        "glyphs_drawn": glyphs,
        "glyphs_when_shown": glyphs_base,
        "camera": { "centre": centre, "zoom": zoom, "script_centre": script_camera },
        "output": report.outputs.first().map(|o| format!("{o:?}")),
        "host": report.host,
        "driver_env": lince_stage::gpu::driver_env::in_effect().into_iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect::<serde_json::Map<_, _>>(),
        "frames_total": report.frame_totals.first(),
        "workflow_intervals": workflow_intervals,
        "output_traces": tracing_outputs.then(|| output_trace::record(&report, &traced_phases, on_displays && !headless, interrupted)),
        "physical_input": presses.record(&report, &traced_phases, physical_input),
        "phases": phases.iter().map(|p| phase_record(frames, &report.overruns, p, period_ns)).collect::<Vec<_>>(),
        "void_phases": phases.iter().filter(|p| hidden_frames(frames, p) > 0).map(|p| p.name).collect::<Vec<_>>(),
        "input_latency": latency.iter().map(|(name, traced)| serde_json::json!({ "phase": name, "classes": latency_record(traced, period_ns) })).collect::<Vec<_>>(),
        "slow_frames": frames.iter().filter(|r| r.late || r.t_submitted.saturating_sub(r.t_latch) > 8_000_000).take(40).map(|r| serde_json::json!({
            "at_ms": after_start(r.t_latch),
            "phase": phases.iter().find(|p| r.t_latch >= p.start && r.t_latch <= p.end).map(|p| p.name),
            "build_ms": ms(r.t_built.saturating_sub(r.t_latch)),
            "record_ms": ms(r.t_recorded.saturating_sub(r.t_built)),
            "submit_ms": ms(r.t_submitted.saturating_sub(r.t_recorded)),
            "gpu_ms": r.gpu_total_ns as f64 / 1e6,
            "late": r.late,
            "why": format!("{:?}", r.why),
            "counts": serde_json::to_value(r.n).unwrap_or_default(),
        })).collect::<Vec<_>>(),
        "stage": report.counters,
        "overruns": {
            "count": report.overruns.len(),
            "long": report.overruns.iter().filter(|o| o.long).count(),
            "worst": report.overruns.iter().max_by_key(|o| o.seen_ns).map(|o| serde_json::json!({ "thread": o.thread, "what": o.what, "ms": o.seen_ns as f64 / 1e6, "limit_ms": o.limit_ns as f64 / 1e6 })),
            "by_thread": report.overruns.iter().fold(std::collections::BTreeMap::<&str, usize>::new(), |mut m, o| { *m.entry(o.thread).or_default() += 1; m }),
            "list": report.overruns.iter().map(|o| serde_json::json!({
                "thread": o.thread, "what": o.what, "ms": o.seen_ns as f64 / 1e6, "long": o.long,
                "cpu_ms": o.cpu_ns as f64 / 1e6, "runq_ms": o.runq_ns as f64 / 1e6, "blocked_ms": o.blocked_ns as f64 / 1e6, "major_faults": o.major_faults, "seen": o.seen,
                "at_ms": after_start(o.since),
                "phase": phases.iter().find(|p| o.since >= p.start && o.since <= p.end).map(|p| p.name),
            })).collect::<Vec<_>>(),
        },
        "zoom_steps": zoom_steps(frames, &wheel_steps),
        "content_turns": turns,
        "physics": {
            "steps": dyn_report.steps,
            "late_ticks": dyn_report.late_ticks,
            "step_ms_mean": dyn_report.step_ns_total as f64 / dyn_report.steps.max(1) as f64 / 1e6,
            "step_ms_max": dyn_report.step_ns_max as f64 / 1e6,
            "snapshots": dyn_report.snapshots,
            "reclaimed": dyn_report.reclaimed,
            "wakes": dyn_report.wakes,
        },
        "adapter": {
            "snapshots": link.stats.snapshots.load(Ordering::Relaxed),
            "deltas": link.stats.deltas.load(Ordering::Relaxed),
            "fetches": link.stats.fetches.load(Ordering::Relaxed),
            "fetch_errors": link.stats.fetch_errors.load(Ordering::Relaxed),
            "fetched_bytes": link.stats.fetched_bytes.load(Ordering::Relaxed),
        },
        "access": access_stats.map(|a| serde_json::json!({
            "updates": a.updates.load(Ordering::Relaxed),
            "nodes_sent": a.nodes.load(Ordering::Relaxed),
            "tree_nodes": a.tree_nodes.load(Ordering::Relaxed),
            "activations": a.activations.load(Ordering::Relaxed),
            "actions": a.actions.load(Ordering::Relaxed),
        })),
        "start_unix_ms": start_unix_ms,
        "timeline": timeline(frames, &report.overruns, program_stats.as_ref().map(|p| &p.events), t_start_ns),
        "video_trace": video_trace(frames, program_stats.as_ref().map(|p| &p.events), t_start_ns, period_ns),
        "programs": program_stats.map(|p| p.json()),
        "status_txns": status.txns.load(Ordering::Relaxed),
    });
    practice.stop();
    if let Some(worker) = practice_worker {
        backend.block_on(worker).map_err(io::Error::other)?;
    }
    let restart_to = restart
        .wanted()
        .then(|| {
            backend
                .cell()
                .information
                .as_ref()
                .filter(|i| i.ready_to_restart())
                .map(|i| i.state.borrow().executable.clone())
        })
        .flatten();
    backend.shutdown();
    if let Some(worker) = canvas_worker {
        worker.abort();
    }
    let exchange = backup.take_exchange();
    if exchange.is_some() {
        journal.close_for_exchange()?;
    } else {
        journal.close();
    }
    Ok((
        record,
        After {
            backup: backup.take(),
            exchange,
            restart: restart_to,
        },
    ))
}

/// Whether item `item` is drawn from Content's rows on the first output: it has a hit map from a
/// Content turn that the last flipped frame contained.
fn live_on_screen(ctl: &mut lince_wire::Sender<StageCtl>, item: u32) -> bool {
    let (reply, answer) = mpsc::channel();
    ctl.send(StageCtl::HitProbe { item, reply });
    ctl.flush();
    answer
        .recv_timeout(Duration::from_secs(1))
        .ok()
        .is_some_and(|p| {
            p.flipped_turn
                .first()
                .is_some_and(|&f| p.maps.iter().any(|(turn, _)| *turn <= f))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_go_from_the_scenes_order_to_the_wires_literal() {
        assert_eq!(literal_colour(0x1122_3344), 0x4433_2211);
        assert_eq!(
            literal_colour(0x2A2A_2EFF).to_le_bytes(),
            [0x2A, 0x2A, 0x2E, 0xFF]
        );
    }

    #[test]
    fn a_new_members_record_is_named_by_its_uid() {
        let uids = Mutex::new(Interner::default());
        let key = uids.lock().expect("interner").id("r-uid-1");
        let (ws, owner) = (Pid::generate(), Pid::generate());
        let new = |key: u64, record: &str| {
            let p = lince_scene::Placement::new(
                Pid::generate(),
                ws,
                lince_scene::Content::Member {
                    owner,
                    key,
                    record: record.into(),
                },
                lince_scene::WorldPos::from_units([1.0, 2.0, 0.0]),
                [10.0, 10.0],
            );
            SceneOp::AddPlacement(Box::new(lince_scene::NewPlacement {
                placement: p,
                at: lince_scene::ZAt::Bottom,
                area: None,
                settings: Vec::new(),
            }))
        };
        let mut batch = Batch {
            group: 1,
            ops: vec![new(key, ""), new(key, "kept"), new(key ^ 1, "")],
        };
        fill_member_records(&mut batch, &uids);
        let records: Vec<String> = batch
            .ops
            .iter()
            .map(|op| match op {
                SceneOp::AddPlacement(np) => match &np.placement.content {
                    lince_scene::Content::Member { record, .. } => record.to_string(),
                    _ => unreachable!(),
                },
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(records, ["r-uid-1", "kept", ""]);
    }

    /// The relation Area and its saved members go onto the Stage with their ids and their whole
    /// flags (P-80; stage DS-86), on the real Stage's null host: a member saved maximised fills
    /// the work rectangle at load, and a state the user then changes, on a member or on the Area
    /// itself, is saved as that placement's flags. Before, a saved state was not applied, and a
    /// change lasted for the run only.
    #[test]
    fn the_relation_area_and_its_saved_members_keep_their_flags() {
        use lince_scene::{PlacementFlags as F, PlacementValue};
        use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
        use lince_stage::stage::proto::StageCtl;
        use lince_wire::screen::command;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        const PATIENCE: Duration = Duration::from_secs(30);
        type Box2 = ([f64; 2], [f32; 2]);
        struct ToTest(mpsc::Sender<Batch>);
        impl lince_scene::BatchSink for ToTest {
            fn push(&mut self, batch: Batch) {
                let _ = self.0.send(batch);
            }
            fn pump(&mut self) -> bool {
                true
            }
        }
        fn wait_box(stage: &mut StageHandle, item: u32, what: &str, want: Box2) {
            let deadline = Instant::now() + PATIENCE;
            loop {
                let (tx, rx) = mpsc::channel();
                stage.send(StageCtl::ItemBox { item, reply: tx });
                let b: Option<Box2> = rx.recv_timeout(PATIENCE).expect("reply");
                if b.is_some_and(|(c, s)| {
                    (c[0] - want.0[0]).abs() < 0.01
                        && (c[1] - want.0[1]).abs() < 0.01
                        && (s[0] - want.1[0]).abs() < 0.01
                        && (s[1] - want.1[1]).abs() < 0.01
                }) {
                    return;
                }
                assert!(Instant::now() < deadline, "{what}: {b:?}, want {want:?}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        fn focus(stage: &mut StageHandle, item: u32) {
            stage.send(StageCtl::Focus { item });
            let deadline = Instant::now() + PATIENCE;
            loop {
                let (tx, rx) = mpsc::channel();
                stage.send(StageCtl::HitProbe { item, reply: tx });
                if rx.recv_timeout(PATIENCE).expect("probe").focus_item == Some(item) {
                    return;
                }
                assert!(Instant::now() < deadline, "the keyboard on {item}");
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        fn flags_saved(batches: &mpsc::Receiver<Batch>, want: usize) -> Vec<(Pid, u32)> {
            let mut got = Vec::new();
            while got.len() < want {
                let batch = batches.recv_timeout(PATIENCE).expect("a saved batch");
                got.extend(batch.ops.into_iter().filter_map(|op| match op {
                    SceneOp::SetPlacement {
                        pid,
                        value: PlacementValue::Flags(f),
                    } => Some((pid, f.0)),
                    _ => None,
                }));
            }
            got
        }
        let (ends, mut content, _dynamics) = lince_wire::channels().expect("channels");
        let (tx, batches) = mpsc::channel();
        let (ws_pid, area_pid, maxed_pid, plain_pid) = (
            Pid::generate(),
            Pid::generate(),
            Pid::generate(),
            Pid::generate(),
        );
        let (mut stage, _grants, (area, maxed, plain)) =
            spawn_null(NullStageConfig::default(), ends, move |s| {
                let ws = s.add_workspace();
                let v = s.add_view(0, ws);
                s.set_camera(v, [0.0, 0.0], 1.0);
                s.set_workspace_pid(ws, ws_pid);
                s.set_batch_sink(Box::new(ToTest(tx)));
                let mut placed = HashMap::new();
                let members = vec![
                    (
                        7,
                        maxed_pid,
                        [-100.0, 0.0],
                        [120.0, 80.0],
                        0xFF20_2020,
                        F(F::MAXIMISED),
                    ),
                    (8, plain_pid, [100.0, 0.0], [120.0, 80.0], 0xFF20_2020, F(0)),
                ];
                let area = place_relation(
                    s,
                    ws,
                    ([0.0, 0.0], [600.0, 400.0], 0xFF20_2020, area_pid, F(0)),
                    members,
                    &mut placed,
                )
                .expect("the Area");
                (area, placed[&maxed_pid], placed[&plain_pid])
            })
            .expect("the null host starts");
        assert!(stage.settle(Duration::from_millis(20), PATIENCE));
        wait_box(
            &mut stage,
            maxed,
            "the member saved maximised",
            ([400.0, 240.0], [800.0, 480.0]),
        );
        wait_box(
            &mut stage,
            plain,
            "the other member",
            ([100.0, 0.0], [120.0, 80.0]),
        );
        assert!(
            batches.try_recv().is_err(),
            "placing saved placements saves nothing"
        );
        let mut turn = 0;
        let mut press = |stage: &mut StageHandle, item: u32, cmd: u32| {
            focus(stage, item);
            turn += 1;
            content.txn_tx.send(Box::new(lince_wire::Txn {
                turn,
                shell: vec![lince_wire::ShellRequest::Command { command: cmd }],
                ..Default::default()
            }));
            content.txn_tx.flush();
        };
        press(&mut stage, maxed, command::TOGGLE_MAXIMISED);
        wait_box(
            &mut stage,
            maxed,
            "the member given back",
            ([-100.0, 0.0], [120.0, 80.0]),
        );
        press(&mut stage, plain, command::TOGGLE_MAXIMISED);
        wait_box(
            &mut stage,
            plain,
            "the other member maximised",
            ([400.0, 240.0], [800.0, 480.0]),
        );
        press(&mut stage, plain, command::TOGGLE_MAXIMISED);
        wait_box(
            &mut stage,
            plain,
            "and given back",
            ([100.0, 0.0], [120.0, 80.0]),
        );
        press(&mut stage, area, command::TOGGLE_MAXIMISED);
        wait_box(
            &mut stage,
            area,
            "the Area maximised",
            ([400.0, 240.0], [800.0, 480.0]),
        );
        assert_eq!(
            flags_saved(&batches, 4),
            vec![
                (maxed_pid, 0),
                (plain_pid, F::MAXIMISED),
                (plain_pid, 0),
                (area_pid, F::MAXIMISED)
            ]
        );
        stage.stop().expect("a clean stop");
    }

    #[test]
    fn requests_before_the_adapter_wait_and_go_first_in_order() {
        let mut held = Held::default();
        held.send(Request::Unsubscribe { sub: 1 });
        held.send(Request::CancelFetch { id: 2 });
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        held.connect(tx);
        held.send(Request::Unsubscribe { sub: 3 });
        let got: Vec<String> = std::iter::from_fn(|| rx.try_recv().ok())
            .map(|r| format!("{r:?}"))
            .collect();
        assert_eq!(
            got,
            [
                "Unsubscribe { sub: 1 }",
                "CancelFetch { id: 2 }",
                "Unsubscribe { sub: 3 }"
            ]
        );
        assert!(held.queued.is_empty());
    }

    /// The UI face and the monospace face keep faces 0 and 1; Content finds the UI family's bold,
    /// italic and bold italic among the rest (content C-101), and a face without them keeps its own.
    #[test]
    fn bold_and_italic_are_the_ui_familys_own_faces() {
        use lince_content::text::{
            TextSys,
            face_bits::{BOLD, ITALIC},
        };
        let db = font_db().expect("fonts");
        assert_eq!(
            db.faces.len(),
            usize::from(SCRIPT_FACE) + 1,
            "the UI three, the fallbacks and the script face after 0 and 1"
        );
        let (_, fonts) = lince_wire::PlainTable::new::<lince_wire::FontInstGpu>(256);
        let (_, glyphs) = lince_wire::PlainTable::new::<lince_wire::GlyphInfo>(1024);
        let mut t = TextSys::new(db, fonts, glyphs).expect("text");
        assert_eq!(
            (t.family(0), t.family(MONO_FACE)),
            ("Lato", "DejaVu Sans Mono")
        );
        assert_eq!(
            [
                t.styled_face(0, BOLD),
                t.styled_face(0, ITALIC),
                t.styled_face(0, BOLD | ITALIC)
            ],
            [2, 3, 4]
        );
        assert_eq!(t.styled_face(MONO_FACE, BOLD | ITALIC), MONO_FACE);
        for sample in ["✅", "❌", "🚀", "👩‍💻"] {
            let shaped = t.word(0, sample);
            assert!(!shaped.glyphs.is_empty());
            assert!(
                shaped.glyphs.iter().all(|(_, glyph, ..)| *glyph != 0),
                "{sample}"
            );
        }
    }
}
