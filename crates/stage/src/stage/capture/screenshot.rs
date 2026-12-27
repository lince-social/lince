use crate::host::{Host, OutputDesc};
use crate::stage::{Stage, input::Target};
use crate::surfaces::{CaptureDst, CaptureEvent, CaptureTarget, drm_format};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak, mpsc};

const SCREENSHOT: u64 = 1 << 61;

#[derive(Debug)]
pub struct ScreenshotOutput {
    pub desc: OutputDesc,
    pub pointer: Option<([i32; 2], crate::host::CursorImage)>,
    pub bgra: mpsc::Receiver<Vec<u8>>,
}

type Start = dyn Fn(bool, Vec<ScreenshotOutput>, Arc<AtomicBool>) + Send;

pub struct ScreenshotKeys {
    pub screen: Option<u32>,
    pub region: Option<u32>,
    pub start: Box<Start>,
}

impl std::fmt::Debug for ScreenshotKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenshotKeys")
            .field("screen", &self.screen)
            .field("region", &self.region)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
pub(super) struct Screenshots {
    keys: Option<ScreenshotKeys>,
    cancel: Weak<AtomicBool>,
    next: u64,
    pending: Vec<u64>,
}

impl<H: Host> Stage<H> {
    pub fn set_screenshot_keys(&mut self, keys: ScreenshotKeys) {
        self.gfx.want_capture_pipelines();
        self.captures().screenshots.keys = Some(keys);
    }

    pub(crate) fn cancel_screenshot(&mut self) -> bool {
        let shots = &mut self.captures().screenshots;
        let active = shots
            .cancel
            .upgrade()
            .is_some_and(|flag| !flag.swap(true, Ordering::AcqRel));
        for frame in std::mem::take(&mut shots.pending) {
            self.cancel_capture(frame);
            self.end_capture_session(frame);
        }
        active
    }

    pub(crate) fn screenshot_key(&mut self, cmd: u32) -> bool {
        let Some(keys) = &self.surfaces.captures.screenshots.keys else {
            return false;
        };
        let region = keys.region == Some(cmd);
        if !region && keys.screen != Some(cmd) {
            return false;
        }
        if self.session_locked || !self.session_active() || self.cancel_screenshot() {
            return true;
        }
        let focused = match self.seat.router.focus() {
            Target::Native(item) => self.item_row(item),
            Target::Program(window) => self.window_row(window),
            Target::None => None,
        };
        let active = focused
            .and_then(|r| self.output_for_row(r, Some(self.seat.output)))
            .unwrap_or(self.seat.output);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.captures().screenshots.cancel = Arc::downgrade(&cancelled);
        let mut sources = Vec::new();
        for (output, desc) in self.output_descs().into_iter().enumerate() {
            if (!region && output != active) || !self.presentable(output) {
                continue;
            }
            let (width, height) = (desc.width, desc.height);
            let bytes = u64::from(width) * u64::from(height);
            if bytes == 0 || bytes > 67_108_864 {
                continue;
            }
            let len = bytes as usize * 4;
            let (tx, bgra) = mpsc::channel();
            let shots = &mut self.captures().screenshots;
            shots.next += 1;
            let frame = SCREENSHOT | shots.next;
            shots.pending.push(frame);
            self.capture(
                frame,
                frame,
                CaptureTarget::Output {
                    output,
                    region: None,
                },
                CaptureDst::Shm {
                    width,
                    height,
                    stride: width * 4,
                    fourcc: drm_format::XRGB8888,
                    write: Arc::new(move |rect, pixels, stride| {
                        rect == [0, 0, width as i32, height as i32]
                            && stride == width as usize * 4
                            && pixels.len() >= len
                            && tx.send(pixels[..len].to_vec()).is_ok()
                    }),
                },
                &[],
                false,
                true,
            );
            if let Some(r) = self
                .captures()
                .queued
                .last_mut()
                .filter(|r| r.frame == frame)
            {
                r.screenshot = true;
                sources.push(ScreenshotOutput {
                    desc,
                    bgra,
                    pointer: self.screenshot_pointer(output),
                });
            }
        }
        if !sources.is_empty()
            && let Some(keys) = &self.surfaces.captures.screenshots.keys
        {
            (keys.start)(region, sources, cancelled);
        }
        true
    }

