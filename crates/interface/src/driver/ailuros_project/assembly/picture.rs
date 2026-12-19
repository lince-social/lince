//! The assembly's picture: an orthographic camera at physical scale, the ray under a point of
//! the picture for picking a face, and a depth-buffered drawing of every occurrence's blocks with
//! the picked faces, the moving occurrence at its first collision and the two witness points.

use super::model::{Face, V3, WorldBox};

/// The picture's size, pixels.
pub(crate) const W: u32 = 480;
pub(crate) const H: u32 = 320;
/// The zoom range, pixels per millimetre.
const ZOOM: (f64, f64) = (0.05, 200.0);

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// How the view looks at the assembly. Orthographic: one millimetre is the same number of
/// pixels everywhere in the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Camera {
    /// Straight down and never orbited.
    pub(crate) overhead: bool,
    /// Turn about z, degrees: 0 looks from −y.
    pub(crate) yaw_deg: f64,
    /// Elevation, degrees: 90 looks straight down, a negative one looks up from below.
    pub(crate) pitch_deg: f64,
    pub(crate) px_per_mm: f64,
    /// The point at the picture's centre.
    pub(crate) target: V3,
}

impl Camera {
    pub(crate) fn overhead() -> Camera {
        Camera {
            overhead: true,
            yaw_deg: 0.0,
            pitch_deg: 90.0,
            px_per_mm: 2.0,
            target: [0.0; 3],
        }
    }

    pub(crate) fn spatial() -> Camera {
        Camera {
            overhead: false,
            yaw_deg: 25.0,
            pitch_deg: 35.0,
            px_per_mm: 2.0,
            target: [0.0; 3],
        }
    }

    /// Screen right, screen up and the direction toward the eye.
    fn basis(&self) -> (V3, V3, V3) {
        let (sy, cy) = self.yaw_deg.to_radians().sin_cos();
        let (sp, cp) = self.pitch_deg.to_radians().sin_cos();
        let d = [sy * cp, -cy * cp, sp];
        let r = [cy, sy, 0.0];
        let u = [
            d[1] * r[2] - d[2] * r[1],
            d[2] * r[0] - d[0] * r[2],
            d[0] * r[1] - d[1] * r[0],
        ];
        (r, u, d)
    }

    /// Where `p` lands in the picture, pixels, and how near the eye it is (larger is nearer).
    pub(crate) fn project(&self, p: V3) -> (f64, f64, f64) {
        let (r, u, d) = self.basis();
        let rel = sub(p, self.target);
        (
            f64::from(W) / 2.0 + dot(rel, r) * self.px_per_mm,
            f64::from(H) / 2.0 - dot(rel, u) * self.px_per_mm,
            dot(rel, d),
        )
    }

    /// The ray under the picture's point `at` (pixels): from in front of everything, away from
    /// the eye.
    pub(crate) fn ray(&self, at: [f64; 2]) -> (V3, V3) {
        let (r, u, d) = self.basis();
        let across = scale(r, (at[0] - f64::from(W) / 2.0) / self.px_per_mm);
        let up = scale(u, (f64::from(H) / 2.0 - at[1]) / self.px_per_mm);
        let from = add(add(self.target, add(across, up)), scale(d, 1e6));
        (from, scale(d, -1.0))
    }

    pub(crate) fn orbit(&mut self, yaw: f64, pitch: f64) -> Result<(), String> {
        if self.overhead {
            return Err(
                "The overhead assembly view is flat; press Assembly 3D to orbit.".to_owned(),
            );
        }
        self.yaw_deg = (self.yaw_deg + yaw).rem_euclid(360.0);
        self.pitch_deg = (self.pitch_deg + pitch).clamp(-85.0, 90.0);
        Ok(())
    }

    pub(crate) fn pan(&mut self, right_px: f64, up_px: f64) {
        let (r, u, _) = self.basis();
        self.target = add(
            self.target,
            add(
                scale(r, right_px / self.px_per_mm),
                scale(u, up_px / self.px_per_mm),
            ),
        );
    }

