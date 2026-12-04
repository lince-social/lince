//! Arrangement on the Stage: tiling per workspace (design: `02c` §6.1–6.2, `05m` §3–4, `01`
//! "Layouts" and the owner's mode model; the saved form is the scene's `Arrangement`; DECISIONS.md
//! DS-85).
//!
//! A workspace's arrangement is Free (authored positions) or tiled: scrolling columns, a row, a
//! column or a grid. Tiled members sit in slots of a **strip** laid out in strip pixels — one world
//! unit each — from an origin in the workspace's world; the canvas camera shows the strip at its
//! zoom (1, or a half for the Tiled view) with the strip's scroll `strip_x` at the left of the work
//! rectangle. Scrolling the strip moves the camera only: no member moves.
//!
//! - **Slots** (`arrange`): columns of a width rule — a third, a half, two thirds, full, a fraction
//!   or pixels; with available = the work width less a gap at each side, a fraction takes
//!   fraction × (available + gap) − gap (`05m` §3), so n columns of 1/n fill it exactly —, each
//!   column's tiles sharing its height by weight or pixels. Row, Column and Grid are the same
//!   members with widths and heights forced equal and no scroll. O(tiles), arithmetic only.
//! - **A tile is the most a member may take; its own size is kept** (L3, R23, W3): a member that
//!   fills takes the slot, one shown at its natural size takes the smaller of each axis at the
//!   slot's top-left. Tiling never writes a member's authored geometry: it is kept aside while
//!   the member is tiled, and turning tiling off puts every member back where and as large as it
//!   was, with the camera the workspace had.
//! - **Focus scrolls the strip**: the focused member's column is kept wholly in view with the
//!   smallest scroll, the camera sliding there on the focus spring; the user's pan scrolls the
//!   strip sideways (its height and zoom stay).
//! - **Membership follows the workspace**: an element or a window that appears in a tiled
//!   workspace takes a new column after the focused one; one that leaves, hides or is pinned
//!   leaves its tile (and takes its own geometry back unless removed). Checked once per turn, only
//!   for a workspace something touched.
//! - **Saved** as the scene's `Arrangement` (mode, gap, columns by persistent id, zoom, the camera
//!   to restore, width presets) in one batch per user action: a mode, a width, a move or a resize
//!   of a tile. Membership that changes by itself is not saved: at load, members the scene lists
//!   take their columns and the others new ones.

use crate::host::Host;
use crate::input::route::Target;
use crate::shell::placements::{Authority, ContentRef, Row, pl_flags};
use crate::shell::tabs::TabStripRec;
use crate::stage::Stage;
use lince_scene::{
    Arrangement, HeightSpec, Pid, PlacementFlags, PlacementValue, SceneOp, TileMode, WidthSpec,
    WorkspaceValue, WorldPos,
};
use lince_wire::screen::command;
use std::collections::{HashMap, HashSet};

mod steps;

/// The largest side of a slot, px.
const SLOT_LIMIT: f32 = 65_536.0;

/// How a tiled member takes its slot (`02c` §6.1 `SlotFit`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    /// The whole slot: program windows and containers.
    #[default]
    Fill,
    /// Its natural size, cut down to the slot on each axis, at the slot's top-left: small Sands.
    Natural,
}

/// One tile: usually one member; several make a compact group (one shown, as tabs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TileRec {
    pub members: Vec<Row>,
    pub active: usize,
    pub height: HeightSpec,
    /// The compact group's name for Content while the tile holds several members in a tiled
    /// workspace (`UiEvent::TileGroup`; DS-87), else 0.
    pub group: u32,
}

impl TileRec {
    /// A tile of one member, sharing its column's height by weight.
    pub fn one(row: Row) -> TileRec {
        TileRec {
            members: vec![row],
            active: 0,
            height: HeightSpec::Auto(1.0),
            group: 0,
        }
    }
}

/// One column of the strip.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Col {
    pub width: WidthSpec,
    pub tiles: Vec<TileRec>,
}

/// A member's own geometry, kept while tiling places it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Authored {
    pub pos: [f64; 3],
    pub half: [f32; 3],
    pub scale: f32,
    pub rot: [f32; 4],
}

/// One workspace's arrangement.
#[derive(Clone, Debug)]
pub(crate) struct Strip {
    pub mode: TileMode,
    /// The tiled mode `TOGGLE_TILING` turns on.
    pub last_tiled: TileMode,
    pub gap: f32,
    pub columns: Vec<Col>,
    /// 1 for the tiled layouts, a half for the Tiled view.
    pub zoom: f32,
    pub presets: Vec<WidthSpec>,
    /// The flat camera to restore when tiling is turned off: centre, zoom, rotation.
    pub saved_camera: Option<([f64; 2], f64, f32)>,
    /// Strip px at the left of the work rectangle.
    pub strip_x: f64,
    pub focus: Option<Row>,
    /// The world point of strip (0, 0), fixed when tiling turns on.
    pub origin: Option<[f64; 2]>,
    /// The members' own geometry.
    pub authored: HashMap<Row, Authored>,
    /// Membership may have changed: reconciled at the next tick.
    pub dirty: bool,
    /// The output and work rectangle (logical px) it was last arranged for.
    pub arranged_for: Option<(usize, [f32; 4])>,
    /// The strip's width, px, as last arranged.
    pub extent: f32,
    /// Each member's slot as last arranged (strip px x, y, w, h) and its column (Columns) or place
    /// in the flattened order (Row, Column, Grid).
    pub slots: HashMap<Row, ([f32; 4], usize)>,
}

impl Default for Strip {
    fn default() -> Self {
        Strip {
            mode: TileMode::Off,
            last_tiled: TileMode::Columns,
            gap: 0.0,
            columns: Vec::new(),
            zoom: 1.0,
            presets: vec![
                WidthSpec::Third,
                WidthSpec::Half,
                WidthSpec::TwoThirds,
                WidthSpec::Full,
            ],
            saved_camera: None,
            strip_x: 0.0,
            focus: None,
            origin: None,
            authored: HashMap::new(),
            dirty: true,
            arranged_for: None,
            extent: 0.0,
            slots: HashMap::new(),
        }
    }
}

impl Strip {
    fn tiled(&self) -> bool {
        self.mode != TileMode::Off
    }

    /// The column and tile that hold `row`.
    pub(crate) fn find(&self, row: Row) -> Option<(usize, usize)> {
        self.columns.iter().enumerate().find_map(|(c, col)| {
            col.tiles
                .iter()
                .position(|t| t.members.contains(&row))
                .map(|t| (c, t))
        })
    }

    fn contains(&self, row: Row) -> bool {
        self.find(row).is_some()
    }

    /// Takes `row` out of its tile; a tile or column left empty goes.
    pub(crate) fn take(&mut self, row: Row) -> bool {
        let Some((c, t)) = self.find(row) else {
            return false;
        };
        let tile = &mut self.columns[c].tiles[t];
        let k = tile.members.iter().position(|&m| m == row).unwrap_or(0);
        tile.members.remove(k);
        if k < tile.active {
            tile.active -= 1;
        } else if tile.active >= tile.members.len() {
            tile.active = tile.members.len().saturating_sub(1);
        }
        if tile.members.is_empty() {
            self.columns[c].tiles.remove(t);
        }
        if self.columns[c].tiles.is_empty() {
            self.columns.remove(c);
        }
        if self.focus == Some(row) {
            self.focus = None;
        }
        true
    }

    /// The members shown, in order: each tile's active member, column by column.
    fn shown(&self) -> Vec<Row> {
        self.columns
            .iter()
            .flat_map(|c| {
                c.tiles
                    .iter()
                    .filter_map(|t| t.members.get(t.active).copied())
            })
            .collect()
    }
}

/// Every workspace's arrangement, and how each row takes a slot.
#[derive(Debug, Default)]
pub(crate) struct Tiling {
    pub strips: HashMap<u8, Strip>,
    pub fits: HashMap<Row, Fit>,
    /// Each row's placement flags (C2 b): the scene's whole word when the Program gave it
    /// (`known`, so a change can be saved as a `Flags` op), else the states the Stage set alone.
    pub flags: HashMap<Row, RowFlags>,
    /// Rows that fill the output or the work rectangle because of their flags, and what to give
    /// back when they stop.
    pub flag_fills: HashMap<Row, FlagFill>,
    /// Members of compact groups that wait hidden behind their tile's shown member (DS-87): hidden
    /// by the Stage, and still members of their tile.
    pub tab_hidden: HashSet<Row>,
    /// The last compact group's name given.
    pub next_group: u32,
    /// The element kept in the band above each compact group's tile, by group
    /// (`ShellRequest::TabStrip`), and those elements' rows: they take no tile of their own.
    pub tab_strips: HashMap<u32, TabStripRec>,
    pub strip_rows: HashSet<Row>,
    /// What Content was last told of each compact group: its workspace, its members in order and
    /// the one shown.
    pub groups_told: HashMap<u32, (u8, Vec<Row>, usize)>,
    /// The step of the size commands, px, when the Program set one (DS-111).
    pub resize_step: Option<f32>,
    /// The user's one gap for every workspace, px, when the Program set it
    /// (`Stage::set_tiling_gap`, DS-120): it stands over the gap a saved arrangement holds.
    pub gap: Option<f32>,
}

/// A row's placement flags as the Stage knows them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RowFlags {
    pub bits: u32,
    /// The scene's whole word, from the Program: changes may be saved.
    pub known: bool,
}

/// What a row filled by its flags had before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FlagFill {
    pub rect: lince_wire::screen::CoverRect,
    /// Its own geometry on the canvas (none for a tiled member, whose slot it goes back to, or
    /// for an element pinned to the screen).
    pub authored: Option<Authored>,
    /// Its pin, when it was pinned to the screen already.
    pub pin: Option<lince_wire::screen::ScreenPin>,
}

