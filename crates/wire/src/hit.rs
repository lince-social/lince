use crate::geom::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct NodeRef(pub u32);

pub mod hit_flags {
    pub const CLICK: u32 = 1;
    pub const DRAG: u32 = 2;
    pub const TEXT: u32 = 4;
    pub const SCROLL_X: u32 = 8;
    pub const SCROLL_Y: u32 = 16;
    pub const WANTS_MOTION: u32 = 32;
    pub const FOCUSABLE: u32 = 64;
    pub const SHELL_HANDLE: u32 = 128;
    pub const PASS: u32 = 256;
    pub const WANTS_SAMPLES: u32 = 512;
    pub const WHEEL: u32 = 1024;
    pub const TOOLTIP: u32 = 2048;
    pub const VALUE: u32 = 4096;
    pub const EDIT_BODY: u32 = 8192;
    pub const PICK: u32 = 16384;
    pub const NAVIGATE: u32 = 32768;
    pub const HOVER: u32 = 65536;
    pub const CLIPPED_SCROLL: u32 = 1 << 17;
    pub const KEEP_SELECTION: u32 = 1 << 18;
    pub const KEEP_FOCUS: u32 = 1 << 19;
    pub const CONTEXT: u32 = 1 << 20;
    pub const MOVE_ON_DRAG: u32 = 1 << 21;
    pub const DRAG_INTERIOR: u32 = 1 << 22;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValueTrack {
    pub target: NodeRef,
    pub axes: [bool; 2],
    pub thumb: u32,
    pub at0: [f32; 2],
    pub at1: [f32; 2],
    pub steps: [u32; 2],
}

impl ValueTrack {
    pub fn fraction(&self, rect: [f32; 4], p: [f32; 2]) -> [f32; 2] {
        let mut f = [0.0; 2];
        for k in 0..2 {
            if !self.axes[k] {
                continue;
            }
            let len = rect[k + 2];
            let x = if len > 0.0 {
                ((p[k] - rect[k]) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            f[k] = if self.steps[k] > 0 {
                (x * self.steps[k] as f32).round() / self.steps[k] as f32
            } else {
                x
            };
        }
        f
    }

    pub fn thumb_at(&self, f: [f32; 2], keep: [f32; 2]) -> [f32; 2] {
        let mut t = keep;
        for k in 0..2 {
            if self.axes[k] {
                t[k] = self.at0[k] + f[k] * (self.at1[k] - self.at0[k]);
            }
        }
        t
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum HitShape {
    #[default]
    Rect,
    RRect(f32),
    Ellipse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum CursorShape {
    #[default]
    Default,
    Pointer,
    Text,
    Move,
    Grab,
    Grabbing,
    Crosshair,
    NotAllowed,
    Wait,
    ResizeN,
    ResizeS,
    ResizeE,
    ResizeW,
    ResizeNe,
    ResizeNw,
    ResizeSe,
    ResizeSw,
}

impl CursorShape {
    pub fn from_css_name(name: &str) -> CursorShape {
        let mut buf = [0u8; 16];
        let n = name.len().min(buf.len());
        for (b, c) in buf.iter_mut().zip(name.bytes().take(n)) {
            *b = if c == b'_' {
                b'-'
            } else {
                c.to_ascii_lowercase()
            };
        }
        match &buf[..n] {
            b"pointer" => CursorShape::Pointer,
            b"text" | b"vertical-text" => CursorShape::Text,
            b"move" | b"all-scroll" | b"all-resize" => CursorShape::Move,
            b"grab" => CursorShape::Grab,
            b"grabbing" => CursorShape::Grabbing,
            b"crosshair" | b"cell" => CursorShape::Crosshair,
            b"not-allowed" | b"no-drop" => CursorShape::NotAllowed,
            b"wait" | b"progress" => CursorShape::Wait,
            b"n-resize" | b"ns-resize" | b"row-resize" => CursorShape::ResizeN,
            b"s-resize" => CursorShape::ResizeS,
            b"e-resize" | b"ew-resize" | b"col-resize" => CursorShape::ResizeE,
            b"w-resize" => CursorShape::ResizeW,
            b"ne-resize" | b"nesw-resize" => CursorShape::ResizeNe,
            b"nw-resize" | b"nwse-resize" => CursorShape::ResizeNw,
            b"se-resize" => CursorShape::ResizeSe,
            b"sw-resize" => CursorShape::ResizeSw,
            _ => CursorShape::Default,
        }
    }
}

pub const NO_PARENT: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitRegion {
    pub rect: [f32; 4],
    pub node: u32,
    pub clip: u32,
    pub target: NodeRef,
    pub bind_gen: u32,
    pub parent: u16,
    pub shape: HitShape,
    pub cursor: CursorShape,
    pub flags: u32,
}

impl HitRegion {
    pub fn rect(
        rect: [f32; 4],
        target: NodeRef,
        bind_gen: u32,
        flags: u32,
        cursor: CursorShape,
    ) -> HitRegion {
        HitRegion {
            rect,
            node: 0,
            clip: 0,
            target,
            bind_gen,
            parent: NO_PARENT,
            shape: HitShape::Rect,
            cursor,
            flags,
        }
    }

    pub fn contains(&self, p: [f32; 2]) -> bool {
        let [x, y, w, h] = self.rect;
        if !(p[0] >= x && p[0] < x + w && p[1] >= y && p[1] < y + h) {
            return false;
        }
        match self.shape {
            HitShape::Rect => true,
            HitShape::RRect(r) => {
                let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
                let qx = (p[0] - (x + w * 0.5)).abs() - (w * 0.5 - r);
                let qy = (p[1] - (y + h * 0.5)).abs() - (h * 0.5 - r);
                qx <= 0.0 || qy <= 0.0 || qx * qx + qy * qy <= r * r
            }
            HitShape::Ellipse => {
                let (rx, ry) = (w * 0.5, h * 0.5);
                if rx <= 0.0 || ry <= 0.0 {
                    return false;
                }
                let (dx, dy) = ((p[0] - (x + rx)) / rx, (p[1] - (y + ry)) / ry);
                dx * dx + dy * dy <= 1.0
            }
        }
    }
}

pub const GRID: usize = 16;
pub const GRID_FROM: usize = 64;

#[derive(Clone, Debug, PartialEq)]
struct Grid {
    bounds: Rect,
    start: Box<[u32]>,
    index: Box<[u16]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HitMap {
    regions: Box<[HitRegion]>,
    grid: Option<Grid>,
    loose: Box<[u16]>,
    values: Box<[ValueTrack]>,
    flags: u32,
}

impl HitMap {
    pub fn new(regions: Vec<HitRegion>) -> HitMap {
        let regions: Box<[HitRegion]> = regions.into_iter().take(u16::MAX as usize).collect();
        let loose: Box<[u16]> = regions
            .iter()
            .enumerate()
            .filter(|(_, r)| r.node != 0)
            .map(|(i, _)| i as u16)
            .collect();
        let fixed = regions.len() - loose.len();
        let grid = (fixed > GRID_FROM).then(|| build_grid(&regions));
        let flags = regions.iter().fold(0, |a, r| a | r.flags);
        HitMap {
            regions,
            grid,
            loose,
            values: Box::new([]),
            flags,
        }
    }

    pub fn flags(&self) -> u32 {
        self.flags
    }

    pub fn with_values(regions: Vec<HitRegion>, values: Vec<ValueTrack>) -> HitMap {
        HitMap {
            values: values.into_boxed_slice(),
            ..HitMap::new(regions)
        }
    }

    pub fn value_of(&self, target: NodeRef) -> Option<&ValueTrack> {
        self.values.iter().find(|v| v.target == target)
    }

    pub fn empty() -> HitMap {
        HitMap::new(Vec::new())
    }

    pub fn regions(&self) -> &[HitRegion] {
        &self.regions
    }

    pub fn len(&self) -> usize {
        self.regions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    pub fn lookup(
        &self,
        p: [f32; 2],
        to_node: impl Fn(u32, [f32; 2]) -> Option<[f32; 2]>,
        in_clip: impl Fn(u32, [f32; 2]) -> bool,
    ) -> Option<(usize, [f32; 2])> {
        let test = |i: usize| -> Option<(usize, [f32; 2])> {
            let r = &self.regions[i];
            if r.flags & hit_flags::PASS != 0 {
                return None;
            }
            let q = if r.node == 0 { p } else { to_node(r.node, p)? };
            if !r.contains(q) || (r.clip != 0 && !in_clip(r.clip, p)) {
                return None;
            }
            Some((i, q))
        };
        let Some(grid) = &self.grid else {
            return (0..self.regions.len()).rev().find_map(test);
        };
        let cell: &[u16] = match grid_cell(grid, p) {
            Some(c) => &grid.index[grid.start[c] as usize..grid.start[c + 1] as usize],
            None => &[],
        };
        let (mut a, mut b) = (cell.len(), self.loose.len());
        while a > 0 || b > 0 {
            let take_cell = b == 0 || (a > 0 && cell[a - 1] > self.loose[b - 1]);
            let i = if take_cell {
                a -= 1;
                cell[a]
            } else {
                b -= 1;
                self.loose[b]
            };
            if let Some(hit) = test(i as usize) {
                return Some(hit);
            }
        }
        None
    }
}

fn region_bounds(r: &HitRegion) -> Rect {
    Rect::from_xywh(r.rect[0], r.rect[1], r.rect[2], r.rect[3])
}

fn grid_cell(g: &Grid, p: [f32; 2]) -> Option<usize> {
    if !g.bounds.contains(p) {
        return None;
    }
    let cx = (((p[0] - g.bounds.x0) / g.bounds.width()) * GRID as f32) as usize;
    let cy = (((p[1] - g.bounds.y0) / g.bounds.height()) * GRID as f32) as usize;
    Some(cy.min(GRID - 1) * GRID + cx.min(GRID - 1))
}

fn build_grid(regions: &[HitRegion]) -> Grid {
    let mut bounds = Rect::EMPTY;
    for r in regions.iter().filter(|r| r.node == 0) {
        bounds = bounds.union(&region_bounds(r));
    }
    if bounds.width() <= 0.0 {
        bounds.x1 = bounds.x0 + 1.0;
    }
    if bounds.height() <= 0.0 {
        bounds.y1 = bounds.y0 + 1.0;
    }
    let (cw, ch) = (bounds.width() / GRID as f32, bounds.height() / GRID as f32);
    let mut cells: Vec<Vec<u16>> = vec![Vec::new(); GRID * GRID];
    for (i, r) in regions.iter().enumerate() {
        if r.node != 0 {
            continue;
        }
        let b = region_bounds(r);
        let x0 = (((b.x0 - bounds.x0) / cw).floor().max(0.0) as usize).min(GRID - 1);
        let x1 = (((b.x1 - bounds.x0) / cw).ceil().max(1.0) as usize).min(GRID);
        let y0 = (((b.y0 - bounds.y0) / ch).floor().max(0.0) as usize).min(GRID - 1);
        let y1 = (((b.y1 - bounds.y0) / ch).ceil().max(1.0) as usize).min(GRID);
        for cy in y0..y1 {
            for cx in x0..x1 {
                cells[cy * GRID + cx].push(i as u16);
            }
        }
    }
    let mut start = Vec::with_capacity(GRID * GRID + 1);
    let mut index = Vec::new();
    for c in &cells {
        start.push(index.len() as u32);
        index.extend_from_slice(c);
    }
    start.push(index.len() as u32);
    Grid {
        bounds,
        start: start.into_boxed_slice(),
        index: index.into_boxed_slice(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(x: f32, y: f32, w: f32, h: f32, id: u32) -> HitRegion {
        HitRegion::rect(
            [x, y, w, h],
            NodeRef(id),
            1,
            hit_flags::CLICK,
            CursorShape::Pointer,
        )
    }

    fn identity(_: u32, p: [f32; 2]) -> Option<[f32; 2]> {
        Some(p)
    }

    #[test]
    fn a_programs_cursor_name_takes_the_nearest_shape() {
        assert_eq!(CursorShape::from_css_name("text"), CursorShape::Text);
        assert_eq!(
            CursorShape::from_css_name("ew-resize"),
            CursorShape::ResizeE
        );
        assert_eq!(
            CursorShape::from_css_name("NOT_ALLOWED"),
            CursorShape::NotAllowed
        );
        assert_eq!(
            CursorShape::from_css_name("nwse_resize"),
            CursorShape::ResizeNw
        );
        assert_eq!(CursorShape::from_css_name("progress"), CursorShape::Wait);
        assert_eq!(CursorShape::from_css_name("help"), CursorShape::Default);
        assert_eq!(
            CursorShape::from_css_name("a-name-longer-than-sixteen-bytes"),
            CursorShape::Default
        );
        assert_eq!(CursorShape::from_css_name(""), CursorShape::Default);
    }

    #[test]
    fn a_value_follows_the_track_in_steps_and_moves_its_thumb_between_its_ends() {
        let t = ValueTrack {
            target: NodeRef(3),
            axes: [true, false],
            thumb: 400,
            at0: [0.0, 4.0],
            at1: [180.0, 4.0],
            steps: [0, 0],
        };
        let rect = [10.0, 0.0, 200.0, 20.0];
        assert_eq!(t.fraction(rect, [110.0, 7.0]), [0.5, 0.0]);
        assert_eq!(t.fraction(rect, [-50.0, 7.0]), [0.0, 0.0], "clamped");
        assert_eq!(t.thumb_at([0.5, 0.0], [0.0, 4.0]), [90.0, 4.0]);
        let stepped = ValueTrack { steps: [4, 0], ..t };
        assert_eq!(
            stepped.fraction(rect, [70.0, 7.0]),
            [0.25, 0.0],
            "0.3 rounds to a quarter"
        );
        let map = HitMap::with_values(vec![region(10.0, 0.0, 200.0, 20.0, 3)], vec![t]);
        assert_eq!(map.value_of(NodeRef(3)), Some(&t));
        assert_eq!(map.value_of(NodeRef(4)), None);
    }

    #[test]
    fn the_topmost_region_wins() {
        let map = HitMap::new(vec![
            region(0.0, 0.0, 320.0, 96.0, 0),
            region(16.0, 12.0, 288.0, 24.0, 1),
            region(256.0, 60.0, 48.0, 24.0, 2),
            region(16.0, 60.0, 24.0, 24.0, 3),
        ]);
        let at = |x, y| {
            map.lookup([x, y], identity, |_, _| true)
                .map(|(i, _)| map.regions()[i].target.0)
        };
        assert_eq!(at(19.6, 20.25), Some(1), "the title");
        assert_eq!(at(260.0, 70.0), Some(2), "the quantity");
        assert_eq!(at(100.0, 80.0), Some(0), "the body");
        assert_eq!(at(400.0, 10.0), None);
    }

    #[test]
    fn the_maps_flags_are_every_regions_together() {
        let mut body = region(0.0, 0.0, 320.0, 96.0, 0);
        body.flags = hit_flags::EDIT_BODY;
        let mut button = region(16.0, 12.0, 288.0, 24.0, 1);
        button.flags = hit_flags::CLICK;
        assert_eq!(
            HitMap::new(vec![body, button]).flags(),
            hit_flags::EDIT_BODY | hit_flags::CLICK
        );
        assert_eq!(HitMap::new(vec![button]).flags() & hit_flags::EDIT_BODY, 0);
        assert_eq!(HitMap::empty().flags(), 0);
    }

    #[test]
    fn pass_regions_are_transparent_and_shapes_are_respected() {
        let mut top = region(0.0, 0.0, 100.0, 100.0, 9);
        top.flags |= hit_flags::PASS;
        let mut round = region(0.0, 0.0, 100.0, 100.0, 5);
        round.shape = HitShape::Ellipse;
        let map = HitMap::new(vec![region(0.0, 0.0, 100.0, 100.0, 1), round, top]);
        let at = |x, y| {
            map.lookup([x, y], identity, |_, _| true)
                .map(|(i, _)| map.regions()[i].target.0)
        };
        assert_eq!(at(50.0, 50.0), Some(5), "PASS falls through to the ellipse");
        assert_eq!(
            at(2.0, 2.0),
            Some(1),
            "the ellipse's corner falls through to the square"
        );
    }

    #[test]
    fn regions_under_an_inner_node_follow_it_and_respect_their_clip() {
        let mut row = region(0.0, 0.0, 100.0, 20.0, 7);
        row.node = 300;
        row.clip = 17_000;
        let map = HitMap::new(vec![row]);
        let scrolled = |slot: u32, p: [f32; 2]| (slot == 300).then_some([p[0], p[1] - 50.0]);
        let viewport = |slot: u32, p: [f32; 2]| slot == 17_000 && p[1] >= 40.0 && p[1] < 100.0;
        assert_eq!(
            map.lookup([10.0, 55.0], scrolled, viewport),
            Some((0, [10.0, 5.0]))
        );
        assert_eq!(
            map.lookup([10.0, 5.0], scrolled, viewport),
            None,
            "outside the row"
        );
        let hidden = |_: u32, p: [f32; 2]| p[1] >= 60.0;
        assert_eq!(
            map.lookup([10.0, 55.0], scrolled, hidden),
            None,
            "clipped away"
        );
        assert_eq!(
            map.lookup([10.0, 55.0], |_, _| None, viewport),
            None,
            "node gone"
        );
    }

    #[test]
    fn the_grid_answers_exactly_like_the_scan() {
        let mut regions = Vec::new();
        for k in 0..400u32 {
            let (x, y) = ((k % 20) as f32 * 15.0, (k / 20) as f32 * 11.0);
            regions.push(region(x, y, 22.0, 17.0, k));
        }
        let mut loose = region(30.0, 30.0, 40.0, 40.0, 1000);
        loose.node = 260;
        regions.insert(150, loose);
        let with_grid = HitMap::new(regions.clone());
        assert!(with_grid.grid.is_some());
        let plain = HitMap {
            regions: with_grid.regions.clone(),
            grid: None,
            loose: with_grid.loose.clone(),
            values: Box::new([]),
            flags: with_grid.flags,
        };
        let mut state = 7u32;
        for _ in 0..5000 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let x = (state >> 8) as f32 / (1 << 24) as f32 * 330.0 - 10.0;
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let y = (state >> 8) as f32 / (1 << 24) as f32 * 240.0 - 10.0;
            assert_eq!(
                with_grid.lookup([x, y], identity, |_, _| true),
                plain.lookup([x, y], identity, |_, _| true),
                "at ({x}, {y})"
            );
        }
    }
}
