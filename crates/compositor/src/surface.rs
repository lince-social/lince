//! Surfaces: creation, commits, buffers, frame callbacks, presentation feedback, subsurface trees.
//!
//! A commit becomes one [`SurfaceCommit`]: the state that became current, with the buffer
//! described and held, damage in both spaces, and the callbacks it asked for queued under its
//! serial. Smithay applies a synchronised subsurface's state together with its parent's and
//! calls the commit handler for each surface of that transaction, children first; those
//! commits are gathered and reported as one [`Commit`].

use std::sync::{Mutex, MutexGuard};

use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Client, Resource};
use smithay::wayland::buffer::BufferHandler;
use smithay::wayland::compositor::{
    self, BufferAssignment, CompositorClientState, CompositorHandler, CompositorState,
    RectangleKind, RegionAttributes, SubsurfaceCachedState, SurfaceAttributes, SurfaceData,
    TraversalAction,
};
use smithay::wayland::dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier};
use smithay::wayland::fractional_scale::{self, FractionalScaleHandler};
use smithay::wayland::presentation::PresentationFeedbackCachedState;
use smithay::wayland::shell::wlr_layer::LayerSurfaceData;
use smithay::wayland::shell::xdg::{
    SurfaceCachedState, XdgPopupSurfaceData, XdgToplevelSurfaceData,
};
use smithay::wayland::viewporter::ViewportCachedState;

use crate::event::{BufferUpdate, Commit, Event, SurfaceCommit, TreeEntry};
use crate::geom::{ContentGeometry, collect_damage};
use crate::state::{State, SurfaceIdCell, SurfaceRec};
use crate::types::*;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn transform_from_wl(t: wl_output::Transform) -> Transform {
    match t {
        wl_output::Transform::_90 => Transform::Rotate90,
        wl_output::Transform::_180 => Transform::Rotate180,
        wl_output::Transform::_270 => Transform::Rotate270,
        wl_output::Transform::Flipped => Transform::Flipped,
        wl_output::Transform::Flipped90 => Transform::Flipped90,
        wl_output::Transform::Flipped180 => Transform::Flipped180,
        wl_output::Transform::Flipped270 => Transform::Flipped270,
        _ => Transform::Normal,
    }
}

pub(crate) fn rect_from(r: smithay::utils::Rectangle<i32, impl Sized>) -> Rect {
    Rect::new(r.loc.x, r.loc.y, r.size.w, r.size.h)
}

pub(crate) fn region_from(attrs: &RegionAttributes) -> Region {
    Region {
        ops: attrs
            .rects
            .iter()
            .map(|(kind, r)| match kind {
                RectangleKind::Add => RegionOp::Add(rect_from(*r)),
                RectangleKind::Subtract => RegionOp::Subtract(rect_from(*r)),
            })
            .collect(),
    }
}

pub(crate) fn role_from_name(name: Option<&'static str>) -> Option<Role> {
    use smithay::wayland::{compositor::SUBSURFACE_ROLE, input_method, seat, shell};
    Some(match name? {
        shell::xdg::XDG_TOPLEVEL_ROLE => Role::Toplevel,
        shell::xdg::XDG_POPUP_ROLE => Role::Popup,
        SUBSURFACE_ROLE => Role::Subsurface,
        shell::wlr_layer::LAYER_SURFACE_ROLE => Role::Layer,
        seat::CURSOR_IMAGE_ROLE => Role::Cursor,
        crate::datadevice::DND_ICON_ROLE => Role::DragIcon,
        input_method::INPUT_POPUP_SURFACE_ROLE => Role::InputMethodPopup,
        "ext_session_lock_surface_v1" => Role::Lock,
        _ => return None,
    })
}

/// What a commit read out of the surface's current state, before buffers are resolved.
struct Raw {
    assignment: Option<BufferAssignment>,
    delta: [i32; 2],
    damage: Vec<compositor::Damage>,
    callbacks: Vec<smithay::reexports::wayland_server::protocol::wl_callback::WlCallback>,
    feedbacks: Vec<smithay::wayland::presentation::PresentationFeedbackCallback>,
    scale: i32,
    transform: Transform,
    opaque: Option<Region>,
    input: Option<Region>,
    src: Option<RectF>,
    dst: Option<[i32; 2]>,
    window_geometry: Option<Rect>,
    min_size: [i32; 2],
    max_size: [i32; 2],
    acked: Option<ConfigureSerial>,
    hotspot: Option<[i32; 2]>,
    sync: Option<ExplicitSync>,
    release_unused: Vec<SyncPoint>,
    timing: crate::timing::TimingCached,
    hints: (PresentationHint, ContentType),
}

