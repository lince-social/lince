//! Backdrop images (render's DR-111, DR-112).
//!
//! The backdrop of an output is its canvas views drawn small — a quarter, an eighth or a sixteenth
//! of the output on each axis — into an image of the Stage's own, by a pass of its own before the
//! output pass ([`super::FrameEncoder::begin_backdrop`]). Read back through the linear sampler by
//! `blit.wgsl` under a blurred row's box, it is that row's blurred backdrop. This file is the
//! image: one per output, in the output's format, placed in the scene's texture array, kept across
//! frames, made again when the output's size, its format or the step changes, and retired past the
//! frames that sample it.
//!
//! **Gated** (`lince_wire::unvalidated`, path `backdrop-blur`): nothing here has run under the
//! validation layers. With the gate closed no image is ever made: [`Backdrops::ensure`] refuses,
//! and the Stage never asks. Validate on lavapipe (validation and GPU-assisted validation) before
//! first real-GPU use.
//!
//! Every size is made with checked arithmetic and bounded by the output's own.

use super::ledger::Owner;
use super::memory::Image;
use super::textures::TextureSet;
use super::{Gpu, GpuError, GpuResult};
use ash::vk;

/// The most outputs that hold a backdrop.
pub const MAX_BACKDROPS: usize = 16;
/// The most blurred rows of one output a frame's set is remembered for (`Backdrops::rows`).
pub const MAX_ROWS: usize = 32;

/// How many device px of the output one texel of a backdrop covers on each axis, for a blur of
/// `radius_px` device px: 4 up to 6 px, 8 up to 12 px, 16 above. 0: no blur (a radius that is not
/// above zero, or not a number).
pub fn step_for(radius_px: f32) -> u32 {
    if !(radius_px.is_finite() && radius_px > 0.0) {
        0
    } else if radius_px <= 6.0 {
        4
    } else if radius_px <= 12.0 {
        8
    } else {
        16
    }
}

/// The size of the backdrop of an `output` of this many device px at `step` px a texel: each axis
/// divided by the step, rounded up, at least 1 and never above the output's. `None` for an empty
/// output or no step.
pub fn small_size(output: [u32; 2], step: u32) -> Option<[u32; 2]> {
    if step == 0 || output[0] == 0 || output[1] == 0 {
        return None;
    }
    let axis = |px: u32| -> Option<u32> {
        Some(px.checked_add(step - 1)?.checked_div(step)?.clamp(1, px))
    };
    Some([axis(output[0])?, axis(output[1])?])
}

/// The handles of one output's backdrop for the frame being recorded: what the backdrop pass draws
/// into and what the blits name. Plain values; the image behind them lives past every frame that
/// may use them ([`Backdrops`]).
#[derive(Clone, Copy, Debug)]
pub struct BackdropTarget {
    pub(crate) image: vk::Image,
    pub(crate) view: vk::ImageView,
    pub(crate) format: vk::Format,
    /// Texels.
    pub size: [u32; 2],
    /// Device px of the output one texel covers on each axis.
    pub step: u32,
    /// Its element of the scene's texture array.
    pub tex: u32,
    /// How many frames of its output were composed since a pass last drew into it; 0: nothing was
    /// drawn into it by a frame that was composed, so its contents are undefined and a pass must
    /// draw all of it (as `TargetImage::age`).
    pub age: u8,
    /// The output it belongs to.
    pub(crate) output: usize,
    /// The count of the output's composed frames when these handles were taken.
    pub(crate) composed: u64,
}

struct Backdrop {
    image: Image,
    tex: u32,
    step: u32,
    /// The output's size it was made for, device px.
    output: [u32; 2],
    /// The count of the output's composed frames when a pass last drew into it. A frame that was
    /// abandoned leaves the count where it was, so the image then reads as never drawn.
    drawn_at: Option<u64>,
}

