//! Image capture under the design's privacy rule: nothing is captured until allowed (`05u` #14,
//! `01b` R5, `04c` C7.5). Protocols: `ext-image-capture-source-v1` with
//! `ext-image-copy-capture-v1`, and `wlr-screencopy-unstable-v1` for older tools.
//!
//! - A window can be captured only after the caller allowed it ([`State::set_capture_allowed`]).
//!   Only allowed windows are listed (`ext-foreign-toplevel-list-v1`), so a capture client cannot
//!   even name another window; a stale or forbidden one is refused and reported.
//! - A whole output can be captured. The Stage renders it with everything not allowed left out.
//! - While the session is locking or locked, every capture stops and none starts (`02d` K3).
//!
//! The pixels come from the Stage: each capture becomes [`Event::CaptureFrame`] with the client's
//! buffer described like a commit's; the Stage fills it and answers with `capture_done` or
//! `capture_failed`. The managers and the window list are visible only to clients with the
//! `capture` capability.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

use smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use smithay::reexports::wayland_protocols::ext::image_capture_source::v1::server::{
    ext_foreign_toplevel_image_capture_source_manager_v1::{self, ExtForeignToplevelImageCaptureSourceManagerV1},
    ext_image_capture_source_v1::{self, ExtImageCaptureSourceV1},
    ext_output_image_capture_source_manager_v1::{self, ExtOutputImageCaptureSourceManagerV1},
};
use smithay::reexports::wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_cursor_session_v1::{self, ExtImageCopyCaptureCursorSessionV1},
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};
use smithay::reexports::wayland_protocols_wlr::screencopy::v1::server::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
};
use smithay::reexports::wayland_server::backend::ClientId as WlClientId;
use smithay::reexports::wayland_server::protocol::{wl_buffer::WlBuffer, wl_output, wl_shm};
use smithay::reexports::wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum};
use smithay::wayland::compositor;
use smithay::wayland::foreign_toplevel_list::{ForeignToplevelHandle, ForeignToplevelListHandler, ForeignToplevelListState};
use smithay::wayland::shell::xdg::XdgToplevelSurfaceData;

use crate::buffer::{Buffer, BufferContent};
use crate::event::{CaptureFrame, Event};
use crate::shm::wl_of_fourcc;
use crate::state::{State, SurfaceIdCell, caps_of};
use crate::types::*;

/// The 8-bit RGB formats offered as capture targets (the Stage renders into them).
const CAPTURE_FOURCCS: [u32; 4] = [
    u32::from_le_bytes(*b"AR24"),
    u32::from_le_bytes(*b"XR24"),
    u32::from_le_bytes(*b"AB24"),
    u32::from_le_bytes(*b"XB24"),
];
const XR24: u32 = u32::from_le_bytes(*b"XR24");
const AR24: u32 = u32::from_le_bytes(*b"AR24");

/// Damage rectangles kept per frame; the Stage treats a frame with this many as wholly damaged.
const MAX_CAPTURE_DAMAGE: usize = 32;

/// Global data of the capture managers.
pub(crate) struct CaptureGlobal;

/// What a capture source names, or nothing when it named a dead or forbidden object.
pub(crate) struct SourceData(pub Option<CaptureSource>);

pub(crate) struct SessionData(pub Option<CaptureSessionId>);

/// An `ext_image_copy_capture_frame_v1`: its buffer and damage until `capture`.
pub(crate) struct FrameData {
    pub id: CaptureFrameId,
    pub session: Option<CaptureSessionId>,
    pub state: Mutex<FrameState>,
}

#[derive(Default)]
pub(crate) struct FrameState {
    buffer: Option<WlBuffer>,
    damage: Vec<[i32; 4]>,
    captured: bool,
}

/// A `zwlr_screencopy_frame_v1`: one frame, its own one-shot session.
pub(crate) struct ScreencopyData {
    pub id: CaptureFrameId,
    pub session: Option<CaptureSessionId>,
    pub used: Mutex<bool>,
}

enum SessionKind {
    Ext(ExtImageCopyCaptureSessionV1),
    Screencopy,
}

pub(crate) struct SessionRec {
    kind: SessionKind,
    source: CaptureSource,
    region: Option<Rect>,
    client: ClientId,
    paint_cursors: bool,
    size: [i32; 2],
    stopped: bool,
    captured_any: bool,
    /// The session's frame object, while it exists (at most one per session).
    frame: Option<CaptureFrameId>,
}

