//! Hosts: where frames go (design: `02a` §1.1 `trait Host`).
//!
//! The Stage is the same code over every host. A host owns its outputs' targets, says when a
//! frame flipped, and delivers host-side input. Two hosts exist in this package:
//!
//! - [`headless::HeadlessHost`]: off-screen images and a virtual vblank, for automated
//!   measurement and tests. It behaves like a display plane: a submitted frame flips at the
//!   first vblank at or after its target at which its GPU work has completed.
//! - [`nested::NestedHost`]: windows in the running Wayland compositor, each with a Vulkan
//!   swapchain (the ordinary-window host of `02` §4).
//! - [`null::NullHost`]: virtual vblanks and no images, for a Stage with no GPU
//!   (`Stage::new_null`): the Stage and Content tested together without a device.
//!
//! The display-plane host (KMS) comes in a later package; nothing in this interface is
//! specific to the two hosts above, and every method takes an output index.

pub mod headless;
pub mod nested;
pub mod null;
pub mod seat;

use crate::gpu::{PresentWait, TargetImage};
use crate::measure::InputClass;
use crate::scene::damage::Region;
use crate::time::Ns;
use std::os::fd::BorrowedFd;

/// Index of an output within its host.
pub type OutputId = usize;

/// Description of one output.
#[derive(Clone, Debug)]
pub struct OutputDesc {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Nominal refresh period.
    pub period_ns: u64,
    /// Device px per logical px.
    pub scale: f32,
    /// Timestamp of a past vblank, if the host knows the phase before the first flip.
    pub phase: Option<Ns>,
    /// Time from the vblank a frame is targeted at to the moment the host shows it. Zero for a
    /// display plane; a nested host adds what the host compositor adds.
    pub present_latency_ns: u64,
    /// Frames for this output need a semaphore for the host's present call.
    pub needs_present_wait: bool,
    /// The host reports the moment a frame reached the screen separately from the flip
    /// (`HostEvent::Presented`). When false, the flip is that moment.
    pub reports_presentation: bool,
    /// While this output is idle the host shows a frame as soon as it is given one, so the
    /// first frame after idle is composed at once instead of at the late latch. True for a
    /// window in another compositor; false for a display plane, which flips only at a vblank.
    pub shows_at_once_when_idle: bool,
}

/// Cursor change that travels with a commit. Hosts without a cursor plane ignore it; the hook
/// is here for the display-plane host (C7: cursor-only commits).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum CursorUpdate {
    #[default]
    Unchanged,
    Move { x: f32, y: f32 },
}

/// A frame handed to the host.
#[derive(Clone, Copy, Debug)]
pub struct PresentInfo {
    pub serial: u64,
    /// The vblank this frame was composed for.
    pub target_vblank: Ns,
    pub target: TargetImage,
    pub present_wait: Option<PresentWait>,
}

/// Something a host reports from `poll`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HostEvent {
    /// The host took frame `serial` of `output` at its vblank `ts`: a page flip on a display
    /// plane, the host compositor's latch on a nested host. Drives the frame clock.
    Flip { output: OutputId, serial: u64, ts: Ns },
    /// Frame `serial` reached the screen at `ts`. Only from hosts that say they report it.
    Presented { output: OutputId, serial: u64, ts: Ns },
    /// Frame `serial` will never be shown (replaced before it was displayed, or the output is
    /// not visible).
    Discarded { output: OutputId, serial: u64 },
    /// A target image is available again for `output`.
    TargetReady { output: OutputId },
    /// The output changed size; its targets were recreated.
    Resized { output: OutputId, width: u32, height: u32 },
    /// Host-window input.
    Input { class: InputClass, code: u32, t_dev: Ns },
    /// A key of the host's keyboard by evdev code (a nested host's parent compositor), for the
    /// Stage's xkb state.
    Key { code: u32, pressed: bool, t_dev: Ns },
    /// The host keyboard's modifier state `[depressed, latched, locked, group]`, after a key or
    /// at enter. Authoritative over the Stage's own prediction.
    Modifiers { masks: [u32; 4] },
    /// The host's keymap changed: [`Host::take_keymap`] has its text.
    Keymap,
    /// The host's key repeat: repeats per second (0: off) and the delay.
    Repeat { rate_hz: u32, delay_ms: u32 },
    /// The host keyboard left every output of this host: held keys count as released.
    KeyboardLeft,
    /// The host's pointer on `output` at device point `pos`.
    Pointer { output: OutputId, pos: [f64; 2], kind: crate::stage::input::PointerCtl, t_dev: Ns },
    /// The host asks the session to end (window closed).
    Close,
}

/// The interface between the Stage and whatever shows its frames.
pub trait Host {
    fn outputs(&self) -> &[OutputDesc];

    /// File descriptors to add to the Stage's `epoll` set. The set is fixed for the host's
    /// life; `poll` is called when any becomes readable.
    fn sources(&self) -> Vec<BorrowedFd<'_>>;

    /// Opaque identifiers of the colour formats this host's targets use, so that every pipeline
    /// exists before the first frame.
    fn target_formats(&self) -> Vec<crate::gpu::target::TargetFormat>;

    /// The next target image of an output, with its age. `None` when none is available yet;
    /// the host then reports `TargetReady`. Asking again before presenting returns the same
    /// image.
    fn acquire(&mut self, o: OutputId) -> Option<AcquiredTarget>;

    /// Hands a submitted frame to the host: swapchain present, or (later) an atomic commit.
    /// Never blocks.
    fn present(&mut self, o: OutputId, frame: PresentInfo, damage: &Region, cursor: CursorUpdate);

    /// The sync file that signals when frame `serial` of output `o` has finished rendering,
    /// handed over just before [`Host::present`] (a KMS host's `IN_FENCE_FD`). Duplicate it to
    /// keep it. Not called for a frame that had completed already when it was submitted.
    fn render_done(&mut self, o: OutputId, serial: u64, fence: std::os::fd::BorrowedFd<'_>) {
        let _ = (o, serial, fence);
    }

    /// The GPU work of frame `serial` has completed at `t_done`.
    fn frame_completed(&mut self, o: OutputId, serial: u64, t_done: Ns);

    /// Collects pending events. Never blocks.
    fn poll(&mut self, now: Ns, events: &mut Vec<HostEvent>);

    /// The newest keymap the host reported with [`HostEvent::Keymap`], as XKB text (v1).
    fn take_keymap(&mut self) -> Option<String> {
        None
    }

    /// Helper threads the host runs (present threads, protocol readers), for the wake-up
    /// counters.
    fn helper_threads(&self) -> Vec<(String, std::sync::Arc<crate::sync::ThreadStats>)> {
        Vec::new()
    }

    /// Host-specific facts for reports.
    fn describe(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    /// Host-specific counters at the end of a run.
    fn stats(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    /// Reads an output's current image back as tightly packed BGRA8 rows: (width, height,
    /// bytes). Blocks until the GPU is idle; tests and image dumps only. Hosts that cannot read
    /// back return `None`.
    fn read_back(&self, _gpu: &crate::gpu::Gpu, _o: OutputId) -> Option<(u32, u32, Vec<u8>)> {
        None
    }
}

/// A target image plus what the submission must wait for before rendering to it.
#[derive(Clone, Copy, Debug)]
pub struct AcquiredTarget {
    pub image: TargetImage,
    pub wait: Option<crate::gpu::AcquireWait>,
}