    pub(crate) fn zoom(&mut self, factor: f64) {
        self.px_per_mm = (self.px_per_mm * factor).clamp(ZOOM.0, ZOOM.1);
    }

    /// Centres the box from `lo` to `hi` and fits it.
    pub(crate) fn frame(&mut self, lo: V3, hi: V3) {
        self.target = scale(add(lo, hi), 0.5);
        let radius = (dot(sub(hi, lo), sub(hi, lo)).sqrt() / 2.0).max(5.0);
        self.px_per_mm = (0.4 * f64::from(W.min(H)) / radius).clamp(ZOOM.0, ZOOM.1);
    }
}

/// The corners spanning every box, for framing.
pub(crate) fn bounds(boxes: &[WorldBox]) -> Option<(V3, V3)> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in boxes.iter().flat_map(WorldBox::corners) {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    lo[0].is_finite().then_some((lo, hi))
}

const BACKGROUND: [u8; 3] = [24, 27, 31];
const EDGE: [u8; 3] = [12, 12, 12];
const KEEPOUT: [u8; 3] = [255, 136, 32];
const BOARD_EDGE: [u8; 3] = [25, 74, 65];
const PICKED: [[u8; 3]; 2] = [[230, 160, 40], [60, 200, 120]];
const MOVING: [u8; 3] = [230, 70, 40];
const WITNESS: [u8; 3] = [250, 250, 250];
/// The session's selection: an occurrence's blocks, a contact's spot.
const SELECTED: [u8; 3] = [200, 90, 240];
const BAR: [u8; 3] = [240, 240, 240];
/// One colour per occurrence, by number; shapes carry the meaning, colours only separate them.
const PALETTE: [[u8; 3]; 6] = [
    [200, 200, 186],
    [70, 110, 160],
    [150, 110, 70],
    [110, 150, 90],
    [140, 90, 140],
    [90, 140, 150],
];

/// The faces of a box: the corners of each, and the face it is.
const FACES: [([usize; 4], Face); 6] = [
    ([0, 2, 6, 4], Face { axis: 0, positive: false }),
    ([1, 3, 7, 5], Face { axis: 0, positive: true }),
    ([0, 1, 5, 4], Face { axis: 1, positive: false }),
    ([2, 3, 7, 6], Face { axis: 1, positive: true }),
    ([0, 1, 3, 2], Face { axis: 2, positive: false }),
    ([4, 5, 7, 6], Face { axis: 2, positive: true }),
];

/// A picture with a depth buffer: larger depth is nearer the eye.
struct Canvas {
    px: Vec<u8>,
    depth: Vec<f64>,
}

impl Canvas {
    fn new() -> Canvas {
        let n = (W * H) as usize;
        let mut px = Vec::with_capacity(n * 4);
        for _ in 0..n {
            px.extend_from_slice(&[BACKGROUND[0], BACKGROUND[1], BACKGROUND[2], 255]);
        }
        Canvas {
            px,
            depth: vec![f64::NEG_INFINITY; n],
        }
    }

    fn put(&mut self, x: i64, y: i64, depth: f64, rgb: [u8; 3], alpha: f64, test: bool) {
        if x < 0 || y < 0 || x >= i64::from(W) || y >= i64::from(H) {
            return;
        }
        let i = (y as usize) * W as usize + x as usize;
        if test && depth < self.depth[i] - 1e-6 {
            return;
        }
        for k in 0..3 {
            let old = f64::from(self.px[4 * i + k]);
            self.px[4 * i + k] = (f64::from(rgb[k]) * alpha + old * (1.0 - alpha)).round() as u8;
        }
        if alpha >= 1.0 {
            self.depth[i] = depth;
        }
    }