/// A frame handed to the Stage and not answered yet.
enum FrameObj {
    Ext(ExtImageCopyCaptureFrameV1),
    Screencopy {
        frame: ZwlrScreencopyFrameV1,
        with_damage: bool,
    },
}

#[derive(Default)]
pub(crate) struct Capture {
    allowed: HashSet<SurfaceId>,
    sessions: HashMap<CaptureSessionId, SessionRec>,
    in_flight: HashMap<CaptureFrameId, (CaptureSessionId, FrameObj)>,
    handles: HashMap<SurfaceId, ForeignToplevelHandle>,
}

impl Capture {
    /// Whether toplevel and output events concern capture at all (the common case is no).
    pub(crate) fn active(&self) -> bool {
        !self.allowed.is_empty() || !self.sessions.is_empty()
    }
}

fn wl_transform(t: Transform) -> wl_output::Transform {
    match t {
        Transform::Normal => wl_output::Transform::Normal,
        Transform::Rotate90 => wl_output::Transform::_90,
        Transform::Rotate180 => wl_output::Transform::_180,
        Transform::Rotate270 => wl_output::Transform::_270,
        Transform::Flipped => wl_output::Transform::Flipped,
        Transform::Flipped90 => wl_output::Transform::Flipped90,
        Transform::Flipped180 => wl_output::Transform::Flipped180,
        Transform::Flipped270 => wl_output::Transform::Flipped270,
    }
}

impl State {
    /// Pixel size of what a source shows: an output's mode (or a region of it at its scale), or
    /// a window's surface at its preferred scale.
    fn capture_size(&self, source: CaptureSource, region: Option<Rect>) -> Option<[i32; 2]> {
        let size = match source {
            CaptureSource::Output(o) => {
                let desc = &self.outputs.get(&o)?.desc;
                match region {
                    None => desc.mode,
                    Some(r) => [
                        (r.w as f64 * desc.scale).round() as i32,
                        (r.h as f64 * desc.scale).round() as i32,
                    ],
                }
            }
            CaptureSource::Window(s) => {
                let rec = self.surfaces.get(&s)?;
                rec.buffer?;
                let scale = rec.scale.unwrap_or(self.config.default_scale);
                [
                    (rec.size[0] as f64 * scale).ceil() as i32,
                    (rec.size[1] as f64 * scale).ceil() as i32,
                ]
            }
        };
        (size[0] > 0 && size[1] > 0).then_some(size)
    }

    /// May this source be captured now?
    fn capture_permitted(&self, source: CaptureSource) -> bool {
        if self.is_locked() {
            return false;
        }
        match source {
            CaptureSource::Output(o) => self.outputs.contains_key(&o),
            CaptureSource::Window(s) => {
                self.capture.allowed.contains(&s) && self.surfaces.contains_key(&s)
            }
        }
    }

    /// Dmabuf formats offered as capture targets: the Stage's render-target formats when it gave
    /// them, else the RGB subset of what it imports.
    fn capture_dmabuf_formats(&self) -> Vec<(u32, Vec<u64>)> {
        let Some(d) = &self.config.dmabuf else {
            return Vec::new();
        };
        match &self.config.capture_formats {
            Some(f) => f.iter().map(|(f, m)| (*f, m.clone())).collect(),
            None => d
                .formats
                .iter()
                .filter(|(f, _)| CAPTURE_FOURCCS.contains(f))
                .map(|(f, m)| (*f, m.clone()))
                .collect(),
        }
    }

    /// The Stage's render-target formats for capture changed: running sessions hear the new
    /// constraints (a frame in flight with an unsuitable buffer then fails when it is answered).
    pub(crate) fn set_capture_formats(
        &mut self,
        formats: std::collections::BTreeMap<u32, Vec<u64>>,
    ) {
        self.config.capture_formats = Some(formats);
        for id in self.sessions_of(|r| matches!(r.kind, SessionKind::Ext(_))) {
            self.send_constraints(id);
        }
    }