impl Tiling {
    /// Row `row` went back to the table (DS-60): what was kept of it goes.
    pub fn forget_row(&mut self, row: Row) {
        self.fits.remove(&row);
        self.flags.remove(&row);
        self.flag_fills.remove(&row);
        self.tab_hidden.remove(&row);
        if self.strip_rows.remove(&row) {
            self.tab_strips.retain(|_, t| t.row != row);
        }
    }

    pub(crate) fn bits(&self, row: Row) -> u32 {
        self.flags.get(&row).map_or(0, |f| f.bits)
    }

    /// Something in `ws` changed that may change who is tiled: looked at by the next tick.
    pub fn touch(&mut self, ws: u8) {
        if let Some(s) = self.strips.get_mut(&ws).filter(|s| s.tiled()) {
            s.dirty = true;
        }
    }
}

/// The gap a work rectangle of size `usable` allows: at most a quarter of its smaller side.
pub(crate) fn clamp_gap(gap: f32, usable: [f32; 2]) -> f32 {
    gap.clamp(0.0, (usable[0].min(usable[1]) * 0.25).max(0.0))
}

/// A column's width, px, by its rule in a work width `w` with gap `g` (`05m` §3): with available
/// = w − 2g, a fraction f takes f × (available + g) − g; pixels as given.
pub(crate) fn column_width(spec: WidthSpec, w: f32, g: f32) -> f32 {
    let f = match spec {
        WidthSpec::Third => 1.0 / 3.0,
        WidthSpec::Half => 0.5,
        WidthSpec::TwoThirds => 2.0 / 3.0,
        WidthSpec::Full => 1.0,
        WidthSpec::Fraction(f) => f.clamp(0.0, 1.0),
        WidthSpec::Px(px) => return px.clamp(1.0, SLOT_LIMIT),
    };
    let available = (w - 2.0 * g).max(1.0);
    (f * (available + g) - g).clamp(1.0, SLOT_LIMIT)
}

/// The heights of a column's tiles, px, in a work height `h` with gap `g`: pixel heights as given
/// (as far as there is room), the rest shared by weight.
pub(crate) fn tile_heights(tiles: &[HeightSpec], h: f32, g: f32) -> Vec<f32> {
    let n = tiles.len().max(1) as f32;
    let room = (h - 2.0 * g - (n - 1.0) * g).max(1.0);
    let fixed: f32 = tiles
        .iter()
        .map(|t| if let HeightSpec::Px(px) = t { *px } else { 0.0 })
        .sum();
    let weights: f32 = tiles
        .iter()
        .map(|t| {
            if let HeightSpec::Auto(w) = t {
                w.max(0.0)
            } else {
                0.0
            }
        })
        .sum();
    let left = (room - fixed).max(0.0);
    let squeeze = if fixed > room { room / fixed } else { 1.0 };
    tiles
        .iter()
        .map(|t| match *t {
            HeightSpec::Px(px) => (px * squeeze).max(1.0),
            HeightSpec::Auto(w) if weights > 0.0 => (left * w.max(0.0) / weights).max(1.0),
            HeightSpec::Auto(_) => (left / n).max(1.0),
        })
        .collect()
}

/// Slots of the shown members of `columns` in `mode` for a work size `usable` (px) and gap `gap`:
/// (member, strip px x, y, w, h, column or place) and the strip's width.
pub(crate) fn arrange(
    mode: TileMode,
    columns: &[Col],
    gap: f32,
    usable: [f32; 2],
    full: &[usize],
) -> (Vec<(Row, [f32; 4], usize)>, f32) {
    let g = clamp_gap(gap, usable);
    let [w, h] = usable;
    let mut out = Vec::new();
    match mode {
        TileMode::Off => (out, 0.0),
        TileMode::Columns => {
            let mut x = g;
            for (k, col) in columns.iter().enumerate() {
                let cw = column_width(
                    if full.contains(&k) {
                        WidthSpec::Full
                    } else {
                        col.width
                    },
                    w,
                    g,
                );
                let heights = tile_heights(
                    &col.tiles.iter().map(|t| t.height).collect::<Vec<_>>(),
                    h,
                    g,
                );
                let mut y = g;
                for (tile, th) in col.tiles.iter().zip(heights) {
                    if let Some(&m) = tile.members.get(tile.active) {
                        out.push((m, [x, y, cw, th], k));
                    }
                    y += th + g;
                }
                x += cw + g;
            }
            (out, x.max(w))
        }
        TileMode::Row | TileMode::Column | TileMode::Grid => {
            let members: Vec<Row> = columns
                .iter()
                .flat_map(|c| {
                    c.tiles
                        .iter()
                        .filter_map(|t| t.members.get(t.active).copied())
                })
                .collect();
            let n = members.len();
            if n == 0 {
                return (out, w);
            }
            let (cols, rows) = match mode {
                TileMode::Row => (n, 1),
                TileMode::Column => (1, n),
                _ => {
                    let c = (n as f64).sqrt().ceil() as usize;
                    (c, n.div_ceil(c))
                }
            };
            let cw = ((w - (cols as f32 + 1.0) * g) / cols as f32).max(1.0);
            let rh = ((h - (rows as f32 + 1.0) * g) / rows as f32).max(1.0);
            for (k, m) in members.into_iter().enumerate() {
                let (c, r) = (k % cols, k / cols);
                out.push((
                    m,
                    [g + c as f32 * (cw + g), g + r as f32 * (rh + g), cw, rh],
                    k,
                ));
            }
            (out, w)
        }
    }
}

/// The scroll that shows the strip span `[x0, x1]` whole in a view `view` px wide, moving least from
/// `from`, with a gap `g` kept beside it, inside a strip `extent` px wide.
pub(crate) fn scroll_to(from: f64, x0: f64, x1: f64, view: f64, extent: f64, g: f64) -> f64 {
    let mut s = from;
    if x1 + g > s + view {
        s = x1 + g - view;
    }
    if x0 - g < s {
        s = x0 - g;
    }
    s.clamp(0.0, (extent - view).max(0.0))
}

/// The next (`step` 1) or previous (−1) width of `presets` after `now`: the first preset wider
/// (narrower) than the column is now, round the list.
pub(crate) fn next_width(
    presets: &[WidthSpec],
    now: f32,
    w: f32,
    g: f32,
    step: i32,
) -> Option<WidthSpec> {
    if presets.is_empty() {
        return None;
    }
    let widths: Vec<f32> = presets.iter().map(|p| column_width(*p, w, g)).collect();
    let pick = if step > 0 {
        widths
            .iter()
            .enumerate()
            .filter(|(_, x)| **x > now + 0.5)
            .min_by(|a, b| a.1.total_cmp(b.1))
            .or_else(|| widths.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)))
    } else {
        widths
            .iter()
            .enumerate()
            .filter(|(_, x)| **x < now - 0.5)
            .max_by(|a, b| a.1.total_cmp(b.1))
            .or_else(|| widths.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)))
    };
    pick.map(|(k, _)| presets[k])
}

/// A new column's width.
const NEW_COLUMN: WidthSpec = WidthSpec::Half;

fn new_column(row: Row) -> Col {
    Col {
        width: NEW_COLUMN,
        tiles: vec![TileRec::one(row)],
    }
}

impl<H: Host> Stage<H> {
    /// Whether `row` takes a slot when its workspace is tiled: a shown element or program window
    /// of the canvas — not a card (its owner places it), a body of a graph, a removed or hidden
    /// row, a compact group's tab strip, nor anything pinned to the screen (a screen workspace is
    /// never tiled). A member that waits hidden behind its tile's shown member stays one (DS-87).
    pub(crate) fn tile_eligible(&self, row: Row) -> bool {
        let pl = &self.shell.placements;
        let i = row as usize;
        if i >= pl.flags.len()
            || pl.flags[i] & pl_flags::REMOVED != 0
            || pl.authority[i] == Authority::Physics
        {
            return false;
        }
        if pl.flags[i] & pl_flags::HIDDEN != 0 && !self.shell.tiling.tab_hidden.contains(&row) {
            return false;
        }
        if self.shell.tiling.bits(row)
            & (PlacementFlags::FLOATING | PlacementFlags::MINIMISED | PlacementFlags::SCRATCH)
            != 0
            || self.shell.tiling.strip_rows.contains(&row)
        {
            return false;
        }
        match pl.content[i] {
            ContentRef::Window(_) => true,
            ContentRef::Native(item) => !self.cards.is_card(item) && !self.is_graph_card(row),
            ContentRef::None => false,
        }
    }

    /// Whether `row` is a member of its workspace's tiled strip.
    pub(crate) fn tiled_member(&self, row: Row) -> bool {
        let Some(&ws) = self.shell.placements.workspace.get(row as usize) else {
            return false;
        };
        self.shell
            .tiling
            .strips
            .get(&ws)
            .is_some_and(|s| s.tiled() && s.contains(row))
    }

    /// A tiled member's own position or natural size changed (an undo's replay): kept for when
    /// tiling lets it go, and its slot taken again (a member shown at its natural size may change).
    /// Whether `row` is a tiled member.
    pub(crate) fn set_tile_authored(
        &mut self,
        row: Row,
        pos: Option<[f64; 3]>,
        natural: Option<[f32; 2]>,
    ) -> bool {
        if !self.tiled_member(row) {
            return false;
        }
        let ws = self.shell.placements.workspace[row as usize];
        if let Some(a) = self
            .shell
            .tiling
            .strips
            .get_mut(&ws)
            .and_then(|s| s.authored.get_mut(&row))
        {
            if let Some(p) = pos {
                a.pos = p;
            }
            if let Some(n) = natural {
                a.half = [n[0] * 0.5, n[1] * 0.5, a.half[2]];
            }
        }
        self.arrange_ws(ws);
        true
    }