fn read_current(
    states: &SurfaceData,
    role: Option<Role>,
    explicit_sync: bool,
    content_timing: bool,
) -> Raw {
    let mut guard = states.cached_state.get::<SurfaceAttributes>();
    let attrs = guard.current();
    let assignment = attrs.buffer.take();
    let delta = attrs
        .buffer_delta
        .take()
        .map(|p| [p.x, p.y])
        .unwrap_or([0, 0]);
    let damage = std::mem::take(&mut attrs.damage);
    let callbacks = std::mem::take(&mut attrs.frame_callbacks);
    let scale = attrs.buffer_scale.max(1);
    let transform = transform_from_wl(attrs.buffer_transform);
    let opaque = attrs.opaque_region.as_ref().map(region_from);
    let input = attrs.input_region.as_ref().map(region_from);
    drop(guard);

    let (src, dst) = {
        let mut v = states.cached_state.get::<ViewportCachedState>();
        let v = v.current();
        (
            v.src.map(|r| RectF {
                x: r.loc.x,
                y: r.loc.y,
                w: r.size.w,
                h: r.size.h,
            }),
            v.dst.map(|s| [s.w, s.h]),
        )
    };
    let feedbacks = std::mem::take(
        &mut states
            .cached_state
            .get::<PresentationFeedbackCachedState>()
            .current()
            .callbacks,
    );

    let mut window_geometry = None;
    let mut min_size = [0, 0];
    let mut max_size = [0, 0];
    let mut acked = None;
    let mut hotspot = None;
    match role {
        Some(Role::Toplevel) | Some(Role::Popup) => {
            let mut c = states.cached_state.get::<SurfaceCachedState>();
            let c = c.current();
            window_geometry = c.geometry.map(rect_from);
            min_size = [c.min_size.w, c.min_size.h];
            max_size = [c.max_size.w, c.max_size.h];
            if role == Some(Role::Toplevel) {
                acked = states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .and_then(|d| lock(d).current_serial)
                    .map(|s| ConfigureSerial(s.into()));
            } else {
                acked = states
                    .data_map
                    .get::<XdgPopupSurfaceData>()
                    .and_then(|d| lock(d).current_serial)
                    .map(|s| ConfigureSerial(s.into()));
            }
        }
        Some(Role::Layer) => {
            acked = states
                .data_map
                .get::<LayerSurfaceData>()
                .and_then(|d| lock(d).configure_serial)
                .map(|s| ConfigureSerial(s.into()));
        }
        Some(Role::Cursor) => {
            hotspot = states
                .data_map
                .get::<smithay::input::pointer::CursorImageSurfaceData>()
                .map(|d| {
                    let h = lock(d).hotspot;
                    [h.x, h.y]
                });
        }
        _ => {}
    }
    let (sync, release_unused) = match explicit_sync {
        true => states
            .cached_state
            .get::<crate::syncobj::SyncCached>()
            .current()
            .take_delivery(),
        false => (None, Vec::new()),
    };
    let timing = match content_timing {
        true => std::mem::take(
            states
                .cached_state
                .get::<crate::timing::TimingCached>()
                .current(),
        ),
        false => Default::default(),
    };
    let hints = crate::tearing::current_hints(states);
    Raw {
        assignment,
        delta,
        damage,
        callbacks,
        feedbacks,
        scale,
        transform,
        opaque,
        input,
        src,
        dst,
        window_geometry,
        min_size,
        max_size,
        acked,
        hotspot,
        sync,
        release_unused,
        timing,
        hints,
    }
}

