//! Views: a camera on a workspace; visibility and level of detail (design: `04c` C3).
//!
//! A view owns no content. It caches the visible rows of its workspace, z-ordered, each with
//! its level of detail, and a `list_dirty` flag that is set exactly when membership, order or a
//! level changed. Nothing here runs per frame unless a placement moved, the camera left the fat
//! bounds or the scale changed by more than 3 % (and once more when a zoom settles off the scale
//! last classified) — but for the rows held at their summary outside the core, looked at again as
//! the camera moves (`promote_core`, O(rows held)). The levels' hysteresis is the camera's
//! (`hyst_zoom`), not each row's: a row coming into view is classified as those already in it.

use super::placements::{Placements, Row, pl_flags};
use crate::geom::{DRect, IRect, split_cell};
use crate::scene::types::{ViewGpu, root_flags, view_flags};
use crate::time::Ns;

/// Level of detail of a placement in a view (crosses to Content in `Demand`).
pub use lince_wire::Lod;

/// Thresholds of C3. Product constants; all are single numbers (`04d` §8 item 15).
pub mod thresholds {
    /// Below this box size in logical px an item is a proxy.
    pub const LABEL_MIN_W: f32 = 40.0;
    pub const LABEL_MIN_H: f32 = 14.0;
    /// Content scale from which an item is drawn Live.
    pub const LIVE_SCALE: f32 = 0.45;
    /// Content scale from which Live content is requested: one zoom step before it is drawn.
    pub const DEMAND_SCALE: f32 = 0.36;
    /// Downward thresholds are this fraction of the upward ones.
    pub const HYSTERESIS: f32 = 0.8;
    /// A view is re-classified when its scale moved by more than this fraction.
    pub const RESCALE: f64 = 0.03;
    /// The visible set is valid for the viewport inflated by this fraction.
    pub const FAT: f64 = 0.25;
    /// An occluder must cover at least this fraction of the view.
    pub const OCCLUDER_MIN_COVER: f64 = 0.25;
    pub const MAX_OCCLUDERS: usize = 16;
    /// How long after the last change a view or root counts as scaling, moving or gliding (C6.4).
    pub const SETTLE_NS: u64 = 150_000_000;
}

/// Level of a placement on a view (C3 `classify`), with hysteresis against its previous level.
///
/// `s_w`, `s_h`: size of the item's box on the viewing output in logical px. `e`: content
/// scale. `live_bias`: the flat governor's factor on the Live threshold (1.0 normally).
///
/// Readability is a matter of scale, not of size (DS-24): an element whose content scale is at
/// least the Live threshold is Live whatever its size — a 22 × 22 button at zoom 1, a corner
/// mark pinned to the screen — and one that must be live always is. Only below that scale does
/// the box need room for a label to be a summary; with less it is a proxy.
#[inline]
pub fn classify(
    prev: Lod,
    s_w: f32,
    s_h: f32,
    e: f32,
    hidden: bool,
    must_be_live: bool,
    live_bias: f32,
) -> Lod {
    use thresholds::*;
    if hidden {
        return Lod::Hidden;
    }
    if must_be_live {
        return Lod::Live;
    }
    let live_k = if prev == Lod::Live { HYSTERESIS } else { 1.0 };
    if e >= LIVE_SCALE * live_bias * live_k {
        return Lod::Live;
    }
    let label_k = if prev >= Lod::Summary {
        HYSTERESIS
    } else {
        1.0
    };
    if s_w < LABEL_MIN_W * label_k || s_h < LABEL_MIN_H * label_k {
        return Lod::Proxy;
    }
    Lod::Summary
}

/// What is asked of Content for a placement (C3 `demand`): Live content is requested one zoom
/// step before it is drawn.
#[inline]
pub fn demand(prev_demand: Lod, level: Lod, e: f32) -> Lod {
    use thresholds::*;
    if level < Lod::Summary {
        return level;
    }
    let k = if prev_demand == Lod::Live {
        HYSTERESIS
    } else {
        1.0
    };
    if level == Lod::Live || e >= DEMAND_SCALE * k {
        Lod::Live
    } else {
        level
    }
}

/// Flat camera: looks straight down at the canvas plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatCamera {
    pub centre: [f64; 2],
    /// Logical px per world unit, 0.0001 … 3.
    pub zoom: f64,
    pub rot: f32,
}

impl Default for FlatCamera {
    fn default() -> Self {
        FlatCamera {
            centre: [0.0, 0.0],
            zoom: 1.0,
            rot: 0.0,
        }
    }
}

/// One visible row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisRow {
    pub row: Row,
    pub lod: Lod,
    /// Wholly behind an opaque element that covers at least a quarter of the view: kept in the
    /// list (it keeps its level and demand), left out of the draw list.
    pub occluded: bool,
}

/// A change of what a view asks of Content for one row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandChange {
    pub row: Row,
    pub level: Lod,
    pub scale: f32,
    /// The level is the same as last reported; the content scale moved by a quarter or more, or
    /// across a power of two (DS-27): Content may want to build a sharper or a lighter picture.
    pub rescale: bool,
    /// The change comes from motion (DS-31): the view's camera moved since the last
    /// classification (a pan, a zoom, a glide), or the row's placement did (a layout or physics
    /// moving it, `GLIDE`, or a position different from the one this view last saw). Not for a
    /// reveal, a visibility change, a workspace switch, a pin, a new element, a resize of the
    /// output, or a row shown again where it was.
    pub moving: bool,
}

/// Whether a content scale moved far enough from the one last reported to tell Content again at
/// the same level: by a factor of 1.25 or more, or across a power of two by more than 3.5 %, so a
/// scale hovering at a boundary does not flap.
#[inline]
pub fn rescaled(last: f32, now: f32) -> bool {
    if !(last > 0.0 && now > 0.0) {
        return last != now;
    }
    let d = (now / last).log2().abs();
    d >= 1.25f32.log2() || (now.log2().floor() != last.log2().floor() && d >= 0.05)
}

/// What a view is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewKind {
    /// A camera on a canvas workspace: it pans and zooms, and its background is the canvas.
    #[default]
    Canvas,
    /// A screen layer over the views below it on the same output (the bell, panels, toasts): one
    /// world unit is one logical px with the origin at the output's top-left, kept on resize. It
    /// draws no background, and the pointer falls through it wherever it shows no item.
    Overlay,
    /// A workspace hole (`shell::holes`, render's DR-110): the workspace behind a canvas, seen
    /// through an Area of it. Listed just below that canvas's view; its target is the Area's
    /// rectangle on the output and its camera the canvas view's, moved so both workspaces line
    /// up; it draws its workspace's background, which the canvas above leaves out there. Never
    /// "the canvas view of an output": [`View::is_overlay`] answers true for it, and
    /// [`View::preview`] is set, so no lookup takes it for the view that shows its workspace —
    /// but, unlike a preview, it asks Content for its rows and its items can be hit.
    Hole,
}

