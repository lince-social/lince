//! Refinement driven by the visible area (D05.4, R0486, R0501, R0502): which tiles a view draws
//! and which it asks for.
//!
//! **The rule.** A tile is refined while its geometric error projects to more than the threshold:
//! one pixel by default, the engine's [`TOLERANCE_PX`] (`e_px = e · f_px / d`, with `f_px` the
//! focal length in pixels and `d` the distance from the eye to the tile's box, at least the near
//! plane — R0501's formula with `f_px = H / (2 tan(fov_y / 2))`). For surface tilings a view-angle
//! term scales the projected error by `GRAZING_FLOOR + (1 − GRAZING_FLOOR) · |v · up|`, `v` the
//! direction from the eye to the tile: a tile seen at a grazing angle near the horizon counts at
//! most a quarter, so it does not dominate Walk and oblique views. **Hysteresis**: a tile refined
//! in the previous selection stays refined until its error falls below `(1 − HYSTERESIS)` of the
//! threshold; an unrefined one refines above `(1 + HYSTERESIS)`.
//!
//! **Replacement** (terrain): a refined tile's visible, available children replace it once every
//! one of them is usable; until then the tile is drawn with the regions of its usable children
//! masked out and those children are drawn (and refined) in their place — a parent stays until its
//! children can take over, and no region is drawn twice. **Addition** (buildings): a tile is
//! drawn whenever it is usable and its usable children are drawn beside it. Only visible,
//! available children are asked for: siblings outside the view and finer levels below an unusable
//! tile are not. A refined tile whose box may be seen while none of its children's may (the
//! conservative sphere test passes the parent at the frustum's edge and fails every child) draws
//! nothing, but is kept: its parent asks for it while its box is seen, so releasing it would only
//! have it asked for again.

use super::id::TileId;
use super::pool::Class;
use super::tree::{Aabb, Refine, Tileset};
use crate::camera::{Camera, Frustum};
use crate::cull::TOLERANCE_PX;
use crate::math::{DVec3, Vec3};
use std::collections::HashSet;

/// The least a grazing view-angle scales a surface tile's projected error by.
pub const GRAZING_FLOOR: f32 = 0.25;
/// The hysteresis band around the threshold, as a fraction of it.
pub const HYSTERESIS: f32 = 0.2;

/// A view as refinement sees it, in a layer's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// The eye in the layer's frame.
    pub eye: DVec3,
    /// Planes relative to the eye (rotation only, so valid in any translated frame).
    pub frustum: Frustum,
    /// Pixels per unit at unit distance.
    pub focal_px: f32,
    /// The least distance used for projected error.
    pub near: f32,
    /// The threshold, pixels.
    pub tolerance_px: f32,
}

impl View {
    /// A perspective camera rendering `height_px` rows, seen from a layer standing at `origin`.
    pub fn perspective(cam: &Camera, height_px: f32, origin: DVec3) -> View {
        View {
            eye: cam.pos - origin,
            frustum: cam.frustum(),
            focal_px: cam.focal_px(height_px),
            near: cam.near,
            tolerance_px: TOLERANCE_PX,
        }
    }

    /// Whether a box may be seen (its sphere against the frustum: conservative).
    pub fn sees(&self, b: &Aabb) -> bool {
        let c = (b.centre() - self.eye).as_vec3();
        self.frustum.sphere(c, b.radius() as f32)
    }

    /// The projected error, in pixels, of `error` units on box `b`; `up` gives the surface's up
    /// axis for the view-angle term.
    pub fn error_px(&self, error: f64, b: &Aabb, up: Option<Vec3>) -> f32 {
        let d = b.distance(self.eye).max(self.near as f64);
        let mut px = (error * self.focal_px as f64 / d) as f32;
        if let Some(up) = up {
            let to = b.nearest(self.eye) - self.eye;
            let len = to.length();
            let cos = if len > 1e-9 {
                (to * (1.0 / len)).as_vec3().dot(up).abs()
            } else {
                1.0
            };
            px *= GRAZING_FLOOR + (1.0 - GRAZING_FLOOR) * cos;
        }
        if px.is_finite() { px } else { f32::MAX }
    }
}

/// A tile drawn, with the children whose regions it leaves out (bit `i`: child `i`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Draw {
    pub tile: TileId,
    pub mask: u8,
}

/// A tile asked for: its admission class and priority (projected error, larger first).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Want {
    pub tile: TileId,
    pub class: Class,
    pub priority: f32,
}

/// What one selection found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Selection {
    pub draws: Vec<Draw>,
    pub wants: Vec<Want>,
    /// Usable tiles kept though nothing of them is drawn: refined tiles whose children all fall
    /// outside the view.
    pub keeps: Vec<TileId>,
    /// Tiles whose boxes were tested.
    pub visited: u32,
    /// Tiles outside the view.
    pub culled: u32,
    /// The deepest level drawn.
    pub deepest: u8,
}

impl Selection {
    pub fn clear(&mut self) {
        self.draws.clear();
        self.wants.clear();
        self.keeps.clear();
        self.visited = 0;
        self.culled = 0;
        self.deepest = 0;
    }

