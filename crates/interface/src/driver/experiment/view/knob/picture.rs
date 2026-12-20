//! Orthographic view of a knurled cylinder, its collar and fixed index ring.
//! Project and pick against the same shaft at an elevation of asin(0.8).
//! All stationary lighting and intersections are precomputed once.
use std::f32::consts::{PI, TAU};
use std::sync::LazyLock;
pub(super) const W: u32 = 320;
pub(super) const H: u32 = 208;
const CENTER: [f32; 2] = [160., 110.];
const S: f32 = 0.60;
const C: f32 = 0.80;
const HEIGHT: f32 = 34.;
const R: f32 = 67.;
type Color = [u8; 3];
const INK: Color = [45, 59, 72];
const MARK: Color = [83, 230, 199];

enum Point {
    Fixed(Color),
    Cap { xy: [f32; 2], base: Color },
    Grip { phase: [f32; 2], value: f32 },
}
fn tint(color: Color, f: f32) -> Color {
    color.map(|v| (f32::from(v) * f).clamp(0., 255.) as u8)
}
fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| {
        let c = f32::from(a[i]);
        (c + (f32::from(b[i]) - c) * t.clamp(0., 1.)) as u8
    })
}
fn ray(x: f32, y: f32) -> Point {
    let x = x - CENTER[0];
    let y = y - CENTER[1];
    let top = (y + S * HEIGHT) / C;
    let radius = x.hypot(top);
    let theta = x.atan2(-top);
    if radius <= R {
        let shine = 1. - 0.007 * (x + top);
        let base = if radius > R - 2.5 {
            tint([127, 151, 165], shine)
        } else if radius > R - 5. {
            tint([20, 32, 42], shine)
        } else if radius > R - 6.5 {
            tint([110, 140, 150], shine)
        } else {
            let brush = (radius * 3.3).sin() * 0.04;
            let reflection = (theta * 2. + 1.).cos() * radius * 0.003;
            tint(INK, 1.12 + brush + reflection - 0.0025 * top)
        };
        return Point::Cap { xy: [x, top], base };
    }
    if x.abs() <= R {
        let front = (R * R - x * x).sqrt();
        let z = (C * front - y) / S;
        if (0.0..=HEIGHT).contains(&z) {
            let a = x.atan2(-front);
            let light = (0.44 + 0.65 * (front * 0.55 - x * 0.80) / R).max(0.18);
            if z < 3. {
                return Point::Fixed(tint([99, 120, 130], light));
            }
            let (sn, cs) = (a * 64.).sin_cos();
            return Point::Grip {
                phase: [sn, cs],
                value: light * (0.84 + 0.18 * z / HEIGHT),
            };
        }
    }
    let base = y / C;
    let r = x.hypot(base);
    let collar = x.hypot((y + 3.) / C);
    if collar <= 73. {
        return Point::Fixed(tint([94, 112, 125], 1. - (x + base) * 0.005));
    }
    if r < 75. {
        return Point::Fixed([22, 35, 45]);
    }
    let shade = 1. - 0.3 * ((95. - (x - 5.).hypot(base - 9.)) / 22.).clamp(0., 1.);
    let ground = tint([22, 32, 43], shade * (1.13 - 0.0012 * (y + x)));
    let a = x.atan2(-base);
    let sector = a / (PI * 0.75);
    if sector.abs() <= 1.008 {
        let n = (sector * 20.).round();
        let prominent = n as i32 % 5 == 0;
        let gap = (sector * 20. - n).abs() * r * 0.75 * PI / 20.;
        let length = if prominent { 14. } else { 6. };
        if (101. - length..=101.).contains(&r) && gap < 1.6 {
            let light = if prominent {
                [205, 225, 230]
            } else {
                [112, 141, 155]
            };
            return Point::Fixed(mix(
                ground,
                light,
                if prominent { 1.65 - gap } else { 1.05 - gap },
            ));
        }
        if (80.0..=82.).contains(&r) {
            return Point::Fixed([104, 146, 154]);
        }
    }
    // Two countersunk mounting screws flank the fixed plate.
    let u = x.abs() - 128.;
    let d = u.hypot(y / C);
    if d < 7. {
        let steel = tint([103, 124, 133], 1. - 0.06 * (u + y));
        return Point::Fixed(if d > 5.7 || (u + y * 0.85).abs() < 1.25 {
            [10, 15, 22]
        } else {
            steel
        });
    }
    Point::Fixed(ground)
}
static SURFACE: LazyLock<Vec<Point>> = LazyLock::new(|| {
    (0..H)
        .flat_map(|y| (0..W).map(move |x| ray(x as f32 + 0.5, y as f32 + 0.5)))
        .collect()
});

pub(super) fn hit(x: f64, y: f64) -> bool {
    matches!(
        ray(x as f32, y as f32),
        Point::Cap { .. } | Point::Grip { .. }
    )
}

pub(super) fn draw(degrees: f64) -> Vec<u8> {
    let a = (degrees as f32 - 135.).to_radians().rem_euclid(TAU);
    let (s, c) = a.sin_cos();
    let (gs, gc) = (64. * a).sin_cos();
    let mut bytes = Vec::with_capacity((W * H * 4) as usize);
    for point in SURFACE.iter() {
        let rgb = match *point {
            Point::Fixed(color) => color,
            Point::Grip {
                phase: [si, co],
                value,
            } => {
                let notch = co * gc + si * gs;
                tint([66, 86, 98], value * (1.24 + 0.54 * notch))
            }
            Point::Cap { xy: [x, y], base } => {
                // A chamfered radial inlay and milled groove rotate with the knob.
                let u = (x * c + y * s).abs();
                let v = x * s - y * c;
                let distance = u.hypot(v - v.clamp(27., R - 5.));
                let groove = mix(base, [10, 19, 26], 4.3 - distance);
                mix(groove, MARK, 2.8 - distance)
            }
        };
        bytes.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    bytes
}
pub(super) fn initial() -> Vec<u8> {
    use image::{
        ImageEncoder,
        codecs::png::{CompressionType, FilterType, PngEncoder},
    };
    let mut bytes = Vec::new();
    PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::NoFilter)
        .write_image(&draw(135.), W, H, image::ExtendedColorType::Rgba8)
        .expect("fixed-size knob image");
    bytes
}