/// A view: a camera on one workspace, shown in a device rectangle of one output.
#[derive(Debug)]
pub struct View {
    pub kind: ViewKind,
    pub workspace: u8,
    pub output: u8,
    pub camera: FlatCamera,
    /// Device rectangle on the output's target.
    pub target: IRect,
    /// Output scale × magnification.
    pub px_per_logical: f32,
    /// Exact raster context of the content scale; `NONE` until text needs one.
    pub exact_ctx: u32,
    /// Exact raster context for scale = `px_per_logical` (labels).
    pub label_ctx: u32,
    /// Cached visible set, z-ordered bottom → top.
    pub visible: Vec<VisRow>,
    scratch: Vec<VisRow>,
    /// Level per row at the last classification (hysteresis). Indexed by row.
    level: Vec<u8>,
    /// Demand per row last reported by this view. Indexed by row.
    demand: Vec<u8>,
    /// The content scale last reported with each row's demand.
    demand_scale: Vec<f32>,
    /// Where this view last saw each row (NaN: never), to tell a row a layout moved (DS-31).
    seen_pos: Vec<[f64; 2]>,
    /// Rows the last classification held at their summary only for lying outside the core: Live
    /// once the core around the camera meets them ([`View::promote_core`]).
    held: Vec<Row>,
    /// The camera `held` was last looked at for: not again until it moves.
    held_seen: Option<FlatCamera>,
    /// The workspace, target and camera at the last classification: a camera that changed with
    /// neither of the others is motion.
    classified: Option<(u8, IRect, FlatCamera)>,
    /// Visibility bits per row.
    vis: Vec<u64>,
    /// Region for which `visible` is valid.
    pub fat_bounds: DRect,
    /// Zoom at the last classification.
    classified_zoom: f64,
    /// The zoom the levels' hysteresis is reckoned from (0: none yet): it follows the zoom with a
    /// play of the hysteresis, `zoom ≤ hyst_zoom ≤ zoom / HYSTERESIS` — up with a zoom in, down
    /// only once a zoom out passes the play. Every row is classified at its size and scale
    /// times `hyst_zoom / zoom`: a row coming into view gets the level the rows already in view
    /// at its scale have, as if it had been there all along — not the higher upward threshold
    /// a per-row memory gave it (columns a zoom out brought in drawn as summaries beside Live
    /// ones, the camera bug's second cause).
    hyst_zoom: f64,
    /// The draw list must be rebuilt.
    pub list_dirty: bool,
    /// A placement of the workspace moved, resized or was reordered since the last update.
    pub placements_changed: bool,
    /// How many times the view has classified its rows (`update`): what was read from `visible`
    /// holds until it changes (DS-94).
    pub updates: u32,
    /// When the scale last changed / the camera last moved (C6.4).
    pub last_scale_change_ns: Ns,
    pub last_move_ns: Ns,
    /// Flags written into the last `ViewGpu`.
    pub gpu_flags: u32,
    /// Camera of the last composed frame; `None` before the first.
    pub drawn_camera: Option<FlatCamera>,
    /// Live-threshold factor from the flat governor (tier 4: 1.25).
    pub live_bias: f32,
    /// Half-octave of the device scale at which the ladder sets were last ensured.
    pub ladder_key: Option<i32>,
    /// A live preview of its workspace in a rectangle of the output (`ShellRequest::Preview`,
    /// DS-76): an overlay-kind view with a camera of its own that asks Content for nothing (no
    /// demand: rows are drawn as they are) and is never hit.
    pub preview: bool,
    /// A preview of one part of its workspace (`ShellRequest::PreviewPart`): unlike other
    /// previews it asks Content for the rows it shows, Live whatever their scale, as a canvas
    /// would at zoom 1 (the store's miniatures of a gallery workspace's items).
    pub builds: bool,
    /// A screen layer split around the element that previews draw above (DS-77): this view shows
    /// only the rows stacked at or below that row (`false`) or only those above it (`true`).
    pub(crate) split: Option<(Row, bool)>,
}

impl View {
    pub fn new(workspace: u8, output: u8, target: IRect, px_per_logical: f32) -> View {
        View {
            kind: ViewKind::Canvas,
            workspace,
            output,
            camera: FlatCamera::default(),
            target,
            px_per_logical,
            exact_ctx: crate::scene::types::NONE,
            label_ctx: crate::scene::types::NONE,
            visible: Vec::new(),
            scratch: Vec::new(),
            level: Vec::new(),
            demand: Vec::new(),
            demand_scale: Vec::new(),
            seen_pos: Vec::new(),
            held: Vec::new(),
            held_seen: None,
            classified: None,
            vis: Vec::new(),
            fat_bounds: DRect::default(),
            classified_zoom: 0.0,
            hyst_zoom: 0.0,
            list_dirty: true,
            placements_changed: true,
            updates: 0,
            last_scale_change_ns: 0,
            last_move_ns: 0,
            gpu_flags: 0,
            drawn_camera: None,
            live_bias: 1.0,
            ladder_key: None,
            preview: false,
            builds: false,
            split: None,
        }
    }

    /// Not a canvas view: a screen layer, a preview, or a workspace hole (which no canvas lookup
    /// may take for the output's canvas, DR-110).
    pub fn is_overlay(&self) -> bool {
        self.kind != ViewKind::Canvas
    }

    /// A workspace hole (DR-110).
    pub fn is_hole(&self) -> bool {
        self.kind == ViewKind::Hole
    }

    /// An overlay's camera: one world unit per logical px, the origin at the target's top-left.
    pub fn fit_overlay(&mut self) {
        let s = f64::from(self.px_per_logical.max(1e-6));
        self.camera = FlatCamera {
            centre: [
                self.target.width() as f64 * 0.5 / s,
                self.target.height() as f64 * 0.5 / s,
            ],
            zoom: 1.0,
            rot: 0.0,
        };
        self.placements_changed = true;
        self.list_dirty = true;
    }

    /// Device px per world unit.
    #[inline]
    pub fn px_per_unit(&self) -> f64 {
        self.camera.zoom * self.px_per_logical as f64
    }

    /// World rectangle the view shows (axis-aligned bound when the camera is rotated).
    pub fn world_rect(&self) -> DRect {
        let ppu = self.px_per_unit();
        let (w, h) = (
            self.target.width() as f64 / ppu,
            self.target.height() as f64 / ppu,
        );
        let (c, s) = (
            self.camera.rot.cos().abs() as f64,
            self.camera.rot.sin().abs() as f64,
        );
        let (hw, hh) = ((w * c + h * s) * 0.5, (w * s + h * c) * 0.5);
        DRect {
            x0: self.camera.centre[0] - hw,
            y0: self.camera.centre[1] - hh,
            x1: self.camera.centre[0] + hw,
            y1: self.camera.centre[1] + hh,
        }
    }

    /// Device rectangle (on the output's target) of a world rectangle, inflated by `pad` px.
    /// Conservative bounding box when the camera is rotated.
    pub fn device_rect(&self, r: &DRect, pad: i32) -> IRect {
        if self.camera.rot == 0.0 {
            self.axis_rect::<false>(r, pad)
        } else {
            let ppu = self.px_per_unit();
            let cx = self.target.x0 as f64 + self.target.width() as f64 * 0.5;
            let cy = self.target.y0 as f64 + self.target.height() as f64 * 0.5;
            let (s, c) = (self.camera.rot as f64).sin_cos();
            let mut out = IRect {
                x0: i32::MAX,
                y0: i32::MAX,
                x1: i32::MIN,
                y1: i32::MIN,
            };
            for (x, y) in [(r.x0, r.y0), (r.x1, r.y0), (r.x0, r.y1), (r.x1, r.y1)] {
                let (dx, dy) = (x - self.camera.centre[0], y - self.camera.centre[1]);
                let px = (c * dx + s * dy) * ppu + cx;
                let py = (-s * dx + c * dy) * ppu + cy;
                out.x0 = out.x0.min(px.floor() as i32 - pad);
                out.y0 = out.y0.min(py.floor() as i32 - pad);
                out.x1 = out.x1.max(px.ceil() as i32 + pad);
                out.y1 = out.y1.max(py.ceil() as i32 + pad);
            }
            out
        }
    }