    pub(crate) fn screenshot_events(&mut self) {
        let captures = self.captures();
        if captures.screenshots.pending.is_empty() {
            return;
        }
        let mut completed = Vec::new();
        captures.events.retain(|e| {
            let frame = match e {
                CaptureEvent::Done { frame, .. } | CaptureEvent::Failed { frame, .. } => *frame,
            };
            if let Some(i) = captures
                .screenshots
                .pending
                .iter()
                .position(|&f| f == frame)
            {
                completed.push(captures.screenshots.pending.swap_remove(i));
                false
            } else {
                true
            }
        });
        for frame in completed {
            self.end_capture_session(frame);
        }
        if self.surfaces.captures.screenshots.cancel.strong_count() == 0 {
            self.cancel_screenshot();
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::harness::{NullStageConfig, spawn_null};
    use crate::shell::placements::{Authority, Pose};
    use lince_wire::Mods;

    #[test]
    fn screenshot_keys_target_focus_freeze_before_selection_and_respect_cancellation() {
        let mut cfg = NullStageConfig::default();
        let mut other = cfg.outputs[0].clone();
        other.name = "Second".into();
        cfg.outputs.push(other);
        let (ends, _content, _dynamics) = lince_wire::channels().unwrap();
        let (stage, _grants, ()) = spawn_null(cfg, ends, |s| {
            let a = s.add_workspace();
            let b = s.add_workspace();
            s.add_view(0, a);
            s.add_view(1, b);
            let item = s
                .add_item(
                    b,
                    Pose::flat(0.0, 0.0),
                    [60.0, 30.0, 0.0],
                    0,
                    Authority::Authored,
                )
                .unwrap();
            s.set_focus(Target::Native(item), false);
            let (send, recv) = mpsc::channel();
            s.set_screenshot_keys(ScreenshotKeys {
                screen: Some(1901),
                region: Some(1902),
                start: Box::new(move |select, outputs, cancel| {
                    send.send((select, outputs, cancel)).unwrap();
                }),
            });
            s.set_binding(Mods(0), 0xff61, Some(1901));
            s.set_binding(Mods(Mods::CTRL), 0xff61, Some(1902));
            assert!(s.bound_key(0xff61, true, Mods(0)));
            let (select, screens, stop) = recv.try_recv().unwrap();
            assert!(!select);
            assert_eq!(screens.len(), 1);
            assert_eq!(screens[0].desc.name, "Second");
            assert_eq!(s.captures().queued.len(), 1);
            assert!(s.captures().queued[0].screenshot);
            assert!(s.bound_key(0xff1b, true, Mods(0)));
            assert!(stop.load(Ordering::Acquire));
            assert!(s.captures().queued.is_empty());
            assert!(s.bound_key(0xff61, true, Mods(Mods::CTRL)));
            let (select, screens, stop) = recv.try_recv().unwrap();
            assert!(select);
            assert_eq!(screens.len(), 2);
            assert_eq!(s.captures().queued.len(), 2);
            s.host_output_changed(1);
            assert!(stop.load(Ordering::Acquire));
            assert!(s.screenshot_key(1902));
            let (_, _, stop) = recv.try_recv().unwrap();
            s.set_session_locked(true);
            assert!(stop.load(Ordering::Acquire));
            assert!(s.screenshot_key(1901));
            assert!(recv.try_recv().is_err());
            assert!(s.captures().sessions.is_empty());
            assert!(!s.screenshot_key(1903));
        })
        .unwrap();
        stage.stop().unwrap();
    }
}
