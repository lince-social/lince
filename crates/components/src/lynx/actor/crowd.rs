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
    let edge = edge as f32;
    let across = ((count as f32).sqrt() * 0.911).round().max(1.) as usize;
    let rows = count.div_ceil(across);
    let step = edge / rows as f32;
    let period = 1.014 * edge;
    let (sin, cos) = angle.sin_cos();
    for id in 0..count {
        let row = id / across;
        let fraction = (row as f32 + 0.5) / rows as f32;
        let columns = (count - row * across).min(across);
        let dx = period / columns as f32;
        let key = super::optics::salt(id + 117);
        let amount = |offset: u32| ((key >> offset) & 255) as f32 / 255.;
        let dir = if row % 2 == 0 { 1. } else { -1. };
        let speed = 0.844 + 0.186 * fraction;
        let span = (0.714 + 0.282 * fraction) * step.min(dx) * (0.928 + 0.133 * amount(8));
        let distance = seconds * speed * 0.526 * step / 1.477;
        let offset =
            (id % across) as f32 + 0.5 + 0.129 * (amount(0) - 0.5) + 0.094 * (row as f32).sin();
        let x = (dx * offset + dir * distance * sin).rem_euclid(period);
        let depth = fraction * edge + 0.159 * step * (amount(16) - 0.5);
        let y = (depth + dir * distance * cos * 0.436).rem_euclid(period);
        let activity = Activity::Walking((seconds * speed + amount(6)).fract());
        let walker = Walker {
            center: [x - 0.007 * edge, y - 0.007 * edge],
            size: span * 1.103,
            yaw: angle + if dir > 0. { std::f32::consts::PI } else { 0. },
            activity,
        };
        walkers.push(walker);
    }
    walkers.sort_unstable_by(|a, b| a.center[1].total_cmp(&b.center[1]));
}
