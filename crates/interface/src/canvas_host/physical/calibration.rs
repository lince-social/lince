//! Corner order, grid and centre of a physical surface after projector calibration.
use super::model::Quad;
use image::{Rgb, RgbImage};
use std::{io::Cursor, sync::Arc};

pub(super) fn colour(u: f64, v: f64) -> [u8; 3] {
    let corners = [
        (0.06, 0.09, [255, 85, 85]),
        (0.94, 0.09, [90, 220, 125]),
        (0.94, 0.91, [95, 150, 255]),
        (0.06, 0.91, [255, 210, 65]),
    ];
    let corner = corners
        .iter()
        .find(|(a, b, _)| (u - a).abs() < 0.028 && (v - b).abs() < 0.045);
    let cross = (u - 0.5).abs() < 0.004 && (v - 0.5).abs() < 0.07
        || (u - 0.5).abs() < 0.045 && (v - 0.5).abs() < 0.007;
    let grid = |p: f64| (p * 10.0 - (p * 10.0).round()).abs() < 0.024;
    if let Some((_, _, colour)) = corner {
        *colour
    } else if cross {
        [255; 3]
    } else if grid(u) || grid(v) {
        [135; 3]
    } else {
        [18; 3]
    }
}

pub(super) fn pattern(quad: &Quad) -> Option<Arc<[u8]>> {
    let (width, height) = (640, 360);
    let mut image = RgbImage::new(width, height);
    let inverse = quad.matrix().ok()?.inverse().to_cols_array_2d();
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let (u, v) = (
            f64::from(x) / f64::from(width - 1),
            f64::from(y) / f64::from(height - 1),
        );
        let row = |i: usize| inverse[0][i] * u + inverse[1][i] * v + inverse[2][i];
        let weight = row(2);
        if weight <= 0.0 {
            continue;
        }
        let (u, v) = (row(0) / weight, row(1) / weight);
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            continue;
        }
        *pixel = Rgb(colour(u, v));
    }
    let mut file = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image)
        .write_to(&mut file, image::ImageFormat::Png)
        .ok()?;
    Some(file.into_inner().into())
}

use super::projection;
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
};

/// Content owns the subscription. Releasing a panel invalidates its camera session
/// even when the request queue is too busy to accept an explicit close.
pub(super) struct Watch {
    pub alive: Arc<AtomicBool>,
    pub changed: Box<dyn Fn(Option<Arc<[u8]>>, String) + Send>,
    pub previous: Option<Frame>,
}

#[derive(Default, PartialEq)]
pub(super) struct Frame {
    pub surfaces: BTreeMap<String, projection::Surface>,
    pub pattern: Option<Quad>,
    pub captions: Vec<String>,
}

impl Watch {
    pub fn present(&mut self, frame: Frame) {
        if !self.alive.load(Ordering::Acquire) || self.previous.as_ref() == Some(&frame) {
            return;
        }
        let image = match frame.pattern.as_ref() {
            Some(quad) => pattern(quad),
            None => projection::preview(&frame.surfaces),
        };
        (self.changed)(image, frame.captions.join("\n"));
        self.previous = Some(frame);
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        (self.changed)(None, String::new());
    }
}