    fn triangle(&mut self, p: [(f64, f64, f64); 3], rgb: [u8; 3], alpha: f64) {
        let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[2].0 - p[0].0) * (p[1].1 - p[0].1);
        if area.abs() < 1e-9 {
            return;
        }
        let lo = |k: fn(&(f64, f64, f64)) -> f64, top: f64| {
            p.iter().map(k).fold(f64::INFINITY, f64::min).floor().clamp(0.0, top) as i64
        };
        let hi = |k: fn(&(f64, f64, f64)) -> f64, top: f64| {
            p.iter().map(k).fold(f64::NEG_INFINITY, f64::max).ceil().clamp(0.0, top) as i64
        };
        let (x0, x1) = (lo(|q| q.0, f64::from(W)), hi(|q| q.0, f64::from(W)));
        let (y0, y1) = (lo(|q| q.1, f64::from(H)), hi(|q| q.1, f64::from(H)));
        for y in y0..y1 {
            for x in x0..x1 {
                let (cx, cy) = (x as f64 + 0.5, y as f64 + 0.5);
                let edge = |a: (f64, f64, f64), b: (f64, f64, f64)| {
                    ((b.0 - a.0) * (cy - a.1) - (cx - a.0) * (b.1 - a.1)) / area
                };
                let (w0, w1, w2) = (edge(p[1], p[2]), edge(p[2], p[0]), edge(p[0], p[1]));
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let depth = w0 * p[0].2 + w1 * p[1].2 + w2 * p[2].2;
                self.put(x, y, depth, rgb, alpha, true);
            }
        }
    }

    fn line(&mut self, a: (f64, f64, f64), b: (f64, f64, f64), rgb: [u8; 3], test: bool) {
        let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.0) as i64;
        // Clip in parameter space so a long cable outside the fitted assembly
        // never takes more than one viewport of raster work.
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        for (start, end, extent) in [(a.0, b.0, f64::from(W)), (a.1, b.1, f64::from(H))] {
            if start == end {
                if start < 0.0 || start >= extent {
                    return;
                }
                continue;
            }
            let enter = -start / (end - start);
            let exit = (extent - start) / (end - start);
            lo = lo.max(enter.min(exit));
            hi = hi.min(enter.max(exit));
        }
        if lo > hi {
            return;
        }
        for i in (lo * steps as f64).floor() as i64..=(hi * steps as f64).ceil() as i64 {
            let t = i as f64 / steps as f64;
            self.put(
                (a.0 + (b.0 - a.0) * t).floor() as i64,
                (a.1 + (b.1 - a.1) * t).floor() as i64,
                a.2 + (b.2 - a.2) * t + 0.05,
                rgb,
                1.0,
                test,
            );
        }
    }

    fn dot(&mut self, c: (f64, f64, f64), r: i64, rgb: [u8; 3]) {
        let (x, y) = (c.0.floor() as i64, c.1.floor() as i64);
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r * r {
                    self.put(x + dx, y + dy, f64::INFINITY, rgb, 1.0, false);
                }
            }
        }
    }

    /// A shaded box: its faces turned toward the eye, lit by how directly they face it; each
    /// face in `marked` filled with its colour instead.
    fn block(
        &mut self,
        camera: &Camera,
        b: &WorldBox,
        rgb: [u8; 3],
        alpha: f64,
        marked: &[(Face, [u8; 3])],
    ) {
        let (_, _, toward) = camera.basis();
        let corners = b.corners();
        for (quad, face) in FACES {
            let normal = scale(b.axes[face.axis], if face.positive { 1.0 } else { -1.0 });
            let facing = dot(normal, toward);
            if facing <= 1e-9 {
                continue;
            }
            let colour = marked
                .iter()
                .find(|(f, _)| *f == face)
                .map_or_else(
                    || {
                        let k = 0.35 + 0.65 * facing;
                        rgb.map(|c| (f64::from(c) * k).round().min(255.0) as u8)
                    },
                    |(_, c)| *c,
                );
            let q = quad.map(|i| camera.project(corners[i]));
            self.triangle([q[0], q[1], q[2]], colour, alpha);
            self.triangle([q[0], q[2], q[3]], colour, alpha);
        }
        for i in 0..8usize {
            for bit in [1usize, 2, 4] {
                if i & bit == 0 {
                    self.line(
                        camera.project(corners[i]),
                        camera.project(corners[i | bit]),
                        EDGE,
                        alpha >= 1.0,
                    );
                }
            }
        }
        // Draw the actual face contours in the same transformed frame as the slab.
        for contour in b.contours.iter() {
            let project = |p: &V3| {
                let mut world = b.centre;
                for k in 0..3 {
                    world = add(world, scale(b.axes[k], p[k]));
                }
                camera.project(world)
            };
            let colour = if contour.keepout { KEEPOUT } else { BOARD_EDGE };
            let points = &contour.points;
            for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
                self.line(project(a), project(b), colour, true);
            }
        }
    }
}

