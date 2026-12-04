//! Content-update timing: `commit-timing-v1` (the earliest time a commit may be shown) and
//! `fifo-v1` (barriers that keep a program's frames in order, at most one per refresh). Both are
//! kept with the commit they belong to (through a synchronised subsurface's cache too) and handed
//! to the Stage, which decides when content is latched (S-02): nothing is held back here.

use std::sync::Mutex;
use std::time::Duration;

use smithay::reexports::wayland_protocols::wp::commit_timing::v1::server::{
    wp_commit_timer_v1::{self, WpCommitTimerV1},
    wp_commit_timing_manager_v1::{self, WpCommitTimingManagerV1},
};
use smithay::reexports::wayland_protocols::wp::fifo::v1::server::{
    wp_fifo_manager_v1::{self, WpFifoManagerV1},
    wp_fifo_v1::{self, WpFifoV1},
};
use smithay::reexports::wayland_server::backend::ClientId as WlClientId;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, Weak,
};
use smithay::wayland::compositor::{self, Cacheable};

use crate::state::State;

/// Global data of both managers.
pub(crate) struct TimingGlobal;

/// The surface a timer or a FIFO object belongs to.
pub(crate) struct SurfaceRef(Weak<WlSurface>);

/// At most one timer and one FIFO object per surface.
#[derive(Default)]
pub(crate) struct TimingCells {
    timer: Mutex<Option<WpCommitTimerV1>>,
    fifo: Mutex<Option<WpFifoV1>>,
}

/// The timing of a commit, double-buffered with it.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TimingCached {
    pub target: Option<Duration>,
    pub set_barrier: bool,
    pub wait_barrier: bool,
}

impl Cacheable for TimingCached {
    fn commit(&mut self, _dh: &DisplayHandle) -> Self {
        std::mem::take(self)
    }

    fn merge_into(self, into: &mut Self, _dh: &DisplayHandle) {
        if self.target.is_some() {
            into.target = self.target;
        }
        into.set_barrier |= self.set_barrier;
        into.wait_barrier |= self.wait_barrier;
    }
}

fn cells(surface: &WlSurface) {
    compositor::with_states(surface, |s| {
        s.data_map
            .insert_if_missing_threadsafe(TimingCells::default);
    });
}

impl GlobalDispatch<WpCommitTimingManagerV1, TimingGlobal> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpCommitTimingManagerV1>,
        _: &TimingGlobal,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<WpCommitTimingManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        manager: &WpCommitTimingManagerV1,
        request: wp_commit_timing_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wp_commit_timing_manager_v1::Request::GetTimer { id, surface } = request {
            cells(&surface);
            let taken = compositor::with_states(&surface, |s| {
                s.data_map.get::<TimingCells>().is_some_and(|c| {
                    c.timer
                        .lock()
                        .is_ok_and(|t| t.as_ref().is_some_and(|t| t.is_alive()))
                })
            });
            if taken {
                manager.post_error(
                    wp_commit_timing_manager_v1::Error::CommitTimerExists,
                    "the surface already has a commit timer",
                );
                return;
            }
            let timer = init.init(id, SurfaceRef(surface.downgrade()));
            compositor::with_states(&surface, |s| {
                if let Some(c) = s.data_map.get::<TimingCells>()
                    && let Ok(mut t) = c.timer.lock()
                {
                    *t = Some(timer);
                }
            });
        }
    }
}

impl Dispatch<WpCommitTimerV1, SurfaceRef> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        timer: &WpCommitTimerV1,
        request: wp_commit_timer_v1::Request,
        data: &SurfaceRef,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wp_commit_timer_v1::Request::SetTimestamp {
            tv_sec_hi,
            tv_sec_lo,
            tv_nsec,
        } = request
        {
            let Ok(surface) = data.0.upgrade() else {
                timer.post_error(
                    wp_commit_timer_v1::Error::SurfaceDestroyed,
                    "the surface was destroyed",
                );
                return;
            };
            if tv_nsec >= 1_000_000_000 {
                timer.post_error(
                    wp_commit_timer_v1::Error::InvalidTimestamp,
                    "tv_nsec out of range",
                );
                return;
            }
            let at = Duration::new((u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo), tv_nsec);
            let exists = compositor::with_states(&surface, |s| {
                let mut c = s.cached_state.get::<TimingCached>();
                let p = c.pending();
                let exists = p.target.is_some();
                p.target = Some(at);
                exists
            });
            if exists {
                timer.post_error(
                    wp_commit_timer_v1::Error::TimestampExists,
                    "a timestamp was already set for this commit",
                );
            }
        }
    }

    fn destroyed(_: &mut Self, _: WlClientId, _: &WpCommitTimerV1, data: &SurfaceRef) {
        if let Ok(surface) = data.0.upgrade() {
            compositor::with_states(&surface, |s| {
                if let Some(c) = s.data_map.get::<TimingCells>()
                    && let Ok(mut t) = c.timer.lock()
                {
                    *t = None;
                }
            });
        }
    }
}

impl GlobalDispatch<WpFifoManagerV1, TimingGlobal> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpFifoManagerV1>,
        _: &TimingGlobal,
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<WpFifoManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        manager: &WpFifoManagerV1,
        request: wp_fifo_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wp_fifo_manager_v1::Request::GetFifo { id, surface } = request {
            cells(&surface);
            let taken = compositor::with_states(&surface, |s| {
                s.data_map.get::<TimingCells>().is_some_and(|c| {
                    c.fifo
                        .lock()
                        .is_ok_and(|f| f.as_ref().is_some_and(|f| f.is_alive()))
                })
            });
            if taken {
                manager.post_error(
                    wp_fifo_manager_v1::Error::AlreadyExists,
                    "the surface already has a fifo object",
                );
                return;
            }
            let fifo = init.init(id, SurfaceRef(surface.downgrade()));
            compositor::with_states(&surface, |s| {
                if let Some(c) = s.data_map.get::<TimingCells>()
                    && let Ok(mut f) = c.fifo.lock()
                {
                    *f = Some(fifo);
                }
            });
        }
    }
}

impl Dispatch<WpFifoV1, SurfaceRef> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        fifo: &WpFifoV1,
        request: wp_fifo_v1::Request,
        data: &SurfaceRef,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let barrier = match request {
            wp_fifo_v1::Request::SetBarrier => true,
            wp_fifo_v1::Request::WaitBarrier => false,
            _ => return,
        };
        let Ok(surface) = data.0.upgrade() else {
            fifo.post_error(
                wp_fifo_v1::Error::SurfaceDestroyed,
                "the surface was destroyed",
            );
            return;
        };
        compositor::with_states(&surface, |s| {
            let mut c = s.cached_state.get::<TimingCached>();
            if barrier {
                c.pending().set_barrier = true;
            } else {
                c.pending().wait_barrier = true;
            }
        });
    }

    fn destroyed(_: &mut Self, _: WlClientId, _: &WpFifoV1, data: &SurfaceRef) {
        if let Ok(surface) = data.0.upgrade() {
            compositor::with_states(&surface, |s| {
                if let Some(c) = s.data_map.get::<TimingCells>()
                    && let Ok(mut f) = c.fifo.lock()
                {
                    *f = None;
                }
            });
        }
    }
}
