//! The state Smithay dispatches into: every global, the records the compositor keeps per surface
//! and role, and the event list the caller drains.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use smithay::input::{Seat, SeatState};
use smithay::output::Output;
use smithay::reexports::wayland_server::backend::{
    ClientData, ClientId as WlClientId, DisconnectReason,
};
use smithay::reexports::wayland_server::protocol::wl_callback::WlCallback;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{Client, DisplayHandle, Resource};
use smithay::wayland::compositor::{self, CompositorClientState, CompositorState};
use smithay::wayland::cursor_shape::CursorShapeManagerState;
use smithay::wayland::dmabuf::{DmabufFeedbackBuilder, DmabufGlobal, DmabufState};
use smithay::wayland::fractional_scale::FractionalScaleManagerState;
use smithay::wayland::idle_inhibit::IdleInhibitManagerState;
use smithay::wayland::keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitState;
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::pointer_constraints::PointerConstraintsState;
use smithay::wayland::pointer_gestures::PointerGesturesState;
use smithay::wayland::presentation::{PresentationFeedbackCallback, PresentationState};
use smithay::wayland::relative_pointer::RelativePointerManagerState;
use smithay::wayland::selection::primary_selection::PrimarySelectionState;
use smithay::wayland::session_lock::{SessionLockManagerState, SessionLocker};
use smithay::wayland::shell::wlr_layer::{LayerSurface, WlrLayerShellState};
use smithay::wayland::shell::xdg::decoration::XdgDecorationState;
use smithay::wayland::shell::xdg::{PopupSurface, PositionerState, ToplevelSurface, XdgShellState};
use smithay::wayland::single_pixel_buffer::SinglePixelBufferState;
use smithay::wayland::viewporter::ViewporterState;
use smithay::wayland::xdg_activation::XdgActivationState;

use crate::buffer::BufferRegistry;
use crate::event::{Event, SurfaceCommit, TreeEntry};
use crate::types::*;

/// Per-client data kept by the Wayland backend.
pub(crate) struct ClientState {
    pub compositor: CompositorClientState,
    pub id: ClientId,
    pub caps: ClientCaps,
    disconnected: Arc<Mutex<Vec<ClientId>>>,
}

impl ClientData for ClientState {
    fn disconnected(&self, _client_id: WlClientId, _reason: DisconnectReason) {
        if let Ok(mut list) = self.disconnected.lock() {
            list.push(self.id);
        }
    }
}

/// Who owns a selection the compositor set: a native editor, or an X11 program bridged in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectionOwner {
    Native,
    X11,
}

/// The compositor's id for a surface, stored in the surface's data map.
pub(crate) struct SurfaceIdCell(pub SurfaceId);

/// What the compositor remembers about one surface.
pub(crate) struct SurfaceRec {
    pub wl: WlSurface,
    pub client: ClientId,
    pub role: Option<Role>,
    /// Number of content updates that became current.
    pub serial: u64,
    /// The buffer shown now and its size in pixels.
    pub buffer: Option<(BufferId, [i32; 2])>,
    /// Scale, transform and viewport of the last update, to tell whether damage must be full.
    pub geometry_key: (i32, Transform, Option<RectF>, Option<[i32; 2]>),
    /// Frame callbacks waiting, with the commit that asked for them.
    pub frame_callbacks: Vec<(u64, WlCallback)>,
    /// Presentation feedback waiting, with the commit it belongs to.
    pub feedbacks: Vec<(u64, Vec<PresentationFeedbackCallback>)>,
    pub mapped: bool,
    /// Preferred scale last told to the surface.
    pub scale: Option<f64>,
    /// Outputs the surface was told it is on.
    pub outputs: Vec<OutputId>,
    /// Size in surface-local units, input region and window geometry of the current state.
    pub size: [i32; 2],
    pub input: Option<Region>,
    pub window_geometry: Option<Rect>,
    /// The opaque region of the current state.
    pub opaque: Option<Region>,
}