    /// Sends an ext session its buffer constraints: size, shared-memory and GPU formats.
    fn send_constraints(&mut self, id: CaptureSessionId) {
        let Some(rec) = self.capture.sessions.get(&id) else {
            return;
        };
        let SessionKind::Ext(session) = &rec.kind else {
            return;
        };
        let session = session.clone();
        let Some(size) = self.capture_size(rec.source, rec.region) else {
            self.stop_session(id);
            return;
        };
        session.buffer_size(size[0] as u32, size[1] as u32);
        for &f in self
            .config
            .shm_formats
            .iter()
            .filter(|f| CAPTURE_FOURCCS.contains(f))
        {
            if let Ok(format) = wl_shm::Format::try_from(wl_of_fourcc(f)) {
                session.shm_format(format);
            }
        }
        let dmabuf = self.capture_dmabuf_formats();
        if let (Some(d), false) = (&self.config.dmabuf, dmabuf.is_empty()) {
            session.dmabuf_device(d.main_device.to_ne_bytes().to_vec());
            for (fourcc, modifiers) in dmabuf {
                session.dmabuf_format(
                    fourcc,
                    modifiers.iter().flat_map(|m| m.to_ne_bytes()).collect(),
                );
            }
        }
        session.done();
        if let Some(rec) = self.capture.sessions.get_mut(&id) {
            rec.size = size;
        }
    }

    /// A frame the Stage holds is no longer wanted: the client hears `reason` when given.
    fn cancel_frame(
        &mut self,
        frame: CaptureFrameId,
        reason: Option<ext_image_copy_capture_frame_v1::FailureReason>,
    ) {
        let Some((_, obj)) = self.capture.in_flight.remove(&frame) else {
            return;
        };
        if let Some(reason) = reason {
            match obj {
                FrameObj::Ext(f) if f.is_alive() => f.failed(reason),
                FrameObj::Screencopy { frame: f, .. } if f.is_alive() => f.failed(),
                _ => {}
            }
        }
        self.emit(Event::CaptureFrameCancelled { frame });
    }

    fn frames_of(&self, session: CaptureSessionId) -> Vec<CaptureFrameId> {
        self.capture
            .in_flight
            .iter()
            .filter(|(_, (s, _))| *s == session)
            .map(|(f, _)| *f)
            .collect()
    }

    /// Stops a session: its frame in flight fails as stopped.
    fn stop_session(&mut self, id: CaptureSessionId) {
        let Some(rec) = self.capture.sessions.get_mut(&id) else {
            return;
        };
        if rec.stopped {
            return;
        }
        rec.stopped = true;
        if let SessionKind::Ext(s) = &rec.kind
            && s.is_alive()
        {
            s.stopped();
        }
        for f in self.frames_of(id) {
            self.cancel_frame(
                f,
                Some(ext_image_copy_capture_frame_v1::FailureReason::Stopped),
            );
        }
        self.emit(Event::CaptureSessionEnded { session: id });
    }

    /// Forgets a session whose objects are gone.
    fn drop_session(&mut self, id: CaptureSessionId) {
        for f in self.frames_of(id) {
            self.cancel_frame(f, None);
        }
        if let Some(rec) = self.capture.sessions.remove(&id)
            && !rec.stopped
        {
            self.emit(Event::CaptureSessionEnded { session: id });
        }
    }

    fn sessions_of(&self, mut pick: impl FnMut(&SessionRec) -> bool) -> Vec<CaptureSessionId> {
        self.capture
            .sessions
            .iter()
            .filter(|(_, r)| !r.stopped && pick(r))
            .map(|(id, _)| *id)
            .collect()
    }

    /// Every session stops (the session is being locked).
    pub(crate) fn stop_all_captures(&mut self) {
        for id in self.sessions_of(|_| true) {
            self.stop_session(id);
        }
    }

    /// The caller ends a session (the person stopped sharing).
    pub(crate) fn stop_capture(&mut self, id: CaptureSessionId) {
        self.stop_session(id);
    }

    pub(crate) fn capture_sessions(&self) -> Vec<(CaptureSessionId, CaptureSource, ClientId)> {
        self.capture
            .sessions
            .iter()
            .filter(|(_, r)| !r.stopped)
            .map(|(id, r)| (*id, r.source, r.client))
            .collect()
    }

