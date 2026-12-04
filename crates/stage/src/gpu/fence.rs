//! How the Stage learns that a frame has completed (render's DR-60; `04c` C4 step 12).
//!
//! Every frame's submission signals one timeline semaphore at the frame's serial. The semaphore
//! was exported once as a DRM syncobj and imported on the device's render node, and one eventfd
//! stays in the Stage's `epoll` set (edge-triggered) for the Stage's whole life. After a submission
//! one `DRM_IOCTL_SYNCOBJ_EVENTFD` (Linux 6.6) asks the kernel to signal the eventfd when the
//! frame's point signals. The eventfd is only a doorbell: when it rings, the semaphore's value
//! (`vkGetSemaphoreCounterValue`, one `DRM_IOCTL_SYNCOBJ_QUERY`) says which frames are done, all of
//! them at once, and it is how the device's own layers (validation) learn it too. A sync file per
//! frame cost the kernel a wait for the submission, the export and a fence reset, a deadline, two
//! `epoll_ctl` calls, a `close` and a second reset at completion: eight calls instead of two.
//!
//! The sync file stays where it is needed or the eventfd is not available: a frame drawn into a
//! scan-out buffer (the KMS host's in-fence), a kernel before 6.6, a driver whose semaphores are
//! not syncobjs, `LINCE_STAGE_FENCE_WATCH=sync-file`. The eventfd rings when the sync file would
//! have become readable (both are callbacks of the frame's fence), so the submit-to-fence time the
//! lead counts (DR-51) is kept.

use super::device::DeviceShared;
use super::syncobj::DrmSync;
use ash::vk;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd};
use std::sync::Arc;

/// Drivers whose fences do nothing with a deadline (`dma_fence_ops::set_deadline`): i915 in
/// Linux 6.18 has none (DR-25's finding), so a deadline there costs an ioctl a frame for nothing.
const IGNORES_DEADLINE: &[&str] = &["i915"];

/// Whether frames are watched on the timeline (`LINCE_STAGE_FENCE_WATCH=sync-file` exports a sync
/// file for every frame instead: before-and-after runs in one binary).
fn timeline_wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("LINCE_STAGE_FENCE_WATCH")
            .map(|v| v != "sync-file")
            .unwrap_or(true)
    })
}

/// Whether a frame's fence gets its vblank as a deadline (DR-25) on kernel driver `driver`:
/// `LINCE_STAGE_FENCE_DEADLINE=on` or `off`, else on unless the driver ignores deadlines.
pub(crate) fn deadlines_for(driver: Option<&str>) -> bool {
    match std::env::var("LINCE_STAGE_FENCE_DEADLINE").as_deref() {
        Ok("off" | "0") => false,
        Ok("on" | "1") => true,
        _ => !driver.is_some_and(|d| IGNORES_DEADLINE.contains(&d)),
    }
}

/// The frames' timeline and its eventfd.
pub(crate) struct FenceWatch {
    shared: Arc<DeviceShared>,
    timeline: vk::Semaphore,
    sync: DrmSync,
    /// The timeline's syncobj on `sync`'s node.
    handle: u32,
    /// Rung by the kernel at each armed point; never read (edge-triggered in `epoll`).
    eventfd: OwnedFd,
    /// The value the timeline was last seen at.
    reached: u64,
    /// Whether frames' points get their vblank as a deadline (DR-25).
    pub(crate) deadlines: bool,
    /// Arms that failed: those frames were waited for instead (never expected).
    pub(crate) failures: u64,
}

impl std::fmt::Debug for FenceWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FenceWatch")
            .field("reached", &self.reached)
            .field("deadlines", &self.deadlines)
            .field("failures", &self.failures)
            .finish_non_exhaustive()
    }
}

