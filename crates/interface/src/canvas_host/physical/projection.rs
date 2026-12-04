//! Bounded previews of the calibrated projector coordinates. Every corner and
//! pointer has passed through the same homography used to target input.
use super::*;
use image::{Rgb, RgbImage};
use std::io::Cursor;

const WIDTH: u32 = 320;
const HEIGHT: u32 = 180;

#[derive(Clone, PartialEq)]
pub(super) struct Part {
    pub owner: usize,
    pub points: [[f64; 2]; 4],
    pub card: bool,
    pub image: Option<mesh::Tile>,
    pub caption: String,
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct Surface {
    pub quad: model::Quad,
    pub images: BTreeMap<usize, mesh::Tile>,
    pub bounds: Vec<[[f64; 2]; 4]>,
    pub labels: Vec<String>,
    pub parts: Vec<Part>,
    pub pointers: Vec<[f64; 2]>,
}

impl Surface {
    /// Whether `other` shows the same pictures and card captions as this, counting a later
    /// image of a live effect as the same picture (`mesh::Tile::same_grant`): what a projector
    /// may go on showing while the other is drawn. With no live picture this is equality of
    /// the pictures and the parts' owners, captions and pictures.
    pub(super) fn same_pictures(&self, other: &Self) -> bool {
        self.images.len() == other.images.len()
            && self
                .images
                .iter()
                .zip(&other.images)
                .all(|((i, a), (j, b))| i == j && a.same_grant(b))
            && self.parts.len() == other.parts.len()
            && self.parts.iter().zip(&other.parts).all(|(a, b)| {
                a.owner == b.owner
                    && a.caption == b.caption
                    && mesh::Tile::same_grants(a.image.as_ref(), b.image.as_ref())
            })
    }

    /// Whether `other` is this scene but for later images of its live effects: everything
    /// else equal. With no live picture this is equality.
    pub(super) fn same_but_live(&self, other: &Self) -> bool {
        self.quad == other.quad
            && self.bounds == other.bounds
            && self.labels == other.labels
            && self.pointers == other.pointers
            && self.same_pictures(other)
            && self
                .parts
                .iter()
                .zip(&other.parts)
                .all(|(a, b)| a.points == b.points && a.card == b.card)
    }
}

fn edge(a: [f64; 2], b: [f64; 2], x: f64, y: f64) -> f64 {
    (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
}
fn paint(
    image: &mut RgbImage,
    oy: u32,
    corners: &[[f64; 2]; 4],
    colour: Rgb<u8>,
    tile: Option<&mesh::Tile>,
    inverse: Option<&glam::DMat3>,
) {
    let points = corners.map(|[x, y]| [x * f64::from(WIDTH - 1), y * f64::from(HEIGHT - 1)]);
    let bounds = points.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |r, p| {
            [
                r[0].min(p[0]),
                r[1].min(p[1]),
                r[2].max(p[0]),
                r[3].max(p[1]),
            ]
        },
    );
    if !bounds.iter().all(|n| n.is_finite()) {
        return;
    }
    for y in bounds[1].floor().max(0.) as u32..=(bounds[3].ceil() as u32).min(HEIGHT - 1) {
        for x in bounds[0].floor().max(0.) as u32..=(bounds[2].ceil() as u32).min(WIDTH - 1) {
            let sides = [0, 1, 2, 3].map(|k| {
                edge(
                    points[k],
                    points[(k + 1) % 4],
                    f64::from(x) + 0.5,
                    f64::from(y) + 0.5,
                )
            });
            if sides.iter().all(|v| *v >= 0.) || sides.iter().all(|v| *v <= 0.) {
                let [r, g, b] = colour.0;
                let mut pixel = [r, g, b, 255];
                if let Some((tile, m)) = tile.zip(inverse) {
                    let point = *m
                        * glam::DVec3::new(
                            (f64::from(x) + 0.5) / f64::from(WIDTH - 1),
                            (f64::from(y) + 0.5) / f64::from(HEIGHT - 1),
                            1.,
                        );
                    if point.z > 0. {
                        tile.paint(point.x / point.z, point.y / point.z, &mut pixel);
                    }
                }
                image.put_pixel(x, oy + y, Rgb([pixel[0], pixel[1], pixel[2]]));
            }
        }
    }
}

pub(super) fn preview(surfaces: &BTreeMap<String, Surface>) -> Option<Arc<[u8]>> {
    let count = surfaces.len().min(8) as u32;
    if count == 0 {
        return None;
    }
    let mut frame = RgbImage::from_pixel(WIDTH, count * HEIGHT, Rgb([12, 16, 21]));
    let palette = [
        Rgb([82, 171, 177]),
        Rgb([229, 154, 99]),
        Rgb([142, 127, 186]),
        Rgb([137, 166, 105]),
    ];
    for (index, surface) in surfaces.values().take(8).enumerate() {
        let oy = index as u32 * HEIGHT;
        let inverse = surface
            .quad
            .matrix()
            .ok()
            .map(|m| glam::DMat3::from_cols_array(&m.inverse().to_cols_array()));
        let mut parts = surface.parts.iter().peekable();
        for (i, corners) in surface.bounds.iter().enumerate() {
            paint(
                &mut frame,
                oy,
                corners,
                palette[i % palette.len()],
                surface.images.get(&i),
                inverse.as_ref(),
            );
            while parts.peek().is_some_and(|part| part.owner == i) {
                let Some(part) = parts.next() else { break };
                paint(
                    &mut frame,
                    oy,
                    &part.points,
                    if part.card {
                        Rgb([140, 185, 193])
                    } else {
                        Rgb([38, 54, 69])
                    },
                    part.image.as_ref(),
                    inverse.as_ref(),
                );
            }
        }
        for &[x, y] in &surface.pointers {
            if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
                continue;
            }
            let cx = (x * f64::from(WIDTH - 1)).round() as i32;
            let cy = (y * f64::from(HEIGHT - 1)).round() as i32;
            for d in -5..=5 {
                for (px, py) in [(cx + d, cy), (cx, cy + d)] {
                    if px >= 0 && py >= 0 && px < WIDTH as i32 && py < HEIGHT as i32 {
                        frame.put_pixel(px as u32, oy + py as u32, Rgb([252, 246, 193]));
                    }
                }
            }
        }
        for x in 0..WIDTH {
            frame.put_pixel(x, oy + HEIGHT - 1, Rgb([69, 79, 92]));
        }
    }
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(frame)
        .write_to(&mut png, image::ImageFormat::Png)
        .ok()?;
    Some(png.into_inner().into())
}