pub(crate) struct ToplevelRec {
    pub toplevel: ToplevelSurface,
    /// `ToplevelNeedsConfigure` was emitted and no configure has been sent since.
    pub awaiting_configure: bool,
    /// The decoration mode last told to the program.
    pub decoration: Option<DecorationMode>,
    /// What the program asked for (`None`: no preference or no decoration object).
    pub requested_decoration: Option<DecorationMode>,
    pub has_decoration_object: bool,
    /// The last configure the caller asked for.
    pub last: Option<ToplevelConfigure>,
}

pub(crate) struct PopupRec {
    pub popup: PopupSurface,
    pub parent: Option<SurfaceId>,
    pub positioner: PositionerState,
    /// Placement relative to the parent's window geometry.
    pub geometry: Rect,
    pub announced: bool,
}

pub(crate) struct LayerRec {
    pub layer: LayerSurface,
    pub output: Option<OutputId>,
    pub kind: Layer,
    /// Creation order, for stable arrangement.
    pub order: u64,
    pub placed: Option<Rect>,
    pub configured_size: Option<[i32; 2]>,
}

pub(crate) struct OutputRec {
    pub output: Output,
    pub desc: OutputDesc,
    pub usable: Rect,
}

/// The state of the session lock (`02d` §9.2, `04c` C10).
#[derive(Default)]
pub(crate) enum LockState {
    #[default]
    Unlocked,
    /// A locker asked; the caller has not confirmed yet.
    Locking(SessionLocker),
    Locked,
}

/// An explicit popup grab: the popups of one client that hold the keyboard, oldest first.
pub(crate) struct PopupGrab {
    pub client: ClientId,
    pub stack: Vec<SurfaceId>,
}

/// Globals Smithay serves through its delegates only; held for the life of the display.
#[expect(
    dead_code,
    reason = "these handles are only kept alive; Smithay never asks for them back"
)]
pub(crate) struct Globals {
    pub xdg_decoration: XdgDecorationState,
    pub viewporter: ViewporterState,
    pub fractional_scale: FractionalScaleManagerState,
    pub presentation: PresentationState,
    pub cursor_shape: CursorShapeManagerState,
    pub pointer_constraints: PointerConstraintsState,
    pub relative_pointer: RelativePointerManagerState,
    pub pointer_gestures: PointerGesturesState,
    pub idle_inhibit: IdleInhibitManagerState,
    pub output_manager: OutputManagerState,
    pub single_pixel: SinglePixelBufferState,
}

pub(crate) struct State {
    pub dh: DisplayHandle,
    pub config: Config,

    pub compositor: CompositorState,
    /// Never read: owning the handles is the point.
    _globals: Globals,
    pub dmabuf: DmabufState,
    pub dmabuf_global: Option<DmabufGlobal>,
    pub xdg_shell: XdgShellState,
    pub seat_state: SeatState<State>,
    pub seat: Seat<State>,
    /// Clipboard and drag-and-drop, served here (`datadevice`).
    pub dd: crate::datadevice::DataDevices,
    pub primary_selection: PrimarySelectionState,
    pub activation: XdgActivationState,
    pub layer_shell: WlrLayerShellState,
    pub session_lock: SessionLockManagerState,
    pub shortcuts_inhibit: KeyboardShortcutsInhibitState,

    pub events: Vec<Event>,
    next_id: u64,
    pub clients: HashMap<ClientId, Client>,
    pub disconnected: Arc<Mutex<Vec<ClientId>>>,

    pub surfaces: HashMap<SurfaceId, SurfaceRec>,
    pub toplevels: HashMap<SurfaceId, ToplevelRec>,
    pub popups: HashMap<SurfaceId, PopupRec>,
    pub layers: HashMap<SurfaceId, LayerRec>,
    pub lock_surfaces: HashMap<SurfaceId, OutputId>,
    pub lock_handles: HashMap<SurfaceId, smithay::wayland::session_lock::LockSurface>,
    pub outputs: HashMap<OutputId, OutputRec>,
    /// Output for layer surfaces that name none.
    pub active_output: Option<OutputId>,
    pub buffers: BufferRegistry,