    /// Title and app id of a toplevel, Wayland or X11.
    fn toplevel_names(&self, id: SurfaceId) -> (String, String) {
        if let Some(rec) = self.x11_rec_of_surface(id) {
            return (rec.window.title(), rec.window.class());
        }
        let Some(wl) = self.wl(id) else {
            return Default::default();
        };
        compositor::with_states(&wl, |states| {
            states
                .data_map
                .get::<XdgToplevelSurfaceData>()
                .and_then(|d| {
                    d.lock().ok().map(|d| {
                        (
                            d.title.clone().unwrap_or_default(),
                            d.app_id.clone().unwrap_or_default(),
                        )
                    })
                })
                .unwrap_or_default()
        })
    }

    fn is_toplevel(&self, id: SurfaceId) -> bool {
        self.surfaces
            .get(&id)
            .is_some_and(|r| r.role == Some(Role::Toplevel))
    }

    /// The caller allows or forbids capturing a window. Allowed windows are listed for capture
    /// clients; forbidding one unlists it and stops its sessions.
    pub(crate) fn set_capture_allowed(&mut self, surface: SurfaceId, allowed: bool) {
        if allowed {
            if !self.is_toplevel(surface) || !self.capture.allowed.insert(surface) {
                return;
            }
            let (title, app_id) = self.toplevel_names(surface);
            let handle = self.foreign_toplevels.new_toplevel::<State>(title, app_id);
            handle
                .user_data()
                .insert_if_missing_threadsafe(|| SurfaceIdCell(surface));
            handle.send_done();
            self.capture.handles.insert(surface, handle);
            return;
        }
        self.capture.allowed.remove(&surface);
        if let Some(h) = self.capture.handles.remove(&surface) {
            self.foreign_toplevels.remove_toplevel(&h);
        }
        for id in self.sessions_of(|r| r.source == CaptureSource::Window(surface)) {
            self.stop_session(id);
        }
    }

    pub(crate) fn capture_allowed(&self, surface: SurfaceId) -> bool {
        self.capture.allowed.contains(&surface)
    }

    /// A source's size may have changed (output mode or scale, window size): sessions get new
    /// constraints, and a frame sized for the old one fails so the client can reallocate.
    pub(crate) fn capture_source_changed(&mut self, source: CaptureSource) {
        for id in self.sessions_of(|r| r.source == source) {
            let Some(rec) = self.capture.sessions.get(&id) else {
                continue;
            };
            if self.capture_size(source, rec.region) == Some(rec.size) {
                continue;
            }
            let ext = matches!(rec.kind, SessionKind::Ext(_));
            for f in self.frames_of(id) {
                self.cancel_frame(
                    f,
                    Some(ext_image_copy_capture_frame_v1::FailureReason::BufferConstraints),
                );
            }
            if ext {
                self.send_constraints(id);
            } else {
                self.stop_session(id);
            }
        }
    }

    /// An output went away: its sessions stop.
    pub(crate) fn capture_output_removed(&mut self, output: OutputId) {
        for id in self.sessions_of(|r| r.source == CaptureSource::Output(output)) {
            self.stop_session(id);
        }
    }

    /// Keeps capture in step with toplevel events: names of listed windows, windows' ends.
    pub(crate) fn capture_track(&mut self, event: &Event) {
        match event {
            Event::TitleChanged { surface, title } => {
                if let Some(h) = self.capture.handles.get(surface) {
                    h.send_title(title);
                    h.send_done();
                }
            }
            Event::AppIdChanged { surface, app_id } => {
                if let Some(h) = self.capture.handles.get(surface) {
                    h.send_app_id(app_id);
                    h.send_done();
                }
            }
            Event::ToplevelDestroyed { surface } => self.set_capture_allowed(*surface, false),
            _ => {}
        }
    }

    pub(crate) fn capture_done(
        &mut self,
        frame: CaptureFrameId,
        damage: &[[i32; 4]],
        time: Duration,
        transform: Transform,
    ) {
        let Some((session, obj)) = self.capture.in_flight.remove(&frame) else {
            return;
        };
        let Some(rec) = self.capture.sessions.get_mut(&session) else {
            return;
        };
        let full = [[0, 0, rec.size[0], rec.size[1]]];
        let damage = if rec.captured_any && !damage.is_empty() {
            damage
        } else {
            &full[..]
        };
        rec.captured_any = true;
        let secs = time.as_secs();
        let (hi, lo, nsec) = ((secs >> 32) as u32, secs as u32, time.subsec_nanos());
        match obj {
            FrameObj::Ext(f) => {
                if !f.is_alive() {
                    return;
                }
                f.transform(wl_transform(transform));
                for d in damage {
                    f.damage(d[0], d[1], d[2], d[3]);
                }
                f.presentation_time(hi, lo, nsec);
                f.ready();
            }
            FrameObj::Screencopy {
                frame: f,
                with_damage,
            } => {
                if !f.is_alive() {
                    return;
                }
                f.flags(zwlr_screencopy_frame_v1::Flags::empty());
                if with_damage && f.version() >= 2 {
                    for d in damage {
                        f.damage(
                            d[0].max(0) as u32,
                            d[1].max(0) as u32,
                            d[2].max(0) as u32,
                            d[3].max(0) as u32,
                        );
                    }
                }
                f.ready(hi, lo, nsec);
            }
        }
    }

