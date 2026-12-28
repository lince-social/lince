use crate::host::Host;
use crate::shell::placements::{Authority, ContentRef, Row, pl_flags};
use crate::shell::tabs::TabStripRec;
use crate::stage::Stage;
use lince_scene::{
    Arrangement, HeightSpec, Pid, PlacementFlags, SceneOp, TileMode, WidthSpec, WorkspaceValue,
    WorldPos,
};
use lince_wire::screen::{CoverRect, ScreenPin, command};
use std::collections::{HashMap, HashSet};

mod steps;
#[cfg(all(target_os = "linux", test))]
mod transitions;

const SLOT_LIMIT: f32 = 65_536.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    #[default]
    Fill,
    Natural,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TileRec {
    pub members: Vec<Row>,
    pub active: usize,
    pub height: HeightSpec,
    pub group: u32,
}

impl TileRec {
    pub fn one(row: Row) -> TileRec {
        TileRec {
            members: vec![row],
            active: 0,
            height: HeightSpec::Auto(1.0),
            group: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Col {
    pub width: WidthSpec,
    pub tiles: Vec<TileRec>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Authored {
    pub pos: [f64; 3],
    pub half: [f32; 3],
    pub scale: f32,
    pub rot: [f32; 4],
    pub pin: Option<ScreenPin>,
}

#[derive(Clone, Debug)]
pub(crate) struct Strip {
    pub mode: TileMode,
    pub last_tiled: TileMode,
    pub gap: f32,
    pub columns: Vec<Col>,
    pub zoom: f32,
    pub presets: Vec<WidthSpec>,
    pub saved_camera: Option<([f64; 2], f64, f32)>,
    pub strip_x: f64,
    pub focus: Option<Row>,
    pub origin: Option<[f64; 2]>,
    pub authored: HashMap<Row, Authored>,
    pub dirty: bool,
    pub arranged_for: Option<(usize, [f32; 4])>,
    pub extent: f32,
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

    fn members(&self) -> impl Iterator<Item = Row> + '_ {
        self.columns
            .iter()
            .flat_map(|c| c.tiles.iter().flat_map(|t| t.members.iter().copied()))
    }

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

#[derive(Debug, Default)]
pub(crate) struct Tiling {
    pub strips: HashMap<u8, Strip>,
    pub fits: HashMap<Row, Fit>,
    pub flags: HashMap<Row, RowFlags>,
    pub tab_hidden: HashSet<Row>,
    pub next_group: u32,
    pub tab_strips: HashMap<u32, TabStripRec>,
    pub strip_rows: HashSet<Row>,
    pub groups_told: HashMap<u32, (u8, Vec<Row>, usize)>,
    pub resize_step: Option<f32>,
    pub gap: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RowFlags {
    pub bits: u32,
    pub known: bool,
}

impl Tiling {
    pub fn forget_row(&mut self, row: Row) {
        self.fits.remove(&row);
        self.flags.remove(&row);
        for s in self.strips.values_mut() {
            s.authored.remove(&row);
            if s.take(row) {
                s.slots.remove(&row);
                s.dirty = true;
            }
        }
        self.tab_hidden.remove(&row);
        if self.strip_rows.remove(&row) {
            self.tab_strips.retain(|_, t| t.row != row);
        }
    }

    pub(crate) fn bits(&self, row: Row) -> u32 {
        self.flags.get(&row).map_or(0, |f| f.bits)
    }

    fn expanded_by<'a>(&'a self, col: &'a Col) -> impl Iterator<Item = Row> + 'a {
        col.tiles
            .iter()
            .flat_map(|t| t.members.iter().copied())
            .filter(|&r| self.bits(r) & PlacementFlags::MAXIMISED != 0)
    }

    pub fn touch(&mut self, ws: u8) {
        if let Some(s) = self.strips.get_mut(&ws).filter(|s| s.tiled()) {
            s.dirty = true;
        }
    }
}

pub(crate) fn clamp_gap(gap: f32, usable: [f32; 2]) -> f32 {
    gap.clamp(0.0, (usable[0].min(usable[1]) * 0.25).max(0.0))
}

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

pub(crate) fn tile_heights(tiles: &[HeightSpec], h: f32, g: f32) -> Vec<f32> {
    if tiles.len() == 1 {
        return vec![(h - 2.0 * g).max(1.0)];
    }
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

const NEW_COLUMN: WidthSpec = WidthSpec::Half;

fn new_column(row: Row) -> Col {
    Col {
        width: NEW_COLUMN,
        tiles: vec![TileRec::one(row)],
    }
}

impl<H: Host> Stage<H> {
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
            || self.backing_owner(row).is_some()
        {
            return false;
        }
        match pl.content[i] {
            ContentRef::Window(_) => true,
            ContentRef::Native(item) => !self.cards.is_card(item) && !self.is_graph_card(row),
            ContentRef::None => false,
        }
    }

    pub(crate) fn workspace_tiled(&self, ws: u8) -> bool {
        self.shell.tiling.strips.get(&ws).is_some_and(Strip::tiled)
    }

    pub(crate) fn layout_mode(&self, row: Row) -> TileMode {
        if row as usize >= self.shell.placements.workspace.len() {
            return TileMode::Off;
        }
        self.shell
            .tiling
            .strips
            .get(&self.row_workspace(row))
            .filter(|s| s.tiled() && s.contains(row))
            .map_or(TileMode::Off, |s| s.mode)
    }

    pub(crate) fn tiled_member(&self, row: Row) -> bool {
        self.layout_mode(row) != TileMode::Off
    }

    fn authored(&self, row: Row) -> Option<&Authored> {
        self.shell
            .tiling
            .strips
            .get(&self.row_workspace(row))?
            .authored
            .get(&row)
    }

    fn canvas_geometry(&self, row: Row) -> Authored {
        if let Some(a) = self.authored(row) {
            return *a;
        }
        let pl = &self.shell.placements;
        let p = pl.resolved[row as usize];
        let ([x, y], [w, h]) = self.wanted_box(row);
        Authored {
            pos: [x, y, p.pos[2]],
            half: [w * 0.5, h * 0.5, pl.half_ext[row as usize][2]],
            scale: p.scale,
            rot: p.rot,
            pin: self.row_pin(row),
        }
    }

    pub(crate) fn backing_pair(&self, row: Row) -> Option<(Row, Row)> {
        let groups = &self.shell.groups;
        let &[a, b] = groups.members(groups.of(row)?) else {
            return None;
        };
        let drawn = |r: Row| {
            let pl = &self.shell.placements;
            let ContentRef::Native(item) = pl.content[r as usize] else {
                return None;
            };
            let flags = pl.flags[r as usize];
            (flags & pl_flags::REMOVED == 0).then(|| {
                flags & pl_flags::DRAWN_AREA != 0 || self.cards.drawn_area_of(item).is_some()
            })
        };
        let pair = match (drawn(a)?, drawn(b)?) {
            (true, false) => (a, b),
            (false, true) => (b, a),
            _ => return None,
        };
        if self.row_workspace(a) != self.row_workspace(b) {
            return None;
        }
        let (x, y) = (self.canvas_geometry(a), self.canvas_geometry(b));
        (x.pin.is_none()
            && y.pin.is_none()
            && x.rot == y.rot
            && (x.scale - y.scale).abs() < 1e-5
            && (x.pos[2] - y.pos[2]).abs() < 0.001
            && (0..2).all(|k| (x.pos[k] - y.pos[k]).abs() < 1.0)
            && (0..2).all(|k| (x.half[k] - y.half[k]).abs() < 0.001))
            .then_some(pair)
    }

    pub(crate) fn backing_owner(&self, row: Row) -> Option<Row> {
        let (area, owner) = self.backing_pair(row)?;
        (row == area).then_some(owner)
    }

    pub fn window_placement(
        &self,
        window: lince_wire::WindowId,
    ) -> Option<(u8, [f64; 2], [f32; 2])> {
        let row = self.window_row(window)?;
        let (pos, size) = match self.authored(row) {
            Some(a) => ([a.pos[0], a.pos[1]], [a.half[0] * 2.0, a.half[1] * 2.0]),
            None => self.wanted_box(row),
        };
        Some((self.row_workspace(row), pos, size))
    }

    pub(crate) fn canvas_position(&self, row: Row) -> [f64; 3] {
        self.authored(row)
            .map_or(self.shell.placements.resolved[row as usize].pos, |a| a.pos)
    }

    pub(crate) fn workspace_covers(&self, ws: u8) -> Vec<Row> {
        self.shell
            .tiling
            .strips
            .get(&ws)
            .into_iter()
            .flat_map(|s| s.authored.keys().copied())
            .filter(|&row| self.row_fill(row).is_some() && !self.shell.placements.hidden(row))
            .collect()
    }

    pub(crate) fn set_tile_authored(
        &mut self,
        row: Row,
        pos: Option<[f64; 3]>,
        natural: Option<[f32; 2]>,
    ) -> bool {
        let ws = self.row_workspace(row);
        let Some(a) = self
            .shell
            .tiling
            .strips
            .get_mut(&ws)
            .and_then(|s| s.authored.get_mut(&row))
        else {
            return false;
        };
        if let Some(p) = pos {
            a.pos = p;
        }
        if let Some(n) = natural {
            a.half = [n[0] * 0.5, n[1] * 0.5, a.half[2]];
        }
        self.arrange_ws(ws);
        true
    }

    pub fn set_tile_fit(&mut self, item: lince_wire::ItemId, fit: Fit) {
        let Some(row) = self.item_row(item) else {
            self.counters.requests_ignored += 1;
            return;
        };
        self.shell.tiling.fits.insert(row, fit);
        let ws = self.row_workspace(row);
        if let Some(s) = self.shell.tiling.strips.get_mut(&ws) {
            s.dirty = true;
        }
    }

    pub fn set_arrangement(&mut self, ws: u8, a: &Arrangement) {
        if (ws as usize) >= self.shell.workspaces.len() || self.is_screen_workspace(ws) {
            self.counters.requests_ignored += 1;
            return;
        }
        let local_row = |pid| {
            self.saved
                .row_of(pid)
                .filter(|&r| self.row_workspace(r) == ws)
        };
        let mut columns = Vec::with_capacity(a.columns.len());
        for col in &a.columns {
            let tiles: Vec<TileRec> = col
                .tiles
                .iter()
                .filter_map(|t| {
                    let members: Vec<Row> =
                        t.members.iter().filter_map(|&p| local_row(p)).collect();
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
        let focus = a.focus.and_then(local_row);
        let was = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .map(|s| s.mode)
            .unwrap_or(TileMode::Off);
        if was != TileMode::Off && a.mode == TileMode::Off {
            self.tiling_off(ws, false);
        }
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
                s.saved_camera = saved_camera.filter(|_| a.mode != TileMode::Off);
                s.strip_x = a.strip_x.max(0.0);
                s.focus = focus;
            }
            let old: Vec<Row> = s.members().collect();
            s.columns = columns;
            s.dirty = true;
            let keep: Vec<Row> = s.members().collect();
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
            (_, TileMode::Off) => {}
            (TileMode::Off, mode) => self.tiling_on(ws, mode),
            _ => self.arrange_ws(ws),
        }
    }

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
        let Some(ws) = self.active_workspace() else {
            return true;
        };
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
            (_, TileMode::Off) => self.tiling_off(ws, true),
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
        let focus = self
            .focus_row()
            .map(|r| self.backing_owner(r).unwrap_or(r))
            .filter(|&r| self.row_workspace(r) == ws && self.tile_eligible(r));
        let gap = self.shell.tiling.gap;
        let s = self.shell.tiling.strips.entry(ws).or_default();
        s.mode = mode;
        s.last_tiled = mode;
        s.gap = gap.unwrap_or(s.gap);
        if let Some(c) = camera {
            s.saved_camera.get_or_insert((c.centre, c.zoom, c.rot));
        }
        s.origin = None;
        s.arranged_for = None;
        s.dirty = true;
        s.focus = focus.or(s.focus);
        self.reconcile(ws);
        self.arrange_ws(ws);
        self.follow_strip(ws);
    }

    fn tiling_off(&mut self, ws: u8, save: bool) {
        let Some(s) = self.shell.tiling.strips.get_mut(&ws) else {
            return;
        };
        s.mode = TileMode::Off;
        s.slots.clear();
        s.arranged_for = None;
        let camera = s.saved_camera.take();
        let members = s.members().collect::<Vec<_>>();
        self.shell.sizing.release(ws);
        self.release_window_trees(ws);
        for row in members {
            let old = self.shell.tiling.bits(row);
            let flags = old & !PlacementFlags::MAXIMISED;
            if flags == old {
                self.present_layout(ws, row, TileMode::Off);
            } else if save {
                self.user_flags(row, flags);
            } else {
                self.apply_scene_flags(row, flags, false);
            }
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
        let size = [2.0 * a.half[0], 2.0 * a.half[1]];
        if matches!(pl.content[row as usize], ContentRef::Window(_))
            || self.wanted_size(row) != size
        {
            self.resize_row(row, size, [a.pos[0], a.pos[1]]);
        } else {
            self.move_row(row, a.pos[0], a.pos[1]);
        }
        self.shell.placements.half_ext[row as usize][2] = a.half[2];
        if a.pin.is_some() {
            self.pin_row(row, a.pin);
        }
        self.tile_owner_moved(row);
        self.window_states_changed(row);
    }

    fn untile_row(&mut self, ws: u8, row: Row, restore: bool) {
        if let Some(s) = self.shell.tiling.strips.get_mut(&ws) {
            s.take(row);
            s.slots.remove(&row);
        }
        if restore {
            self.present_layout(ws, row, TileMode::Off);
            self.tab_show(row);
        } else {
            self.shell.tiling.tab_hidden.remove(&row);
            if let Some(s) = self.shell.tiling.strips.get_mut(&ws) {
                s.authored.remove(&row);
            }
        }
    }

    pub(crate) fn leave_tiles(&mut self, row: Row) {
        let placed = self.shell.placements.workspace[row as usize];
        let ws = self.row_workspace(row);
        if self
            .shell
            .tiling
            .strips
            .get(&ws)
            .is_some_and(|s| s.contains(row))
        {
            self.untile_row(ws, row, ws == placed);
            self.shell.tiling.touch(ws);
        }
    }

    pub(crate) fn transfer_layout(&mut self, row: Row, to: u8) {
        let from = self.row_workspace(row);
        if self.tiled_member(row) {
            self.user_flags(
                row,
                self.shell.tiling.bits(row) & !PlacementFlags::MAXIMISED,
            );
        }
        if self.row_fill(row).is_some()
            && let Some(a) = self
                .shell
                .tiling
                .strips
                .get_mut(&from)
                .and_then(|s| s.authored.remove(&row))
        {
            self.shell
                .tiling
                .strips
                .entry(to)
                .or_default()
                .authored
                .insert(row, a);
            self.shell.tiling.touch(to);
        }
        self.leave_tiles(row);
        self.tab_show(row);
    }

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

    pub(crate) fn tiling_look(&mut self, ws: u8) {
        if !self.workspace_tiled(ws) {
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

    fn reconcile(&mut self, ws: u8) {
        let Some(s) = self.shell.tiling.strips.get_mut(&ws) else {
            return;
        };
        s.dirty = false;
        let members: Vec<Row> = s.members().collect();
        let pl = &self.shell.placements;
        let gone: Vec<(Row, bool)> = members
            .into_iter()
            .filter(|&r| !self.tile_eligible(r) || self.row_workspace(r) != ws)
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
            .chain(s.authored.iter().filter_map(|(&row, a)| {
                (a.pin.is_none() && self.row_fill(row).is_some() && self.row_workspace(row) == ws)
                    .then_some(row)
            }))
            .filter(|&r| !s.contains(r) && self.tile_eligible(r))
            .collect();
        if fresh.is_empty() {
            return;
        }
        if s.columns.is_empty() {
            fresh.sort_by(|&a, &b| {
                let (pa, pb) = (self.canvas_position(a), self.canvas_position(b));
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
        let mode = s.mode;
        let full: Vec<usize> = if mode == TileMode::Columns {
            s.columns
                .iter()
                .enumerate()
                .filter(|(_, c)| self.shell.tiling.expanded_by(c).next().is_some())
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
            self.present_layout(ws, row, mode);
            if !matches!(
                self.shell.placements.content[row as usize],
                ContentRef::Window(_)
            ) || self.row_fill(row).is_some()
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
            if self.row_fill(row).is_some() {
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

    fn present_layout(&mut self, ws: u8, row: Row, mode: TileMode) {
        let bits = self.shell.tiling.bits(row);
        let cover = if bits & PlacementFlags::FULLSCREEN != 0 {
            Some(CoverRect::Output)
        } else if bits & PlacementFlags::MAXIMISED != 0 && mode != TileMode::Columns {
            Some(CoverRect::Usable)
        } else {
            None
        };
        let restore = mode == TileMode::Off && cover.is_none();
        if self.authored(row).is_none() {
            if restore {
                return;
            }
            let a = self.canvas_geometry(row);
            self.shell
                .tiling
                .strips
                .entry(ws)
                .or_default()
                .authored
                .insert(row, a);
        }
        if self.row_fill(row) != cover {
            if cover.is_some() {
                self.tile_upright(row);
                self.fill_row(row, cover);
            } else if self.shell.tiling.strips[&ws].authored[&row].pin.is_some() {
                self.fill_row(row, None);
            } else {
                self.pin_row(row, None);
            }
        }
        if restore {
            self.restore_authored(ws, row);
        }
    }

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

    pub(crate) fn tile_owner_moved(&mut self, row: Row) {
        if let ContentRef::Native(item) = self.shell.placements.content[row as usize]
            && self.is_owner(item)
        {
            self.owner_moved(item);
        }
    }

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

    pub(crate) fn follow_strip(&mut self, ws: u8) {
        let focus = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .and_then(|s| s.focus)
            .filter(|&r| self.tile_focus(r) && self.row_fill(r).is_none());
        let zoom = self
            .shell
            .tiling
            .strips
            .get(&ws)
            .map_or(1.0, |s| f64::from(s.zoom));
        for v in self.canvases_of(ws) {
            if let Some(c) = self.strip_centre(ws, v) {
                let view = &mut self.shell.views[v as usize];
                view.camera.rot = 0.0;
                let centre = if focus.is_some() {
                    view.camera.centre
                } else {
                    if let Some(s) = self.seat.slides.get_mut(v as usize) {
                        *s = None;
                    }
                    c
                };
                self.set_camera(v, centre, zoom);
            }
        }
        if let Some(row) = focus {
            self.follow_row(row);
        }
    }

    pub(crate) fn tile_follow_target(&self, v: u32, row: Row) -> Option<[f64; 2]> {
        if !self.tiled_member(row) {
            return None;
        }
        let ws = self.shell.views.get(v as usize)?.workspace;
        self.strip_centre(ws, v)
    }

    pub(crate) fn tile_focus(&mut self, row: Row) -> bool {
        if !self.tiled_member(row) {
            return false;
        }
        let ws = self.row_workspace(row);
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

    pub(crate) fn tiles_disturbed(&mut self, rows: &[Row]) {
        let mut spaces: Vec<u8> = Vec::new();
        for &r in rows {
            let ws = self.row_workspace(r);
            if self.tiled_member(r) && !spaces.contains(&ws) {
                spaces.push(ws);
            }
        }
        for ws in spaces {
            self.arrange_ws(ws);
        }
    }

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
        if self.shell.tiling.expanded_by(col).next().is_some() {
            return;
        }
        let g = clamp_gap(s.gap, [rect[2], rect[3]]);
        let now = column_width(col.width, rect[2], g);
        let Some(next) = next_width(&s.presets, now, rect[2], g, step) else {
            return;
        };
        let s = self.shell.tiling.strips.get_mut(&ws).expect("strip");
        s.columns[c].width = next;
        self.arrange_ws(ws);
        self.follow_strip(ws);
        self.save_arrangement(ws);
    }

    fn toggle_tiled_view(&mut self, ws: u8) {
        let Some(s) = self.shell.tiling.strips.get_mut(&ws).filter(|s| s.tiled()) else {
            return;
        };
        let zoom = if s.zoom < 0.75 { 1.0 } else { 0.5 };
        self.set_tiled_zoom(ws, zoom);
    }

    pub(crate) fn set_tiled_zoom(&mut self, ws: u8, zoom: f32) {
        let Some(s) = self.shell.tiling.strips.get_mut(&ws).filter(|s| s.tiled()) else {
            return;
        };
        if s.zoom == zoom {
            return;
        }
        s.zoom = zoom;
        self.arrange_ws(ws);
        self.follow_strip(ws);
        self.save_arrangement(ws);
    }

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

    fn focus_direction(&mut self, ws: u8, dir: [i32; 2]) {
        self.tiling_look(ws);
        if let Some(row) = self.nearest_in_direction(ws, dir) {
            self.focus_by_key(row);
        }
    }

    fn nearest_in_direction(&self, ws: u8, dir: [i32; 2]) -> Option<Row> {
        let strip = self.shell.tiling.strips.get(&ws).filter(|s| s.tiled());
        let eligible = |row| {
            !self.shell.placements.hidden(row)
                && self.switch_entry(row).is_some_and(|e| e.workspace == ws)
        };
        let from = self
            .focus_row()
            .filter(|&r| self.row_workspace(r) == ws)
            .or_else(|| strip.and_then(|s| s.focus));
        let centre = |row| match strip {
            Some(s) => {
                let ([x, y, w, h], _) = *s.slots.get(&row)?;
                Some([f64::from(x + w * 0.5), f64::from(y + h * 0.5)])
            }
            None => {
                let [x, y, _] = self.canvas_position(row);
                Some([x, y])
            }
        };
        let at = match from.and_then(centre) {
            Some(p) => p,
            None => {
                if let Some(s) = strip {
                    return s.shown().into_iter().find(|&r| eligible(r));
                }
                let view = self.canvas_view(self.active_output())?;
                self.shell.views[view as usize].camera.centre
            }
        };
        let (dx, dy) = (f64::from(dir[0]), f64::from(dir[1]));
        self.shell
            .workspaces
            .get(ws as usize)?
            .z_list
            .iter()
            .copied()
            .chain(self.workspace_covers(ws))
            .filter(|&r| Some(r) != from && eligible(r))
            .filter_map(|r| {
                let p = centre(r)?;
                let (vx, vy) = (p[0] - at[0], p[1] - at[1]);
                let along = vx * dx + vy * dy;
                let across = (vx * dy - vy * dx).abs();
                if from.is_some() && along <= 0.5 {
                    return None;
                }
                let score = match strip {
                    Some(s) if s.mode == TileMode::Columns => {
                        if dy != 0.0 && across > 0.5 {
                            return None;
                        }
                        along
                    }
                    _ => along.abs() + 2.0 * across,
                };
                Some((r, score, across))
            })
            .min_by(|a, b| {
                a.1.total_cmp(&b.1)
                    .then(a.2.total_cmp(&b.2))
                    .then(a.0.cmp(&b.0))
            })
            .map(|(row, ..)| row)
    }

    fn move_direction(&mut self, ws: u8, dir: [i32; 2]) {
        let Some(row) = self
            .focus_row()
            .filter(|&r| self.tiled_member(r) && self.row_workspace(r) == ws)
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

    pub fn window_flags(&self, window: lince_wire::WindowId) -> Option<PlacementFlags> {
        self.window_row(window)
            .map(|r| PlacementFlags(self.shell.tiling.bits(r)))
    }

    pub fn set_window_flags(&mut self, window: lince_wire::WindowId, flags: PlacementFlags) {
        match self.window_row(window) {
            Some(row) => self.apply_scene_flags(row, flags.0, true),
            None => self.counters.requests_ignored += 1,
        }
    }

    pub fn windowed_fullscreen(&self, window: lince_wire::WindowId) -> bool {
        self.window_row(window)
            .is_some_and(|r| self.shell.tiling.bits(r) & PlacementFlags::WINDOWED_FULLSCREEN != 0)
    }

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
        let ws = self.row_workspace(row);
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
        if changed & (PlacementFlags::FULLSCREEN | PlacementFlags::MAXIMISED) != 0 {
            if self.tiled_member(row) {
                self.arrange_ws(ws);
                self.follow_strip(ws);
            } else {
                self.present_layout(ws, row, TileMode::Off);
            }
        }
        if changed
            & (PlacementFlags::FLOATING | PlacementFlags::MINIMISED | PlacementFlags::SCRATCH)
            != 0
        {
            self.shell.tiling.touch(ws);
        }
        self.window_states_changed(row);
    }

    fn item_state_command(&mut self, cmd: u32) {
        let Some(row) = self.acted_row() else {
            return;
        };
        if cmd == command::TOGGLE_MAXIMISED
            && let Some(s) = self.shell.tiling.strips.get(&self.row_workspace(row))
            && s.mode == TileMode::Columns
            && let Some((c, _)) = s.find(row)
        {
            let owners = self
                .shell
                .tiling
                .expanded_by(&s.columns[c])
                .collect::<Vec<_>>();
            if !owners.is_empty() {
                for owner in owners {
                    self.user_flags(
                        owner,
                        self.shell.tiling.bits(owner) & !PlacementFlags::MAXIMISED,
                    );
                }
                return;
            }
        }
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

    pub(crate) fn user_flags(&mut self, row: Row, new: u32) {
        if self.workspace_control(row) {
            return;
        }
        let old = self.shell.tiling.bits(row);
        if new == old {
            return;
        }
        self.apply_scene_flags(row, new, false);
        if self.shell.tiling.flags.get(&row).is_some_and(|f| f.known)
            && let Some(pid) = self.saved.pid(row)
        {
            self.save_layout_flags(vec![(pid, old, new)]);
        }
    }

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