    /// How a tiled element takes its slot (`02c` §6.1): `Fill` by default; a small Sand at its
    /// natural size (`Fit::Natural`).
    pub fn set_tile_fit(&mut self, item: lince_wire::ItemId, fit: Fit) {
        let Some(row) = self.item_row(item) else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.shell.tiling.fits.insert(row, fit);
        let ws = self.shell.placements.workspace[row as usize];
        if let Some(s) = self.shell.tiling.strips.get_mut(&ws) {
            s.dirty = true;
        }
    }

    /// Workspace `ws`'s saved arrangement (the Program's, at load; an undo's replay): its mode,
    /// gap, columns by persistent id (members the Stage does not hold are left out; those it holds
    /// and the arrangement does not list take new columns), zoom, presets and the camera to
    /// restore. A tiled mode puts the members in their slots and the canvas on the strip; Free puts
    /// tiled members back where they were. Nothing is saved. The scroll and the focus the Stage
    /// has are kept.
    pub fn set_arrangement(&mut self, ws: u8, a: &Arrangement) {
        if (ws as usize) >= self.shell.workspaces.len() || self.is_screen_workspace(ws) {
            self.counters.requests_ignored += 1;
            return;
        }
        let mut columns = Vec::with_capacity(a.columns.len());
        for col in &a.columns {
            let tiles: Vec<TileRec> = col
                .tiles
                .iter()
                .filter_map(|t| {
                    let members: Vec<Row> = t
                        .members
                        .iter()
                        .filter_map(|&p| self.saved.row_of(p))
                        .filter(|&r| self.shell.placements.workspace.get(r as usize) == Some(&ws))
                        .collect();
                    (!members.is_empty()).then(|| TileRec {
                        active: usize::from(t.active).min(members.len() - 1),
                        members,
                        height: t.height,
                        group: 0,
                    })
                })
                .collect();
            if !tiles.is_empty() {
                columns.push(Col {
                    width: col.width,
                    tiles,
                });
            }
        }
        let was = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .map(|s| s.mode)
            .unwrap_or(TileMode::Off);
        let saved_camera = a.saved_camera.map(|c| {
            let u = c.centre.to_units();
            ([u[0], u[1]], c.zoom, c.rot)
        });
        {
            let s = self.shell.tiling.strips.entry(ws).or_default();
            s.gap = self.shell.tiling.gap.unwrap_or(a.gap.max(0.0));
            s.zoom = if a.zoom.is_finite() && a.zoom > 0.0 {
                a.zoom
            } else {
                1.0
            };
            if !a.width_presets.is_empty() {
                s.presets = a.width_presets.iter().copied().take(32).collect();
            }
            if was == TileMode::Off {
                s.saved_camera = saved_camera.or(s.saved_camera);
                s.strip_x = a.strip_x.max(0.0);
                s.focus = a.focus.and_then(|p| self.saved.row_of(p));
            }
            let old: Vec<Row> = s
                .columns
                .iter()
                .flat_map(|c| c.tiles.iter().flat_map(|t| t.members.iter().copied()))
                .collect();
            s.columns = columns;
            s.dirty = true;
            let keep: Vec<Row> = s
                .columns
                .iter()
                .flat_map(|c| c.tiles.iter().flat_map(|t| t.members.iter().copied()))
                .collect();
            let gone: Vec<Row> = old.into_iter().filter(|r| !keep.contains(r)).collect();
            if a.mode != TileMode::Off {
                s.last_tiled = a.mode;
            }
            if was != TileMode::Off && a.mode != TileMode::Off {
                s.mode = a.mode;
                for r in gone {
                    self.untile_row(ws, r, true);
                }
            }
        }
        match (was, a.mode) {
            (TileMode::Off, TileMode::Off) => {}
            (TileMode::Off, mode) => self.tiling_on(ws, mode),
            (_, TileMode::Off) => self.tiling_off(ws),
            _ => self.arrange_ws(ws),
        }
    }

    /// The arrangement commands (`command::LAYOUT_*`, `TOGGLE_TILING`, the column widths, the
    /// Tiled view, directional focus and move, the per-item states, compact groups, scratch
    /// items, the switcher); whether `cmd` is one.
    pub(crate) fn tiling_command(&mut self, cmd: u32) -> bool {
        if (command::ITEM_WIDTH_SHRINK..=command::ROW_HEIGHT_NEXT).contains(&cmd) {
            self.step_command(cmd);
            return true;
        }
        if !(command::LAYOUT_FREE..=command::SWITCH_RECENT_BACK).contains(&cmd) {
            return false;
        }
        match cmd {
            command::TOGGLE_FLOATING..=command::MINIMISE | command::TOGGLE_SCRATCH => {
                self.item_state_command(cmd);
                return true;
            }
            command::TAB_NEXT..=command::TAB_DISSOLVE => {
                self.tab_command(cmd);
                return true;
            }
            command::SCRATCH_CALL => {
                self.scratch_call();
                return true;
            }
            command::SWITCH_RECENT | command::SWITCH_RECENT_BACK => {
                self.switch_recent(cmd == command::SWITCH_RECENT_BACK);
                return true;
            }
            _ => {}
        }
        let Some(view) = self.canvas_view(self.seat.output) else {
            return true;
        };
        let ws = self.shell.views[view as usize].workspace;
        let mode = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .map_or(TileMode::Off, |s| s.mode);
        match cmd {
            command::LAYOUT_FREE => self.set_tile_mode(ws, TileMode::Off),
            command::LAYOUT_COLUMNS => self.set_tile_mode(ws, TileMode::Columns),
            command::LAYOUT_ROW => self.set_tile_mode(ws, TileMode::Row),
            command::LAYOUT_COLUMN => self.set_tile_mode(ws, TileMode::Column),
            command::LAYOUT_GRID => self.set_tile_mode(ws, TileMode::Grid),
            command::TOGGLE_TILING => {
                let to = if mode == TileMode::Off {
                    self.shell
                        .tiling
                        .strips
                        .get(&ws)
                        .map_or(TileMode::Columns, |s| s.last_tiled)
                } else {
                    TileMode::Off
                };
                self.set_tile_mode(ws, to);
            }
            command::COLUMN_WIDTH_NEXT | command::COLUMN_WIDTH_PREVIOUS => self.step_width(
                ws,
                if cmd == command::COLUMN_WIDTH_NEXT {
                    1
                } else {
                    -1
                },
            ),
            command::TILED_VIEW => self.toggle_tiled_view(ws),
            command::FOCUS_LEFT
            | command::FOCUS_RIGHT
            | command::FOCUS_UP
            | command::FOCUS_DOWN => self.focus_direction(ws, direction(cmd)),
            command::MOVE_LEFT | command::MOVE_RIGHT | command::MOVE_UP | command::MOVE_DOWN => {
                self.move_direction(ws, direction(cmd))
            }
            _ => {}
        }
        true
    }

    /// The user turns workspace `ws`'s arrangement to `mode`: one saved action.
    fn set_tile_mode(&mut self, ws: u8, mode: TileMode) {
        let was = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .map_or(TileMode::Off, |s| s.mode);
        if was == mode {
            return;
        }
        match (was, mode) {
            (TileMode::Off, _) => self.tiling_on(ws, mode),
            (_, TileMode::Off) => self.tiling_off(ws),
            _ => {
                if let Some(s) = self.shell.tiling.strips.get_mut(&ws) {
                    s.mode = mode;
                    s.last_tiled = mode;
                    s.strip_x = 0.0;
                }
                self.arrange_ws(ws);
                self.follow_strip(ws);
            }
        }
        self.save_arrangement(ws);
    }

    /// Tiling starts on `ws`: the camera it had is kept to restore, the strip's origin is where
    /// the work rectangle starts under it, every member keeps its own geometry aside and takes its
    /// slot, and the canvas shows the strip.
    fn tiling_on(&mut self, ws: u8, mode: TileMode) {
        self.area_bodies_leave(ws);
        let camera = self
            .canvases_of(ws)
            .first()
            .map(|&v| self.shell.views[v as usize].camera)
            .or_else(|| {
                self.shell
                    .workspaces
                    .get(ws as usize)
                    .and_then(|w| w.camera)
            });
        let focus = match self.seat.router.focus() {
            Target::Native(item) => self.item_row(item),
            Target::Program(window) => self.window_row(window),
            Target::None => None,
        };
        let gap = self.shell.tiling.gap;
        let s = self.shell.tiling.strips.entry(ws).or_default();
        s.mode = mode;
        s.last_tiled = mode;
        s.gap = gap.unwrap_or(s.gap);
        if let Some(c) = camera {
            s.saved_camera = Some((c.centre, c.zoom, c.rot));
        }
        s.origin = None;
        s.arranged_for = None;
        s.dirty = true;
        if s.focus.is_none() {
            s.focus = focus;
        }
        self.reconcile(ws);
        self.arrange_ws(ws);
        self.follow_strip(ws);
    }

    /// Tiling stops on `ws`: every member takes its own geometry back and the canvas the camera it
    /// had. The columns stay for the next time.
    fn tiling_off(&mut self, ws: u8) {
        let Some(s) = self.shell.tiling.strips.get_mut(&ws) else {
            return;
        };
        s.mode = TileMode::Off;
        s.slots.clear();
        s.arranged_for = None;
        self.shell.sizing.release(ws);
        self.release_window_trees(ws);
        let Some(s) = self.shell.tiling.strips.get_mut(&ws) else {
            return;
        };
        let members: Vec<Row> = s.authored.keys().copied().collect();
        let camera = s.saved_camera;
        for row in members {
            self.restore_authored(ws, row);
        }
        for v in self.canvases_of(ws) {
            if let Some(s) = self.seat.slides.get_mut(v as usize) {
                *s = None;
            }
            if let Some((centre, zoom, rot)) = camera {
                self.shell.views[v as usize].camera.rot = rot;
                self.set_camera(v, centre, zoom);
            }
        }
        if let (Some((centre, zoom, rot)), Some(w)) =
            (camera, self.shell.workspaces.get_mut(ws as usize))
        {
            w.camera = Some(crate::shell::view::FlatCamera { centre, zoom, rot });
        }
        self.sync_tabs(ws);
        self.shell.area_bodies.mark(ws);
    }