impl State {
    /// Turns the surface's newly current state into a [`SurfaceCommit`], and says whether the
    /// commit changed what its window's tree reports (a buffer appeared or went away, a new
    /// size, a new window geometry). An ordinary new frame changes none of these.
    fn build_commit(
        &mut self,
        id: SurfaceId,
        surface: &WlSurface,
    ) -> Option<(SurfaceCommit, bool)> {
        let role = {
            let rec = self.surfaces.get_mut(&id)?;
            if rec.role.is_none() {
                rec.role = role_from_name(compositor::get_role(surface));
            }
            rec.role
        };
        let (explicit_sync, content_timing) =
            (self.config.explicit_sync, self.config.content_timing);
        let raw = compositor::with_states(surface, |states| {
            read_current(states, role, explicit_sync, content_timing)
        });

        let candidate = BufferId(self.next_id());
        let (update, prev_size) = {
            let prev = self.surfaces.get(&id)?.buffer;
            let update = match raw.assignment {
                None => BufferUpdate::Unchanged,
                Some(BufferAssignment::Removed) => BufferUpdate::Removed,
                Some(BufferAssignment::NewBuffer(b)) => match self.buffers.attach(&b, candidate) {
                    Some(buf) => BufferUpdate::New(buf),
                    None => {
                        b.release();
                        BufferUpdate::Removed
                    }
                },
            };
            (update, prev.map(|(_, s)| s))
        };

        let rec = self.surfaces.get_mut(&id)?;
        let had_buffer = rec.buffer.is_some();
        rec.serial += 1;
        let serial = rec.serial;
        match &update {
            BufferUpdate::Unchanged => {}
            BufferUpdate::Removed => rec.buffer = None,
            BufferUpdate::New(b) => rec.buffer = Some((b.id, [b.width as i32, b.height as i32])),
        }
        let buffer_size = rec.buffer.map(|(_, s)| s).unwrap_or([0, 0]);
        let geo = ContentGeometry {
            buffer: buffer_size,
            scale: raw.scale,
            transform: raw.transform,
            src: raw.src,
            dst: raw.dst,
        };
        if raw.src.is_some() && rec.buffer.is_some() {
            let [cw, ch] = geo.content_size();
            compositor::with_states(surface, |states| {
                smithay::wayland::viewporter::ensure_viewport_valid(states, (cw, ch).into())
            });
        }
        let key = (raw.scale, raw.transform, raw.src, raw.dst);
        let size = if rec.buffer.is_some() {
            geo.surface_size()
        } else {
            [0, 0]
        };

        let full = match &update {
            BufferUpdate::New(b) => prev_size != Some([b.width as i32, b.height as i32]),
            _ => false,
        } || (rec.buffer.is_some() && key != rec.geometry_key);
        rec.geometry_key = key;

        let (damage_surface, damage_buffer) = if rec.buffer.is_none() {
            (Damage::None, Damage::None)
        } else if full {
            (Damage::Full, Damage::Full)
        } else {
            let mut ds = Vec::new();
            let mut db = Vec::new();
            for d in &raw.damage {
                match d {
                    compositor::Damage::Surface(r) => {
                        let r = rect_from(*r);
                        ds.push(r);
                        db.extend(geo.surface_to_buffer(r));
                    }
                    compositor::Damage::Buffer(r) => {
                        let r = rect_from(*r);
                        db.push(r);
                        ds.extend(geo.buffer_to_surface(r));
                    }
                }
            }
            (
                collect_damage(ds, Rect::new(0, 0, size[0], size[1])),
                collect_damage(db, Rect::new(0, 0, buffer_size[0], buffer_size[1])),
            )
        };

        let structural = rec.size != size
            || rec.window_geometry != raw.window_geometry
            || had_buffer != rec.buffer.is_some();
        let opaque_changed = rec.opaque != raw.opaque;
        if opaque_changed {
            rec.opaque = raw.opaque.clone();
        }
        rec.size = size;
        rec.input = raw.input.clone();
        rec.window_geometry = raw.window_geometry;
        let wants_frame = !raw.callbacks.is_empty();
        rec.frame_callbacks
            .extend(raw.callbacks.into_iter().map(|cb| (serial, cb)));
        let wants_feedback = !raw.feedbacks.is_empty();
        if wants_feedback {
            rec.feedbacks.push((serial, raw.feedbacks));
        }

        Some((
            SurfaceCommit {
                surface: id,
                serial: CommitSerial(serial),
                role,
                buffer: update,
                buffer_size,
                buffer_scale: raw.scale,
                buffer_transform: raw.transform,
                viewport_src: raw.src,
                viewport_dst: raw.dst,
                size,
                offset: raw.delta,
                damage_surface,
                damage_buffer,
                opaque: raw.opaque,
                opaque_changed,
                input: raw.input,
                wants_frame,
                frame_callbacks: rec.frame_callbacks.len() as u32,
                wants_feedback,
                window_geometry: raw.window_geometry,
                acked_configure: raw.acked,
                min_size: raw.min_size,
                max_size: raw.max_size,
                cursor_hotspot: raw.hotspot,
                sync: raw.sync,
                release_unused: raw.release_unused,
                target_time: raw.timing.target,
                fifo_barrier: raw.timing.set_barrier,
                fifo_wait: raw.timing.wait_barrier,
                presentation_hint: raw.hints.0,
                content_type: raw.hints.1,
            },
            structural,
        ))
    }