impl FenceWatch {
    /// The watch, when the device exports timeline semaphores as syncobjs and the kernel signals
    /// eventfds from them; `None` otherwise (every frame then exports a sync file).
    pub(crate) fn new(shared: &Arc<DeviceShared>) -> Option<FenceWatch> {
        if !timeline_wanted() {
            return None;
        }
        let semaphore_fd = shared.semaphore_fd.as_ref()?;
        let (_, minor) = shared.info.drm_render?;
        let sync = DrmSync::open(Some(minor)).ok()?;
        if !sync.eventfd_works() {
            return None;
        }
        let eventfd = rustix::event::eventfd(
            0,
            rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
        )
        .ok()?;
        let deadlines = deadlines_for(sync.driver_name().ok().as_deref());
        let dev = &shared.device;
        let mut ty = vk::SemaphoreTypeCreateInfo::default()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(0);
        let mut export = vk::ExportSemaphoreCreateInfo::default()
            .handle_types(vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_FD);
        let info = vk::SemaphoreCreateInfo::default()
            .push_next(&mut ty)
            .push_next(&mut export);
        // SAFETY: valid create info; the device enabled timeline semaphores and their OPAQUE_FD
        // export (`DeviceInfo::timeline_export`, which `semaphore_fd` stands for).
        let timeline = unsafe { dev.create_semaphore(&info, None) }.ok()?;
        let get = vk::SemaphoreGetFdInfoKHR::default()
            .semaphore(timeline)
            .handle_type(vk::ExternalSemaphoreHandleTypeFlags::OPAQUE_FD);
        // SAFETY: the semaphore was created exportable as OPAQUE_FD and has no pending signal.
        let handle = match unsafe { semaphore_fd.get_semaphore_fd(&get) } {
            Ok(raw) if raw >= 0 => {
                // SAFETY: a new descriptor the driver returned, which this process now owns. It is
                // closed at the end of this statement: the imported handle holds the syncobj.
                let fd = unsafe { OwnedFd::from_raw_fd(raw) };
                sync.import(fd.as_fd()).ok()
            }
            _ => None,
        };
        let Some(handle) = handle else {
            // SAFETY: the semaphore was never submitted.
            unsafe { dev.destroy_semaphore(timeline, None) };
            return None;
        };
        Some(FenceWatch {
            shared: shared.clone(),
            timeline,
            sync,
            handle,
            eventfd,
            reached: 0,
            deadlines,
            failures: 0,
        })
    }

    /// The semaphore every submission signals at its frame's serial.
    pub(crate) fn timeline(&self) -> vk::Semaphore {
        self.timeline
    }

    /// The doorbell: in the Stage's `epoll` set, edge-triggered, for as long as the Stage lives.
    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.eventfd.as_fd()
    }

    /// Rings the doorbell when point `serial`, which a submission has just signalled, signals.
    /// `false`: it could not be armed (the caller waits for the point instead).
    pub(crate) fn arm(&mut self, serial: u64) -> bool {
        match self
            .sync
            .arm_eventfd(self.handle, serial, self.eventfd.as_fd())
        {
            Ok(()) => true,
            Err(_) => {
                self.failures += 1;
                false
            }
        }
    }

    /// The highest serial whose frame is done: the timeline's value, read through the device (one
    /// `DRM_IOCTL_SYNCOBJ_QUERY`), so the device's layers see the completion as well.
    pub(crate) fn reached(&mut self) -> u64 {
        // SAFETY: the semaphore belongs to this device and is a timeline semaphore; the query has
        // no side effects.
        if let Ok(v) = unsafe {
            self.shared
                .device
                .get_semaphore_counter_value(self.timeline)
        } {
            self.reached = self.reached.max(v);
        }
        self.reached
    }

    /// The timeline's value as last read ([`FenceWatch::reached`]): no system call.
    pub(crate) fn last_reached(&self) -> u64 {
        self.reached
    }

    /// Blocks until point `serial` has signalled: a frame whose arm failed (never expected).
    pub(crate) fn wait(&self, serial: u64) {
        let (semaphores, values) = ([self.timeline], [serial]);
        let info = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        // SAFETY: the semaphore belongs to this device and a submission signals `serial` on it;
        // waiting has no side effects.
        let _ = unsafe { self.shared.device.wait_semaphores(&info, u64::MAX) };
    }

    /// Tells the driver that frame `serial` is needed by `deadline_ns` (its vblank), where the
    /// driver uses deadlines (DR-25). Never waits.
    pub(crate) fn set_deadline(&self, serial: u64, deadline_ns: u64) {
        if self.deadlines {
            let _ = self.sync.set_deadline(self.handle, serial, deadline_ns);
        }
    }
}

impl Drop for FenceWatch {
    fn drop(&mut self) {
        self.sync.destroy(self.handle);
        // SAFETY: the frame pool that owns this watch drained the queue before its fields are
        // dropped (`FramePool::drop`), so no submission signals the semaphore any more.
        unsafe { self.shared.device.destroy_semaphore(self.timeline, None) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_are_off_only_where_the_driver_ignores_them() {
        if std::env::var("LINCE_STAGE_FENCE_DEADLINE").is_ok() {
            return;
        }
        assert!(!deadlines_for(Some("i915")));
        assert!(deadlines_for(Some("msm")));
        assert!(deadlines_for(Some("xe")));
        assert!(deadlines_for(None));
    }
}
