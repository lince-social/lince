//! Explicit synchronization (`linux-drm-syncobj-v1`). A commit's acquire and release timeline
//! points reach the Stage as plain file descriptors with their point values: the Stage waits on
//! the acquire point before it samples the buffer and signals the release point when it no longer
//! reads it (it owns the DRM device). The compositor checks the protocol's rules and makes sure
//! a release point is never lost: a synchronised subsurface's cached commit that is replaced
//! before it applies hands its release point over as unused.

use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Arc, Mutex};

use smithay::reexports::wayland_protocols::wp::linux_drm_syncobj::v1::server::{
    wp_linux_drm_syncobj_manager_v1::{self, WpLinuxDrmSyncobjManagerV1},
    wp_linux_drm_syncobj_surface_v1::{self, WpLinuxDrmSyncobjSurfaceV1},
    wp_linux_drm_syncobj_timeline_v1::{self, WpLinuxDrmSyncobjTimelineV1},
};
use smithay::reexports::wayland_server::backend::{ClientId as WlClientId, ObjectId};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, Weak,
};
use smithay::wayland::compositor::{self, BufferAssignment, Cacheable, HookId, SurfaceAttributes};
use smithay::wayland::dmabuf::get_dmabuf;

use crate::state::State;
use crate::types::*;

/// Global data of `wp_linux_drm_syncobj_manager_v1`.
pub(crate) struct SyncobjGlobal;

/// An imported timeline: the client's syncobj file descriptor.
pub(crate) struct TimelineData(Arc<OwnedFd>);

/// The surface a `wp_linux_drm_syncobj_surface_v1` extends, and its pre-commit check.
pub(crate) struct SyncSurfaceData {
    surface: Weak<WlSurface>,
    hook: Mutex<Option<HookId>>,
}

/// Marks a surface as extended (at most one object per surface).
#[derive(Default)]
pub(crate) struct SyncSurfaceCell(Mutex<Option<WpLinuxDrmSyncobjSurfaceV1>>);

/// A timeline point with the object it was set through (to tell identical timelines apart).
#[derive(Clone)]
struct Point {
    point: SyncPoint,
    timeline: ObjectId,
}

/// The double-buffered points of a surface, applied with its commits.
#[derive(Default)]
pub(crate) struct SyncCached {
    acquire: Option<Point>,
    release: Option<Point>,
    /// Release points of cached commits replaced before they applied: never read, release now.
    unused: Vec<SyncPoint>,
}

impl Cacheable for SyncCached {
    fn commit(&mut self, _dh: &DisplayHandle) -> Self {
        std::mem::take(self)
    }

    fn merge_into(self, into: &mut Self, _dh: &DisplayHandle) {
        if self.acquire.is_some() || self.release.is_some() {
            if let Some(old) = into.release.take() {
                into.unused.push(old.point);
            }
            into.acquire = self.acquire;
            into.release = self.release;
        }
        into.unused.extend(self.unused);
    }
}

impl SyncCached {
    /// Takes what the commit that just applied carries for the Stage.
    pub(crate) fn take_delivery(&mut self) -> (Option<ExplicitSync>, Vec<SyncPoint>) {
        let sync = match (self.acquire.take(), self.release.take()) {
            (Some(a), Some(r)) => Some(ExplicitSync {
                acquire: a.point,
                release: r.point,
            }),
            _ => None,
        };
        (sync, std::mem::take(&mut self.unused))
    }
}

/// Whether a file descriptor is a DRM syncobj (the kernel names their files `syncobj_file`).
fn is_syncobj(fd: &OwnedFd) -> bool {
    std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))
        .is_ok_and(|p| p.as_os_str() == "anon_inode:syncobj_file")
}

/// The protocol's rules, checked when the surface commits (before the state applies).
fn check_commit(_: &mut State, _: &DisplayHandle, surface: &WlSurface) {
    compositor::with_states(surface, |states| {
        let Some(sync_surface) = states
            .data_map
            .get::<SyncSurfaceCell>()
            .and_then(|c| c.0.lock().ok()?.clone())
        else {
            return;
        };
        let new_buffer = {
            let mut attrs = states.cached_state.get::<SurfaceAttributes>();
            match attrs.pending().buffer.as_ref() {
                Some(BufferAssignment::NewBuffer(b)) => Some(b.clone()),
                _ => None,
            }
        };
        let mut cached = states.cached_state.get::<SyncCached>();
        let p = cached.pending();
        use wp_linux_drm_syncobj_surface_v1::Error as E;
        let error = match (&p.acquire, &p.release, &new_buffer) {
            (None, None, None) => None,
            (_, _, None) => Some((E::NoBuffer, "timeline points without a new buffer")),
            (None, _, Some(_)) => Some((E::NoAcquirePoint, "a buffer without an acquire point")),
            (Some(_), None, Some(_)) => {
                Some((E::NoReleasePoint, "a buffer without a release point"))
            }
            (Some(a), Some(r), Some(b)) => {
                if a.timeline == r.timeline && r.point.point <= a.point.point {
                    Some((
                        E::ConflictingPoints,
                        "the release point is not after the acquire point on one timeline",
                    ))
                } else if get_dmabuf(b).is_err() {
                    Some((
                        E::UnsupportedBuffer,
                        "explicit synchronization needs a dmabuf buffer",
                    ))
                } else {
                    None
                }
            }
        };
        if let Some((code, msg)) = error {
            sync_surface.post_error(code, msg);
        }
    });
}