    /// Reports the group gathered so far as one [`Commit`].
    pub(crate) fn close_group(&mut self) {
        if !self.pending_group.is_empty() {
            let surfaces = std::mem::take(&mut self.pending_group);
            let captured: Vec<SurfaceId> = if self.capture.active() {
                surfaces.iter().map(|s| s.surface).collect()
            } else {
                Vec::new()
            };
            self.emit(Event::Commit(Commit { surfaces }));
            for id in captured {
                self.capture_source_changed(CaptureSource::Window(id));
            }
        }
    }

    /// Recomputes the flattened tree of a root and reports it when it changed.
    /// Runs at every commit that closes a group, so it allocates only when the tree changed.
    pub(crate) fn refresh_tree(&mut self, root: SurfaceId) {
        let Some(wl) = self.wl(root) else {
            self.trees.remove(&root);
            return;
        };
        let mut scratch = std::mem::take(&mut self.tree_scratch);
        scratch.clear();
        flatten_tree_into(&wl, &mut scratch);
        if self.trees.get(&root).map(Vec::as_slice) != Some(scratch.as_slice()) {
            let entries = scratch.clone();
            self.trees.insert(root, entries.clone());
            self.emit(Event::TreeChanged { root, entries });
            self.mark_window(root);
        }
        self.tree_scratch = scratch;
    }

    /// Mapped or unmapped, for the roles that map.
    pub(crate) fn update_mapping(&mut self, id: SurfaceId) {
        let Some(rec) = self.surfaces.get(&id) else {
            return;
        };
        let Some(role) = rec.role else { return };
        if !matches!(
            role,
            Role::Toplevel | Role::Popup | Role::Layer | Role::Lock
        ) {
            return;
        }
        let has_buffer = rec.buffer.is_some();
        let mapped = rec.mapped;
        if !mapped && has_buffer {
            if let Some(r) = self.surfaces.get_mut(&id) {
                r.mapped = true;
            }
            self.emit(Event::Mapped { surface: id, role });
            self.role_mapped(id, role);
        } else if mapped && !has_buffer {
            if let Some(r) = self.surfaces.get_mut(&id) {
                r.mapped = false;
            }
            self.emit(Event::Unmapped { surface: id, role });
            self.role_unmapped(id, role);
        }
    }

    /// Sends `wl_callback.done` for every waiting frame callback of a surface.
    pub(crate) fn frame_done(&mut self, id: SurfaceId, time_ms: u32) {
        if let Some(rec) = self.surfaces.get_mut(&id) {
            for (_, cb) in rec.frame_callbacks.drain(..) {
                cb.done(time_ms);
            }
        }
    }