    /// Commits of synchronised subsurfaces waiting for the surface that closes their group.
    pub pending_group: Vec<SurfaceCommit>,
    /// Roots whose flattened tree must be recomputed, and the trees last reported.
    pub dirty_trees: HashSet<SurfaceId>,
    pub trees: HashMap<SurfaceId, Vec<TreeEntry>>,
    /// Outputs whose layer surfaces must be arranged again.
    pub dirty_outputs: HashSet<OutputId>,

    /// Popup constraint rectangles per root, in the root's window-geometry coordinates.
    pub popup_constraints: HashMap<SurfaceId, Rect>,
    /// Per-surface dmabuf feedback the Stage gave (direct scan-out candidates).
    pub surface_feedback: HashMap<SurfaceId, smithay::wayland::dmabuf::DmabufFeedback>,
    /// Pings sent and not answered: when, and whether the client was reported unresponsive.
    pub pings: HashMap<ClientId, (std::time::Instant, bool)>,
    /// X11 windows pinged (`_NET_WM_PING`) and not answered: when, and whether reported. X11
    /// programs share Xwayland's client, so they are told apart by window.
    pub x11_pings: HashMap<SurfaceId, (std::time::Instant, bool)>,
    /// How long a pinged program has before the compositor reports it on its own timer
    /// (`Compositor::set_ping_timeout`, W-09); `None`: only the caller's `check_pings` judges.
    pub ping_timeout: Option<std::time::Duration>,
    pub popup_grab: Option<PopupGrab>,
    pub lock: LockState,

    /// What the caller asked to focus; the keyboard may be redirected to a grabbing popup.
    pub keyboard_target: Option<SurfaceId>,
    pub pointer_target: Option<SurfaceId>,
    /// The pointer buttons held, as the caller reported them: released on the seat's own record
    /// when the caller takes the pointer for a gesture of its own ([`State::pointer_taken`]).
    pub pointer_buttons: Vec<u32>,
    /// Desktop automation: the helpers bound to `lince_park_control_v1` (`control`).
    pub control: crate::control::Control,
    /// Surfaces with an active pointer constraint, with the constraint as last reported.
    pub active_constraints: HashMap<SurfaceId, crate::types::PointerConstraintKind>,
    /// Surfaces a program made a pointer constraint for (it may have destroyed it since): a
    /// pointer motion looks for a constraint to activate only on these.
    pub constrained: HashSet<SurfaceId>,
    /// The rectangles the active confinement clamps the pointer into (I-11), kept while its
    /// region and its surface's size stay the same.
    pub confine_rects: Option<crate::seat::ConfineRects>,
    /// Activation tokens the caller created for programs it launches.
    pub caller_tokens: HashSet<String>,
    /// Serials of recent input events and the client each went to.
    pub recent_serials: crate::seat::RecentSerials,
    /// Text input, input method and virtual keyboards.
    pub ime: crate::ime::Ime,
    /// Xwayland: the shell global, the window manager once running, the server's client, the X11
    /// windows by X id and by surface, override-redirect windows placed as popups.
    pub xwayland_shell: smithay::wayland::xwayland_shell::XWaylandShellState,
    pub xwm: Option<smithay::xwayland::X11Wm>,
    /// X11 drag and drop on the window manager's connection (`xdnd.rs`).
    pub xdnd: Option<crate::xdnd::Xdnd>,
    pub xwayland_client: Option<(Client, ClientId)>,
    pub x11: HashMap<u32, crate::xwayland::X11Rec>,
    pub x11_by_surface: HashMap<SurfaceId, u32>,
    pub x11_popups: HashMap<SurfaceId, (SurfaceId, Rect)>,
    pub loop_handle: smithay::reexports::calloop::LoopHandle<'static, State>,
    /// The keymap as text when the Stage supplied one, and the copy that reads its masks.
    pub keymap_string: Option<String>,
    pub mask_keymap: Option<crate::seat::MaskKeymap>,
    /// Capture sessions, frames in flight, allowed windows, and the list of allowed windows.
    pub capture: crate::capture::Capture,
    pub foreign_toplevels: smithay::wayland::foreign_toplevel_list::ForeignToplevelListState,
    /// Tablets and tools announced to programs.
    pub tablets: crate::tablet::Tablets,
    /// The Stage's modifier state, once it gives masks; programs receive exactly this.
    pub stage_mods: Option<smithay::input::keyboard::ModifiersState>,
    /// Windows whose whole tree must be recomputed, and the trees last reported.
    pub dirty_windows: HashSet<SurfaceId>,
    pub window_trees: HashMap<SurfaceId, Vec<crate::event::WindowSurface>>,
    /// The popups (xdg and X11) of each window root, oldest first, and the root each popup is
    /// filed under: a window's tree never looks at other windows' popups.
    pub window_popups: HashMap<SurfaceId, Vec<SurfaceId>>,
    pub popup_roots: HashMap<SurfaceId, SurfaceId>,
    /// Surfaces by their protocol object, for lookups that must not lock the surface's state.
    pub surface_by_object:
        HashMap<smithay::reexports::wayland_server::backend::ObjectId, SurfaceId>,
    /// Reused by every subsurface-tree refresh, so a commit allocates nothing for it.
    pub tree_scratch: Vec<TreeEntry>,
}

