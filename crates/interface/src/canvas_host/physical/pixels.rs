use super::*;
use image::RgbaImage;
use lince_stage::stage::spatial::EffectPixels;

const SIDE: f32 = 128.0;
const SIDE_MIN: f32 = 16.0;

pub(super) fn shown() -> bool {
    lince_stage::stage::spatial::effect_readbacks()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProjectedEffect {
    pub item: ItemId,
    pub program: Arc<str>,
    pub report: (u64, u64),
    pub frozen: bool,
    pub size: [u32; 2],
}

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

#[derive(Clone)]
pub(super) struct Want {
    report: (u64, u64),
    program: Arc<str>,
    frozen: bool,
    size: [u32; 2],
}

impl Want {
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

pub(super) struct Picture {
    source: Arc<EffectPixels>,
    pub report: (u64, u64),
    pub pixels: Arc<RgbaImage>,
}

#[derive(Default)]
pub(super) struct Pictures {
    asked: bool,
    entries: BTreeMap<ItemId, Picture>,
}

impl Pictures {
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
