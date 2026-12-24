use super::ledger::Owner;
use super::memory::Image;
use super::textures::TextureSet;
use super::{Gpu, GpuError, GpuResult};
use ash::vk;

pub const MAX_BACKDROPS: usize = 16;
pub const MAX_ROWS: usize = 32;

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

pub fn small_size(output: [u32; 2], step: u32) -> Option<[u32; 2]> {
    if step == 0 || output[0] == 0 || output[1] == 0 {
        return None;
    }
    let axis = |px: u32| -> Option<u32> {
        Some(px.checked_add(step - 1)?.checked_div(step)?.clamp(1, px))
    };
    Some([axis(output[0])?, axis(output[1])?])
}

#[derive(Clone, Copy, Debug)]
pub struct BackdropTarget {
    pub(crate) image: vk::Image,
    pub(crate) view: vk::ImageView,
    pub(crate) format: vk::Format,
    pub size: [u32; 2],
    pub step: u32,
    pub tex: u32,
    pub age: u8,
    pub(crate) output: usize,
    pub(crate) composed: u64,
}

struct Backdrop {
    image: Image,
    tex: u32,
    step: u32,
    output: [u32; 2],
    drawn_at: Option<u64>,
}

#[derive(Default)]
struct Slot {
    backdrop: Option<Backdrop>,
    refused: Option<vk::Format>,
    waiting: bool,
    reused: bool,
    rows: Vec<(u32, [i32; 4])>,
}

#[derive(Default)]
pub struct Backdrops {
    slots: Vec<Slot>,
    retired: Vec<(u64, Image)>,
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

    fn retire(&mut self, textures: &mut TextureSet, o: usize, last_submitted: u64) {
        if let Some(b) = self.slots.get_mut(o).and_then(|s| s.backdrop.take()) {
            textures.drop_texture(b.tex, last_submitted);
            self.retired.push((last_submitted, b.image));
        }
    }

    pub fn release(&mut self, textures: &mut TextureSet, o: usize, last_submitted: u64) {
        self.retire(textures, o, last_submitted);
        if let Some(s) = self.slots.get_mut(o) {
            s.waiting = false;
            s.reused = false;
        }
    }

    pub fn holds(&self, o: usize) -> bool {
        self.slots
            .get(o)
            .is_some_and(|s| s.backdrop.is_some() || !s.rows.is_empty() || s.waiting || s.reused)
    }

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

    pub fn follow_up(&self, o: usize) -> (bool, bool) {
        self.slots
            .get(o)
            .map_or((false, false), |s| (s.waiting, s.reused))
    }

    pub fn rows(&self, o: usize) -> &[(u32, [i32; 4])] {
        self.slots.get(o).map_or(&[][..], |s| s.rows.as_slice())
    }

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

    pub(crate) fn forget_rows(&mut self, o: usize) {
        if let Some(s) = self.slots.get_mut(o) {
            s.rows.clear();
        }
    }

    pub fn reclaim(&mut self, completed: u64) {
        if !self.retired.is_empty() {
            self.retired.retain(|(serial, _)| *serial > completed);
        }
    }

    pub fn live(&self) -> usize {
        self.slots.iter().filter(|s| s.backdrop.is_some()).count()
    }

    pub fn made(&self) -> u64 {
        self.made
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