/// What the picture marks beside the blocks.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Marks {
    pub(crate) routes: Vec<(Vec<V3>, bool)>,
    /// The picked faces, first then second: occurrence number, block and face.
    pub(crate) picked: Vec<(usize, usize, Face)>,
    /// The moving occurrence's blocks where they stand at the first collision.
    pub(crate) ghost: Vec<WorldBox>,
    /// The two witness points of the first collision.
    pub(crate) witness: Vec<V3>,
    /// The blocks the session's selection names as an occurrence, by occurrence number and block,
    /// drawn in the selection's colour: the same occurrence the bench and the sheet show
    /// (`bench::assembly::assembly_marks`).
    pub(crate) selected: Vec<(usize, usize)>,
    /// Where the selected contact stands on each bench envelope.
    pub(crate) spots: Vec<V3>,
}

/// The assembly as `camera` sees it, as RGBA pixels.
pub(crate) fn render(boxes: &[WorldBox], camera: &Camera, marks: &Marks) -> Vec<u8> {
    let mut c = Canvas::new();
    for b in boxes {
        let marked: Vec<(Face, [u8; 3])> = marks
            .picked
            .iter()
            .enumerate()
            .filter(|(_, (n, block, _))| *n == b.number && *block == b.block)
            .map(|(i, (_, _, face))| (*face, PICKED[i.min(1)]))
            .collect();
        let rgb = if marks.selected.contains(&(b.number, b.block)) {
            SELECTED
        } else {
            PALETTE[b.number.saturating_sub(1) % PALETTE.len()]
        };
        c.block(camera, b, rgb, 1.0, &marked);
    }
    for g in &marks.ghost {
        c.block(camera, g, MOVING, 0.45, &[]);
    }
    for (points, extended) in marks.routes.iter().rev() {
        let ink = if *extended {
            [239, 120, 30]
        } else {
            [20, 105, 229]
        };
        for span in points.windows(2) {
            c.line(camera.project(span[0]), camera.project(span[1]), ink, false);
        }
        for point in points.first().into_iter().chain(points.last()) {
            c.dot(camera.project(*point), 3, ink);
        }
    }
    for p in &marks.witness {
        c.dot(camera.project(*p), 3, WITNESS);
    }
    for p in &marks.spots {
        c.dot(camera.project(*p), 4, SELECTED);
    }
    // The scale bar: a round length at the picture's own scale, with a tick at each end.
    let bar_mm = scale_bar(camera.px_per_mm);
    let bar = bar_mm * camera.px_per_mm;
    let y = f64::from(H) - 12.0;
    c.line((10.0, y, 0.0), (10.0 + bar, y, 0.0), BAR, false);
    c.line((10.0, y - 4.0, 0.0), (10.0, y + 4.0, 0.0), BAR, false);
    c.line((10.0 + bar, y - 4.0, 0.0), (10.0 + bar, y + 4.0, 0.0), BAR, false);
    c.px
}

/// The length of the scale bar, mm: a round length between 40 and 160 pixels where one exists.
pub(crate) fn scale_bar(px_per_mm: f64) -> f64 {
    const ROUND: [f64; 12] = [
        0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0,
    ];
    ROUND
        .iter()
        .copied()
        .find(|mm| (40.0..=160.0).contains(&(mm * px_per_mm)))
        .unwrap_or(10.0)
}

/// An opaque picture of the view's size, so the image has its natural size before it is drawn.
pub(crate) fn blank_png() -> Vec<u8> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let pixels = vec![0u8; (W * H * 4) as usize];
    let mut out = Vec::new();
    let encoded =
        PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::NoFilter)
            .write_image(&pixels, W, H, image::ExtendedColorType::Rgba8);
    if encoded.is_err() { Vec::new() } else { out }
}