#[derive(Default)]
struct Slot {
    backdrop: Option<Backdrop>,
    /// A format no backdrop can be made in: asked of the device once, not every frame.
    refused: Option<vk::Format>,
    /// A blurred row is shown and the pipelines of its blit are still being made.
    waiting: bool,
    /// The last frame recorded showed the backdrop without drawing it (the governor's reuse tier).
    reused: bool,
    /// The blurred rows of the last frame recorded: (placement row, the device px it paints).
    rows: Vec<(u32, [i32; 4])>,
}

/// The backdrops of the outputs, by output index.
#[derive(Default)]
pub struct Backdrops {
    slots: Vec<Slot>,
    /// Images a frame in flight may still sample: (the newest such frame, the image).
    retired: Vec<(u64, Image)>,
    /// Images made so far (tests: none at rest).
    made: u64,
}

impl std::fmt::Debug for Backdrops {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Backdrops")
            .field("live", &self.live())
            .field("retired", &self.retired.len())
            .field("made", &self.made)
            .finish()
    }
}

/// Whether `format` can be drawn into, blended into and read back through a linear sampler.
fn format_fits(gpu: &Gpu, format: vk::Format) -> bool {
    let need = vk::FormatFeatureFlags::COLOR_ATTACHMENT
        | vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND
        | vk::FormatFeatureFlags::SAMPLED_IMAGE
        | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR;
    // SAFETY: a plain query of the live instance for the device's own physical device.
    let props = unsafe {
        gpu.shared
            .instance
            .get_physical_device_format_properties(gpu.shared.pdev, format)
    };
    props.optimal_tiling_features.contains(need)
}

impl Backdrops {
    /// The backdrop of output `o` for a frame that shows a blurred row: the one it has when that
    /// fits (`output` device px, `format`, `step` px a texel), else a new one, the old one retired
    /// past frame `last_submitted`. `composed`: the output's count of composed frames, which gives
    /// the image its age. Refused with the gate of unvalidated GPU paths closed, for an output past
    /// [`MAX_BACKDROPS`], a format the device cannot draw into and sample, a size that cannot be
    /// made, and when the texture array is full; an output refused keeps no image.
    #[allow(clippy::too_many_arguments, reason = "what one backdrop is made for")]
    pub fn ensure(
        &mut self,
        gpu: &Gpu,
        textures: &mut TextureSet,
        o: usize,
        output: [u32; 2],
        format: vk::Format,
        step: u32,
        composed: u64,
        last_submitted: u64,
    ) -> GpuResult<BackdropTarget> {
        if !lince_wire::unvalidated::allows(lince_wire::unvalidated::path::BACKDROP_BLUR) {
            return Err(GpuError::Missing(
                "backdrop images (gated: never validated)".into(),
            ));
        }
        if o >= MAX_BACKDROPS {
            return Err(GpuError::Exhausted("backdrops"));
        }
        if self.slots.len() <= o {
            self.slots.resize_with(o + 1, Slot::default);
        }
        let fits = self.slots[o]
            .backdrop
            .as_ref()
            .is_some_and(|b| b.output == output && b.step == step && b.image.format == format);
        if !fits {
            self.retire(textures, o, last_submitted);
            if self.slots[o].refused == Some(format) {
                return Err(GpuError::Missing(
                    "a backdrop in the output's format".into(),
                ));
            }
            let Some([w, h]) = small_size(output, step) else {
                return Err(GpuError::Exhausted("backdrop size"));
            };
            if !format_fits(gpu, format) {
                self.slots[o].refused = Some(format);
                return Err(GpuError::Missing(
                    "a backdrop in the output's format".into(),
                ));
            }
            let image = Image::new(
                gpu,
                w,
                h,
                1,
                false,
                format,
                vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
                Owner::Capture,
            )?;
            let tex = textures
                .place_external(image.view, [w, h])
                .ok_or(GpuError::Exhausted("texture slots"))?;
            self.slots[o].backdrop = Some(Backdrop {
                image,
                tex,
                step,
                output,
                drawn_at: None,
            });
            self.made += 1;
        }
        let Some(b) = self.slots[o].backdrop.as_ref() else {
            return Err(GpuError::Exhausted("backdrops"));
        };
        let age = b
            .drawn_at
            .and_then(|at| composed.checked_sub(at))
            .map_or(0, |frames| frames.min(u64::from(u8::MAX)) as u8);
        Ok(BackdropTarget {
            image: b.image.handle,
            view: b.image.view,
            format: b.image.format,
            size: [b.image.width, b.image.height],
            step: b.step,
            tex: b.tex,
            age,
            output: o,
            composed,
        })
    }

