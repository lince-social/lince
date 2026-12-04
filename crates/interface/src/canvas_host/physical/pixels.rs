//! Pictures of the flat and volume effects of assigned items (the old `output.rs`:
//! `shader_effects::projection_image`; stage DR-114).
//!
//! A projector window is drawn on the CPU, so an effect's picture has to come as bytes. Content
//! says which assigned items show a flat or volume effect and with which program
//! ([`Want::read`], on Content's thread, for the items its read authorized); the Stage draws
//! each one small into an image no frame shows and copies it out
//! (`Stage::show_effect_readback`, asked through the adder); what it has read so far comes back
//! with the report of the program that drew it, and only a picture whose report is the one
//! asked with is kept. The picture then sits where a mesh effect's does (`mesh::Cache::tile`).
//!
//! Asking is what keeps an effect drawn: each update is one poll, a program that reads its time
//! draws one image a poll, and effects no longer asked for end with the next update (or by
//! themselves, ten seconds after the last one).
//!
//! **Gated** (`lince_wire::unvalidated`, path `effect-readback`): with the gate closed nothing
//! is asked of the Stage and a projector shows captions, cards and mesh pictures, as before.

use super::*;
use image::RgbaImage;
use lince_stage::stage::spatial::EffectPixels;

/// The side of the box an effect's picture is asked in, px: a projector shows it at a fraction
/// of a surface drawn at most 1,024 px wide.
const SIDE: f32 = 128.0;
/// The smallest side asked, px.
const SIDE_MIN: f32 = 16.0;

/// Whether effects' pictures are read back in this process.
pub(super) fn shown() -> bool {
    lince_stage::stage::spatial::effect_readbacks()
}

/// One effect asked of the Stage for a projector: the item it is of, the program the Stage
/// checks, the report that names its text, whether it is one image, and its picture's size.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProjectedEffect {
    pub item: ItemId,
    pub program: Arc<str>,
    pub report: (u64, u64),
    pub frozen: bool,
    pub size: [u32; 2],
}

/// The size a picture of an item of `size` logical px is asked in: the item's shape inside a
/// box of [`SIDE`], no side under [`SIDE_MIN`]. A size that is no positive number is the box.
fn fit(size: [f32; 2]) -> [u32; 2] {
    let [w, h] = size;
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return [SIDE as u32; 2];
    }
    let k = SIDE / w.max(h);
    [
        (w * k).round().clamp(SIDE_MIN, SIDE) as u32,
        (h * k).round().clamp(SIDE_MIN, SIDE) as u32,
    ]
}

/// The effect of an assigned item, as Content holds it now.
#[derive(Clone)]
pub(super) struct Want {
    report: (u64, u64),
    program: Arc<str>,
    frozen: bool,
    size: [u32; 2],
}

impl Want {
    /// The flat or volume effect `item` shows, on Content's thread: nothing for an item of
    /// another Cell's, an item with no effect on itself, or where pictures are not read back.
    pub fn read(w: &World, item: ItemId) -> Option<Self> {
        if !shown() || w.cell_source(item).is_some() {
            return None;
        }
        let size = fit(w.items.get(&item)?.size);
        let (report, program, frozen) = w
            .ext::<crate::effects::Installed>()?
            .projection_effect(item)?;
        Some(Self {
            report,
            program,
            frozen,
            size,
        })
    }
}

/// A picture read: the Stage's pixels it was made from, the report it was asked with, and the
/// pixels with straight alpha, as a projector's tile paints them.
pub(super) struct Picture {
    source: Arc<EffectPixels>,
    pub report: (u64, u64),
    pub pixels: Arc<RgbaImage>,
}

/// The pictures of the assigned items' effects.
#[derive(Default)]
pub(super) struct Pictures {
    /// Whether the last update asked the Stage for any: the next one then says so when none
    /// is wanted any more, which ends them there.
    asked: bool,
    entries: BTreeMap<ItemId, Picture>,
}