impl GlobalDispatch<WpLinuxDrmSyncobjManagerV1, SyncobjGlobal> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpLinuxDrmSyncobjManagerV1>,
        _: &SyncobjGlobal,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<WpLinuxDrmSyncobjManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        manager: &WpLinuxDrmSyncobjManagerV1,
        request: wp_linux_drm_syncobj_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        use wp_linux_drm_syncobj_manager_v1::Request as R;
        match request {
            R::GetSurface { id, surface } => {
                let taken = compositor::with_states(&surface, |states| {
                    states
                        .data_map
                        .insert_if_missing_threadsafe(SyncSurfaceCell::default);
                    states.data_map.get::<SyncSurfaceCell>().is_some_and(|c| {
                        c.0.lock()
                            .is_ok_and(|g| g.as_ref().is_some_and(|s| s.is_alive()))
                    })
                });
                if taken {
                    manager.post_error(
                        wp_linux_drm_syncobj_manager_v1::Error::SurfaceExists,
                        "the surface already has a synchronization object",
                    );
                    return;
                }
                let hook = compositor::add_pre_commit_hook::<State, _>(&surface, check_commit);
                let obj = init.init(
                    id,
                    SyncSurfaceData {
                        surface: surface.downgrade(),
                        hook: Mutex::new(Some(hook)),
                    },
                );
                compositor::with_states(&surface, |states| {
                    if let Some(c) = states.data_map.get::<SyncSurfaceCell>()
                        && let Ok(mut g) = c.0.lock()
                    {
                        *g = Some(obj);
                    }
                });
            }
            R::ImportTimeline { id, fd } => {
                if !is_syncobj(&fd) {
                    manager.post_error(
                        wp_linux_drm_syncobj_manager_v1::Error::InvalidTimeline,
                        "not a DRM syncobj",
                    );
                    return;
                }
                init.init(id, TimelineData(Arc::new(fd)));
            }
            R::Destroy => {}
            _ => {}
        }
    }
}

impl Dispatch<WpLinuxDrmSyncobjTimelineV1, TimelineData> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpLinuxDrmSyncobjTimelineV1,
        _: wp_linux_drm_syncobj_timeline_v1::Request,
        _: &TimelineData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<WpLinuxDrmSyncobjSurfaceV1, SyncSurfaceData> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        obj: &WpLinuxDrmSyncobjSurfaceV1,
        request: wp_linux_drm_syncobj_surface_v1::Request,
        data: &SyncSurfaceData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use wp_linux_drm_syncobj_surface_v1::Request as R;
        let (timeline, hi, lo, acquire) = match request {
            R::SetAcquirePoint {
                timeline,
                point_hi,
                point_lo,
            } => (timeline, point_hi, point_lo, true),
            R::SetReleasePoint {
                timeline,
                point_hi,
                point_lo,
            } => (timeline, point_hi, point_lo, false),
            _ => return,
        };
        let Ok(surface) = data.surface.upgrade() else {
            obj.post_error(
                wp_linux_drm_syncobj_surface_v1::Error::NoSurface,
                "the surface was destroyed",
            );
            return;
        };
        let Some(fd) = timeline.data::<TimelineData>().map(|t| t.0.clone()) else {
            return;
        };
        let point = Point {
            point: SyncPoint {
                timeline: fd,
                point: (u64::from(hi) << 32) | u64::from(lo),
            },
            timeline: timeline.id(),
        };
        compositor::with_states(&surface, |states| {
            let mut cached = states.cached_state.get::<SyncCached>();
            if acquire {
                cached.pending().acquire = Some(point);
            } else {
                cached.pending().release = Some(point);
            }
        });
    }

    fn destroyed(
        _: &mut Self,
        _: WlClientId,
        _: &WpLinuxDrmSyncobjSurfaceV1,
        data: &SyncSurfaceData,
    ) {
        let Ok(surface) = data.surface.upgrade() else {
            return;
        };
        if let Some(hook) = data.hook.lock().ok().and_then(|mut h| h.take()) {
            compositor::remove_pre_commit_hook(&surface, hook);
        }
        compositor::with_states(&surface, |states| {
            let mut cached = states.cached_state.get::<SyncCached>();
            let pending = cached.pending();
            pending.acquire = None;
            pending.release = None;
            if let Some(c) = states.data_map.get::<SyncSurfaceCell>()
                && let Ok(mut g) = c.0.lock()
            {
                *g = None;
            }
        });
    }
}