    /// Takes the image of output `o` out of the texture array and keeps it until frame
    /// `last_submitted`, the newest that may sample it, has completed.
    fn retire(&mut self, textures: &mut TextureSet, o: usize, last_submitted: u64) {
        if let Some(b) = self.slots.get_mut(o).and_then(|s| s.backdrop.take()) {
            textures.drop_texture(b.tex, last_submitted);
            self.retired.push((last_submitted, b.image));
        }
    }

    /// Output `o` shows no blurred row: its image goes, once frame `last_submitted` has completed,
    /// and nothing of it waits.
    pub fn release(&mut self, textures: &mut TextureSet, o: usize, last_submitted: u64) {
        self.retire(textures, o, last_submitted);
        if let Some(s) = self.slots.get_mut(o) {
            s.waiting = false;
            s.reused = false;
        }
    }

    /// Whether anything is kept for output `o`: an image, or the rows of its last frame. False for
    /// every output while no blurred row was ever shown.
    pub fn holds(&self, o: usize) -> bool {
        self.slots
            .get(o)
            .is_some_and(|s| s.backdrop.is_some() || !s.rows.is_empty() || s.waiting || s.reused)
    }

    /// The pass that draws into `t` was recorded (or nothing changed since the last one): a frame
    /// composed after this one finds the image one frame old. When the frame is abandoned the
    /// output's count stays where it is, and the image reads as never drawn.
    pub(crate) fn drawn(&mut self, t: &BackdropTarget) {
        if let Some(b) = self
            .slots
            .get_mut(t.output)
            .and_then(|s| s.backdrop.as_mut())
            && b.image.handle == t.image
        {
            b.drawn_at = Some(t.composed);
        }
    }

    /// What the frame recorded for output `o` leaves to follow up: `waiting`, the pipelines of the
    /// blit are still being made; `reused`, it showed the last backdrop without drawing it.
    pub fn set_follow_up(&mut self, o: usize, waiting: bool, reused: bool) {
        if o >= MAX_BACKDROPS || (self.slots.len() <= o && !(waiting || reused)) {
            return;
        }
        if self.slots.len() <= o {
            self.slots.resize_with(o + 1, Slot::default);
        }
        self.slots[o].waiting = waiting;
        self.slots[o].reused = reused;
    }

    /// (waiting, reused) of output `o` ([`Backdrops::set_follow_up`]).
    pub fn follow_up(&self, o: usize) -> (bool, bool) {
        self.slots
            .get(o)
            .map_or((false, false), |s| (s.waiting, s.reused))
    }

    /// The blurred rows of the last frame recorded for output `o`: (placement row, the device px
    /// it paints: x0, y0, x1, y1).
    pub fn rows(&self, o: usize) -> &[(u32, [i32; 4])] {
        self.slots.get(o).map_or(&[][..], |s| s.rows.as_slice())
    }

    /// Remembers the blurred rows of the frame being recorded for output `o`, at most
    /// [`MAX_ROWS`]. The list keeps its room, so a steady frame allocates nothing.
    pub fn set_rows(&mut self, o: usize, rows: impl Iterator<Item = (u32, [i32; 4])>) {
        if o >= MAX_BACKDROPS {
            return;
        }
        if self.slots.len() <= o {
            self.slots.resize_with(o + 1, Slot::default);
        }
        let list = &mut self.slots[o].rows;
        list.clear();
        list.extend(rows.take(MAX_ROWS));
    }