pub(crate) const CLOCK_MONOTONIC: u32 = 1;

impl State {
    pub(crate) fn new(
        dh: DisplayHandle,
        config: Config,
        loop_handle: smithay::reexports::calloop::LoopHandle<'static, State>,
    ) -> Result<Self, Error> {
        let compositor = CompositorState::new_v6::<State>(&dh);
        let shm_formats: Vec<u32> = config
            .shm_formats
            .iter()
            .copied()
            .filter(|f| crate::shm::bytes_per_pixel(*f).is_some())
            .collect();
        dh.create_global::<State, smithay::reexports::wayland_server::protocol::wl_shm::WlShm, _>(
            1,
            crate::shm::ShmGlobalData {
                formats: shm_formats,
            },
        );
        let mut dmabuf = DmabufState::new();
        let dmabuf_global = match &config.dmabuf {
            Some(cfg) => {
                let feedback = build_feedback(cfg)?;
                Some(dmabuf.create_global_with_default_feedback::<State>(&dh, &feedback))
            }
            None => None,
        };
        let xdg_shell = XdgShellState::new::<State>(&dh);
        let xdg_decoration = XdgDecorationState::new::<State>(&dh);
        let viewporter = ViewporterState::new::<State>(&dh);
        let fractional_scale = FractionalScaleManagerState::new::<State>(&dh);
        let presentation = PresentationState::new::<State>(&dh, CLOCK_MONOTONIC);
        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&dh, config.seat_name.clone());
        let kb = &config.keyboard;
        let xkb = smithay::input::keyboard::XkbConfig {
            rules: &kb.rules,
            model: &kb.model,
            layout: &kb.layout,
            variant: &kb.variant,
            options: kb.options.clone(),
        };
        seat.add_keyboard(xkb, kb.repeat_delay_ms, kb.repeat_rate)
            .map_err(|e| Error::Keymap(format!("{e:?}")))?;
        seat.add_pointer();
        seat.add_touch();
        let cursor_shape = CursorShapeManagerState::new::<State>(&dh);
        dh.create_global::<State, smithay::reexports::wayland_server::protocol::wl_data_device_manager::WlDataDeviceManager, _>(3, ());
        let primary_selection = PrimarySelectionState::new::<State>(&dh);
        let activation = XdgActivationState::new::<State>(&dh);
        let layer_shell =
            WlrLayerShellState::new_with_filter::<State, _>(&dh, |c| caps_of(c).layer_shell);
        let session_lock =
            SessionLockManagerState::new::<State, _>(&dh, |c| caps_of(c).session_lock);
        let pointer_constraints = PointerConstraintsState::new::<State>(&dh);
        let relative_pointer = RelativePointerManagerState::new::<State>(&dh);
        let pointer_gestures = PointerGesturesState::new::<State>(&dh);
        {
            use smithay::reexports::wayland_protocols::wp::text_input::zv3::server::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
            use smithay::reexports::wayland_protocols_misc::zwp_input_method_v2::server::zwp_input_method_manager_v2::ZwpInputMethodManagerV2;
            use smithay::reexports::wayland_protocols_misc::zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
            dh.create_global::<State, ZwpTextInputManagerV3, _>(1, ());
            dh.create_global::<State, ZwpInputMethodManagerV2, _>(1, crate::ime::Privileged);
            dh.create_global::<State, ZwpVirtualKeyboardManagerV1, _>(1, crate::ime::Privileged);
        }
        let idle_inhibit = IdleInhibitManagerState::new::<State>(&dh);
        let shortcuts_inhibit = KeyboardShortcutsInhibitState::new::<State>(&dh);
        let output_manager = OutputManagerState::new_with_xdg_output::<State>(&dh);
        let single_pixel = SinglePixelBufferState::new::<State>(&dh);
        let xwayland_shell =
            smithay::wayland::xwayland_shell::XWaylandShellState::new::<State>(&dh);
        let mask_keymap = crate::seat::MaskKeymap::from_config(&config.keyboard);
        let _tablet_manager =
            smithay::wayland::tablet_manager::TabletManagerState::new::<State>(&dh);
        if config.content_timing {
            use smithay::reexports::wayland_protocols::wp::commit_timing::v1::server::wp_commit_timing_manager_v1::WpCommitTimingManagerV1;
            use smithay::reexports::wayland_protocols::wp::fifo::v1::server::wp_fifo_manager_v1::WpFifoManagerV1;
            dh.create_global::<State, WpCommitTimingManagerV1, _>(1, crate::timing::TimingGlobal);
            dh.create_global::<State, WpFifoManagerV1, _>(1, crate::timing::TimingGlobal);
        }
        {
            use smithay::reexports::wayland_protocols::wp::tearing_control::v1::server::wp_tearing_control_manager_v1::WpTearingControlManagerV1;
            dh.create_global::<State, WpTearingControlManagerV1, _>(
                1,
                crate::tearing::TearingGlobal,
            );
        }
        let _content_type = smithay::wayland::content_type::ContentTypeState::new::<State>(&dh);
        if config.explicit_sync {
            use smithay::reexports::wayland_protocols::wp::linux_drm_syncobj::v1::server::wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1;
            dh.create_global::<State, WpLinuxDrmSyncobjManagerV1, _>(
                1,
                crate::syncobj::SyncobjGlobal,
            );
        }
        let foreign_toplevels =
            smithay::wayland::foreign_toplevel_list::ForeignToplevelListState::new_with_filter::<
                State,
            >(&dh, |c| caps_of(c).capture);
        {
            use smithay::reexports::wayland_protocols::ext::image_capture_source::v1::server as src;
            use smithay::reexports::wayland_protocols::ext::image_copy_capture::v1::server as copy;
            use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server as wlr;
            dh.create_global::<State, src::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1, _>(1, crate::capture::CaptureGlobal);
            dh.create_global::<State, src::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1, _>(
                1,
                crate::capture::CaptureGlobal,
            );
            dh.create_global::<State, copy::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1, _>(1, crate::capture::CaptureGlobal);
            dh.create_global::<State, wlr::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1, _>(
                3,
                crate::capture::CaptureGlobal,
            );
        }