    pub fn draws_tile(&self, tile: TileId) -> bool {
        self.draws.iter().any(|d| d.tile == tile)
    }
}

/// A view's refinement state: which tiles it refined last time (the hysteresis).
#[derive(Clone, Debug, Default)]
pub struct Selector {
    refined: HashSet<TileId>,
    next: HashSet<TileId>,
}

impl Selector {
    pub fn new() -> Selector {
        Selector::default()
    }

    /// Tiles refined by the last selection.
    pub fn refined(&self) -> usize {
        self.refined.len()
    }

    /// Selects what `view` draws of `set`, given which tiles are `usable` (resident, possibly of an
    /// older revision: still coverage while the current one is made).
    pub fn select(
        &mut self,
        set: &Tileset,
        view: &View,
        usable: &dyn Fn(TileId) -> bool,
        out: &mut Selection,
    ) {
        out.clear();
        self.next.clear();
        let root = set.root();
        if !set.available(root) {
            return;
        }
        let b = set.bounds_of(root);
        out.visited += 1;
        if !view.sees(&b) {
            out.culled += 1;
            std::mem::swap(&mut self.refined, &mut self.next);
            return;
        }
        if !usable(root) {
            out.wants.push(Want {
                tile: root,
                class: Class::Coarse,
                priority: f32::MAX,
            });
        } else {
            let up = match set.subdivision {
                super::id::Subdivision::Quadtree => Some(Vec3::Z),
                super::id::Subdivision::Octree => None,
            };
            let mut cx = Cx {
                set,
                view,
                usable,
                up,
                out,
                refined: &self.refined,
                next: &mut self.next,
            };
            cx.visit(root, b);
        }
        std::mem::swap(&mut self.refined, &mut self.next);
    }
}

struct Cx<'a> {
    set: &'a Tileset,
    view: &'a View,
    usable: &'a dyn Fn(TileId) -> bool,
    up: Option<Vec3>,
    out: &'a mut Selection,
    refined: &'a HashSet<TileId>,
    next: &'a mut HashSet<TileId>,
}

