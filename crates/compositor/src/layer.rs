//! Layer-shell: bars, backgrounds, launchers and notifications from other programs, and the
//! usable area their exclusive zones leave on each output (`05m` §3, §10).
//!
//! Arrangement of one output, in logical coordinates of that output:
//! 1. surfaces with an exclusive zone, by layer from overlay down and by creation, are placed in
//!    the area still usable and shrink it on the edge they are anchored to;
//! 2. surfaces with a zone of 0 are placed in what is left;
//! 3. surfaces with a zone of −1 are placed in the whole output.
//!
//! A surface anchored to two opposite edges with a size of 0 on that axis is stretched to the
//! area less its margins. A zone counts only for a surface anchored to one edge, or to one edge
//! and both of its neighbours, and only while the surface is mapped.

use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::wayland::compositor;
use smithay::wayland::shell::wlr_layer::{
    self, Anchor, LayerSurface, LayerSurfaceCachedState, LayerSurfaceData, WlrLayerShellHandler,
    WlrLayerShellState,
};
use smithay::wayland::shell::xdg::PopupSurface;

use crate::event::Event;
use crate::state::{LayerRec, State};
use crate::surface::lock;
use crate::types::*;

/// The client's wishes for one layer surface, as committed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerWish {
    pub size: [i32; 2],
    pub anchor: (bool, bool, bool, bool),
    /// > 0 exclusive, 0 neutral, < 0 ignores other zones.
    pub zone: i32,
    pub margin: [i32; 4],
}

/// Which edge an exclusive zone pushes from, if any.
pub fn exclusive_edge(w: &LayerWish) -> Option<usize> {
    let (t, b, l, r) = w.anchor;
    match (t, b, l, r) {
        (true, false, false, false) | (true, false, true, true) => Some(0),
        (false, true, false, false) | (false, true, true, true) => Some(2),
        (false, false, true, false) | (true, true, true, false) => Some(3),
        (false, false, false, true) | (true, true, false, true) => Some(1),
        _ => None,
    }
}

/// Size and position of a layer surface inside `area`.
pub fn place(w: &LayerWish, area: Rect) -> Rect {
    let (t, b, l, r) = w.anchor;
    let [mt, mr, mb, ml] = w.margin;
    let width = if w.size[0] == 0 && l && r {
        (area.w - ml - mr).max(0)
    } else {
        w.size[0]
    };
    let height = if w.size[1] == 0 && t && b {
        (area.h - mt - mb).max(0)
    } else {
        w.size[1]
    };
    let x = match (l, r) {
        (true, true) => area.x + ml + ((area.w - ml - mr) - width) / 2,
        (true, false) => area.x + ml,
        (false, true) => area.x + area.w - mr - width,
        (false, false) => area.x + (area.w - width) / 2,
    };
    let y = match (t, b) {
        (true, true) => area.y + mt + ((area.h - mt - mb) - height) / 2,
        (true, false) => area.y + mt,
        (false, true) => area.y + area.h - mb - height,
        (false, false) => area.y + (area.h - height) / 2,
    };
    Rect::new(x, y, width, height)
}

/// Shrinks `area` by an exclusive zone on `edge` (0 top, 1 right, 2 bottom, 3 left).
pub fn shrink(area: Rect, edge: usize, w: &LayerWish) -> Rect {
    let [mt, mr, mb, ml] = w.margin;
    let mut a = area;
    match edge {
        0 => {
            let d = (w.zone + mt).clamp(0, a.h);
            a.y += d;
            a.h -= d;
        }
        2 => a.h -= (w.zone + mb).clamp(0, a.h),
        3 => {
            let d = (w.zone + ml).clamp(0, a.w);
            a.x += d;
            a.w -= d;
        }
        _ => a.w -= (w.zone + mr).clamp(0, a.w),
    }
    a
}

/// One output's arrangement: where each surface goes, and the usable area.
pub fn arrange(output: Rect, surfaces: &[(Layer, u64, bool, LayerWish)]) -> (Vec<Rect>, Rect) {
    let mut placed = vec![Rect::default(); surfaces.len()];
    let mut order: Vec<usize> = (0..surfaces.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(surfaces[i].0), surfaces[i].1));
    let mut usable = output;
    for &i in &order {
        let (_, _, mapped, w) = &surfaces[i];
        if w.zone > 0 {
            placed[i] = place(w, usable);
            if *mapped && let Some(edge) = exclusive_edge(w) {
                usable = shrink(usable, edge, w);
            }
        }
    }
    for &i in &order {
        let w = &surfaces[i].3;
        if w.zone == 0 {
            placed[i] = place(w, usable);
        } else if w.zone < 0 {
            placed[i] = place(w, output);
        }
    }
    (placed, usable)
}

fn wish_of(cached: &LayerSurfaceCachedState) -> LayerWish {
    let a = cached.anchor;
    LayerWish {
        size: [cached.size.w, cached.size.h],
        anchor: (
            a.contains(Anchor::TOP),
            a.contains(Anchor::BOTTOM),
            a.contains(Anchor::LEFT),
            a.contains(Anchor::RIGHT),
        ),
        zone: i32::from(cached.exclusive_zone),
        margin: [
            cached.margin.top,
            cached.margin.right,
            cached.margin.bottom,
            cached.margin.left,
        ],
    }
}