    /// Reject offscreen damage before rounding four coordinates for every
    /// moving row and incident edge. The bounds and pad are integral, so
    /// rejecting at an exact boundary preserves the half-open clip.
    #[inline]
    fn axis_rect<const REJECT: bool>(&self, r: &DRect, pad: i32) -> IRect {
        let ppu = self.px_per_unit();
        let cy = self.target.y0 as f64 + self.target.height() as f64 * 0.5;
        let y1 = (r.y1 - self.camera.centre[1]) * ppu + cy;
        if REJECT && y1 <= self.target.y0 as f64 - pad as f64 {
            return IRect::default();
        }
        let y0 = (r.y0 - self.camera.centre[1]) * ppu + cy;
        if REJECT && y0 >= self.target.y1 as f64 + pad as f64 {
            return IRect::default();
        }
        let cx = self.target.x0 as f64 + self.target.width() as f64 * 0.5;
        let x1 = (r.x1 - self.camera.centre[0]) * ppu + cx;
        let x0 = (r.x0 - self.camera.centre[0]) * ppu + cx;
        if REJECT
            && (x1 <= self.target.x0 as f64 - pad as f64
                || x0 >= self.target.x1 as f64 + pad as f64)
        {
            return IRect::default();
        }
        IRect {
            x0: x0.floor() as i32 - pad,
            y0: y0.floor() as i32 - pad,
            x1: x1.ceil() as i32 + pad,
            y1: y1.ceil() as i32 + pad,
        }
    }

    #[inline]
    pub(crate) fn damage_rect(&self, r: &DRect, pad: i32) -> Option<IRect> {
        let rect = if self.camera.rot == 0.0 {
            self.axis_rect::<true>(r, pad)
        } else {
            self.device_rect(r, pad)
        }
        .intersect(&self.target);
        (!rect.is_empty()).then_some(rect)
    }

    /// Moves the camera. At steady scale the centre is quantised so that
    /// `centre · px_per_unit` is integral: a pan then moves everything by whole device pixels
    /// and text stays on the exact atlas (C4 step 5, C6.4).
    pub fn set_centre(&mut self, centre: [f64; 2], now: Ns, steady_scale: bool) {
        let ppu = self.px_per_unit();
        let c = if steady_scale && self.camera.rot == 0.0 {
            [
                (centre[0] * ppu).round() / ppu,
                (centre[1] * ppu).round() / ppu,
            ]
        } else {
            centre
        };
        if c != self.camera.centre {
            self.camera.centre = c;
            self.last_move_ns = now;
        }
    }

    pub fn set_zoom(&mut self, zoom: f64, now: Ns) {
        let z = zoom.clamp(0.0001, 3.0);
        if z != self.camera.zoom {
            self.camera.zoom = z;
            self.last_scale_change_ns = now;
        }
    }

    /// Whether `update` must run: the camera left the fat bounds, a placement changed, or the
    /// scale moved by more than 3 % since the last classification.
    pub fn needs_update(&self) -> bool {
        if self.placements_changed || self.classified_zoom == 0.0 {
            return true;
        }
        if (self.camera.zoom / self.classified_zoom - 1.0).abs() > thresholds::RESCALE {
            return true;
        }
        !self.fat_bounds.contains_rect(&self.world_rect())
    }

    /// The zoom has settled (its last `view_gpu` cleared SCALING) other than where the view was
    /// last classified: a zoom that stopped within 3 % of its last classification — just past a
    /// threshold — is classified once more at rest, so levels and demand are those of the zoom
    /// shown. One comparison a frame; one classification at the end of such a zoom.
    pub fn settled_off_scale(&self) -> bool {
        self.camera.zoom != self.classified_zoom && self.gpu_flags & view_flags::SCALING == 0
    }

    /// The factor on a row's size and scale that carries the levels' hysteresis at `zoom`
    /// (1 to 1/HYSTERESIS; [`View::hyst_zoom`]), and the reference zoom it comes from.
    pub(crate) fn hysteresis_at(&self, zoom: f64) -> (f32, f64) {
        let h = if self.hyst_zoom > 0.0 {
            self.hyst_zoom
                .clamp(zoom, zoom / f64::from(thresholds::HYSTERESIS))
        } else {
            zoom
        };
        ((h / zoom) as f32, h)
    }

    /// C3 `update_view`. Scans the bounds columns, walks the stacking order, classifies, marks
    /// occlusion, and diffs against the previous result.
    ///
    /// `members` is the workspace's row bitmap (hidden rows excluded by the caller's flags),
    /// `z_list` its stacking order bottom → top. `opaque` returns the world rectangle a row
    /// covers opaquely, if any. Demand changes are appended to `demand_out`.
    ///
    /// Sets `list_dirty` if membership, order or any level changed. Returns whether it did.
    pub fn update(
        &mut self,
        pl: &Placements,
        members: &[u64],
        z_list: &[Row],
        opaque: impl Fn(Row) -> Option<DRect>,
        demand_out: &mut Vec<DemandChange>,
    ) -> bool {
        let world = self.world_rect();
        let fat = world.inflate_frac(thresholds::FAT);
        let core = world.inflate_frac(thresholds::FAT * 0.5);
        let first_change = demand_out.len();
        self.held.clear();
        self.held_seen = Some(self.camera);
        let rows = pl.len() as usize;
        let words = rows.div_ceil(64);
        self.vis.clear();
        self.vis.resize(words, 0);
        if self.level.len() < rows {
            self.level.resize(rows, Lod::Hidden as u8);
            self.demand.resize(rows, Lod::Hidden as u8);
            self.demand_scale.resize(rows, 0.0);
            self.seen_pos.resize(rows, [f64::NAN; 2]);
        }
        let camera_moved = self.classified.is_some_and(|(ws, target, cam)| {
            ws == self.workspace && target == self.target && cam != self.camera
        });
        let switched = self.classified.is_some_and(|(ws, ..)| ws != self.workspace);
        let row_moved = |seen: &mut [f64; 2], i: usize| {
            let p = pl.resolved[i].pos;
            let jumped = !switched && !seen[0].is_nan() && (seen[0] != p[0] || seen[1] != p[1]);
            *seen = [p[0], p[1]];
            jumped || pl.motion_flags[i] & root_flags::GLIDE != 0
        };
        scan_visible(
            &pl.bx0,
            &pl.by0,
            &pl.bx1,
            &pl.by1,
            members,
            &fat,
            &mut self.vis,
        );

        let ppu = self.px_per_unit() as f32;
        let ppl = self.px_per_logical;
        let (k, hyst_zoom) = self.hysteresis_at(self.camera.zoom);
        self.hyst_zoom = hyst_zoom;
        let cut = self.split.map(|(owner, upper)| {
            (
                pl.z_rank.get(owner as usize).copied().unwrap_or(u32::MAX),
                upper,
            )
        });
        self.scratch.clear();
        for &r in z_list {
            let i = r as usize;
            if self.vis[i >> 6] & (1u64 << (i & 63)) == 0 {
                continue;
            }
            if let Some((rank, upper)) = cut
                && (pl.z_rank[i] > rank) != upper
            {
                continue;
            }
            let h = pl.half_ext[i];
            let scale = pl.resolved[i].scale;
            let s_w = 2.0 * h[0] * scale * ppu / ppl;
            let s_h = 2.0 * h[1] * scale * ppu / ppl;
            let e = self.camera.zoom as f32 * scale;
            let f = pl.flags[i];
            let moving = camera_moved || row_moved(&mut self.seen_pos[i], i);
            let lod = classify(
                Lod::Hidden,
                s_w * k,
                s_h * k,
                e * k,
                f & pl_flags::HIDDEN != 0,
                f & pl_flags::MUST_BE_LIVE != 0 || self.builds,
                self.live_bias,
            );
            self.level[i] = lod as u8;
            let prev_demand = Lod::from_u8(self.demand[i]);
            let mut want = if self.preview && self.kind != ViewKind::Hole && !self.builds {
                Lod::Hidden
            } else {
                demand(Lod::Hidden, lod, e * k)
            };
            if want == Lod::Live && prev_demand != Lod::Live {
                let gliding = pl.motion_flags[i] & root_flags::GLIDE != 0;
                let in_core = pl.bx1[i] >= core.x0
                    && pl.bx0[i] <= core.x1
                    && pl.by1[i] >= core.y0
                    && pl.by0[i] <= core.y1;
                if gliding || !in_core {
                    want = Lod::Summary;
                    if !gliding {
                        self.held.push(r);
                    }
                }
            }
            if want != prev_demand {
                self.demand[i] = want as u8;
                self.demand_scale[i] = e;
                demand_out.push(DemandChange {
                    row: r,
                    level: want,
                    scale: e,
                    rescale: false,
                    moving,
                });
            } else if want >= Lod::Summary && rescaled(self.demand_scale[i], e) {
                self.demand_scale[i] = e;
                demand_out.push(DemandChange {
                    row: r,
                    level: want,
                    scale: e,
                    rescale: true,
                    moving,
                });
            }
            if lod != Lod::Hidden {
                self.scratch.push(VisRow {
                    row: r,
                    lod,
                    occluded: false,
                });
            }
        }
        for v in &self.visible {
            let i = v.row as usize;
            if i < rows
                && self.vis[i >> 6] & (1u64 << (i & 63)) == 0
                && self.demand[i] != Lod::Hidden as u8
            {
                self.demand[i] = Lod::Hidden as u8;
                self.level[i] = Lod::Hidden as u8;
                self.demand_scale[i] = 0.0;
                let moving = camera_moved || row_moved(&mut self.seen_pos[i], i);
                demand_out.push(DemandChange {
                    row: v.row,
                    level: Lod::Hidden,
                    scale: 0.0,
                    rescale: false,
                    moving,
                });
            }
        }

        let c = self.camera.centre;
        let dist = |r: Row| {
            let p = pl.resolved[r as usize].pos;
            (p[0] - c[0]) * (p[0] - c[0]) + (p[1] - c[1]) * (p[1] - c[1])
        };
        demand_out[first_change..].sort_by(|a, b| dist(a.row).total_cmp(&dist(b.row)));

        mark_occluded(&mut self.scratch, pl, &world, &opaque);

        let changed = self.scratch != self.visible;
        if changed {
            std::mem::swap(&mut self.scratch, &mut self.visible);
            self.list_dirty = true;
        }
        self.fat_bounds = fat;
        self.classified_zoom = self.camera.zoom;
        self.classified = Some((self.workspace, self.target, self.camera));
        self.placements_changed = false;
        self.updates = self.updates.wrapping_add(1);
        changed
    }