    /// Puts `row` back as it was before tiling placed it, and forgets that.
    fn restore_authored(&mut self, ws: u8, row: Row) {
        let Some(a) = self
            .shell
            .tiling
            .strips
            .get_mut(&ws)
            .and_then(|s| s.authored.remove(&row))
        else {
            return;
        };
        if self
            .shell
            .placements
            .flags
            .get(row as usize)
            .is_none_or(|f| f & pl_flags::REMOVED != 0)
        {
            return;
        }
        let pl = &mut self.shell.placements;
        pl.resolved[row as usize].scale = a.scale;
        pl.resolved[row as usize].rot = a.rot;
        pl.resolved[row as usize].pos[2] = a.pos[2];
        pl.refresh_bounds(row);
        let h = pl.half_ext[row as usize];
        if (h[0] - a.half[0]).abs() > 0.005 || (h[1] - a.half[1]).abs() > 0.005 {
            self.resize_row(
                row,
                [2.0 * a.half[0], 2.0 * a.half[1]],
                [a.pos[0], a.pos[1]],
            );
        } else {
            self.move_row(row, a.pos[0], a.pos[1]);
        }
        self.shell.placements.half_ext[row as usize][2] = a.half[2];
        self.tile_owner_moved(row);
        self.window_states_changed(row);
    }

    /// `row` leaves `ws`'s strip; with `restore` it takes its own geometry back, and shows again
    /// if it waited hidden behind its tile's shown member.
    fn untile_row(&mut self, ws: u8, row: Row, restore: bool) {
        if let Some(s) = self.shell.tiling.strips.get_mut(&ws) {
            s.take(row);
            s.slots.remove(&row);
        }
        if restore {
            self.restore_authored(ws, row);
            self.tab_show(row);
        } else {
            self.shell.tiling.tab_hidden.remove(&row);
            if let Some(s) = self.shell.tiling.strips.get_mut(&ws) {
                s.authored.remove(&row);
            }
        }
    }

    /// `row` leaves the tiles of its workspace, if it is in one, with its own geometry back (it
    /// became a compact group's tab strip).
    pub(crate) fn leave_tiles(&mut self, row: Row) {
        if self.tiled_member(row) {
            let ws = self.shell.placements.workspace[row as usize];
            self.untile_row(ws, row, true);
        }
    }

    /// Once per turn: each tiled workspace something touched takes its members again, and one
    /// shown on an output whose work rectangle changed is arranged again. Nothing for a workspace
    /// nothing touched.
    pub(crate) fn tiling_tick(&mut self) {
        if self.shell.tiling.strips.is_empty() {
            return;
        }
        let spaces: Vec<u8> = self
            .shell
            .tiling
            .strips
            .iter()
            .filter(|(_, s)| s.tiled())
            .map(|(&w, _)| w)
            .collect();
        for ws in spaces {
            self.tiling_look(ws);
        }
    }

    /// The tick's look at one workspace, also made at once where its result is needed in the same
    /// turn (a row shown again that takes the keyboard, DS-89): when something touched it while
    /// tiled its members are taken again, and when that or its output's work rectangle changed
    /// it is arranged again.
    pub(crate) fn tiling_look(&mut self, ws: u8) {
        if !self.shell.tiling.strips.get(&ws).is_some_and(|s| s.tiled()) {
            return;
        }
        let dirty = self.shell.tiling.strips.get(&ws).is_some_and(|s| s.dirty);
        let rect = self
            .output_of_workspace(ws)
            .and_then(|o| self.work_rect(o).map(|r| (o, r)));
        let moved = rect.is_some()
            && self
                .shell
                .tiling
                .strips
                .get(&ws)
                .is_some_and(|s| s.arranged_for != rect);
        if dirty {
            self.reconcile(ws);
        }
        if dirty || moved {
            self.arrange_ws(ws);
            if moved {
                self.follow_strip(ws);
            }
        }
    }

    /// Members of `ws`'s strip that left, hid or were removed leave their tiles (those still
    /// there take their own geometry back); rows that may be tiled and are not take new columns
    /// after the focused one (at load or when tiling starts: in the order of their authored x).
    fn reconcile(&mut self, ws: u8) {
        let Some(s) = self.shell.tiling.strips.get_mut(&ws) else {
            return;
        };
        s.dirty = false;
        let members: Vec<Row> = s
            .columns
            .iter()
            .flat_map(|c| c.tiles.iter().flat_map(|t| t.members.iter().copied()))
            .collect();
        let pl = &self.shell.placements;
        let filling = |r: Row| {
            self.shell.tiling.flag_fills.contains_key(&r)
                && pl
                    .workspace
                    .get(r as usize)
                    .is_some_and(|&w| self.screen_canvas(w) == Some(ws))
        };
        let gone: Vec<(Row, bool)> = members
            .iter()
            .copied()
            .filter(|&r| {
                !filling(r) && (pl.workspace.get(r as usize) != Some(&ws) || !self.tile_eligible(r))
            })
            .map(|r| {
                (
                    r,
                    pl.flags
                        .get(r as usize)
                        .is_some_and(|f| f & pl_flags::REMOVED == 0),
                )
            })
            .collect();
        for (r, keep) in gone {
            self.untile_row(ws, r, keep);
        }
        let Some(w) = self.shell.workspaces.get(ws as usize) else {
            return;
        };
        let s = &self.shell.tiling.strips[&ws];
        let mut fresh: Vec<Row> = w
            .z_list
            .iter()
            .copied()
            .filter(|&r| !s.contains(r) && self.tile_eligible(r))
            .collect();
        if fresh.is_empty() {
            return;
        }
        let pl = &self.shell.placements;
        let empty = s.columns.is_empty();
        if empty {
            fresh.sort_by(|&a, &b| {
                let (pa, pb) = (pl.resolved[a as usize].pos, pl.resolved[b as usize].pos);
                pa[0].total_cmp(&pb[0]).then(pa[1].total_cmp(&pb[1]))
            });
        }
        let s = self.shell.tiling.strips.get_mut(&ws).expect("strip");
        let at = s
            .focus
            .and_then(|f| s.find(f))
            .map_or(s.columns.len(), |(c, _)| c + 1);
        for (k, r) in fresh.into_iter().enumerate() {
            s.columns
                .insert((at + k).min(s.columns.len()), new_column(r));
        }
    }