fn layer_kind(l: wlr_layer::Layer) -> Layer {
    match l {
        wlr_layer::Layer::Background => Layer::Background,
        wlr_layer::Layer::Bottom => Layer::Bottom,
        wlr_layer::Layer::Top => Layer::Top,
        wlr_layer::Layer::Overlay => Layer::Overlay,
    }
}

fn keyboard_of(k: wlr_layer::KeyboardInteractivity) -> KeyboardInteractivity {
    match k {
        wlr_layer::KeyboardInteractivity::Exclusive => KeyboardInteractivity::Exclusive,
        wlr_layer::KeyboardInteractivity::OnDemand => KeyboardInteractivity::OnDemand,
        wlr_layer::KeyboardInteractivity::None => KeyboardInteractivity::None,
    }
}

impl State {
    /// Arranges one output's layer surfaces; configures the ones whose size changed, reports
    /// placements and the usable area.
    pub(crate) fn arrange_output(&mut self, output: OutputId) {
        let Some(out) = self.outputs.get(&output) else {
            return;
        };
        let [w, h] = out.desc.logical_size();
        let full = Rect::new(0, 0, w, h);
        let mut ids: Vec<SurfaceId> = self
            .layers
            .iter()
            .filter(|(_, l)| l.output == Some(output))
            .map(|(id, _)| *id)
            .collect();
        ids.sort_by_key(|id| self.layers.get(id).map(|l| l.order).unwrap_or(0));
        let mut inputs = Vec::with_capacity(ids.len());
        let mut extra = Vec::with_capacity(ids.len());
        for id in &ids {
            let Some(l) = self.layers.get(id) else {
                continue;
            };
            let (cached, kb, kind) = compositor::with_states(l.layer.wl_surface(), |s| {
                let mut c = s.cached_state.get::<LayerSurfaceCachedState>();
                let c = *c.current();
                (c, c.keyboard_interactivity, c.layer)
            });
            let mapped = self.surfaces.get(id).is_some_and(|r| r.mapped);
            inputs.push((layer_kind(kind), l.order, mapped, wish_of(&cached)));
            extra.push((keyboard_of(kb), layer_kind(kind)));
        }
        let (placed, usable) = arrange(full, &inputs);
        for (i, id) in ids.iter().enumerate() {
            let rect = placed[i];
            let (keyboard, kind) = extra[i];
            let zone = inputs[i].3.zone;
            let Some(l) = self.layers.get_mut(id) else {
                continue;
            };
            l.kind = kind;
            let size = [rect.w, rect.h];
            let initial_sent = compositor::with_states(l.layer.wl_surface(), |s| {
                s.data_map
                    .get::<LayerSurfaceData>()
                    .map(|d| lock(d).initial_configure_sent)
                    .unwrap_or(false)
            });
            if initial_sent && l.configured_size != Some(size) {
                l.configured_size = Some(size);
                l.layer
                    .with_pending_state(|s| s.size = Some((size[0], size[1]).into()));
                l.layer.send_pending_configure();
            }
            if l.placed != Some(rect) {
                l.placed = Some(rect);
                self.emit(Event::LayerPlaced {
                    surface: *id,
                    output,
                    layer: kind,
                    rect,
                    keyboard,
                    exclusive_zone: zone,
                });
            }
        }
        if let Some(out) = self.outputs.get_mut(&output)
            && out.usable != usable
        {
            out.usable = usable;
            self.emit(Event::UsableAreaChanged {
                output,
                area: usable,
            });
        }
    }

    /// The initial configure of a layer surface: its size inside the current arrangement.
    pub(crate) fn layer_commit(&mut self, id: SurfaceId) {
        let Some(l) = self.layers.get(&id) else {
            return;
        };
        let initial_sent = compositor::with_states(l.layer.wl_surface(), |s| {
            s.data_map
                .get::<LayerSurfaceData>()
                .map(|d| lock(d).initial_configure_sent)
                .unwrap_or(false)
        });
        if initial_sent {
            return;
        }
        let Some(output) = l
            .output
            .or(self.active_output)
            .or_else(|| self.outputs.keys().min().copied())
        else {
            l.layer.send_close();
            return;
        };
        if let Some(l) = self.layers.get_mut(&id) {
            l.output = Some(output);
        }
        let scale = self
            .outputs
            .get(&output)
            .map(|o| o.desc.scale)
            .unwrap_or(self.config.default_scale);
        self.send_scale(id, scale);
        self.arrange_output(output);
        let Some(l) = self.layers.get_mut(&id) else {
            return;
        };
        let rect = l.placed.unwrap_or_default();
        l.configured_size = Some([rect.w, rect.h]);
        l.layer
            .with_pending_state(|s| s.size = Some((rect.w, rect.h).into()));
        l.layer.send_configure();
    }