        let control = crate::control::Control::new(&dh);
        Ok(State {
            dh,
            config,
            compositor,
            _globals: Globals {
                xdg_decoration,
                viewporter,
                fractional_scale,
                presentation,
                cursor_shape,
                pointer_constraints,
                relative_pointer,
                pointer_gestures,
                idle_inhibit,
                output_manager,
                single_pixel,
            },
            dmabuf,
            dmabuf_global,
            xdg_shell,
            seat_state,
            seat,
            dd: Default::default(),
            primary_selection,
            activation,
            layer_shell,
            session_lock,
            shortcuts_inhibit,
            events: Vec::new(),
            next_id: 0,
            clients: HashMap::new(),
            disconnected: Arc::new(Mutex::new(Vec::new())),
            surfaces: HashMap::new(),
            toplevels: HashMap::new(),
            popups: HashMap::new(),
            layers: HashMap::new(),
            lock_surfaces: HashMap::new(),
            lock_handles: HashMap::new(),
            outputs: HashMap::new(),
            active_output: None,
            buffers: BufferRegistry::default(),
            pending_group: Vec::new(),
            dirty_trees: HashSet::new(),
            trees: HashMap::new(),
            dirty_outputs: HashSet::new(),
            popup_constraints: HashMap::new(),
            surface_feedback: HashMap::new(),
            pings: HashMap::new(),
            ping_timeout: None,
            x11_pings: HashMap::new(),
            popup_grab: None,
            lock: LockState::Unlocked,
            keyboard_target: None,
            pointer_target: None,
            pointer_buttons: Vec::new(),
            control,
            active_constraints: HashMap::new(),
            constrained: HashSet::new(),
            confine_rects: None,
            caller_tokens: HashSet::new(),
            recent_serials: Default::default(),
            ime: Default::default(),
            keymap_string: None,
            mask_keymap,
            stage_mods: None,
            tablets: Default::default(),
            capture: Default::default(),
            foreign_toplevels,
            xwayland_shell,
            xwm: None,
            xdnd: None,
            xwayland_client: None,
            x11: HashMap::new(),
            x11_by_surface: HashMap::new(),
            x11_popups: HashMap::new(),
            loop_handle,
            dirty_windows: HashSet::new(),
            window_trees: HashMap::new(),
            window_popups: HashMap::new(),
            popup_roots: HashMap::new(),
            surface_by_object: HashMap::new(),
            tree_scratch: Vec::new(),
        })
    }

    pub(crate) fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub(crate) fn new_client_state(&mut self, caps: ClientCaps) -> ClientState {
        let id = ClientId(self.next_id());
        ClientState {
            compositor: CompositorClientState::default(),
            id,
            caps,
            disconnected: self.disconnected.clone(),
        }
    }

    pub(crate) fn emit(&mut self, event: Event) {
        if self.capture.active()
            && matches!(
                event,
                Event::TitleChanged { .. }
                    | Event::AppIdChanged { .. }
                    | Event::ToplevelDestroyed { .. }
            )
        {
            self.capture_track(&event);
        }
        self.events.push(event);
    }

    /// The compositor's id for a Wayland surface, if it has one.
    pub(crate) fn id_of(surface: &WlSurface) -> Option<SurfaceId> {
        if !surface.is_alive() {
            return None;
        }
        compositor::with_states(surface, |s| s.data_map.get::<SurfaceIdCell>().map(|c| c.0))
    }

    pub(crate) fn wl(&self, id: SurfaceId) -> Option<WlSurface> {
        self.surfaces
            .get(&id)
            .map(|r| r.wl.clone())
            .filter(|s| s.is_alive())
    }

    pub(crate) fn client_of_surface(&self, id: SurfaceId) -> Option<ClientId> {
        self.surfaces.get(&id).map(|r| r.client)
    }

    pub(crate) fn output_of(
        &self,
        wl_output: &smithay::reexports::wayland_server::protocol::wl_output::WlOutput,
    ) -> Option<OutputId> {
        let output = Output::from_resource(wl_output)?;
        self.outputs
            .iter()
            .find(|(_, r)| r.output == output)
            .map(|(id, _)| *id)
    }

    /// The root of a surface's subsurface tree.
    pub(crate) fn subsurface_root(surface: &WlSurface) -> WlSurface {
        let mut s = surface.clone();
        while let Some(p) = compositor::get_parent(&s) {
            s = p;
        }
        s
    }

    /// The compositor's id for a client: ours, or the Xwayland server's.
    pub(crate) fn client_id(&self, client: &Client) -> Option<ClientId> {
        client_id_of(client).or_else(|| {
            self.xwayland_client
                .as_ref()
                .filter(|(c, _)| c.id() == client.id())
                .map(|(_, id)| *id)
        })
    }

    pub(crate) fn is_locked(&self) -> bool {
        !matches!(self.lock, LockState::Unlocked)
    }
}