    /// Places `ws`'s members in their slots for the work rectangle of the output that shows it
    /// (nothing while no output does): each keeps its own geometry aside the first time, takes
    /// its slot's box (unscaled and unturned), and is stacked under the workspace's other rows; the
    /// strip's scroll stays inside the strip. A compact group's tab strip, when an element is one,
    /// takes a band at the top of its tile and the shown member the rest; the members that are
    /// not shown hide (DS-87). Programs are asked for their slots' sizes once, and while one of
    /// them has not answered no member moves: every one takes its slot together (DS-91).
    pub(crate) fn arrange_ws(&mut self, ws: u8) {
        let Some(o) = self.output_of_workspace(ws) else {
            return;
        };
        let Some(rect) = self.work_rect(o) else {
            return;
        };
        let Some(s) = self.shell.tiling.strips.get(&ws).filter(|s| s.tiled()) else {
            return;
        };
        let full: Vec<usize> = if s.mode == TileMode::Columns {
            s.columns
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    c.tiles.iter().any(|t| {
                        t.members
                            .iter()
                            .any(|&m| self.shell.tiling.bits(m) & PlacementFlags::MAXIMISED != 0)
                    })
                })
                .map(|(k, _)| k)
                .collect()
        } else {
            Vec::new()
        };
        let (slots, extent) = arrange(s.mode, &s.columns, s.gap, [rect[2], rect[3]], &full);
        let origin = match s.origin {
            Some(o) => o,
            None => self.strip_origin(ws, o, rect),
        };
        let view_w = f64::from(rect[2]) / f64::from(s.zoom.max(1e-3));
        {
            let s = self.shell.tiling.strips.get_mut(&ws).expect("strip");
            s.origin = Some(origin);
            s.arranged_for = Some((o, rect));
            s.extent = extent;
            s.slots = slots.iter().map(|&(r, b, k)| (r, (b, k))).collect();
            if s.mode != TileMode::Columns {
                s.strip_x = 0.0;
            }
            s.strip_x = s.strip_x.clamp(0.0, (f64::from(extent) - view_w).max(0.0));
        }
        let mut waiting: Vec<(Row, u32)> = Vec::new();
        for &(row, slot, _) in &slots {
            self.keep_authored(ws, row);
            if !matches!(
                self.shell.placements.content[row as usize],
                ContentRef::Window(_)
            ) || self.shell.tiling.flag_fills.contains_key(&row)
            {
                continue;
            }
            let (_, slot) = self.member_slot(ws, row, slot);
            let corner = [
                origin[0] + f64::from(slot[0]),
                origin[1] + f64::from(slot[1]),
            ];
            if let Some(serial) = self.ask_window(row, [slot[2], slot[3]], corner) {
                waiting.push((row, serial));
            }
        }
        if !self.hold_layout(ws, waiting) {
            self.place_members(ws);
        }
    }

    /// The part of `slot` (strip px) that `member` takes: all of it, or what its compact group's
    /// tab strip leaves below its band — at most half the tile (DS-87) —, with the band's group,
    /// the strip's row and the band's height.
    fn member_slot(
        &self,
        ws: u8,
        member: Row,
        slot: [f32; 4],
    ) -> (Option<(u32, Row, f32)>, [f32; 4]) {
        match self.tab_band(ws, member) {
            Some((group, strip, height)) => {
                let b = height.clamp(1.0, (slot[3] * 0.5).max(1.0));
                (
                    Some((group, strip, b)),
                    [slot[0], slot[1] + b, slot[2], (slot[3] - b).max(1.0)],
                )
            }
            None => (None, slot),
        }
    }

    /// Every shown member of `ws` takes its slot as last arranged, in one pass: a native element
    /// the slot's box (or its own size cut to it), a program window the size its program
    /// committed from the slot's top-left corner, a tab strip its band; then the members of
    /// compact groups that are not shown hide and Content hears what changed of the groups
    /// (DS-87). Called at once when no program has to resize, else when the last one asked has
    /// answered or its time is up (DS-91).
    pub(crate) fn place_members(&mut self, ws: u8) {
        self.release_window_trees(ws);
        let Some(s) = self.shell.tiling.strips.get(&ws).filter(|s| s.tiled()) else {
            return;
        };
        let Some(origin) = s.origin else {
            return;
        };
        let mut slots: Vec<(Row, [f32; 4], usize)> =
            s.slots.iter().map(|(&r, &(b, k))| (r, b, k)).collect();
        slots.sort_unstable_by_key(|&(r, _, k)| (k, r));
        for (row, slot, _) in slots {
            let (band, slot) = self.member_slot(ws, row, slot);
            if self.shell.tiling.flag_fills.contains_key(&row) {
                if let Some((group, ..)) = band {
                    self.tab_strip_shown(group, false);
                }
                continue;
            }
            if let Some((group, strip, b)) = band {
                self.tab_strip_shown(group, true);
                self.place_tiled(
                    strip,
                    [slot[2], b],
                    [
                        origin[0] + f64::from(slot[0] + slot[2] * 0.5),
                        origin[1] + f64::from(slot[1] - b * 0.5),
                    ],
                );
            }
            if matches!(
                self.shell.placements.content[row as usize],
                ContentRef::Window(_)
            ) {
                self.tile_upright(row);
                self.window_to_corner(
                    row,
                    [
                        origin[0] + f64::from(slot[0]),
                        origin[1] + f64::from(slot[1]),
                    ],
                );
                continue;
            }
            let fit = self
                .shell
                .tiling
                .fits
                .get(&row)
                .copied()
                .unwrap_or_default();
            let size = match fit {
                Fit::Fill => [slot[2], slot[3]],
                Fit::Natural => {
                    let own = self.shell.tiling.strips[&ws]
                        .authored
                        .get(&row)
                        .map_or([slot[2], slot[3]], |a| [2.0 * a.half[0], 2.0 * a.half[1]]);
                    [own[0].min(slot[2]), own[1].min(slot[3])]
                }
            };
            let centre = [
                origin[0] + f64::from(slot[0] + size[0] * 0.5),
                origin[1] + f64::from(slot[1] + size[1] * 0.5),
            ];
            self.place_tiled(row, size, centre);
        }
        self.sync_tabs(ws);
    }

    /// A tiled member shows unscaled and unturned.
    fn tile_upright(&mut self, row: Row) {
        let pl = &mut self.shell.placements;
        let p = pl.resolved[row as usize];
        if p.scale != 1.0 || p.rot != lince_scene::IDENTITY {
            pl.resolved[row as usize].scale = 1.0;
            pl.resolved[row as usize].rot = lince_scene::IDENTITY;
            pl.refresh_bounds(row);
            self.tables
                .roots
                .write(row, self.shell.placements.root(row));
        }
    }

    /// The world point at the top-left of output `o`'s work rectangle `rect` under the camera
    /// `ws` has (its canvas's, else the one it keeps): where the strip starts.
    fn strip_origin(&self, ws: u8, o: usize, rect: [f32; 4]) -> [f64; 2] {
        let cam = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .and_then(|s| s.saved_camera)
            .map(|(c, z, r)| crate::shell::view::FlatCamera {
                centre: c,
                zoom: z,
                rot: r,
            });
        let cam = cam
            .or_else(|| {
                self.canvases_of(ws)
                    .first()
                    .map(|&v| self.shell.views[v as usize].camera)
            })
            .unwrap_or_default();
        let Some(out) = self.outputs.get(o) else {
            return cam.centre;
        };
        let s = f64::from(out.desc.scale.max(1e-3));
        let (w, h) = (
            f64::from(out.desc.width) / s,
            f64::from(out.desc.height) / s,
        );
        let z = cam.zoom.max(1e-9);
        [
            cam.centre[0] + (f64::from(rect[0]) - w * 0.5) / z,
            cam.centre[1] + (f64::from(rect[1]) - h * 0.5) / z,
        ]
    }

    /// Keeps `row`'s own geometry aside, once, before tiling first places it.
    fn keep_authored(&mut self, ws: u8, row: Row) {
        let pl = &self.shell.placements;
        let p = pl.resolved[row as usize];
        let a = Authored {
            pos: p.pos,
            half: pl.half_ext[row as usize],
            scale: p.scale,
            rot: p.rot,
        };
        if let Some(s) = self.shell.tiling.strips.get_mut(&ws) {
            s.authored.entry(row).or_insert(a);
        }
    }

    /// A tiled member's box: `size` px centred at world `centre`, unscaled and unturned. A size
    /// change configures the element (or the program) at once.
    fn place_tiled(&mut self, row: Row, size: [f32; 2], centre: [f64; 2]) {
        let pl = &mut self.shell.placements;
        let p = pl.resolved[row as usize];
        if p.scale != 1.0 || p.rot != lince_scene::IDENTITY {
            pl.resolved[row as usize].scale = 1.0;
            pl.resolved[row as usize].rot = lince_scene::IDENTITY;
            pl.refresh_bounds(row);
        }
        let h = self.shell.placements.half_ext[row as usize];
        let p = self.shell.placements.resolved[row as usize].pos;
        if (2.0 * h[0] - size[0]).abs() > 0.01 || (2.0 * h[1] - size[1]).abs() > 0.01 {
            self.resize_row(row, size, centre);
        } else if p[0] != centre[0] || p[1] != centre[1] {
            self.move_row(row, centre[0], centre[1]);
        } else {
            return;
        }
        self.tile_owner_moved(row);
    }

    /// An owner's Areas and cards follow its box.
    pub(crate) fn tile_owner_moved(&mut self, row: Row) {
        if let ContentRef::Native(item) = self.shell.placements.content[row as usize]
            && self.is_owner(item)
        {
            self.owner_moved(item);
        }
    }

    /// The camera centre of canvas view `v` that shows `ws`'s strip from its scroll.
    fn strip_centre(&self, ws: u8, v: u32) -> Option<[f64; 2]> {
        let s = self.shell.tiling.strips.get(&ws).filter(|s| s.tiled())?;
        let (_, rect) = s.arranged_for?;
        let origin = s.origin?;
        let view = self.shell.views.get(v as usize)?;
        let ppl = f64::from(view.px_per_logical);
        let ppu = f64::from(s.zoom) * ppl;
        let t = view.target;
        let (tx, ty) = (
            f64::from(t.x0) + f64::from(t.width()) * 0.5,
            f64::from(t.y0) + f64::from(t.height()) * 0.5,
        );
        let (ux0, uy_mid) = (
            f64::from(rect[0]) * ppl,
            (f64::from(rect[1]) + f64::from(rect[3]) * 0.5) * ppl,
        );
        Some([
            origin[0] + s.strip_x + (tx - ux0) / ppu,
            origin[1] + f64::from(rect[3]) * 0.5 + (ty - uy_mid) / ppu,
        ])
    }

    /// The canvases of `ws` show its strip: they slide there following its focused member, or are
    /// put there at once when nothing is focused.
    pub(crate) fn follow_strip(&mut self, ws: u8) {
        let focus = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .and_then(|s| s.focus)
            .filter(|&r| self.tiled_member(r));
        if let Some(row) = focus {
            self.follow_row(row);
            return;
        }
        let zoom = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .map_or(1.0, |s| f64::from(s.zoom));
        for v in self.canvases_of(ws) {
            if let Some(c) = self.strip_centre(ws, v) {
                if let Some(s) = self.seat.slides.get_mut(v as usize) {
                    *s = None;
                }
                self.shell.views[v as usize].camera.rot = 0.0;
                self.set_camera(v, c, zoom);
            }
        }
    }

    /// Where a camera that follows `row` aims, when `row` is a tiled member that `v` shows: the
    /// strip at its scroll (which already shows the member's column).
    pub(crate) fn tile_follow_target(&self, v: u32, row: Row) -> Option<[f64; 2]> {
        if !self.tiled_member(row) {
            return None;
        }
        let ws = self.shell.views.get(v as usize)?.workspace;
        self.strip_centre(ws, v)
    }

    /// Keyboard focus came to `row`: when it is a tiled member, it is the strip's focus and its
    /// column scrolls into view with the smallest scroll; the camera follows (the caller slides).
    /// Returns whether the strip took it.
    pub(crate) fn tile_focus(&mut self, row: Row) -> bool {
        if !self.tiled_member(row) {
            return false;
        }
        let ws = self.shell.placements.workspace[row as usize];
        let waiting = self.shell.tiling.strips.get_mut(&ws).and_then(|s| {
            let (c, t) = s.find(row)?;
            let tile = &mut s.columns[c].tiles[t];
            let k = tile.members.iter().position(|&m| m == row)?;
            (k != tile.active).then(|| tile.active = k)
        });
        if waiting.is_some() {
            self.arrange_ws(ws);
        }
        let Some(s) = self.shell.tiling.strips.get_mut(&ws) else {
            return false;
        };
        s.focus = Some(row);
        if s.mode == TileMode::Columns
            && let (Some(&(slot, _)), Some((_, rect))) = (s.slots.get(&row), s.arranged_for)
        {
            let view_w = f64::from(rect[2]) / f64::from(s.zoom.max(1e-3));
            let g = f64::from(clamp_gap(s.gap, [rect[2], rect[3]]));
            s.strip_x = scroll_to(
                s.strip_x,
                f64::from(slot[0]),
                f64::from(slot[0] + slot[2]),
                view_w,
                f64::from(s.extent),
                g,
            );
        }
        true
    }

    /// A camera the user moves over a tiled canvas stays on the strip: its zoom and height are
    /// the strip's and it scrolls sideways inside the strip, which takes the new scroll. `None`
    /// for a canvas that is not tiled.
    pub(crate) fn tile_constrain(&mut self, v: u32, centre: [f64; 2]) -> Option<([f64; 2], f64)> {
        let ws = self.shell.views.get(v as usize)?.workspace;
        let rest = self.strip_centre(ws, v)?;
        let s = self.shell.tiling.strips.get_mut(&ws)?;
        let (_, rect) = s.arranged_for?;
        let view_w = f64::from(rect[2]) / f64::from(s.zoom.max(1e-3));
        let x =
            (s.strip_x + centre[0] - rest[0]).clamp(0.0, (f64::from(s.extent) - view_w).max(0.0));
        let c = [rest[0] + (x - s.strip_x), rest[1]];
        s.strip_x = x;
        Some((c, f64::from(s.zoom)))
    }

    /// Tiled members a gesture moved or resized as companions go back to their slots.
    pub(crate) fn tiles_disturbed(&mut self, rows: &[Row]) {
        let mut spaces: Vec<u8> = Vec::new();
        for &r in rows {
            let ws = self.shell.placements.workspace[r as usize];
            if self.tiled_member(r) && !spaces.contains(&ws) {
                spaces.push(ws);
            }
        }
        for ws in spaces {
            self.arrange_ws(ws);
        }
    }

    /// The focused member's column (or the first) takes the next or previous width preset.
    fn step_width(&mut self, ws: u8, step: i32) {
        let Some(s) = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .filter(|s| s.mode == TileMode::Columns)
        else {
            return;
        };
        let Some((_, rect)) = s.arranged_for else {
            return;
        };
        let c = s.focus.and_then(|f| s.find(f)).map_or(0, |(c, _)| c);
        let Some(col) = s.columns.get(c) else {
            return;
        };
        let g = clamp_gap(s.gap, [rect[2], rect[3]]);
        let now = column_width(col.width, rect[2], g);
        let Some(next) = next_width(&s.presets, now, rect[2], g, step) else {
            return;
        };
        let s = self.shell.tiling.strips.get_mut(&ws).expect("strip");
        s.columns[c].width = next;
        self.arrange_ws(ws);
        let focus = self.shell.tiling.strips.get(&ws).and_then(|s| s.focus);
        if let Some(f) = focus {
            self.tile_focus(f);
        }
        self.follow_strip(ws);
        self.save_arrangement(ws);
    }

    /// The Tiled view: the strip shown at half zoom, or back at full size.
    fn toggle_tiled_view(&mut self, ws: u8) {
        let Some(s) = self.shell.tiling.strips.get_mut(&ws).filter(|s| s.tiled()) else {
            return;
        };
        s.zoom = if s.zoom < 0.75 { 1.0 } else { 0.5 };
        self.arrange_ws(ws);
        let focus = self.shell.tiling.strips.get(&ws).and_then(|s| s.focus);
        if let Some(f) = focus {
            self.tile_focus(f);
        }
        self.follow_strip(ws);
        self.save_arrangement(ws);
    }

    /// A move of a tiled member ended: dropped beside another column, its tile becomes a column
    /// there (its own column moving, or leaving the column it shared); dropped over its own
    /// column, it goes back to its slot. One saved action when the columns changed.
    pub(crate) fn tile_dropped(&mut self, row: Row) {
        let ws = self.shell.placements.workspace[row as usize];
        let Some(s) = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .filter(|s| s.mode == TileMode::Columns)
        else {
            self.arrange_ws(ws);
            return;
        };
        let (Some(origin), Some((c0, _))) = (s.origin, s.find(row)) else {
            return;
        };
        let x = (self.shell.placements.resolved[row as usize].pos[0] - origin[0]) as f32;
        let spans: Vec<(f32, f32)> = s
            .columns
            .iter()
            .map(|col| {
                col.tiles
                    .iter()
                    .filter_map(|t| t.members.get(t.active))
                    .find_map(|m| s.slots.get(m))
                    .map_or((0.0, 0.0), |(b, _)| (b[0], b[0] + b[2]))
            })
            .collect();
        let over_own = spans.get(c0).is_some_and(|&(a, b)| x >= a && x <= b);
        let alone = s.columns[c0].tiles.len() == 1 && s.columns[c0].tiles[0].members.len() == 1;
        if over_own {
            self.arrange_ws(ws);
            return;
        }
        let mut at = spans
            .iter()
            .position(|&(a, b)| (a + b) * 0.5 > x)
            .unwrap_or(spans.len());
        let s = self.shell.tiling.strips.get_mut(&ws).expect("strip");
        let width = s.columns[c0].width;
        let col = if alone {
            s.columns.remove(c0)
        } else {
            s.take(row);
            Col {
                width,
                tiles: vec![TileRec::one(row)],
            }
        };
        if alone && at > c0 {
            at -= 1;
        }
        s.columns.insert(at.min(s.columns.len()), col);
        s.focus = Some(row);
        self.arrange_ws(ws);
        self.tile_focus(row);
        self.follow_strip(ws);
        self.save_arrangement(ws);
    }

    /// A resize of a tiled member ended: the edges it dragged set its column's width (a drag of
    /// the left or right edge) and its tile's height (the top or bottom edge, in a column of
    /// several), in pixels; its own size is untouched. One saved action.
    pub(crate) fn tile_resized(&mut self, row: Row, edges: u8) {
        let ws = self.shell.placements.workspace[row as usize];
        let size = self.wanted_size(row);
        let Some(s) = self
            .shell
            .tiling
            .strips
            .get_mut(&ws)
            .filter(|s| s.mode == TileMode::Columns)
        else {
            self.arrange_ws(ws);
            return;
        };
        let Some((c, t)) = s.find(row) else {
            return;
        };
        if edges & (crate::input::gesture::edges::LEFT | crate::input::gesture::edges::RIGHT) != 0 {
            s.columns[c].width = WidthSpec::Px(size[0].clamp(1.0, SLOT_LIMIT));
        }
        if edges & (crate::input::gesture::edges::TOP | crate::input::gesture::edges::BOTTOM) != 0
            && s.columns[c].tiles.len() > 1
        {
            s.columns[c].tiles[t].height = HeightSpec::Px(size[1].clamp(1.0, SLOT_LIMIT));
        }
        self.arrange_ws(ws);
        self.tile_focus(row);
        self.follow_strip(ws);
        self.save_arrangement(ws);
    }

    /// Directional focus (`05m` §4): in scrolling columns the neighbouring column's shown member
    /// (left, right) or the neighbouring tile (up, down); otherwise the nearest row in that
    /// direction, found by one pass over the workspace. The camera follows.
    fn focus_direction(&mut self, ws: u8, dir: [i32; 2]) {
        let from = match self.seat.router.focus() {
            Target::Native(item) => self.item_row(item),
            Target::Program(window) => self.window_row(window),
            Target::None => None,
        }
        .filter(|&r| self.shell.placements.workspace.get(r as usize) == Some(&ws))
        .or_else(|| self.shell.tiling.strips.get(&ws).and_then(|s| s.focus));
        let target = match self
            .shell
            .tiling
            .strips
            .get(&ws)
            .filter(|s| s.mode == TileMode::Columns)
        {
            Some(s) => match from.and_then(|f| s.find(f)) {
                Some((c, t)) => {
                    if dir[0] != 0 {
                        let c2 = c as i64 + i64::from(dir[0]);
                        usize::try_from(c2)
                            .ok()
                            .and_then(|c2| s.columns.get(c2))
                            .and_then(|col| {
                                let t2 = t.min(col.tiles.len().saturating_sub(1));
                                col.tiles
                                    .get(t2)
                                    .and_then(|tile| tile.members.get(tile.active))
                                    .copied()
                            })
                    } else {
                        let t2 = t as i64 + i64::from(dir[1]);
                        usize::try_from(t2)
                            .ok()
                            .and_then(|t2| s.columns[c].tiles.get(t2))
                            .and_then(|tile| tile.members.get(tile.active))
                            .copied()
                    }
                }
                None => s.shown().first().copied(),
            },
            None => self.nearest_in_direction(ws, from, dir),
        };
        let Some(row) = target else {
            return;
        };
        let to = match self.shell.placements.content[row as usize] {
            ContentRef::Native(item) => Target::Native(item),
            ContentRef::Window(window) => Target::Program(window),
            ContentRef::None => return,
        };
        self.set_focus(to, true);
        self.focus_warp_to(row);
    }

    /// The row of `ws` nearest `from` in direction `dir` (its centre in that half-plane, the
    /// distance along the direction counting once and across it twice); from nothing, the row
    /// nearest the canvas's centre.
    fn nearest_in_direction(&self, ws: u8, from: Option<Row>, dir: [i32; 2]) -> Option<Row> {
        let w = self.shell.workspaces.get(ws as usize)?;
        let pl = &self.shell.placements;
        let at = match from {
            Some(r) => {
                let p = pl.resolved[r as usize].pos;
                [p[0], p[1]]
            }
            None => self
                .canvases_of(ws)
                .first()
                .map(|&v| self.shell.views[v as usize].camera.centre)?,
        };
        let (dx, dy) = (f64::from(dir[0]), f64::from(dir[1]));
        w.z_list
            .iter()
            .copied()
            .filter(|&r| Some(r) != from && self.tile_eligible(r))
            .filter_map(|r| {
                let p = pl.resolved[r as usize].pos;
                let (vx, vy) = (p[0] - at[0], p[1] - at[1]);
                let along = vx * dx + vy * dy;
                let across = (vx * dy - vy * dx).abs();
                (from.is_none() || along > 0.5).then_some((r, along.abs() + 2.0 * across))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(r, _)| r)
    }

    /// Directional move: in scrolling columns the focused member's column trades places with its
    /// neighbour (left, right) and its tile with the neighbouring tile (up, down); in a row, a
    /// column or a grid the member trades places with its neighbour in their order. One saved
    /// action.
    fn move_direction(&mut self, ws: u8, dir: [i32; 2]) {
        let from = match self.seat.router.focus() {
            Target::Native(item) => self.item_row(item),
            Target::Program(window) => self.window_row(window),
            Target::None => None,
        };
        let Some(row) = from
            .filter(|&r| self.tiled_member(r) && self.shell.placements.workspace[r as usize] == ws)
        else {
            return;
        };
        let Some(s) = self.shell.tiling.strips.get_mut(&ws) else {
            return;
        };
        let Some((c, t)) = s.find(row) else {
            return;
        };
        let moved = match s.mode {
            TileMode::Columns if dir[0] != 0 => {
                let c2 = c as i64 + i64::from(dir[0]);
                match usize::try_from(c2).ok().filter(|&c2| c2 < s.columns.len()) {
                    Some(c2) => {
                        s.columns.swap(c, c2);
                        true
                    }
                    None => false,
                }
            }
            TileMode::Columns => {
                let t2 = t as i64 + i64::from(dir[1]);
                match usize::try_from(t2)
                    .ok()
                    .filter(|&t2| t2 < s.columns[c].tiles.len())
                {
                    Some(t2) => {
                        s.columns[c].tiles.swap(t, t2);
                        true
                    }
                    None => false,
                }
            }
            _ => {
                let order: Vec<(usize, usize)> = s
                    .columns
                    .iter()
                    .enumerate()
                    .flat_map(|(c, col)| (0..col.tiles.len()).map(move |t| (c, t)))
                    .collect();
                let k = order.iter().position(|&p| p == (c, t)).unwrap_or(0);
                let n = order.len();
                let cols = match s.mode {
                    TileMode::Row => n,
                    TileMode::Column => 1,
                    _ => (n as f64).sqrt().ceil() as usize,
                }
                .max(1);
                let step = i64::from(dir[0]) + i64::from(dir[1]) * cols as i64;
                match usize::try_from(k as i64 + step).ok().filter(|&k2| k2 < n) {
                    Some(k2) => {
                        let (a, b) = (order[k], order[k2]);
                        let ta = s.columns[a.0].tiles[a.1].clone();
                        let tb = std::mem::replace(&mut s.columns[b.0].tiles[b.1], ta);
                        s.columns[a.0].tiles[a.1] = tb;
                        true
                    }
                    None => false,
                }
            }
        };
        if !moved {
            return;
        }
        self.arrange_ws(ws);
        self.tile_focus(row);
        self.follow_strip(ws);
        self.save_arrangement(ws);
    }

    /// A placement's whole flags from the saved scene (the Program, at load and when it places
    /// one): floating, minimised, maximised, fullscreen and windowed fullscreen are applied, and
    /// the Stage may save its changes to them from now on. Nothing is saved.
    pub fn capture_policy(&self, row: Row) -> (Option<Pid>, bool) {
        (
            self.saved.pid(row),
            self.shell.tiling.bits(row) & PlacementFlags::CAPTURE_OK != 0,
        )
    }

    pub fn save_capture_policy(&mut self, row: Row, allowed: bool) {
        let flags =
            PlacementFlags(self.shell.tiling.bits(row)).with(PlacementFlags::CAPTURE_OK, allowed);
        self.user_flags(row, flags.0);
    }

    pub fn set_item_flags(&mut self, item: lince_wire::ItemId, flags: PlacementFlags) {
        match self.item_row(item) {
            Some(row) => self.apply_scene_flags(row, flags.0, true),
            None => self.counters.requests_ignored += 1,
        }
    }

    /// A program window's whole flags from the saved scene, as [`Stage::set_item_flags`].
    pub fn set_window_flags(&mut self, window: lince_wire::WindowId, flags: PlacementFlags) {
        match self.window_row(window) {
            Some(row) => self.apply_scene_flags(row, flags.0, true),
            None => self.counters.requests_ignored += 1,
        }
    }

    /// Whether a program window is in windowed fullscreen (it fills its own tile or box; the
    /// program is told it is fullscreen — the glue's part).
    pub fn windowed_fullscreen(&self, window: lince_wire::WindowId) -> bool {
        self.window_row(window)
            .is_some_and(|r| self.shell.tiling.bits(r) & PlacementFlags::WINDOWED_FULLSCREEN != 0)
    }

    /// `row`'s flags become `bits` (`known`: the scene's whole word), and what they show follows:
    /// floating and minimised leave the strip (minimised hidden too), fullscreen fills the output and
    /// maximised the work rectangle (in scrolling columns its column takes the whole width
    /// instead), each giving back what the row had when it stops.
    pub(crate) fn apply_scene_flags(&mut self, row: Row, bits: u32, known: bool) {
        let old = self.shell.tiling.bits(row);
        let entry = self.shell.tiling.flags.entry(row).or_default();
        entry.bits = bits;
        entry.known |= known;
        let changed = old ^ bits;
        if changed & PlacementFlags::CAPTURE_OK != 0 {
            match self.shell.placements.content[row as usize] {
                ContentRef::Native(item) => self.refresh_family_capture(item),
                ContentRef::Window(id) => {
                    self.set_capture_allowed(row, bits & PlacementFlags::CAPTURE_OK != 0);
                    self.refresh_window_views(id);
                }
                _ => self.set_capture_allowed(row, bits & PlacementFlags::CAPTURE_OK != 0),
            }
        }
        let ws = self.shell.placements.workspace[row as usize];
        if changed & PlacementFlags::WORLD_PINNED != 0 && self.shell.area_bodies.is_body(row) {
            self.area_body_leave(row);
            self.shell.area_bodies.touch(ws);
        }
        if changed & PlacementFlags::MINIMISED != 0 {
            if bits & PlacementFlags::MINIMISED != 0 {
                let before = self.seat.before;
                self.focus_away(row, before);
                self.set_hidden(row, true);
            } else if !self.held_hidden(row) {
                self.set_hidden(row, false);
            }
        }
        if changed & PlacementFlags::FLOATING != 0 && bits & PlacementFlags::FLOATING != 0 {
            self.restack(row);
        }
        if changed & PlacementFlags::SCRATCH != 0 {
            self.scratch_changed(row, bits & PlacementFlags::SCRATCH != 0);
        }
        if changed & PlacementFlags::CAMERA_BOUND != 0 {
            self.camera_bound_changed(row, bits & PlacementFlags::CAMERA_BOUND != 0);
        }
        let tiled_columns = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .is_some_and(|s| s.mode == TileMode::Columns)
            && self.tiled_member(row);
        let want = if bits & PlacementFlags::FULLSCREEN != 0 {
            Some(lince_wire::screen::CoverRect::Output)
        } else if bits & PlacementFlags::MAXIMISED != 0 && !tiled_columns {
            Some(lince_wire::screen::CoverRect::Usable)
        } else {
            None
        };
        let now = self.shell.tiling.flag_fills.get(&row).map(|f| f.rect);
        if want != now {
            match want {
                Some(rect) => self.flag_fill(row, rect),
                None => self.flag_unfill(row),
            }
        }
        self.shell.tiling.touch(ws);
        if let Some(s) = self.shell.tiling.strips.get_mut(&ws) {
            s.dirty = true;
        }
        self.window_states_changed(row);
    }

    /// `row` fills `rect` because of its flags; what it had is kept for its return.
    fn flag_fill(&mut self, row: Row, rect: lince_wire::screen::CoverRect) {
        let ws = self.shell.placements.workspace[row as usize];
        let pin = self.row_pin(row);
        let authored = if self.tiled_member(row) || self.is_screen_workspace(ws) {
            None
        } else {
            let p = self.shell.placements.resolved[row as usize];
            Some(Authored {
                pos: p.pos,
                half: self.shell.placements.half_ext[row as usize],
                scale: p.scale,
                rot: p.rot,
            })
        };
        let kept = self
            .shell
            .tiling
            .flag_fills
            .get(&row)
            .map(|f| (f.authored, f.pin));
        let (authored, pin) = kept.unwrap_or((authored, pin));
        self.shell.tiling.flag_fills.insert(
            row,
            FlagFill {
                rect,
                authored,
                pin,
            },
        );
        self.fill_row(row, Some(rect));
        self.restack(row);
    }

    /// `row` stops filling because of its flags: a tiled member goes back to its slot, an element
    /// pinned to the screen to its pin and size, an element of the canvas to its own place and
    /// size.
    fn flag_unfill(&mut self, row: Row) {
        let Some(f) = self.shell.tiling.flag_fills.remove(&row) else {
            return;
        };
        self.fill_row(row, None);
        match (f.pin, f.authored) {
            (Some(pin), _) => {
                self.pin_row(row, Some(pin));
            }
            (None, Some(a)) => {
                self.pin_row(row, None);
                let pl = &mut self.shell.placements;
                pl.resolved[row as usize].scale = a.scale;
                pl.resolved[row as usize].rot = a.rot;
                pl.resolved[row as usize].pos[2] = a.pos[2];
                pl.refresh_bounds(row);
                self.resize_row(
                    row,
                    [2.0 * a.half[0], 2.0 * a.half[1]],
                    [a.pos[0], a.pos[1]],
                );
            }
            (None, None) => {
                self.pin_row(row, None);
            }
        }
    }

    /// `TOGGLE_FLOATING`, `TOGGLE_MAXIMISED`, `TOGGLE_FULLSCREEN`, `TOGGLE_WINDOWED_FULLSCREEN`,
    /// `MINIMISE` and `TOGGLE_SCRATCH` for the element or window with the keyboard (else the one
    /// selected): one saved action when its flags are the scene's.
    fn item_state_command(&mut self, cmd: u32) {
        let row = match self.seat.router.focus() {
            Target::Native(item) => self.item_row(item),
            Target::Program(window) => self.window_row(window),
            Target::None => None,
        }
        .or_else(|| match self.seat.selection.rows() {
            [one] => Some(*one),
            _ => None,
        });
        let Some(row) = row.filter(|&r| {
            self.shell
                .placements
                .flags
                .get(r as usize)
                .is_some_and(|f| f & pl_flags::REMOVED == 0)
        }) else {
            return;
        };
        let old = self.shell.tiling.bits(row);
        let new = match cmd {
            command::TOGGLE_FLOATING => old ^ PlacementFlags::FLOATING,
            command::TOGGLE_MAXIMISED => old ^ PlacementFlags::MAXIMISED,
            command::TOGGLE_FULLSCREEN => old ^ PlacementFlags::FULLSCREEN,
            command::TOGGLE_WINDOWED_FULLSCREEN => old ^ PlacementFlags::WINDOWED_FULLSCREEN,
            command::TOGGLE_SCRATCH => old ^ PlacementFlags::SCRATCH,
            _ => old | PlacementFlags::MINIMISED,
        };
        self.user_flags(row, new);
    }

    /// The user changed `row`'s flags to `new`: applied, and one saved action when its flags are
    /// the scene's.
    pub(crate) fn user_flags(&mut self, row: Row, new: u32) {
        if new == self.shell.tiling.bits(row) {
            return;
        }
        self.apply_scene_flags(row, new, false);
        if self.shell.tiling.flags.get(&row).is_some_and(|f| f.known)
            && let Some(pid) = self.saved.pid(row)
        {
            self.save_action(vec![SceneOp::SetPlacement {
                pid,
                value: PlacementValue::Flags(PlacementFlags(new)),
            }]);
        }
    }

    /// The scene's form of `ws`'s arrangement: members by persistent id (a tile with none saved,
    /// and a column with no such tile, are left out).
    pub(crate) fn arrangement_of(&self, ws: u8) -> Option<Arrangement> {
        let s = self.shell.tiling.strips.get(&ws)?;
        let columns = s
            .columns
            .iter()
            .filter_map(|col| {
                let tiles: Vec<lince_scene::Tile> = col
                    .tiles
                    .iter()
                    .filter_map(|t| {
                        let active = t.members.get(t.active).copied();
                        let members: Vec<Pid> = t
                            .members
                            .iter()
                            .filter_map(|&r| self.saved.pid(r))
                            .collect();
                        let active = active
                            .and_then(|r| self.saved.pid(r))
                            .and_then(|p| members.iter().position(|&m| m == p))
                            .unwrap_or(0);
                        (!members.is_empty()).then(|| lince_scene::Tile {
                            members,
                            active: u16::try_from(active).unwrap_or(0),
                            height: t.height,
                        })
                    })
                    .collect();
                (!tiles.is_empty()).then_some(lince_scene::TileColumn {
                    width: col.width,
                    tiles,
                })
            })
            .collect();
        Some(Arrangement {
            mode: s.mode,
            gap: s.gap,
            columns,
            strip_x: s.strip_x,
            zoom: s.zoom,
            focus: s.focus.and_then(|r| self.saved.pid(r)),
            saved_camera: s
                .saved_camera
                .map(|(c, zoom, rot)| lince_scene::FlatCamera {
                    centre: WorldPos::from_units([c[0], c[1], 0.0]),
                    zoom,
                    rot,
                }),
            width_presets: s.presets.clone(),
        })
    }

    /// One user action on `ws`'s arrangement, saved when the workspace is.
    pub(crate) fn save_arrangement(&mut self, ws: u8) {
        let (Some(pid), Some(a)) = (self.saved.ws_pid(ws), self.arrangement_of(ws)) else {
            return;
        };
        self.save_action(vec![SceneOp::SetWorkspace {
            pid,
            value: WorkspaceValue::Arrangement(Box::new(a)),
        }]);
    }
}