    pub(crate) fn layer_unmapped(&mut self, id: SurfaceId) {
        let Some(l) = self.layers.get_mut(&id) else {
            return;
        };
        compositor::with_states(l.layer.wl_surface(), |s| {
            if let Some(d) = s.data_map.get::<LayerSurfaceData>() {
                lock(d).initial_configure_sent = false;
            }
        });
        l.configured_size = None;
        if let Some(out) = l.output {
            self.dirty_outputs.insert(out);
        }
    }

    pub(crate) fn layer_destroyed_id(&mut self, id: SurfaceId) {
        if let Some(l) = self.layers.remove(&id) {
            if let Some(out) = l.output {
                self.dirty_outputs.insert(out);
            }
            self.emit(Event::LayerDestroyed { surface: id });
        }
    }
}

impl WlrLayerShellHandler for State {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        output: Option<WlOutput>,
        layer: wlr_layer::Layer,
        namespace: String,
    ) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        if let Some(r) = self.surfaces.get_mut(&id) {
            r.role = Some(Role::Layer);
        }
        let output = output
            .as_ref()
            .and_then(|o| self.output_of(o))
            .or(self.active_output)
            .or_else(|| self.outputs.keys().min().copied());
        let order = self.next_id();
        let kind = layer_kind(layer);
        self.layers.insert(
            id,
            LayerRec {
                layer: surface,
                output,
                kind,
                order,
                placed: None,
                configured_size: None,
            },
        );
        if let Some(output) = output {
            self.emit(Event::LayerCreated {
                surface: id,
                output,
                layer: kind,
                namespace,
            });
        }
    }

    fn new_popup(&mut self, parent: LayerSurface, popup: PopupSurface) {
        let (Some(p), Some(c)) = (
            State::id_of(parent.wl_surface()),
            State::id_of(popup.wl_surface()),
        ) else {
            return;
        };
        self.popup_parent_set(c, p);
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        let Some(id) = State::id_of(surface.wl_surface()) else {
            return;
        };
        if self.surfaces.get(&id).is_some_and(|r| r.mapped) {
            if let Some(r) = self.surfaces.get_mut(&id) {
                r.mapped = false;
            }
            self.emit(Event::Unmapped {
                surface: id,
                role: Role::Layer,
            });
        }
        self.layer_destroyed_id(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wish(size: [i32; 2], anchor: (bool, bool, bool, bool), zone: i32) -> LayerWish {
        LayerWish {
            size,
            anchor,
            zone,
            margin: [0; 4],
        }
    }

    #[test]
    fn top_bar_reserves_its_edge() {
        let out = Rect::new(0, 0, 1920, 1080);
        let bar = wish([0, 32], (true, false, true, true), 32);
        let (placed, usable) = arrange(out, &[(Layer::Top, 1, true, bar)]);
        assert_eq!(placed[0], Rect::new(0, 0, 1920, 32));
        assert_eq!(usable, Rect::new(0, 32, 1920, 1048));
    }

    #[test]
    fn unmapped_zone_does_not_count() {
        let out = Rect::new(0, 0, 1920, 1080);
        let bar = wish([0, 32], (true, false, true, true), 32);
        let (_, usable) = arrange(out, &[(Layer::Top, 1, false, bar)]);
        assert_eq!(usable, out);
    }

    #[test]
    fn zones_stack_and_neutral_surfaces_respect_them() {
        let out = Rect::new(0, 0, 1000, 800);
        let top = wish([0, 30], (true, false, true, true), 30);
        let left = wish([40, 0], (true, true, true, false), 40);
        let note = wish([200, 100], (true, false, false, true), 0);
        let wall = wish([0, 0], (true, true, true, true), -1);
        let (placed, usable) = arrange(
            out,
            &[
                (Layer::Top, 1, true, top),
                (Layer::Top, 2, true, left),
                (Layer::Overlay, 3, true, note),
                (Layer::Background, 4, true, wall),
            ],
        );
        assert_eq!(usable, Rect::new(40, 30, 960, 770));
        assert_eq!(placed[1], Rect::new(0, 30, 40, 770));
        assert_eq!(placed[2], Rect::new(800, 30, 200, 100));
        assert_eq!(placed[3], out);
    }

    #[test]
    fn corner_anchored_zone_is_ignored() {
        let out = Rect::new(0, 0, 1000, 800);
        let corner = wish([100, 100], (true, false, true, false), 50);
        let (placed, usable) = arrange(out, &[(Layer::Top, 1, true, corner)]);
        assert_eq!(usable, out);
        assert_eq!(placed[0], Rect::new(0, 0, 100, 100));
    }

    #[test]
    fn margins_offset_and_stretch() {
        let out = Rect::new(0, 0, 1000, 800);
        let mut bar = wish([0, 20], (false, true, true, true), 20);
        bar.margin = [0, 10, 5, 10];
        let (placed, usable) = arrange(out, &[(Layer::Bottom, 1, true, bar)]);
        assert_eq!(placed[0], Rect::new(10, 775, 980, 20));
        assert_eq!(usable, Rect::new(0, 0, 1000, 775));
    }
}