/// Capabilities of a client, from its data.
pub(crate) fn caps_of(client: &Client) -> ClientCaps {
    client
        .get_data::<ClientState>()
        .map(|d| d.caps)
        .unwrap_or(ClientCaps::none())
}

pub(crate) fn client_id_of(client: &Client) -> Option<ClientId> {
    client.get_data::<ClientState>().map(|d| d.id)
}

pub(crate) fn build_feedback(
    cfg: &DmabufConfig,
) -> Result<smithay::wayland::dmabuf::DmabufFeedback, Error> {
    use smithay::backend::allocator::{Format, Fourcc, Modifier};
    use smithay::reexports::wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags;
    fn formats(map: &std::collections::BTreeMap<u32, Vec<u64>>) -> Vec<Format> {
        let mut out = Vec::new();
        for (fourcc, modifiers) in map {
            let Ok(code) = Fourcc::try_from(*fourcc) else {
                continue;
            };
            out.extend(modifiers.iter().map(|m| Format {
                code,
                modifier: Modifier::from(*m),
            }));
        }
        out
    }
    let mut builder = DmabufFeedbackBuilder::new(cfg.main_device, formats(&cfg.formats));
    for t in &cfg.tranches {
        let flags = if t.scanout {
            TrancheFlags::Scanout
        } else {
            TrancheFlags::empty()
        };
        let sampled: std::collections::BTreeMap<u32, Vec<u64>> = t
            .formats
            .iter()
            .filter_map(|(fourcc, mods)| {
                let ok = cfg.formats.get(fourcc)?;
                let kept: Vec<u64> = mods.iter().copied().filter(|m| ok.contains(m)).collect();
                (!kept.is_empty()).then_some((*fourcc, kept))
            })
            .collect();
        if sampled.is_empty() {
            continue;
        }
        builder = builder.add_preference_tranche(t.target_device, Some(flags), formats(&sampled));
    }
    builder.build().map_err(|e| Error::Dmabuf(e.to_string()))
}

smithay::delegate_compositor!(State);
smithay::delegate_dmabuf!(State);
smithay::delegate_xdg_shell!(State);
smithay::delegate_xdg_decoration!(State);
smithay::delegate_viewporter!(State);
smithay::delegate_fractional_scale!(State);
smithay::delegate_presentation!(State);
smithay::delegate_seat!(State);
smithay::delegate_cursor_shape!(State);
smithay::delegate_primary_selection!(State);
smithay::delegate_xdg_activation!(State);
smithay::delegate_layer_shell!(State);
smithay::delegate_session_lock!(State);
smithay::delegate_pointer_constraints!(State);
smithay::delegate_relative_pointer!(State);
smithay::delegate_pointer_gestures!(State);
smithay::delegate_idle_inhibit!(State);
smithay::delegate_keyboard_shortcuts_inhibit!(State);
smithay::delegate_output!(State);
smithay::delegate_single_pixel_buffer!(State);
smithay::delegate_xwayland_shell!(State);
smithay::delegate_foreign_toplevel_list!(State);
smithay::delegate_tablet_manager!(State);
smithay::delegate_content_type!(State);