    pub(crate) fn capture_failed(&mut self, frame: CaptureFrameId, reason: CaptureFailure) {
        let Some((_, obj)) = self.capture.in_flight.remove(&frame) else {
            return;
        };
        match obj {
            FrameObj::Ext(f) if f.is_alive() => f.failed(match reason {
                CaptureFailure::BufferConstraints => {
                    ext_image_copy_capture_frame_v1::FailureReason::BufferConstraints
                }
                CaptureFailure::Stopped => ext_image_copy_capture_frame_v1::FailureReason::Stopped,
                CaptureFailure::Unknown => ext_image_copy_capture_frame_v1::FailureReason::Unknown,
            }),
            FrameObj::Screencopy { frame: f, .. } if f.is_alive() => f.failed(),
            _ => {}
        }
    }

    /// Checks a client's buffer against a session and describes it, or `None` if it does not fit.
    fn capture_buffer(&mut self, session: CaptureSessionId, buffer: &WlBuffer) -> Option<Buffer> {
        let size = self.capture.sessions.get(&session)?.size;
        let candidate = BufferId(self.next_id());
        let buf = self.buffers.peek(buffer, candidate)?;
        let ok = match &buf.content {
            BufferContent::Shm(s) => {
                self.config.shm_formats.contains(&s.fourcc) && CAPTURE_FOURCCS.contains(&s.fourcc)
            }
            BufferContent::Dmabuf(d) => self
                .capture_dmabuf_formats()
                .iter()
                .any(|(f, m)| *f == d.fourcc && m.contains(&d.modifier)),
            BufferContent::SinglePixel(_) => false,
        };
        (ok && [buf.width as i32, buf.height as i32] == size).then_some(buf)
    }

    /// Hands a checked frame to the Stage.
    fn submit_frame(
        &mut self,
        frame: CaptureFrameId,
        session: CaptureSessionId,
        obj: FrameObj,
        buffer: Buffer,
        buffer_damage: Vec<[i32; 4]>,
        immediate: bool,
    ) {
        let Some(rec) = self.capture.sessions.get(&session) else {
            return;
        };
        let (source, region, paint_cursors) = (rec.source, rec.region, rec.paint_cursors);
        self.capture.in_flight.insert(frame, (session, obj));
        self.emit(Event::CaptureFrame(CaptureFrame {
            frame,
            session,
            source,
            region,
            buffer,
            buffer_damage,
            paint_cursors,
            immediate,
        }));
    }

    /// `ext_image_copy_capture_frame_v1.capture`: checked, then handed to the Stage.
    fn ext_capture(
        &mut self,
        frame: ExtImageCopyCaptureFrameV1,
        data: &FrameData,
        buffer: &WlBuffer,
        damage: Vec<[i32; 4]>,
    ) {
        let usable = data.session.and_then(|s| {
            self.capture
                .sessions
                .get(&s)
                .map(|r| (s, r.stopped, r.source, r.captured_any))
        });
        let Some((session, false, source, captured_any)) = usable else {
            frame.failed(ext_image_copy_capture_frame_v1::FailureReason::Stopped);
            return;
        };
        if !self.capture_permitted(source) {
            frame.failed(ext_image_copy_capture_frame_v1::FailureReason::Stopped);
            self.stop_session(session);
            return;
        }
        let Some(buf) = self.capture_buffer(session, buffer) else {
            frame.failed(ext_image_copy_capture_frame_v1::FailureReason::BufferConstraints);
            return;
        };
        let full = [0, 0, buf.width as i32, buf.height as i32];
        let damage = if damage.is_empty() || damage.len() >= MAX_CAPTURE_DAMAGE {
            vec![full]
        } else {
            damage
        };
        self.submit_frame(
            data.id,
            session,
            FrameObj::Ext(frame),
            buf,
            damage,
            !captured_any,
        );
    }
}