    /// Content up to `through` was shown: frame callbacks of those commits are done, their
    /// feedback presented (the newest) or discarded (superseded ones).
    pub(crate) fn presented(&mut self, id: SurfaceId, through: CommitSerial, info: &PresentInfo) {
        let output = self.outputs.get(&info.output).map(|o| o.output.clone());
        let Some(rec) = self.surfaces.get_mut(&id) else {
            return;
        };
        let time_ms = info.time.as_millis() as u32;
        let mut kept = Vec::new();
        for (serial, cb) in rec.frame_callbacks.drain(..) {
            if serial <= through.0 {
                cb.done(time_ms);
            } else {
                kept.push((serial, cb));
            }
        }
        rec.frame_callbacks = kept;

        let refresh = if info.refresh_ns == 0 {
            smithay::wayland::presentation::Refresh::Unknown
        } else if info.variable_refresh {
            smithay::wayland::presentation::Refresh::variable(std::time::Duration::from_nanos(
                u64::from(info.refresh_ns),
            ))
        } else {
            smithay::wayland::presentation::Refresh::fixed(std::time::Duration::from_nanos(
                u64::from(info.refresh_ns),
            ))
        };
        let mut flags = smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind::empty();
        {
            use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind;
            if info.flags.vsync {
                flags |= Kind::Vsync;
            }
            if info.flags.hw_clock {
                flags |= Kind::HwClock;
            }
            if info.flags.hw_completion {
                flags |= Kind::HwCompletion;
            }
            if info.flags.zero_copy {
                flags |= Kind::ZeroCopy;
            }
        }
        let newest = rec
            .feedbacks
            .iter()
            .filter(|(s, _)| *s <= through.0)
            .map(|(s, _)| *s)
            .max();
        let mut kept = Vec::new();
        for (serial, cbs) in rec.feedbacks.drain(..) {
            if serial > through.0 {
                kept.push((serial, cbs));
            } else if let (true, Some(output)) = (Some(serial) == newest, &output) {
                for cb in cbs {
                    cb.presented(output, info.time, refresh, info.seq, flags);
                }
            } else {
                for cb in cbs {
                    cb.discarded();
                }
            }
        }
        rec.feedbacks = kept;
    }

    /// Content up to `through` will never be shown: its feedback is discarded.
    pub(crate) fn discarded(&mut self, id: SurfaceId, through: CommitSerial) {
        let Some(rec) = self.surfaces.get_mut(&id) else {
            return;
        };
        rec.feedbacks.retain_mut(|(serial, cbs)| {
            if *serial <= through.0 {
                for cb in cbs.drain(..) {
                    cb.discarded();
                }
                false
            } else {
                true
            }
        });
    }

    /// Creates the dmabuf global, or replaces its default feedback.
    /// Per-surface feedback (`get_surface_feedback`): `tranches` go first, before the default
    /// ones (a plane's formats flagged scan-out while the surface could be scanned out
    /// directly); `None` returns the surface to the default feedback.
    pub(crate) fn set_surface_dmabuf_feedback(
        &mut self,
        id: SurfaceId,
        tranches: Option<Vec<DmabufTranche>>,
    ) -> Result<(), Error> {
        let Some(cfg) = self.config.dmabuf.clone() else {
            return Ok(());
        };
        let feedback = match &tranches {
            Some(t) => {
                let mut c = cfg.clone();
                c.tranches = t
                    .iter()
                    .cloned()
                    .chain(cfg.tranches.iter().cloned())
                    .collect();
                crate::state::build_feedback(&c)?
            }
            None => crate::state::build_feedback(&cfg)?,
        };
        match tranches {
            Some(_) => self.surface_feedback.insert(id, feedback.clone()),
            None => self.surface_feedback.remove(&id),
        };
        if let Some(wl) = self.wl(id) {
            compositor::with_states(&wl, |states| {
                if let Some(f) =
                    smithay::wayland::dmabuf::SurfaceDmabufFeedbackState::from_states(states)
                {
                    f.set_feedback(&feedback);
                }
            });
        }
        Ok(())
    }

    pub(crate) fn set_dmabuf_feedback(&mut self, config: DmabufConfig) -> Result<(), Error> {
        let feedback = crate::state::build_feedback(&config)?;
        match &self.dmabuf_global {
            Some(global) => self.dmabuf.set_default_feedback(global, &feedback),
            None => {
                let global = self
                    .dmabuf
                    .create_global_with_default_feedback::<State>(&self.dh, &feedback);
                self.dmabuf_global = Some(global);
            }
        }
        self.config.dmabuf = Some(config);
        Ok(())
    }

