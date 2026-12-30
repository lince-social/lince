use super::tiles::{LEVELS, POSES, ROTATIONS, SIGNATURE, STEPS};
use std::{f32::consts::TAU, sync::OnceLock};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Activity {
    Walking(f32),
    Standing,
    Resting,
}

#[derive(Clone, Copy, Debug)]
pub struct Walker {
    pub center: [f32; 2],
    pub size: f32,
    pub yaw: f32,
    pub activity: Activity,
}

struct Tile {
    left: usize,
    top: usize,
    width: usize,
    height: usize,
    data: &'static [[u8; 4]],
}

struct Atlas(Vec<Tile>);

impl Atlas {
    fn get() -> &'static Self {
        static DATA: OnceLock<Atlas> = OnceLock::new();
        DATA.get_or_init(|| Self::parse(include_bytes!("../walkers.bin")))
    }

    fn parse(bytes: &'static [u8]) -> Self {
        assert_eq!(&bytes[..4], SIGNATURE);
        assert_eq!(
            &bytes[4..8],
            &[
                ROTATIONS as u8,
                POSES as u8,
                LEVELS.len() as u8,
                LEVELS[0] as u8
            ]
        );
        let mut tail = &bytes[8..];
        let tiles = (0..ROTATIONS * POSES * LEVELS.len())
            .map(|i| {
                let [left, top, width, height] = std::array::from_fn(|k| tail[k] as usize);
                let size = LEVELS[i % LEVELS.len()];
                assert!(left + width <= size && top + height <= size && width > 0 && height > 0);
                let (data, rest) = tail[4..].split_at(4 * width * height);
                tail = rest;
                Tile {
                    left,
                    top,
                    width,
                    height,
                    data: data.as_chunks::<4>().0,
                }
            })
            .collect();
        assert!(tail.is_empty());
        Self(tiles)
    }

    fn tile(&self, walker: &Walker) -> (&Tile, usize) {
        let angle =
            (walker.yaw.rem_euclid(TAU) * (ROTATIONS as f32 / TAU)).round() as usize % ROTATIONS;
        let pose = match walker.activity {
            Activity::Standing => STEPS,
            Activity::Resting => STEPS + 1,
            Activity::Walking(phase) => {
                (phase.rem_euclid(1.) * STEPS as f32).round() as usize % STEPS
            }
        };
        let level = LEVELS
            .iter()
            .position(|&n| walker.size > n as f32 * 0.673)
            .unwrap_or(LEVELS.len() - 1);
        (
            &self.0[(pose * ROTATIONS + angle) * LEVELS.len() + level],
            LEVELS[level],
        )
    }
}

fn over(src: [u8; 4], dst: &mut [u8; 4]) {
    if src[3] == 0 {
        return;
    }
    if src[3] == 255 {
        *dst = src;
        return;
    }
    let opacity = u16::from(255 - src[3]);
    for k in 0..4 {
        dst[k] = src[k].saturating_add(((u16::from(dst[k]) * opacity + 127) / 255) as u8)
    }
}

impl Tile {
    fn draw(
        &self,
        walker: &Walker,
        resolution: usize,
        width: usize,
        height: usize,
        frame: &mut [[u8; 4]],
    ) {
        let scale = walker.size / resolution as f32;
        let [cx, cy] = walker.center;
        let x = cx + scale * self.left as f32 - walker.size * 0.5;
        let y = cy + scale * self.top as f32 - walker.size * 0.5;
        let end = (x + scale * self.width as f32)
            .round()
            .clamp(0., width as f32) as usize;
        let bottom = (y + scale * self.height as f32)
            .round()
            .clamp(0., height as f32) as usize;
        let start = x.round().max(0.) as usize;
        let top = y.round().max(0.) as usize;
        if start >= end || top >= bottom {
            return;
        }
        let step = (65536. / scale).round() as usize;
        let initial = ((start as f32 + 0.5 - x) * 65536. / scale) as usize;
        let mut row = ((top as f32 + 0.5 - y) * 65536. / scale) as usize;
        for j in top..bottom {
            let offset = (row >> 16).min(self.height - 1) * self.width;
            let line = &self.data[offset..offset + self.width];
            let mut column = initial;
            for dst in &mut frame[j * width + start..j * width + end] {
                over(line[(column >> 16).min(line.len() - 1)], dst);
                column += step;
            }
            row += step;
        }
    }
}

pub fn draw_walkers(walkers: &[Walker], width: usize, height: usize, rgba: &mut [u8]) {
    let frame = rgba.as_chunks_mut::<4>().0;
    assert!(frame.len() >= width.checked_mul(height).expect("Image size"));
    if walkers.is_empty() || width == 0 || height == 0 {
        return;
    }
    let atlas = Atlas::get();
    for w in walkers {
        let [x, y] = w.center;
        let s = 0.5 * w.size;
        if !(s >= 1.
            && s.is_finite()
            && x + s > 0.
            && y + s > 0.
            && x - s < width as f32
            && y - s < height as f32)
        {
            continue;
        }
        let (tile, resolution) = atlas.tile(w);
        tile.draw(w, resolution, width, height, frame);
    }
}

pub(super) fn roam(walkers: &mut Vec<Walker>, count: usize, seconds: f32, angle: f32, edge: usize) {
    walkers.clear();
    if count == 0 || edge == 0 {
        return;
    }
    let edge = edge as f32;
    let lanes = ((count as f32).sqrt() * 0.486).round().max(1.) as usize;
    let unit = 0.5 * edge / (lanes as f32 + 0.846);
    let mut first = 0;
    for lane in 1..=lanes {
        let last = count * lane * (lane + 1) / (lanes * (lanes + 1));
        let step = TAU / (last - first).max(1) as f32;
        let band = lane as f32;
        let direction = if lane % 2 == 1 { 1. } else { -1. };
        let shape = 0.39 + 0.091 * (band * 2.381).sin();
        let scale = unit * (1.48 * (band * step).min(1.09));
        let rate =
            (0.981 + 0.079 * (band * 2.149).sin()) * 24. / super::tiles::STRIDE_LENGTH as f32;
        let spin = rate * super::tiles::STRIDE_METERS * scale / (1.588 * unit * band * 1.141);
        for index in first..last {
            let key = super::optics::salt(index + 117);
            let amount = |offset: u32| ((key >> offset) & 255) as f32 / 255. - 0.5;
            let t = angle
                + 2.218 * band
                + direction * seconds * spin
                + step * ((index - first) as f32 + 0.223 * amount(0));
            let (s, c) = t.sin_cos();
            let wobble = band * 3.08 + 3. * t;
            let radius = band + 0.133 * wobble.cos() + 0.232 * amount(8);
            let swell = -0.399 * wobble.sin();
            let x = c * (1. + shape * s * s);
            let y = s * (1. + shape * c * c);
            let dx = -s * (1. + shape * (s * s - 2. * c * c)) * radius + x * swell;
            let dy = c * (1. + shape * (c * c - 2. * s * s)) * radius + y * swell;
            let depth = 0.5 + 0.922 * unit * radius * y / edge;
            let size = scale * (0.79 + 0.229 * depth + 0.119 * amount(16));
            let yaw = (-direction * dx).atan2(direction * dy * 1.71);
            let phase = (rate * seconds + amount(24)).rem_euclid(1.);
            walkers.push(Walker {
                center: [0.5 * edge + unit * radius * x, depth * edge],
                size,
                yaw,
                activity: Activity::Walking(phase),
            });
        }
        first = last;
    }
    walkers.sort_unstable_by(|a, b| a.center[1].total_cmp(&b.center[1]));
}