impl ForeignToplevelListHandler for State {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.foreign_toplevels
    }
}

impl GlobalDispatch<ExtOutputImageCaptureSourceManagerV1, CaptureGlobal> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtOutputImageCaptureSourceManagerV1>,
        _: &CaptureGlobal,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }

    fn can_view(client: Client, _: &CaptureGlobal) -> bool {
        caps_of(&client).capture
    }
}

impl Dispatch<ExtOutputImageCaptureSourceManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtOutputImageCaptureSourceManagerV1,
        request: ext_output_image_capture_source_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let ext_output_image_capture_source_manager_v1::Request::CreateSource {
            source,
            output,
        } = request
        {
            let o = state.output_of(&output).map(CaptureSource::Output);
            init.init(source, SourceData(o));
        }
    }
}

impl GlobalDispatch<ExtForeignToplevelImageCaptureSourceManagerV1, CaptureGlobal> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtForeignToplevelImageCaptureSourceManagerV1>,
        _: &CaptureGlobal,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }

    fn can_view(client: Client, _: &CaptureGlobal) -> bool {
        caps_of(&client).capture
    }
}

impl Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtForeignToplevelImageCaptureSourceManagerV1,
        request: ext_foreign_toplevel_image_capture_source_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let ext_foreign_toplevel_image_capture_source_manager_v1::Request::CreateSource {
            source,
            toplevel_handle,
        } = request
        {
            let s = window_of_handle(&toplevel_handle).map(CaptureSource::Window);
            init.init(source, SourceData(s));
        }
    }
}

fn window_of_handle(h: &ExtForeignToplevelHandleV1) -> Option<SurfaceId> {
    let handle = ForeignToplevelHandle::from_resource(h)?;
    if handle.is_closed() {
        return None;
    }
    handle.user_data().get::<SurfaceIdCell>().map(|c| c.0)
}

impl Dispatch<ExtImageCaptureSourceV1, SourceData> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtImageCaptureSourceV1,
        _: ext_image_capture_source_v1::Request,
        _: &SourceData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl GlobalDispatch<ExtImageCopyCaptureManagerV1, CaptureGlobal> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtImageCopyCaptureManagerV1>,
        _: &CaptureGlobal,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }

    fn can_view(client: Client, _: &CaptureGlobal) -> bool {
        caps_of(&client).capture
    }
}

impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        manager: &ExtImageCopyCaptureManagerV1,
        request: ext_image_copy_capture_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use ext_image_copy_capture_manager_v1::Request as R;
        match request {
            R::CreateSession {
                session,
                source,
                options,
            } => {
                let paint_cursors = match options {
                    WEnum::Value(o) => {
                        o.contains(ext_image_copy_capture_manager_v1::Options::PaintCursors)
                    }
                    WEnum::Unknown(_) => {
                        manager.post_error(
                            ext_image_copy_capture_manager_v1::Error::InvalidOption,
                            "unknown capture option",
                        );
                        return;
                    }
                };
                let client_id = state.client_id(client).unwrap_or(ClientId(0));
                let src = source.data::<SourceData>().and_then(|d| d.0);
                let Some(src) = src.filter(|s| state.capture_permitted(*s)) else {
                    init.init(session, SessionData(None)).stopped();
                    if let Some(src) = src {
                        state.emit(Event::CaptureRefused {
                            source: src,
                            client: client_id,
                        });
                    }
                    return;
                };
                let id = CaptureSessionId(state.next_id());
                let s = init.init(session, SessionData(Some(id)));
                state.insert_session(id, SessionKind::Ext(s), src, None, client_id, paint_cursors);
                state.send_constraints(id);
            }
            R::CreatePointerCursorSession { session, .. } => {
                init.init(session, ());
            }
            R::Destroy => {}
            _ => {}
        }
    }
}