impl Pictures {
    /// Asks the Stage for the pictures of `wants` (and to end every other one) and takes what
    /// it has read: a picture whose report is the one asked with replaces the item's, one of
    /// another program's removes it, and an item not answered for keeps the picture it has
    /// while its report is still the one wanted.
    pub fn update(&mut self, adder: &Adder, wants: BTreeMap<ItemId, Want>) {
        if !shown() || (wants.is_empty() && !self.asked) {
            self.entries.clear();
            return;
        }
        self.asked = !wants.is_empty();
        let reports: BTreeMap<ItemId, (u64, u64)> = wants
            .iter()
            .map(|(item, want)| (*item, want.report))
            .collect();
        self.entries
            .retain(|item, picture| reports.get(item) == Some(&picture.report));
        let asked = wants
            .into_iter()
            .map(|(item, want)| ProjectedEffect {
                item,
                program: want.program,
                report: want.report,
                frozen: want.frozen,
                size: want.size,
            })
            .collect();
        let Some(read) = adder
            .projected_effects(asked)
            .and_then(|answer| answer.recv_timeout(Duration::from_secs(1)).ok())
        else {
            return;
        };
        for (item, pixels) in read {
            let Some(&report) = reports.get(&item) else {
                continue;
            };
            if pixels.report != Some(report) {
                self.entries.remove(&item);
                continue;
            }
            if self
                .entries
                .get(&item)
                .is_some_and(|picture| Arc::ptr_eq(&picture.source, &pixels))
            {
                continue;
            }
            match straight(&pixels) {
                Some(image) => {
                    self.entries.insert(
                        item,
                        Picture {
                            source: pixels,
                            report,
                            pixels: Arc::new(image),
                        },
                    );
                }
                None => {
                    self.entries.remove(&item);
                }
            }
        }
    }

    pub fn get(&self, item: ItemId) -> Option<&Picture> {
        self.entries.get(&item)
    }
}

/// The Stage's premultiplied pixels with straight alpha: `None` unless the bytes are the
/// image's size exactly, each side within the Stage's limit.
fn straight(pixels: &EffectPixels) -> Option<RgbaImage> {
    let [w, h] = pixels.size;
    let side = lince_stage::stage::spatial::EFFECT_READBACK_SIDE;
    if w == 0 || h == 0 || w > side || h > side {
        return None;
    }
    let bytes = usize::try_from(w)
        .ok()?
        .checked_mul(usize::try_from(h).ok()?)?
        .checked_mul(4)?;
    if pixels.rgba.len() != bytes {
        return None;
    }
    let mut out = pixels.rgba.to_vec();
    for px in out.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    RgbaImage::from_raw(w, h, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_asked_in_the_items_shape_within_the_box() {
        assert_eq!(fit([320.0, 160.0]), [128, 64]);
        assert_eq!(fit([100.0, 400.0]), [32, 128]);
        assert_eq!(fit([4000.0, 10.0]), [128, 16]);
        for bad in [
            [0.0, 10.0],
            [f32::NAN, 10.0],
            [10.0, f32::INFINITY],
            [-4.0, 4.0],
        ] {
            assert_eq!(fit(bad), [128, 128], "{bad:?}");
        }
    }

    #[test]
    fn premultiplied_pixels_become_straight_and_a_wrong_size_is_refused() {
        let pixels = |size: [u32; 2], rgba: Vec<u8>| EffectPixels {
            size,
            report: Some((7, 1)),
            serial: 1,
            rgba: rgba.into(),
        };
        let image = straight(&pixels(
            [3, 1],
            vec![64, 0, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0],
        ))
        .expect("three pixels");
        assert_eq!(image.get_pixel(0, 0).0, [128, 0, 0, 128]);
        assert_eq!(image.get_pixel(1, 0).0, [10, 20, 30, 255]);
        assert_eq!(image.get_pixel(2, 0).0, [0, 0, 0, 0]);
        assert_eq!(
            straight(&pixels([1, 1], vec![200, 0, 0, 100]))
                .expect("a pixel")
                .get_pixel(0, 0)
                .0,
            [255, 0, 0, 100]
        );
        assert!(
            straight(&pixels([2, 2], vec![0; 12])).is_none(),
            "too few bytes"
        );
        assert!(straight(&pixels([0, 4], Vec::new())).is_none());
        assert!(
            straight(&pixels([1024, 1], vec![0; 4096])).is_none(),
            "wider than a readback image"
        );
    }
}