    /// Tells a surface (and its subsurfaces) its preferred scale: fractional where bound,
    /// integer (`wl_surface.preferred_buffer_scale`, rounded up) otherwise.
    pub(crate) fn send_scale(&mut self, id: SurfaceId, scale: f64) {
        let Some(wl) = self.wl(id) else { return };
        let mut ids = Vec::new();
        compositor::with_surface_tree_downward(
            &wl,
            (),
            |_, _, _| TraversalAction::DoChildren(()),
            |s, states, _| {
                fractional_scale::with_fractional_scale(states, |fs| fs.set_preferred_scale(scale));
                compositor::send_surface_state(
                    s,
                    states,
                    scale.ceil().max(1.0) as i32,
                    smithay::utils::Transform::Normal,
                );
                if let Some(c) = states.data_map.get::<SurfaceIdCell>() {
                    ids.push(c.0);
                }
            },
            |_, _, _| true,
        );
        for i in ids {
            if let Some(r) = self.surfaces.get_mut(&i) {
                r.scale = Some(scale);
            }
        }
    }

    /// The scale a new surface is told before its first configure.
    pub(crate) fn initial_scale(&self, id: SurfaceId) -> f64 {
        self.surfaces
            .get(&id)
            .and_then(|r| r.scale)
            .unwrap_or(self.config.default_scale)
    }
}

/// Every surface of a subsurface tree in paint order with its offset from the root, appended
/// to `out`.
pub(crate) fn flatten_tree_into(root: &WlSurface, out: &mut Vec<TreeEntry>) {
    let root_id = root.id();
    compositor::with_surface_tree_upward(
        root,
        [0i32, 0i32],
        |s, states, parent_offset| {
            let offset = own_offset(s.id() == root_id, states, *parent_offset);
            TraversalAction::DoChildren(offset)
        },
        |s, states, parent_offset| {
            let offset = own_offset(s.id() == root_id, states, *parent_offset);
            if let Some(c) = states.data_map.get::<SurfaceIdCell>() {
                out.push(TreeEntry {
                    surface: c.0,
                    offset,
                });
            }
        },
        |_, _, _| true,
    );
}

fn own_offset(is_root: bool, states: &SurfaceData, parent: [i32; 2]) -> [i32; 2] {
    if is_root || states.role != Some(compositor::SUBSURFACE_ROLE) {
        return parent;
    }
    let loc = states
        .cached_state
        .get::<SubsurfaceCachedState>()
        .current()
        .location;
    [parent[0] + loc.x, parent[1] + loc.y]
}

impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        static FALLBACK: std::sync::OnceLock<CompositorClientState> = std::sync::OnceLock::new();
        if let Some(d) = client.get_data::<crate::state::ClientState>() {
            return &d.compositor;
        }
        if let Some(d) = client.get_data::<smithay::xwayland::XWaylandClientData>() {
            return &d.compositor_state;
        }
        FALLBACK.get_or_init(CompositorClientState::default)
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        let id = SurfaceId(self.next_id());
        compositor::with_states(surface, |s| {
            s.data_map
                .insert_if_missing_threadsafe(|| SurfaceIdCell(id));
        });
        let client = surface
            .client()
            .and_then(|c| self.client_id(&c))
            .unwrap_or(ClientId(0));
        self.surface_by_object.insert(surface.id(), id);
        self.surfaces.insert(
            id,
            SurfaceRec {
                wl: surface.clone(),
                client,
                role: None,
                serial: 0,
                buffer: None,
                geometry_key: (1, Transform::Normal, None, None),
                frame_callbacks: Vec::new(),
                feedbacks: Vec::new(),
                mapped: false,
                scale: None,
                outputs: Vec::new(),
                size: [0, 0],
                input: None,
                window_geometry: None,
                opaque: None,
            },
        );
        self.emit(Event::SurfaceCreated {
            surface: id,
            client,
        });
    }

    fn new_subsurface(&mut self, surface: &WlSurface, parent: &WlSurface) {
        if let Some(id) = State::id_of(surface) {
            if let Some(r) = self.surfaces.get_mut(&id) {
                r.role = Some(Role::Subsurface);
            }
            if let Some(scale) = State::id_of(parent)
                .and_then(|p| self.surfaces.get(&p))
                .and_then(|r| r.scale)
            {
                self.send_scale(id, scale);
            }
        }
        if let Some(root) = State::id_of(&State::subsurface_root(parent)) {
            self.dirty_trees.insert(root);
        }
    }

    fn commit(&mut self, surface: &WlSurface) {
        let Some(id) = State::id_of(surface) else {
            return;
        };
        if self
            .surfaces
            .get(&id)
            .map(|r| r.role.is_none())
            .unwrap_or(false)
        {
            let role = role_from_name(compositor::get_role(surface));
            if let Some(r) = self.surfaces.get_mut(&id) {
                r.role = role;
            }
        }
        self.role_commit(id);

        let had_content = self.surfaces.get(&id).is_some_and(|r| r.buffer.is_some());
        if let Some((sc, structural)) = self.build_commit(id, surface) {
            self.pending_group.push(sc);
            if structural {
                self.mark_window(id);
            }
        }
        let has_content = self.surfaces.get(&id).is_some_and(|r| r.buffer.is_some());
        if had_content != has_content {
            self.content_outputs(id, has_content);
        }
        self.update_mapping(id);
        self.role_after_commit(id);

        if !compositor::is_sync_subsurface(surface) {
            self.close_group();
            if let Some(root) = State::id_of(&State::subsurface_root(surface)) {
                self.dirty_trees.remove(&root);
                self.refresh_tree(root);
            }
        }
    }

    fn destroyed(&mut self, surface: &WlSurface) {
        // After a disconnect the backend can report the surface as dead before
        // invoking this callback. Its object ID still identifies the original
        // surface, even if another client uses the same protocol number.
        let Some(id) = self.surface_by_object.remove(&surface.id()) else {
            return;
        };
        self.x11_surface_destroyed(id);
        if let Some(parent) = compositor::get_parent(surface)
            && let Some(root) = State::id_of(&State::subsurface_root(&parent))
        {
            self.dirty_trees.insert(root);
        }
        self.role_destroyed(id);
        if let Some(rec) = self.surfaces.remove(&id) {
            for (_, cbs) in rec.feedbacks {
                for cb in cbs {
                    cb.discarded();
                }
            }
        }
        self.window_trees.remove(&id);
        self.trees.remove(&id);
        self.dirty_trees.remove(&id);
        self.window_popups.remove(&id);
        self.popup_constraints.remove(&id);
        self.surface_feedback.remove(&id);
        if self.keyboard_target == Some(id) {
            self.keyboard_target = None;
        }
        if self.pointer_target == Some(id) {
            self.pointer_target = None;
        }
        if !self.active_constraints.contains_key(&id) {
            self.constrained.remove(&id);
        }
        self.emit(Event::SurfaceDestroyed { surface: id });
    }
}

impl BufferHandler for State {
    fn buffer_destroyed(&mut self, buffer: &WlBuffer) {
        if let Some(id) = self.buffers.destroyed(buffer) {
            self.emit(Event::BufferDestroyed { buffer: id });
        }
    }
}

impl DmabufHandler for State {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf
    }

    fn new_surface_feedback(
        &mut self,
        surface: &WlSurface,
        _global: &DmabufGlobal,
    ) -> Option<smithay::wayland::dmabuf::DmabufFeedback> {
        if self.surface_feedback.is_empty() {
            return None;
        }
        let id = self.surface_by_object.get(&surface.id())?;
        self.surface_feedback.get(id).cloned()
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: smithay::backend::allocator::dmabuf::Dmabuf,
        notifier: ImportNotifier,
    ) {
        use smithay::backend::allocator::Buffer as _;
        let format = dmabuf.format();
        let advertised = self.config.dmabuf.as_ref().is_some_and(|c| {
            c.formats
                .get(&(format.code as u32))
                .is_some_and(|mods| mods.contains(&u64::from(format.modifier)))
        });
        let size = dmabuf.size();
        if advertised && size.w > 0 && size.h > 0 && size.w <= 16384 && size.h <= 16384 {
            let _ = notifier.successful::<State>();
        } else {
            notifier.failed();
        }
    }
}

impl FractionalScaleHandler for State {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let Some(id) = State::id_of(&surface) else {
            return;
        };
        let scale = self.initial_scale(id);
        compositor::with_states(&surface, |states| {
            fractional_scale::with_fractional_scale(states, |fs| fs.set_preferred_scale(scale));
        });
    }
}