impl Cx<'_> {
    /// Visits a usable, visible tile.
    fn visit(&mut self, id: TileId, b: Aabb) {
        let e = self
            .view
            .error_px(self.set.geometric_error(id), &b, self.up);
        let band = if self.refined.contains(&id) {
            1.0 - HYSTERESIS
        } else {
            1.0 + HYSTERESIS
        };
        let refine = e > self.view.tolerance_px * band && self.set.has_children(id);
        if !refine {
            self.draw(id, 0);
            return;
        }
        self.next.insert(id);
        let mut visible: Vec<(TileId, Aabb)> = Vec::new();
        for child in self.set.available_children(id) {
            let cb = self.set.bounds_of(child);
            self.out.visited += 1;
            if self.view.sees(&cb) {
                visible.push((child, cb));
            } else {
                self.out.culled += 1;
            }
        }
        let mut ready_mask = 0u8;
        let mut all_ready = true;
        for (child, _) in &visible {
            if (self.usable)(*child) {
                ready_mask |= 1 << child.child_index();
            } else {
                all_ready = false;
                self.out.wants.push(Want {
                    tile: *child,
                    class: Class::Refine,
                    priority: e,
                });
            }
        }
        match self.set.refine {
            Refine::Replace => {
                if !all_ready {
                    self.draw(id, ready_mask);
                } else if visible.is_empty() {
                    self.out.keeps.push(id);
                }
            }
            Refine::Add => self.draw(id, 0),
        }
        for (child, cb) in visible {
            if (ready_mask >> child.child_index()) & 1 == 1 {
                self.visit(child, cb);
            }
        }
    }

    fn draw(&mut self, tile: TileId, mask: u8) {
        self.out.deepest = self.out.deepest.max(tile.level());
        self.out.draws.push(Draw { tile, mask });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tileset::id::Subdivision;

    /// A full quadtree of four levels over 1024 × 1024 units, flat, root error 64.
    fn ground(refine: Refine) -> Tileset {
        let mut t = Tileset::new(
            Subdivision::Quadtree,
            refine,
            Aabb::new(DVec3::ZERO, DVec3::new(1024.0, 1024.0, 10.0)),
            64.0,
            4,
            4,
        );
        let mut stack = vec![t.root()];
        while let Some(id) = stack.pop() {
            t.mark(id, true, None);
            if id.level() < 3 {
                stack.extend(id.children());
            }
        }
        t
    }

    fn looking_down(height: f64) -> View {
        let cam = Camera::from_yaw_pitch(
            DVec3::new(512.0, 512.0, height),
            0.0,
            -std::f32::consts::FRAC_PI_2 + 1e-3,
            1.0,
            0.5,
            16.0 / 9.0,
        );
        View::perspective(&cam, 1080.0, DVec3::ZERO)
    }

    #[test]
    fn the_projected_error_matches_r0501_and_falls_with_distance() {
        let v = looking_down(1000.0);
        let b = Aabb::new(DVec3::new(0.0, 0.0, 0.0), DVec3::new(1.0, 1.0, 0.0));
        let at = |d: f64| {
            let mut v = v;
            v.eye = DVec3::new(0.5, 0.5, d);
            v.error_px(1.0, &b, None)
        };
        assert!((at(10.0) / at(1000.0) - 100.0).abs() < 1e-3);
        let f = 1080.0 / (2.0 * (0.5f64).tan());
        assert!((at(1000.0) as f64 - f / 1000.0).abs() < 1e-3);
        // Seen edge-on from the side, a surface tile counts a quarter.
        let mut side = v;
        side.eye = DVec3::new(-100.0, 0.5, 0.0);
        let full = side.error_px(1.0, &b, None);
        let grazing = side.error_px(1.0, &b, Some(Vec3::Z));
        assert!((grazing / full - GRAZING_FLOOR).abs() < 1e-3);
    }

    #[test]
    fn far_views_draw_the_root_and_near_views_ask_for_children_without_drawing_twice() {
        let set = ground(Refine::Replace);
        let mut sel = Selector::new();
        let mut out = Selection::default();
        let only_root = |t: TileId| t.level() == 0;
        sel.select(&set, &looking_down(200_000.0), &only_root, &mut out);
        assert_eq!(
            out.draws,
            vec![Draw {
                tile: set.root(),
                mask: 0
            }]
        );
        assert!(out.wants.is_empty());
        // Close: the root refines, its children are asked for, and the root is still drawn.
        sel.select(&set, &looking_down(300.0), &only_root, &mut out);
        assert_eq!(
            out.draws,
            vec![Draw {
                tile: set.root(),
                mask: 0
            }]
        );
        assert_eq!(out.wants.len(), 4);
        assert!(out.wants.iter().all(|w| w.class == Class::Refine));
        // Two children usable: the root leaves their quadrants out and they are drawn.
        let some = |t: TileId| t.level() == 0 || (t.level() == 1 && t.child_index() < 2);
        sel.select(&set, &looking_down(300.0), &some, &mut out);
        let root = out.draws.iter().find(|d| d.tile == set.root()).unwrap();
        assert_eq!(root.mask, 0b0011);
        assert_eq!(out.draws.iter().filter(|d| d.tile.level() == 1).count(), 2);
        // Everything usable: the root is no longer drawn.
        let all = |_: TileId| true;
        sel.select(&set, &looking_down(300.0), &all, &mut out);
        assert!(!out.draws_tile(set.root()));
        assert!(out.deepest >= 1);
    }

    #[test]
    fn hysteresis_keeps_a_refined_tile_refined_inside_the_band() {
        let set = ground(Refine::Replace);
        let all = |_: TileId| true;
        let root_px =
            |h: f64| looking_down(h).error_px(64.0, &set.bounds_of(set.root()), Some(Vec3::Z));
        // Find the height where the root's error is exactly the threshold.
        let (mut lo, mut hi) = (1.0f64, 1.0e7f64);
        for _ in 0..80 {
            let mid = (lo * hi).sqrt();
            if root_px(mid) > TOLERANCE_PX {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let edge = lo;
        let mut out = Selection::default();
        // Slightly above the threshold: not refined coming from far away …
        let mut sel = Selector::new();
        sel.select(&set, &looking_down(edge * 0.95), &all, &mut out);
        assert!(out.draws_tile(set.root()));
        // … but refined from close up, and kept refined at the same place.
        let mut sel = Selector::new();
        sel.select(&set, &looking_down(edge * 0.5), &all, &mut out);
        assert!(!out.draws_tile(set.root()));
        sel.select(&set, &looking_down(edge * 1.05), &all, &mut out);
        assert!(!out.draws_tile(set.root()));
        sel.select(&set, &looking_down(edge * 2.0), &all, &mut out);
        assert!(out.draws_tile(set.root()));
    }

    #[test]
    fn additive_tiles_are_drawn_with_their_children() {
        let set = ground(Refine::Add);
        let mut sel = Selector::new();
        let mut out = Selection::default();
        sel.select(&set, &looking_down(300.0), &|_| true, &mut out);
        assert!(out.draws_tile(set.root()));
        assert!(out.draws.iter().any(|d| d.tile.level() == 1));
        assert!(out.draws.iter().all(|d| d.mask == 0));
    }

    #[test]
    fn tiles_outside_the_view_are_neither_drawn_nor_asked_for() {
        let set = ground(Refine::Replace);
        let mut sel = Selector::new();
        let mut out = Selection::default();
        // Low over one corner, looking straight down: most of the ground is outside the view.
        let cam = Camera::from_yaw_pitch(
            DVec3::new(64.0, 64.0, 40.0),
            0.0,
            -std::f32::consts::FRAC_PI_2 + 1e-3,
            0.6,
            0.5,
            1.0,
        );
        let view = View::perspective(&cam, 1080.0, DVec3::ZERO);
        sel.select(&set, &view, &|_| true, &mut out);
        assert!(out.culled > 0);
        let far = TileId::from_coords(Subdivision::Quadtree, 1, [1, 1, 0]).unwrap();
        assert!(!out.draws.iter().any(|d| far.contains(d.tile)));
        assert!(out.draws.len() < set.count());
    }
}