/// The direction of a directional command: (x, y), y down.
fn direction(cmd: u32) -> [i32; 2] {
    match cmd {
        command::FOCUS_LEFT | command::MOVE_LEFT => [-1, 0],
        command::FOCUS_RIGHT | command::MOVE_RIGHT => [1, 0],
        command::FOCUS_UP | command::MOVE_UP => [0, -1],
        _ => [0, 1],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_follow_the_products_rule_and_fill_the_usable_width() {
        let w = |s| column_width(s, 1920.0, 8.0);
        assert!((w(WidthSpec::Third) - 629.333).abs() < 0.01);
        assert!((w(WidthSpec::Half) - 948.0).abs() < 0.01);
        assert!((w(WidthSpec::Full) - 1904.0).abs() < 0.01);
        assert_eq!(w(WidthSpec::Px(500.0)), 500.0);
        let cols: Vec<Col> = (0..3)
            .map(|k| Col {
                width: WidthSpec::Third,
                tiles: vec![TileRec::one(k)],
            })
            .collect();
        let (slots, extent) = arrange(TileMode::Columns, &cols, 8.0, [1920.0, 1048.0], &[]);
        assert!((extent - 1920.0).abs() < 0.01);
        assert_eq!(slots[0].1[0], 8.0);
        assert!((slots[2].1[0] + slots[2].1[2] + 8.0 - 1920.0).abs() < 0.01);
        assert_eq!(
            slots[0].1[3],
            1048.0 - 16.0,
            "a tile takes the height less the gaps"
        );
        let mut cols = cols;
        cols[1].width = WidthSpec::Half;
        let (_, extent) = arrange(TileMode::Columns, &cols, 8.0, [1920.0, 1048.0], &[]);
        assert!((extent - 2238.67).abs() < 0.01, "{extent}");
        assert_eq!(
            clamp_gap(1000.0, [400.0, 300.0]),
            75.0,
            "at most a quarter of the smaller side"
        );
    }

    #[test]
    fn tiles_share_a_column_by_weight_and_pixels() {
        let h = tile_heights(
            &[
                HeightSpec::Auto(1.0),
                HeightSpec::Px(200.0),
                HeightSpec::Auto(3.0),
            ],
            1000.0,
            10.0,
        );
        assert_eq!(h, vec![190.0, 200.0, 570.0]);
    }

    #[test]
    fn a_row_a_column_and_a_grid_force_equal_slots_and_never_scroll() {
        let cols: Vec<Col> = (0..5)
            .map(|k| Col {
                width: WidthSpec::Px(900.0),
                tiles: vec![TileRec::one(k)],
            })
            .collect();
        let (row, e) = arrange(TileMode::Row, &cols, 0.0, [1000.0, 500.0], &[]);
        assert_eq!((row[4].1, e), ([800.0, 0.0, 200.0, 500.0], 1000.0));
        let (col, _) = arrange(TileMode::Column, &cols, 0.0, [1000.0, 500.0], &[]);
        assert_eq!(col[1].1, [0.0, 100.0, 1000.0, 100.0]);
        let (grid, _) = arrange(TileMode::Grid, &cols, 0.0, [900.0, 600.0], &[]);
        assert_eq!(grid[4].1, [300.0, 300.0, 300.0, 300.0]);
    }

    #[test]
    fn the_strip_scrolls_least_to_show_a_column_whole() {
        assert_eq!(
            scroll_to(0.0, 100.0, 600.0, 1000.0, 3000.0, 8.0),
            0.0,
            "already in view"
        );
        assert_eq!(
            scroll_to(0.0, 900.0, 1400.0, 1000.0, 3000.0, 8.0),
            408.0,
            "its right edge and gap come in"
        );
        assert_eq!(
            scroll_to(1500.0, 900.0, 1400.0, 1000.0, 3000.0, 8.0),
            892.0,
            "its left edge and gap come in"
        );
        assert_eq!(
            scroll_to(0.0, 2600.0, 3100.0, 1000.0, 3000.0, 8.0),
            2000.0,
            "never past the strip's end"
        );
    }

    #[test]
    fn width_presets_step_round_the_list() {
        let p = [WidthSpec::Third, WidthSpec::Half, WidthSpec::TwoThirds];
        let w = 1200.0;
        assert_eq!(
            next_width(&p, column_width(WidthSpec::Third, w, 0.0), w, 0.0, 1),
            Some(WidthSpec::Half)
        );
        assert_eq!(
            next_width(&p, column_width(WidthSpec::TwoThirds, w, 0.0), w, 0.0, 1),
            Some(WidthSpec::Third),
            "round to the narrowest"
        );
        assert_eq!(
            next_width(&p, 700.0, w, 0.0, -1),
            Some(WidthSpec::Half),
            "from a dragged width, the next narrower"
        );
        assert_eq!(next_width(&[], 10.0, w, 0.0, 1), None);
    }

    #[test]
    fn a_member_taken_out_leaves_no_empty_tile_or_column() {
        let mut s = Strip {
            columns: vec![
                new_column(1),
                Col {
                    width: WidthSpec::Half,
                    tiles: vec![TileRec {
                        members: vec![2, 3],
                        active: 1,
                        height: HeightSpec::Auto(1.0),
                        group: 0,
                    }],
                },
            ],
            focus: Some(3),
            ..Strip::default()
        };
        assert!(s.take(3));
        assert_eq!(
            (
                s.columns[1].tiles[0].members.clone(),
                s.columns[1].tiles[0].active,
                s.focus
            ),
            (vec![2], 0, None)
        );
        let mut tabs = Strip {
            columns: vec![Col {
                width: WidthSpec::Half,
                tiles: vec![TileRec {
                    members: vec![4, 5, 6],
                    active: 2,
                    height: HeightSpec::Auto(1.0),
                    group: 0,
                }],
            }],
            ..Strip::default()
        };
        assert!(tabs.take(4));
        assert_eq!(
            (
                tabs.columns[0].tiles[0].members.clone(),
                tabs.columns[0].tiles[0].active
            ),
            (vec![5, 6], 1)
        );
        assert_eq!(tabs.shown(), vec![6]);
        assert!(s.take(1));
        assert_eq!(s.columns.len(), 1);
        assert_eq!(s.shown(), vec![2]);
        assert!(!s.take(9));
    }
}