    /// Between classifications (the camera still inside the fat bounds): the rows the last one
    /// held at their summary for lying outside the core that the core around the camera now
    /// meets are asked for at Live — a pan that brought them into view and stopped short of the
    /// fat bounds' edge would otherwise leave them drawn as their summaries until the next
    /// classification. Changes are appended to `demand_out`, nearest the centre first; returns
    /// whether there were any. O(rows held) when the camera moved since it last looked, nothing
    /// otherwise or while none is held.
    pub fn promote_core(&mut self, pl: &Placements, demand_out: &mut Vec<DemandChange>) -> bool {
        if self.held.is_empty() || self.held_seen == Some(self.camera) {
            return false;
        }
        self.held_seen = Some(self.camera);
        let core = self.world_rect().inflate_frac(thresholds::FAT * 0.5);
        let moving = self.classified.is_some_and(|(ws, target, cam)| {
            ws == self.workspace && target == self.target && cam != self.camera
        });
        let zoom = self.camera.zoom as f32;
        let (k, _) = self.hysteresis_at(self.camera.zoom);
        let first = demand_out.len();
        let (level, demand_of, demand_scale) =
            (&self.level, &mut self.demand, &mut self.demand_scale);
        let rows = pl.len() as usize;
        self.held.retain(|&r| {
            let i = r as usize;
            if i >= rows || i >= demand_of.len() || demand_of[i] != Lod::Summary as u8 {
                return false;
            }
            if pl.bx1[i] < core.x0
                || pl.bx0[i] > core.x1
                || pl.by1[i] < core.y0
                || pl.by0[i] > core.y1
                || pl.motion_flags[i] & root_flags::GLIDE != 0
            {
                return true;
            }
            let e = zoom * pl.resolved[i].scale;
            if demand(Lod::Hidden, Lod::from_u8(level[i]), e * k) != Lod::Live {
                return true;
            }
            demand_of[i] = Lod::Live as u8;
            demand_scale[i] = e;
            demand_out.push(DemandChange {
                row: r,
                level: Lod::Live,
                scale: e,
                rescale: false,
                moving,
            });
            false
        });
        let c = self.camera.centre;
        let dist = |r: Row| {
            let p = pl.resolved[r as usize].pos;
            (p[0] - c[0]) * (p[0] - c[0]) + (p[1] - c[1]) * (p[1] - c[1])
        };
        demand_out[first..].sort_by(|a, b| dist(a.row).total_cmp(&dist(b.row)));
        demand_out.len() > first
    }

    /// The level row `row` had at this view's last classification: what the view draws it as
    /// (`Hidden` if it never classified it).
    pub fn level_of(&self, row: Row) -> Lod {
        self.level
            .get(row as usize)
            .map_or(Lod::Hidden, |&l| Lod::from_u8(l))
    }

    /// Demand this view last reported for a row.
    pub fn demand_of(&self, row: Row) -> Lod {
        self.demand
            .get(row as usize)
            .map_or(Lod::Hidden, |&d| Lod::from_u8(d))
    }

    /// The content scale this view reported with a row's demand (0 when it asks for nothing).
    pub fn demand_scale_of(&self, row: Row) -> f32 {
        self.demand_scale.get(row as usize).copied().unwrap_or(0.0)
    }

    /// Row `row` was given back for another element (DS-60): what this view saw of it goes, so the
    /// next element there is classified from scratch. Its demand is the caller's to clear.
    pub fn forget_row(&mut self, row: Row) {
        let i = row as usize;
        if i < self.level.len() {
            self.level[i] = Lod::Hidden as u8;
            self.demand[i] = Lod::Hidden as u8;
            self.demand_scale[i] = 0.0;
            self.seen_pos[i] = [f64::NAN; 2];
        }
        if self.visible.iter().any(|v| v.row == row) {
            self.visible.retain(|v| v.row != row);
            self.list_dirty = true;
        }
        self.placements_changed = true;
    }

    /// Forgets everything the view saw (a view taken off its output, DS-55): its visible set,
    /// levels, demand and where it saw each row; the next update classifies from scratch. Returns
    /// the rows it asked Content for something, for the caller to withdraw (the coalesced demand
    /// is the Stage's, over every view of a workspace). O(rows).
    pub fn reset(&mut self) -> Vec<Row> {
        let asked: Vec<Row> = self
            .demand
            .iter()
            .enumerate()
            .filter(|&(_, &d)| d != Lod::Hidden as u8)
            .map(|(r, _)| r as Row)
            .collect();
        self.visible.clear();
        self.scratch.clear();
        self.level.fill(Lod::Hidden as u8);
        self.demand.fill(Lod::Hidden as u8);
        self.demand_scale.fill(0.0);
        self.seen_pos.fill([f64::NAN; 2]);
        self.held.clear();
        self.held_seen = None;
        self.classified = None;
        self.vis.clear();
        self.fat_bounds = DRect::default();
        self.classified_zoom = 0.0;
        self.hyst_zoom = 0.0;
        self.list_dirty = true;
        self.placements_changed = true;
        self.drawn_camera = None;
        self.ladder_key = None;
        self.exact_ctx = crate::scene::types::NONE;
        asked
    }