impl State {
    fn insert_session(
        &mut self,
        id: CaptureSessionId,
        kind: SessionKind,
        source: CaptureSource,
        region: Option<Rect>,
        client: ClientId,
        paint_cursors: bool,
    ) {
        let size = self.capture_size(source, region).unwrap_or([0, 0]);
        self.capture.sessions.insert(
            id,
            SessionRec {
                kind,
                source,
                region,
                client,
                paint_cursors,
                size,
                stopped: false,
                captured_any: false,
                frame: None,
            },
        );
        self.emit(Event::CaptureSessionStarted {
            session: id,
            source,
            client,
            paint_cursors,
        });
    }
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtImageCopyCaptureCursorSessionV1,
        request: ext_image_copy_capture_cursor_session_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let ext_image_copy_capture_cursor_session_v1::Request::GetCaptureSession { session } =
            request
        {
            init.init(session, SessionData(None)).stopped();
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, SessionData> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        session: &ExtImageCopyCaptureSessionV1,
        request: ext_image_copy_capture_session_v1::Request,
        data: &SessionData,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let ext_image_copy_capture_session_v1::Request::CreateFrame { frame } = request {
            let id = CaptureFrameId(state.next_id());
            if let Some(rec) = data.0.and_then(|s| state.capture.sessions.get_mut(&s)) {
                if rec.frame.is_some() {
                    session.post_error(
                        ext_image_copy_capture_session_v1::Error::DuplicateFrame,
                        "a frame of this session exists",
                    );
                    return;
                }
                rec.frame = Some(id);
            }
            init.init(
                frame,
                FrameData {
                    id,
                    session: data.0,
                    state: Mutex::new(FrameState::default()),
                },
            );
        }
    }

    fn destroyed(
        state: &mut Self,
        _: WlClientId,
        _: &ExtImageCopyCaptureSessionV1,
        data: &SessionData,
    ) {
        if let Some(id) = data.0 {
            state.drop_session(id);
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, FrameData> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        frame: &ExtImageCopyCaptureFrameV1,
        request: ext_image_copy_capture_frame_v1::Request,
        data: &FrameData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Request as R;
        let mut st = data.state.lock().unwrap_or_else(|e| e.into_inner());
        match request {
            R::AttachBuffer { buffer } => {
                if st.captured {
                    frame.post_error(
                        ext_image_copy_capture_frame_v1::Error::AlreadyCaptured,
                        "attach after capture",
                    );
                    return;
                }
                st.buffer = Some(buffer);
            }
            R::DamageBuffer {
                x,
                y,
                width,
                height,
            } => {
                if st.captured {
                    frame.post_error(
                        ext_image_copy_capture_frame_v1::Error::AlreadyCaptured,
                        "damage after capture",
                    );
                    return;
                }
                if x < 0 || y < 0 || width <= 0 || height <= 0 {
                    frame.post_error(
                        ext_image_copy_capture_frame_v1::Error::InvalidBufferDamage,
                        "invalid buffer damage",
                    );
                    return;
                }
                if st.damage.len() < MAX_CAPTURE_DAMAGE {
                    st.damage.push([x, y, width, height]);
                }
            }
            R::Capture => {
                if st.captured {
                    frame.post_error(
                        ext_image_copy_capture_frame_v1::Error::AlreadyCaptured,
                        "capture sent twice",
                    );
                    return;
                }
                let Some(buffer) = st.buffer.clone() else {
                    frame.post_error(
                        ext_image_copy_capture_frame_v1::Error::NoBuffer,
                        "no buffer attached",
                    );
                    return;
                };
                st.captured = true;
                let damage = std::mem::take(&mut st.damage);
                drop(st);
                state.ext_capture(frame.clone(), data, &buffer, damage);
            }
            R::Destroy => {}
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: WlClientId,
        _: &ExtImageCopyCaptureFrameV1,
        data: &FrameData,
    ) {
        state.cancel_frame(data.id, None);
        if let Some(rec) = data
            .session
            .and_then(|s| state.capture.sessions.get_mut(&s))
            && rec.frame == Some(data.id)
        {
            rec.frame = None;
        }
    }
}

impl GlobalDispatch<ZwlrScreencopyManagerV1, CaptureGlobal> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        _: &CaptureGlobal,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }

