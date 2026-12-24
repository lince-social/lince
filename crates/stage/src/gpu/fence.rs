use super::device::DeviceShared;
use super::syncobj::DrmSync;
use ash::vk;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd};
use std::sync::Arc;

const IGNORES_DEADLINE: &[&str] = &["i915"];

fn timeline_wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("LINCE_STAGE_FENCE_WATCH")
            .map(|v| v != "sync-file")
            .unwrap_or(true)
    })
}

pub(crate) fn deadlines_for(driver: Option<&str>) -> bool {
    match std::env::var("LINCE_STAGE_FENCE_DEADLINE").as_deref() {
        Ok("off" | "0") => false,
        Ok("on" | "1") => true,
        _ => !driver.is_some_and(|d| IGNORES_DEADLINE.contains(&d)),
    }
}

pub(crate) struct FenceWatch {
    shared: Arc<DeviceShared>,
    timeline: vk::Semaphore,
    sync: DrmSync,
    handle: u32,
    eventfd: OwnedFd,
    reached: u64,
    pub(crate) deadlines: bool,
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

    pub(crate) fn timeline(&self) -> vk::Semaphore {
        self.timeline
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.eventfd.as_fd()
    }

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

    pub(crate) fn last_reached(&self) -> u64 {
        self.reached
    }

    pub(crate) fn wait(&self, serial: u64) {
        let (semaphores, values) = ([self.timeline], [serial]);
        let info = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        // SAFETY: the semaphore belongs to this device and a submission signals `serial` on it;
        // waiting has no side effects.
        let _ = unsafe { self.shared.device.wait_semaphores(&info, u64::MAX) };
    }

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