    /// The view uniform for a frame presented at `t_present`.
    pub fn view_gpu(&mut self, t_present: Ns, extra_flags: u32) -> ViewGpu {
        let ppu = self.px_per_unit();
        let (vw, vh) = (self.target.width() as f64, self.target.height() as f64);
        let (s, c) = (self.camera.rot as f64).sin_cos();
        let (cx, ox) = split_cell(self.camera.centre[0]);
        let (cy, oy) = split_cell(self.camera.centre[1]);
        let mut flags = extra_flags;
        if self.camera.rot == 0.0 {
            flags |= view_flags::AXIS_ALIGNED;
        }
        if t_present.saturating_sub(self.last_scale_change_ns) < thresholds::SETTLE_NS
            && self.last_scale_change_ns != 0
        {
            flags |= view_flags::SCALING;
        }
        if t_present.saturating_sub(self.last_move_ns) < thresholds::SETTLE_NS
            && self.last_move_ns != 0
        {
            flags |= view_flags::MOVING;
        }
        if self.preview
            && self.builds
            && lince_wire::unvalidated::allows(lince_wire::unvalidated::path::PREVIEW_LINES)
        {
            flags |= view_flags::PREVIEW_LINES;
        }
        if self.preview
            && self.builds
            && lince_wire::unvalidated::allows(lince_wire::unvalidated::path::PREVIEW_TEXT)
        {
            flags |= view_flags::PREVIEW_TEXT;
        }
        self.gpu_flags = flags;
        let (kx, ky) = ((2.0 * ppu / vw) as f32, (2.0 * ppu / vh) as f32);
        let (s, c) = (s as f32, c as f32);
        ViewGpu {
            cell: [cx, cy, 0],
            flags,
            off: [ox, oy, 0.0],
            time: (t_present % 3_600_000_000_000) as f32 * 1e-9,
            rel_to_clip: [
                [c * kx, -s * ky, 0.0, 0.0],
                [s * kx, c * ky, 0.0, 0.0],
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            viewport: [
                self.target.x0 as f32,
                self.target.y0 as f32,
                vw as f32,
                vh as f32,
            ],
            px_per_unit: ppu as f32,
            px_per_logical: self.px_per_logical,
            exact_ctx: self.exact_ctx,
            depth_tex: 0,
            root_base: 0,
            label_ctx: self.label_ctx,
            text_mode: 0,
            _reserved: [0; 29],
        }
    }

    /// Whether the SCALING or MOVING flag is due to clear at some future time: the time of the
    /// settle frame, if one is needed.
    pub fn settle_at(&self) -> Option<Ns> {
        let latest = self.last_scale_change_ns.max(self.last_move_ns);
        if latest != 0 && self.gpu_flags & (view_flags::SCALING | view_flags::MOVING) != 0 {
            Some(latest + thresholds::SETTLE_NS)
        } else {
            None
        }
    }
}

/// The visibility scan: `vis[r] = bx1[r] ≥ fat.x0 && bx0[r] ≤ fat.x1 && by1[r] ≥ fat.y0 &&
/// by0[r] ≤ fat.y1`, masked by workspace membership. O(n), branch-free per row so the compiler
/// can compare several lanes of `f64` at a time. No index is maintained: a moving placement
/// costs nothing beyond its four bounds.
pub fn scan_visible(
    bx0: &[f64],
    by0: &[f64],
    bx1: &[f64],
    by1: &[f64],
    members: &[u64],
    fat: &DRect,
    vis: &mut [u64],
) {
    let n = bx0.len().min(by0.len()).min(bx1.len()).min(by1.len());
    for (w, out) in vis.iter_mut().enumerate() {
        let base = w * 64;
        if base >= n {
            *out = 0;
            continue;
        }
        let m = members.get(w).copied().unwrap_or(0);
        if m == 0 {
            *out = 0;
            continue;
        }
        let end = (base + 64).min(n);
        let mut bits = 0u64;
        let (x0, y0, x1, y1) = (
            &bx0[base..end],
            &by0[base..end],
            &bx1[base..end],
            &by1[base..end],
        );
        for k in 0..end - base {
            let hit = (x1[k] >= fat.x0) & (x0[k] <= fat.x1) & (y1[k] >= fat.y0) & (y0[k] <= fat.y1);
            bits |= (hit as u64) << k;
        }
        *out = bits & m;
    }
}

/// Occlusion bits (02a §2.2): a row is occluded when it lies wholly inside the opaque
/// rectangle of a higher element that covers at least a quarter of the view. At most 16
/// occluders are tracked; only true opaque rectangles count.
fn mark_occluded(
    visible: &mut [VisRow],
    pl: &Placements,
    world: &DRect,
    opaque: &impl Fn(Row) -> Option<DRect>,
) {
    use thresholds::*;
    let view_area = (world.x1 - world.x0) * (world.y1 - world.y0);
    let mut occluders = [DRect::default(); MAX_OCCLUDERS];
    let mut n = 0;
    for v in visible.iter_mut().rev() {
        let b = pl.bounds(v.row);
        if occluders[..n].iter().any(|o| o.contains_rect(&b)) {
            v.occluded = true;
            continue;
        }
        if n < MAX_OCCLUDERS
            && v.lod == Lod::Live
            && let Some(o) = opaque(v.row)
        {
            let cx0 = o.x0.max(world.x0);
            let cy0 = o.y0.max(world.y0);
            let cx1 = o.x1.min(world.x1);
            let cy1 = o.y1.min(world.y1);
            if cx1 > cx0 && cy1 > cy0 && (cx1 - cx0) * (cy1 - cy0) >= OCCLUDER_MIN_COVER * view_area
            {
                occluders[n] = o;
                n += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::placements::{Authority, Pose};

    #[test]
    fn a_scale_is_told_again_after_a_quarter_or_a_power_of_two_without_flapping() {
        assert!(!rescaled(1.0, 1.2) && rescaled(1.0, 1.25) && rescaled(1.0, 0.8));
        assert!(!rescaled(0.99, 1.01), "hovering at 1");
        assert!(rescaled(0.99, 1.04));
        assert!(!rescaled(1.04, 1.01) && rescaled(1.04, 0.99));
        assert!(rescaled(0.0, 0.5));
    }

    #[test]
    fn zooming_within_live_reports_the_new_scale_at_the_same_level() {
        let (pl, members, z) = grid(1000);
        let mut v = view_over(40.0, 1.0);
        let mut demand = Vec::new();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(demand.iter().any(|d| d.level == Lod::Live && !d.rescale));
        demand.clear();
        v.camera.zoom = 1.1;
        v.placements_changed = true;
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(
            demand.iter().all(|d| !d.rescale),
            "{} rescales after 10 %",
            demand.iter().filter(|d| d.rescale).count()
        );
        demand.clear();
        v.camera.zoom = 1.4;
        v.placements_changed = true;
        v.update(&pl, &members, &z, |_| None, &mut demand);
        let live: Vec<&DemandChange> = demand.iter().filter(|d| d.level == Lod::Live).collect();
        assert!(
            !live.is_empty()
                && live
                    .iter()
                    .all(|d| d.rescale && (d.scale - 1.4).abs() < 1e-6),
            "{demand:?}"
        );
        assert!(
            demand
                .iter()
                .all(|d| d.level == Lod::Live || d.level == Lod::Hidden)
        );
    }

    #[test]
    fn a_reset_view_forgets_what_it_saw_and_returns_what_it_asked_for() {
        let (pl, members, z) = grid(1000);
        let mut v = view_over(40.0, 1.0);
        let mut demand = Vec::new();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        let mut want: Vec<Row> = demand
            .iter()
            .filter(|d| d.level != Lod::Hidden)
            .map(|d| d.row)
            .collect();
        want.sort_unstable();
        assert!(!want.is_empty());
        assert!(v.demand_scale_of(want[0]) > 0.0);
        let asked = v.reset();
        assert_eq!(asked, want, "every row it asked for, in row order");
        assert!(v.visible.is_empty() && v.needs_update() && v.list_dirty);
        assert!(want.iter().all(|&r| v.demand_of(r) == Lod::Hidden
            && v.level_of(r) == Lod::Hidden
            && v.demand_scale_of(r) == 0.0));
        demand.clear();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        let mut again: Vec<Row> = demand.iter().map(|d| d.row).collect();
        again.sort_unstable();
        assert_eq!(again, want);
        assert!(demand.iter().all(|d| !d.moving));
    }

    #[test]
    fn a_switch_is_not_motion_even_for_a_row_a_layout_moved_while_the_workspace_was_hidden() {
        let (mut pl, all, z) = grid(1000);
        let mut m0 = all.clone();
        let mut m1 = all;
        for r in 0..1000usize {
            let other = if r < 500 { &mut m1 } else { &mut m0 };
            other[r >> 6] &= !(1u64 << (r & 63));
        }
        let (z0, z1): (Vec<Row>, Vec<Row>) = z.iter().partition(|&&r| r < 500);
        let mut v = view_over(40.0, 0.164);
        let mut demand = Vec::new();
        v.update(&pl, &m0, &z0, |_| None, &mut demand);
        assert!(!demand.is_empty() && demand.iter().all(|d| d.row < 500));
        v.workspace = 1;
        demand.clear();
        v.update(&pl, &m1, &z1, |_| None, &mut demand);
        assert!(
            demand.iter().any(|d| d.row < 500 && d.level == Lod::Hidden)
                && demand
                    .iter()
                    .any(|d| d.row >= 500 && d.level != Lod::Hidden)
        );
        assert!(demand.iter().all(|d| !d.moving), "a switch is not motion");
        pl.resolved[3].pos[0] += 7.0;
        pl.refresh_bounds(3);
        v.workspace = 0;
        demand.clear();
        v.update(&pl, &m0, &z0, |_| None, &mut demand);
        assert!(demand.iter().any(|d| d.row == 3));
        assert!(
            demand.iter().all(|d| !d.moving),
            "{:?}",
            demand.iter().filter(|d| d.moving).collect::<Vec<_>>()
        );
    }

    #[test]
    fn levels_follow_the_thresholds() {
        let c = |prev, w, h, e| classify(prev, w, h, e, false, false, 1.0);
        assert_eq!(c(Lod::Hidden, 39.9, 20.0, 0.2), Lod::Proxy);
        assert_eq!(c(Lod::Hidden, 60.0, 13.9, 0.2), Lod::Proxy);
        assert_eq!(c(Lod::Hidden, 40.0, 14.0, 0.164), Lod::Summary);
        assert_eq!(c(Lod::Proxy, 46.0, 18.0, 0.164), Lod::Summary);
        assert_eq!(c(Lod::Summary, 200.0, 80.0, 0.449), Lod::Summary);
        assert_eq!(c(Lod::Summary, 200.0, 80.0, 0.45), Lod::Live);
        assert_eq!(
            classify(Lod::Live, 500.0, 500.0, 1.0, true, true, 1.0),
            Lod::Hidden
        );
        assert_eq!(
            classify(Lod::Summary, 100.0, 50.0, 0.1, false, true, 1.0),
            Lod::Live
        );
        assert_eq!(
            classify(Lod::Summary, 10.0, 5.0, 0.1, false, true, 1.0),
            Lod::Live
        );
        assert_eq!(c(Lod::Hidden, 22.0, 22.0, 1.0), Lod::Live);
        assert_eq!(
            c(Lod::Hidden, 22.0, 22.0, 0.2),
            Lod::Proxy,
            "too small for a label when zoomed out"
        );
    }

    #[test]
    fn downward_thresholds_are_point_eight_of_the_upward_ones() {
        let c = |prev, w, h, e| classify(prev, w, h, e, false, false, 1.0);
        assert_eq!(c(Lod::Summary, 33.0, 12.0, 0.1), Lod::Summary);
        assert_eq!(c(Lod::Summary, 31.9, 12.0, 0.1), Lod::Proxy);
        assert_eq!(c(Lod::Summary, 33.0, 11.1, 0.1), Lod::Proxy);
        assert_eq!(c(Lod::Proxy, 33.0, 12.0, 0.1), Lod::Proxy);
        assert_eq!(c(Lod::Live, 200.0, 80.0, 0.37), Lod::Live);
        assert_eq!(c(Lod::Live, 200.0, 80.0, 0.359), Lod::Summary);
        assert_eq!(c(Lod::Summary, 200.0, 80.0, 0.37), Lod::Summary);
    }

    #[test]
    fn governor_bias_raises_the_live_threshold() {
        assert_eq!(
            classify(Lod::Summary, 200.0, 80.0, 0.5, false, false, 1.25),
            Lod::Summary
        );
        assert_eq!(
            classify(Lod::Summary, 200.0, 80.0, 0.57, false, false, 1.25),
            Lod::Live
        );
    }

    #[test]
    fn demand_leads_the_drawn_level_by_one_zoom_step() {
        assert_eq!(demand(Lod::Summary, Lod::Summary, 0.35), Lod::Summary);
        assert_eq!(demand(Lod::Summary, Lod::Summary, 0.36), Lod::Live);
        assert_eq!(demand(Lod::Live, Lod::Summary, 0.30), Lod::Live);
        assert_eq!(demand(Lod::Live, Lod::Summary, 0.28), Lod::Summary);
        assert_eq!(demand(Lod::Live, Lod::Proxy, 1.0), Lod::Proxy);
        assert_eq!(demand(Lod::Summary, Lod::Hidden, 1.0), Lod::Hidden);
    }

    fn grid(n: usize) -> (Placements, Vec<u64>, Vec<Row>) {
        let mut pl = Placements::default();
        let mut z = Vec::new();
        for k in 0..n {
            let (x, y) = ((k % 40) as f64 * 300.0, (k / 40) as f64 * 130.0);
            z.push(
                pl.push(
                    0,
                    Pose::flat(x, y),
                    [140.0, 56.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .unwrap(),
            );
        }
        let mut members = vec![0u64; n.div_ceil(64)];
        for k in 0..n {
            members[k >> 6] |= 1 << (k & 63);
        }
        (pl, members, z)
    }

    #[test]
    fn scan_matches_brute_force() {
        let (pl, members, _) = grid(1000);
        let fat = DRect {
            x0: 500.0,
            y0: 100.0,
            x1: 3000.0,
            y1: 900.0,
        };
        let mut vis = vec![0u64; 16];
        scan_visible(&pl.bx0, &pl.by0, &pl.bx1, &pl.by1, &members, &fat, &mut vis);
        let mut count = 0;
        for r in 0..1000u32 {
            let want = pl.bounds(r).intersects(&fat);
            let got = vis[(r >> 6) as usize] & (1 << (r & 63)) != 0;
            assert_eq!(want, got, "row {r}");
            count += got as u32;
        }
        assert!(count > 0 && count < 1000);
    }

    #[test]
    fn scan_respects_membership() {
        let (pl, mut members, _) = grid(200);
        members[1] = 0;
        let fat = DRect {
            x0: -1e9,
            y0: -1e9,
            x1: 1e9,
            y1: 1e9,
        };
        let mut vis = vec![0u64; 4];
        scan_visible(&pl.bx0, &pl.by0, &pl.bx1, &pl.by1, &members, &fat, &mut vis);
        assert_eq!(vis[0], u64::MAX);
        assert_eq!(vis[1], 0);
        assert_eq!(vis[3], (1u64 << 8) - 1);
    }

    fn view_over(n_cols: f64, zoom: f64) -> View {
        let mut v = View::new(0, 0, IRect::from_size(1920, 1080), 1.0);
        v.camera.centre = [n_cols * 150.0, 1600.0];
        v.camera.zoom = zoom;
        v
    }

    #[test]
    fn offscreen_damage_rejection_matches_projection_and_clipping() {
        let mut v = View::new(0, 0, IRect::new(-33, 5, 68, 86), 1.);
        v.camera.centre = [120., -70.];
        for (zoom, rot) in [(1., 0.), (0.164, 0.), (1.75, 0.), (1., 0.7)] {
            v.camera.zoom = zoom;
            v.camera.rot = rot;
            for pad in [0, 2, 7, 32] {
                let bounds = v.world_rect();
                for delta in [-0.001, 0., 0.001, 1., 1_000.] {
                    let p = (pad as f64 + delta) / v.px_per_unit();
                    let left = bounds.x0 - p;
                    let right = bounds.x1 + p;
                    let top = bounds.y0 - p;
                    let bottom = bounds.y1 + p;
                    for (x0, y0, x1, y1) in [
                        (left - 2., -71., left, -70.),
                        (right, -71., right + 2., -70.),
                        (120., top - 2., 121., top),
                        (120., bottom, 121., bottom + 2.),
                        // Both endpoints are offscreen, the edge spans the view.
                        (left, top, right, bottom),
                    ] {
                        let r = DRect { x0, y0, x1, y1 };
                        let expected = v.device_rect(&r, pad).intersect(&v.target);
                        assert_eq!(
                            v.damage_rect(&r, pad),
                            (!expected.is_empty()).then_some(expected)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn update_sets_list_dirty_only_when_something_changed() {
        let (mut pl, members, z) = grid(1000);
        let mut v = view_over(40.0, 0.164);
        let mut demand = Vec::new();
        assert!(v.needs_update());
        assert!(v.update(&pl, &members, &z, |_| None, &mut demand));
        assert!(v.list_dirty);
        assert_eq!(v.visible.len(), 1000, "overview zoom shows every card");
        assert!(
            v.visible.iter().all(|r| r.lod == Lod::Summary),
            "46×18 px cards are Summary"
        );
        assert_eq!(demand.len(), 1000);
        assert!(demand.iter().all(|d| d.level == Lod::Summary));

        v.list_dirty = false;
        demand.clear();
        assert!(!v.needs_update());
        assert!(!v.update(&pl, &members, &z, |_| None, &mut demand));
        assert!(!v.list_dirty);
        assert!(demand.is_empty());

        pl.resolved[17].pos[0] += 3.0;
        pl.refresh_bounds(17);
        v.placements_changed = true;
        assert!(v.needs_update());
        assert!(!v.update(&pl, &members, &z, |_| None, &mut demand));
        assert!(
            !v.list_dirty,
            "moving does not invalidate the draw list (K4)"
        );

        pl.resolved[17].pos[0] = 1.0e6;
        pl.refresh_bounds(17);
        v.placements_changed = true;
        assert!(v.update(&pl, &members, &z, |_| None, &mut demand));
        assert!(v.list_dirty);
        assert_eq!(v.visible.len(), 999);
        assert_eq!(
            demand,
            vec![DemandChange {
                row: 17,
                level: Lod::Hidden,
                scale: 0.0,
                rescale: false,
                moving: true
            }],
            "a layout moved it out"
        );
    }

    #[test]
    fn demand_says_whether_it_comes_from_motion() {
        let (mut pl, members, z) = grid(1000);
        let mut v = view_over(40.0, 0.164);
        let mut demand = Vec::new();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(demand.len() == 1000 && demand.iter().all(|d| !d.moving));
        pl.flags[5] |= pl_flags::HIDDEN;
        demand.clear();
        v.placements_changed = true;
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert_eq!(
            demand
                .iter()
                .map(|d| (d.row, d.level, d.moving))
                .collect::<Vec<_>>(),
            vec![(5, Lod::Hidden, false)]
        );
        pl.flags[5] &= !pl_flags::HIDDEN;
        demand.clear();
        v.placements_changed = true;
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert_eq!(
            demand
                .iter()
                .map(|d| (d.row, d.level, d.moving))
                .collect::<Vec<_>>(),
            vec![(5, Lod::Summary, false)]
        );
        v.target = IRect::from_size(960, 540);
        demand.clear();
        v.placements_changed = true;
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(
            !demand.is_empty() && demand.iter().all(|d| d.level == Lod::Hidden && !d.moving),
            "{:?}",
            &demand[..3.min(demand.len())]
        );
        v.set_zoom(0.5, 1);
        demand.clear();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(!demand.is_empty() && demand.iter().all(|d| d.moving));
        let r = v.visible[0].row;
        pl.motion_flags[r as usize] |= root_flags::GLIDE;
        pl.flags[r as usize] |= pl_flags::HIDDEN;
        demand.clear();
        v.placements_changed = true;
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert_eq!(
            demand.iter().map(|d| (d.row, d.moving)).collect::<Vec<_>>(),
            vec![(r, true)]
        );
    }

    #[test]
    fn live_waits_for_a_moving_layout_to_settle_and_for_the_core_and_demand_comes_nearest_first() {
        let (mut pl, members, z) = grid(1000);
        let mut v = view_over(40.0, 1.0);
        for f in pl.motion_flags.iter_mut() {
            *f |= root_flags::GLIDE;
        }
        let mut demand = Vec::new();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(
            !demand.is_empty() && demand.iter().all(|d| d.level == Lod::Summary),
            "no Live while moving"
        );
        let c = v.camera.centre;
        let d2 = |r: Row| {
            (pl.resolved[r as usize].pos[0] - c[0]).powi(2)
                + (pl.resolved[r as usize].pos[1] - c[1]).powi(2)
        };
        assert!(
            demand.windows(2).all(|w| d2(w[0].row) <= d2(w[1].row)),
            "sorted by distance"
        );
        for f in pl.motion_flags.iter_mut() {
            *f &= !root_flags::GLIDE;
        }
        demand.clear();
        v.placements_changed = true;
        v.update(&pl, &members, &z, |_| None, &mut demand);
        let core = v.world_rect().inflate_frac(thresholds::FAT * 0.5);
        assert!(!demand.is_empty());
        for d in &demand {
            assert_eq!(d.level, Lod::Live, "only promotions change");
            let b = pl.bounds(d.row);
            assert!(
                b.x1 >= core.x0 && b.x0 <= core.x1 && b.y1 >= core.y0 && b.y0 <= core.y1,
                "promoted inside the core"
            );
        }
        let r = demand[0].row;
        let fat = v.world_rect().inflate_frac(thresholds::FAT);
        pl.resolved[r as usize].pos = [fat.x1 - 1.0, pl.resolved[r as usize].pos[1], 0.0];
        pl.refresh_bounds(r);
        pl.motion_flags[r as usize] |= root_flags::GLIDE;
        demand.clear();
        v.placements_changed = true;
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(!demand.iter().any(|d| d.row == r), "kept Live: {demand:?}");
    }

    #[test]
    fn a_pan_inside_the_fat_bounds_promotes_the_rows_the_core_reaches_without_classifying() {
        let (pl, members, z) = grid(1000);
        let mut v = view_over(40.0, 1.0);
        let mut demand = Vec::new();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        let core = |v: &View| v.world_rect().inflate_frac(thresholds::FAT * 0.5);
        let meets =
            |b: DRect, c: DRect| b.x1 >= c.x0 && b.x0 <= c.x1 && b.y1 >= c.y0 && b.y0 <= c.y1;
        let held: Vec<Row> = demand
            .iter()
            .filter(|d| d.level == Lod::Summary)
            .map(|d| d.row)
            .collect();
        assert!(
            !held.is_empty(),
            "rows in the fat margin are held at their summary"
        );
        let w = v.world_rect();
        v.set_centre(
            [v.camera.centre[0] + (w.x1 - w.x0) * 0.2, v.camera.centre[1]],
            1,
            true,
        );
        assert!(!v.needs_update());
        demand.clear();
        assert!(v.promote_core(&pl, &mut demand));
        let c = core(&v);
        assert!(
            demand
                .iter()
                .all(|d| d.level == Lod::Live && d.moving && meets(pl.bounds(d.row), c)),
            "{demand:?}"
        );
        for &r in &held {
            assert_eq!(
                v.demand_of(r) == Lod::Live,
                meets(pl.bounds(r), c),
                "row {r}: Live exactly when the core meets it"
            );
        }
        demand.clear();
        assert!(!v.promote_core(&pl, &mut demand) && demand.is_empty());
    }

    #[test]
    fn pan_inside_the_fat_bounds_needs_no_update_and_three_percent_zoom_does() {
        let (pl, members, z) = grid(1000);
        let mut v = view_over(40.0, 0.164);
        let mut demand = Vec::new();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        let w = v.world_rect();
        v.camera.centre[0] += (w.x1 - w.x0) * 0.2;
        assert!(!v.needs_update());
        v.camera.centre[0] += (w.x1 - w.x0) * 0.1;
        assert!(v.needs_update(), "left the fat bounds");
        v.update(&pl, &members, &z, |_| None, &mut demand);
        v.camera.zoom *= 1.02;
        assert!(!v.needs_update());
        v.camera.zoom *= 1.02;
        assert!(v.needs_update(), "scale moved by more than 3 %");
    }

    #[test]
    fn zoom_walks_proxy_summary_live_with_demand() {
        let (pl, members, z) = grid(8);
        let mut v = View::new(0, 0, IRect::from_size(1920, 1080), 1.0);
        v.camera.centre = [1050.0, 0.0];
        v.camera.zoom = 0.1;
        let mut demand = Vec::new();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(v.visible.iter().all(|r| r.lod == Lod::Proxy));
        v.camera.zoom = 0.2;
        demand.clear();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(v.visible.iter().all(|r| r.lod == Lod::Summary));
        assert!(demand.iter().all(|d| d.level == Lod::Summary));
        v.camera.zoom = 0.4;
        demand.clear();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(
            v.visible.iter().all(|r| r.lod == Lod::Summary),
            "drawn level is still Summary at 0.4"
        );
        assert!(
            !demand.is_empty() && demand.iter().all(|d| d.level == Lod::Live),
            "Live is requested from 0.36"
        );
        v.camera.zoom = 0.5;
        demand.clear();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(v.visible.iter().all(|r| r.lod == Lod::Live));
        assert!(
            demand.iter().all(|d| d.level == Lod::Live && d.rescale),
            "{demand:?}"
        );
    }

    #[test]
    fn a_row_a_zoom_out_brings_into_view_takes_the_level_of_the_rows_already_in_it() {
        let (pl, members, z) = grid(40);
        let mut v = View::new(0, 0, IRect::from_size(1920, 1080), 1.0);
        v.camera.centre = [0.0, 0.0];
        let mut demand = Vec::new();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        let seen = v.visible.len();
        assert!(seen < 15 && v.visible.iter().all(|r| r.lod == Lod::Live));
        v.camera.zoom = 0.4;
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(
            v.visible.len() > seen + 5,
            "{} rows at 0.4",
            v.visible.len()
        );
        assert!(
            v.visible.iter().all(|r| r.lod == Lod::Live),
            "{:?}",
            v.visible
                .iter()
                .filter(|r| r.lod != Lod::Live)
                .collect::<Vec<_>>()
        );
        for (zoom, live) in [
            (0.3, false),
            (0.4, false),
            (0.44, false),
            (0.46, true),
            (0.37, true),
            (0.35, false),
        ] {
            v.camera.zoom = zoom;
            v.update(&pl, &members, &z, |_| None, &mut demand);
            assert!(
                v.visible.iter().all(|r| (r.lod == Lod::Live) == live),
                "at {zoom}: Live {live}"
            );
        }
    }

    #[test]
    fn a_zoom_that_settles_within_three_percent_of_its_classification_is_classified_at_rest() {
        let (pl, members, z) = grid(8);
        let mut v = View::new(0, 0, IRect::from_size(1920, 1080), 1.0);
        v.camera.centre = [1050.0, 0.0];
        v.camera.zoom = 0.44;
        let mut demand = Vec::new();
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(v.visible.iter().all(|r| r.lod == Lod::Summary));
        v.set_zoom(0.452, 1);
        let _ = v.view_gpu(2, 0);
        assert!(
            !v.needs_update() && !v.settled_off_scale(),
            "scaling: not yet"
        );
        let _ = v.view_gpu(1 + thresholds::SETTLE_NS, 0);
        assert!(v.settled_off_scale());
        v.update(&pl, &members, &z, |_| None, &mut demand);
        assert!(v.visible.iter().all(|r| r.lod == Lod::Live));
        assert!(!v.settled_off_scale(), "once");
    }

    #[test]
    fn rows_behind_a_large_opaque_element_are_occluded_but_listed() {
        let (mut pl, mut members, mut z) = grid(8);
        let top = pl
            .push(
                0,
                Pose::flat(600.0, 0.0),
                [2000.0, 2000.0, 0.0],
                0,
                Authority::Authored,
            )
            .unwrap();
        pl.flags[top as usize] |= pl_flags::MUST_BE_LIVE;
        members[0] |= 1 << top;
        z.push(top);
        let mut v = View::new(0, 0, IRect::from_size(1920, 1080), 1.0);
        v.camera.centre = [600.0, 0.0];
        let mut demand = Vec::new();
        let opaque = |r: Row| if r == top { Some(pl.bounds(r)) } else { None };
        v.update(&pl, &members, &z, opaque, &mut demand);
        let occluded: Vec<bool> = v.visible.iter().map(|r| r.occluded).collect();
        assert_eq!(v.visible.last().unwrap().row, top);
        assert!(!occluded.last().unwrap());
        assert!(
            occluded[..occluded.len() - 1].iter().all(|&o| o),
            "everything under it is occluded"
        );
        assert!(
            v.visible.len() > 1,
            "occluded rows keep their place in the list"
        );
    }

    #[test]
    fn quantised_pan_moves_by_whole_device_pixels() {
        let mut v = View::new(0, 0, IRect::from_size(1920, 1080), 1.0);
        v.camera.zoom = 0.164;
        v.set_centre([1234.567, 987.654], 1, true);
        let ppu = v.px_per_unit();
        for c in v.camera.centre {
            let px = c * ppu;
            assert!((px - px.round()).abs() < 1e-6, "{px}");
        }
        v.set_centre([1234.567, 987.654], 2, false);
        assert_eq!(v.camera.centre, [1234.567, 987.654]);
    }

    #[test]
    fn device_rect_maps_world_to_pixels() {
        let mut v = View::new(0, 0, IRect::new(100, 50, 1100, 850), 1.0);
        v.camera.centre = [0.0, 0.0];
        v.camera.zoom = 2.0;
        let r = v.device_rect(
            &DRect {
                x0: -10.0,
                y0: -10.0,
                x1: 10.0,
                y1: 10.0,
            },
            0,
        );
        assert_eq!(r, IRect::new(580, 430, 620, 470));
        assert_eq!(
            v.device_rect(
                &DRect {
                    x0: -10.0,
                    y0: -10.0,
                    x1: 10.0,
                    y1: 10.0
                },
                2
            ),
            IRect::new(578, 428, 622, 472)
        );
    }
}