    fn can_view(client: Client, _: &CaptureGlobal) -> bool {
        caps_of(&client).capture
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &ZwlrScreencopyManagerV1,
        request: zwlr_screencopy_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use zwlr_screencopy_manager_v1::Request as R;
        let (frame, overlay_cursor, output, region) = match request {
            R::CaptureOutput {
                frame,
                overlay_cursor,
                output,
            } => (frame, overlay_cursor, output, None),
            R::CaptureOutputRegion {
                frame,
                overlay_cursor,
                output,
                x,
                y,
                width,
                height,
            } => (
                frame,
                overlay_cursor,
                output,
                Some(Rect::new(x, y, width, height)),
            ),
            _ => return,
        };
        let id = CaptureFrameId(state.next_id());
        let client_id = state.client_id(client).unwrap_or(ClientId(0));
        let source = state.output_of(&output).map(CaptureSource::Output);
        let region = match (region, source) {
            (Some(r), Some(CaptureSource::Output(o))) => {
                let logical = state
                    .outputs
                    .get(&o)
                    .map(|r| r.desc.logical_size())
                    .unwrap_or([0, 0]);
                let x0 = r.x.clamp(0, logical[0]);
                let y0 = r.y.clamp(0, logical[1]);
                let x1 = r.x.saturating_add(r.w).clamp(0, logical[0]);
                let y1 = r.y.saturating_add(r.h).clamp(0, logical[1]);
                Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
            }
            (r, _) => r,
        };
        let permitted = source.filter(|s| state.capture_permitted(*s));
        let usable = permitted.and_then(|s| state.capture_size(s, region).map(|size| (s, size)));
        let Some((src, size)) = usable else {
            init.init(
                frame,
                ScreencopyData {
                    id,
                    session: None,
                    used: Mutex::new(true),
                },
            )
            .failed();
            if let (Some(src), None) = (source, permitted) {
                state.emit(Event::CaptureRefused {
                    source: src,
                    client: client_id,
                });
            }
            return;
        };
        let session = CaptureSessionId(state.next_id());
        let f = init.init(
            frame,
            ScreencopyData {
                id,
                session: Some(session),
                used: Mutex::new(false),
            },
        );
        state.insert_session(
            session,
            SessionKind::Screencopy,
            src,
            region,
            client_id,
            overlay_cursor != 0,
        );
        if let Some(rec) = state.capture.sessions.get_mut(&session) {
            rec.frame = Some(id);
        }
        let (w, h) = (size[0] as u32, size[1] as u32);
        f.buffer(wl_shm::Format::Xrgb8888, w, h, w * 4);
        if f.version() >= 3 {
            let dmabuf = state.capture_dmabuf_formats();
            if let Some(fourcc) = [XR24, AR24]
                .into_iter()
                .find(|f| dmabuf.iter().any(|(d, _)| d == f))
            {
                f.linux_dmabuf(fourcc, w, h);
            }
            f.buffer_done();
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ScreencopyData> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        frame: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        data: &ScreencopyData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use zwlr_screencopy_frame_v1::Request as R;
        let (buffer, with_damage) = match request {
            R::Copy { buffer } => (buffer, false),
            R::CopyWithDamage { buffer } => (buffer, true),
            _ => return,
        };
        {
            let mut used = data.used.lock().unwrap_or_else(|e| e.into_inner());
            if *used {
                frame.post_error(
                    zwlr_screencopy_frame_v1::Error::AlreadyUsed,
                    "frame already used",
                );
                return;
            }
            *used = true;
        }
        let usable = data.session.and_then(|s| {
            state
                .capture
                .sessions
                .get(&s)
                .map(|r| (s, r.stopped, r.source))
        });
        let Some((session, false, source)) = usable else {
            frame.failed();
            return;
        };
        if !state.capture_permitted(source) {
            frame.failed();
            state.stop_session(session);
            return;
        }
        let Some(buf) = state.capture_buffer(session, &buffer) else {
            frame.post_error(
                zwlr_screencopy_frame_v1::Error::InvalidBuffer,
                "buffer does not match the advertised parameters",
            );
            return;
        };
        let full = vec![[0, 0, buf.width as i32, buf.height as i32]];
        state.submit_frame(
            data.id,
            session,
            FrameObj::Screencopy {
                frame: frame.clone(),
                with_damage,
            },
            buf,
            full,
            !with_damage,
        );
    }

    fn destroyed(
        state: &mut Self,
        _: WlClientId,
        _: &ZwlrScreencopyFrameV1,
        data: &ScreencopyData,
    ) {
        state.cancel_frame(data.id, None);
        if let Some(session) = data.session {
            state.drop_session(session);
        }
    }
}
