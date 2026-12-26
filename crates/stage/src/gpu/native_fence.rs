use super::device::DeviceShared;
use super::{GpuError, GpuResult, VkCtx};
use ash::vk;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};

pub(crate) struct FenceWatch {
    shared: Arc<DeviceShared>,
    timeline: vk::Semaphore,
    tx: Option<mpsc::Sender<u64>>,
    worker: Option<JoinHandle<()>>,
    reached: u64,
    failed: Arc<AtomicBool>,
    pub(crate) failures: u64,
}

impl FenceWatch {
    pub(crate) fn new(shared: &Arc<DeviceShared>) -> GpuResult<Self> {
        let mut ty =
            vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
        let info = vk::SemaphoreCreateInfo::default().push_next(&mut ty);
        let timeline =
            unsafe { shared.device.create_semaphore(&info, None) }.ctx("vkCreateSemaphore")?;
        let (tx, rx) = mpsc::channel();
        let failed = Arc::new(AtomicBool::new(false));
        let mut watch = Self {
            failed: failed.clone(),
            shared: shared.clone(),
            timeline,
            tx: Some(tx),
            worker: None,
            reached: 0,
            failures: 0,
        };
        let stage = thread::current();
        let gpu = shared.clone();
        watch.worker = Some(
            thread::Builder::new()
                .name("gpu-completion".into())
                .spawn(move || {
                    while let Ok(serial) = rx.recv() {
                        let result = wait(&gpu, timeline, serial);
                        if result.is_err() {
                            failed.store(true, Ordering::Release);
                            stage.unpark();
                            break;
                        }
                        stage.unpark();
                    }
                })
                .map_err(|e| GpuError::Platform(e.to_string()))?,
        );
        Ok(watch)
    }

    pub(crate) fn timeline(&self) -> vk::Semaphore {
        self.timeline
    }

    pub(crate) fn arm(&mut self, serial: u64) -> bool {
        let sent = self.tx.as_ref().is_some_and(|tx| tx.send(serial).is_ok());
        self.failures += u64::from(!sent);
        sent
    }

    pub(crate) fn reached(&mut self) -> u64 {
        if self.failed.load(Ordering::Acquire) {
            self.failures += 1;
        }
        match unsafe {
            self.shared
                .device
                .get_semaphore_counter_value(self.timeline)
        } {
            Ok(value) => self.reached = self.reached.max(value),
            Err(_) => self.failures += 1,
        }
        self.reached
    }

    pub(crate) fn last_reached(&self) -> u64 {
        self.reached
    }

    pub(crate) fn wait(&self, serial: u64) {
        let _ = wait(&self.shared, self.timeline, serial);
    }
}

fn wait(gpu: &DeviceShared, timeline: vk::Semaphore, serial: u64) -> Result<(), vk::Result> {
    let semaphores = [timeline];
    let values = [serial];
    let info = vk::SemaphoreWaitInfo::default()
        .semaphores(&semaphores)
        .values(&values);
    unsafe { gpu.device.wait_semaphores(&info, u64::MAX) }
}

impl Drop for FenceWatch {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        unsafe { self.shared.device.destroy_semaphore(self.timeline, None) };
    }
}
