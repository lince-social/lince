//! Presentation hints of a surface's content for the Stage and the display host:
//! `wp_tearing_control_v1` (a fullscreen game accepts tearing for less latency) here, and
//! `wp_content_type_v1` (photo, video, game) through Smithay. Both are double-buffered with the
//! commit and reach the Stage in [`crate::SurfaceCommit`]; nothing is decided here. The physical
//! host honours an asynchronous hint with an asynchronous flip while the surface is scanned out
//! directly; everywhere else it is a hint only (DECISIONS.md P-04).

use std::sync::Mutex;

use smithay::reexports::wayland_protocols::wp::content_type::v1::server::wp_content_type_v1;
use smithay::reexports::wayland_protocols::wp::tearing_control::v1::server::{
    wp_tearing_control_manager_v1::{self, WpTearingControlManagerV1},
    wp_tearing_control_v1::{self, WpTearingControlV1},
};
use smithay::reexports::wayland_server::backend::ClientId as WlClientId;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum, Weak,
};
use smithay::wayland::compositor::{self, Cacheable, SurfaceData};
use smithay::wayland::content_type::ContentTypeSurfaceCachedState;

use crate::state::State;
use crate::types::{ContentType, PresentationHint};

/// Global data of `wp_tearing_control_manager_v1`.
pub(crate) struct TearingGlobal;

/// The surface a tearing-control object extends.
pub(crate) struct TearingData(Weak<WlSurface>);

/// At most one tearing-control object per surface.
#[derive(Default)]
struct TearingCell(Mutex<Option<WpTearingControlV1>>);

/// The hint, double-buffered with the surface's commits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TearingCached(pub PresentationHint);

impl Cacheable for TearingCached {
    fn commit(&mut self, _dh: &DisplayHandle) -> Self {
        *self
    }

    fn merge_into(self, into: &mut Self, _dh: &DisplayHandle) {
        *into = self;
    }
}

/// The hints of the state that just became current. A surface that never used either protocol
/// costs two lookups, and gets no cached state of their kinds.
pub(crate) fn current_hints(states: &SurfaceData) -> (PresentationHint, ContentType) {
    let hint = match states.cached_state.has::<TearingCached>() {
        true => states.cached_state.get::<TearingCached>().current().0,
        false => PresentationHint::Vsync,
    };
    let content = match states.cached_state.has::<ContentTypeSurfaceCachedState>() {
        true => match *states
            .cached_state
            .get::<ContentTypeSurfaceCachedState>()
            .current()
            .content_type()
        {
            wp_content_type_v1::Type::Photo => ContentType::Photo,
            wp_content_type_v1::Type::Video => ContentType::Video,
            wp_content_type_v1::Type::Game => ContentType::Game,
            _ => ContentType::None,
        },
        false => ContentType::None,
    };
    (hint, content)
}

fn set_pending(surface: &WlSurface, hint: PresentationHint) {
    compositor::with_states(surface, |s| {
        s.cached_state.get::<TearingCached>().pending().0 = hint
    });
}

impl GlobalDispatch<WpTearingControlManagerV1, TearingGlobal> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpTearingControlManagerV1>,
        _: &TearingGlobal,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<WpTearingControlManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        manager: &WpTearingControlManagerV1,
        request: wp_tearing_control_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wp_tearing_control_manager_v1::Request::GetTearingControl { id, surface } = request {
            let taken = compositor::with_states(&surface, |s| {
                s.data_map
                    .insert_if_missing_threadsafe(TearingCell::default);
                s.data_map.get::<TearingCell>().is_some_and(|c| {
                    c.0.lock()
                        .is_ok_and(|t| t.as_ref().is_some_and(|t| t.is_alive()))
                })
            });
            if taken {
                manager.post_error(
                    wp_tearing_control_manager_v1::Error::TearingControlExists,
                    "the surface already has a tearing control object",
                );
                return;
            }
            let object = init.init(id, TearingData(surface.downgrade()));
            compositor::with_states(&surface, |s| {
                if let Some(c) = s.data_map.get::<TearingCell>()
                    && let Ok(mut t) = c.0.lock()
                {
                    *t = Some(object);
                }
            });
        }
    }
}

impl Dispatch<WpTearingControlV1, TearingData> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpTearingControlV1,
        request: wp_tearing_control_v1::Request,
        data: &TearingData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Ok(surface) = data.0.upgrade() else {
            return;
        };
        match request {
            wp_tearing_control_v1::Request::SetPresentationHint { hint } => {
                let hint = match hint {
                    WEnum::Value(wp_tearing_control_v1::PresentationHint::Async) => {
                        PresentationHint::Async
                    }
                    _ => PresentationHint::Vsync,
                };
                set_pending(&surface, hint);
            }
            wp_tearing_control_v1::Request::Destroy => {
                set_pending(&surface, PresentationHint::Vsync)
            }
            _ => {}
        }
    }

    fn destroyed(_: &mut Self, _: WlClientId, object: &WpTearingControlV1, data: &TearingData) {
        if let Ok(surface) = data.0.upgrade() {
            compositor::with_states(&surface, |s| {
                if let Some(c) = s.data_map.get::<TearingCell>()
                    && let Ok(mut t) = c.0.lock()
                    && t.as_ref().is_some_and(|t| t == object)
                {
                    *t = None;
                }
            });
        }
    }
}