    /// The rows of output `o` were not drawn blurred after all (the pass could not be recorded):
    /// they count as new in the next frame, which draws their boxes again.
    pub(crate) fn forget_rows(&mut self, o: usize) {
        if let Some(s) = self.slots.get_mut(o) {
            s.rows.clear();
        }
    }

    /// Every frame up to `completed` has finished: retired images go.
    pub fn reclaim(&mut self, completed: u64) {
        if !self.retired.is_empty() {
            self.retired.retain(|(serial, _)| *serial > completed);
        }
    }

    /// Outputs that hold an image now.
    pub fn live(&self) -> usize {
        self.slots.iter().filter(|s| s.backdrop.is_some()).count()
    }

    /// Images made so far.
    pub fn made(&self) -> u64 {
        self.made
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The step follows the radius in device px; no radius, no step.
    #[test]
    fn the_step_follows_the_radius() {
        assert_eq!(step_for(0.0), 0);
        assert_eq!(step_for(-3.0), 0);
        assert_eq!(step_for(f32::NAN), 0);
        assert_eq!(step_for(f32::INFINITY), 0);
        assert_eq!(step_for(0.5), 4);
        assert_eq!(step_for(6.0), 4);
        assert_eq!(step_for(6.5), 8);
        assert_eq!(step_for(12.0), 8);
        assert_eq!(step_for(12.5), 16);
        assert_eq!(step_for(48.0), 16);
    }

    /// A backdrop is the output divided by the step, rounded up, at least one texel and never
    /// larger than the output; an empty output or no step has none, and no size overflows.
    #[test]
    fn a_backdrop_is_never_larger_than_its_output() {
        assert_eq!(small_size([1920, 1080], 4), Some([480, 270]));
        assert_eq!(small_size([1920, 1080], 16), Some([120, 68]));
        assert_eq!(small_size([1921, 1081], 8), Some([241, 136]));
        assert_eq!(small_size([3, 2], 16), Some([1, 1]));
        assert_eq!(small_size([1, 1], 4), Some([1, 1]));
        assert_eq!(small_size([0, 1080], 4), None);
        assert_eq!(small_size([1920, 0], 4), None);
        assert_eq!(small_size([1920, 1080], 0), None);
        assert_eq!(small_size([u32::MAX, 16], 16), None);
        for step in [4, 8, 16] {
            for px in [1u32, 5, 63, 64, 65, 4096, 7680] {
                let [w, h] = small_size([px, px], step).expect("a size");
                assert!(w >= 1 && w <= px && h == w, "{px} px at {step}");
                assert!(
                    w as u64 * step as u64 >= px as u64,
                    "the texels cover the output: {px} px at {step}"
                );
            }
        }
    }

    /// With nothing asked, nothing is held: no slot, no image, nothing to follow up.
    #[test]
    fn nothing_is_held_at_rest() {
        let mut b = Backdrops::default();
        assert!(!b.holds(0) && !b.holds(MAX_BACKDROPS + 3));
        assert_eq!((b.live(), b.made()), (0, 0));
        assert_eq!(b.follow_up(2), (false, false));
        b.set_follow_up(2, false, false);
        assert!(!b.holds(2), "nothing to follow up makes no slot");
        b.set_follow_up(2, true, false);
        assert!(b.holds(2));
        assert_eq!(b.follow_up(2), (true, false));
        b.set_follow_up(2, false, false);
        assert!(!b.holds(2));
        b.set_rows(1, [(7, [0, 0, 10, 10]), (9, [5, 5, 20, 20])].into_iter());
        assert_eq!(b.rows(1).len(), 2);
        assert!(b.holds(1));
        b.forget_rows(1);
        assert!(!b.holds(1) && b.rows(1).is_empty());
        b.set_rows(MAX_BACKDROPS, [(1, [0, 0, 1, 1])].into_iter());
        assert!(
            b.rows(MAX_BACKDROPS).is_empty(),
            "an output past the cap keeps nothing"
        );
        b.reclaim(100);
    }
}
