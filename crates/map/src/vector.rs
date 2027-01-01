use crate::raster::{HeightOutline, Label};
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillTessellator, FillVertex, LineCap, LineJoin, StrokeOptions,
    StrokeTessellator, StrokeVertex, VertexBuffers, math::point, path::Path,
};
use std::sync::Arc;
use tiny_skia::{PathBuilder, PathSegment};

pub struct Ground {
    pub pixels: Arc<[u32]>,
    pub mesh: Mesh,
    pub labels: Vec<Label>,
    pub outlines: Vec<HeightOutline>,
}

#[derive(Default)]
pub struct Mesh {
    pub vertices: Vec<([f32; 2], u32)>,
    pub indices: Vec<u32>,
}

fn clip(mut line: [[f32; 2]; 2], size: [u32; 2]) -> Option<[[f32; 2]; 2]> {
    for axis in 0..2 {
        for limit in [0., size[axis] as f32] {
            let [a, b] = line.map(|p| {
                if limit == 0. {
                    p[axis]
                } else {
                    limit - p[axis]
                }
            });
            if a < 0. && b < 0. {
                return None;
            }
            if a < 0. || b < 0. {
                line[usize::from(b < 0.)] =
                    std::array::from_fn(|i| line[0][i] + (line[1][i] - line[0][i]) * a / (a - b));
            }
        }
    }
    Some(line)
}

#[derive(Default, Clone, Debug)]
pub struct Baseline(Vec<[f32; 3]>);

impl Baseline {
    pub fn bytes(&self) -> usize {
        self.0.capacity() * size_of::<[f32; 3]>()
    }

    fn point(&self, at: f32) -> [f32; 2] {
        let i = self
            .0
            .partition_point(|p| p[2] < at)
            .clamp(1, self.0.len() - 1);
        let [a, b, s] = self.0[i - 1];
        let [x, y, end] = self.0[i];
        let t = (at - s) / (end - s);
        [a + t * (x - a), b + t * (y - b)]
    }

    pub fn is_road(&self) -> bool {
        !self.0.is_empty()
    }

    pub fn fits(&self, half: f32) -> bool {
        self.0.is_empty() || self.0[0][2] <= -half && self.0.last().unwrap()[2] >= half
    }
}

impl Label {
    pub fn offset(&self, along: f64, across: f64, em: f64) -> [f64; 2] {
        if self.road.0.is_empty() {
            return [
                f64::from(self.at[0]) + along,
                f64::from(self.at[1]) + across,
            ];
        }
        let [u, v] = self.road.point(along as f32);
        let [a, b] = self.road.point((along - em * 0.45) as f32);
        let [x, y] = self.road.point((along + em * 0.45) as f32);
        let (dx, dy) = (f64::from(x - a), f64::from(y - b));
        let k = across / dx.hypot(dy).max(1e-8);
        [f64::from(u) - dy * k, f64::from(v) + dx * k]
    }
}

pub fn label_position(
    points: impl Iterator<Item = [f32; 2]>,
    size: [u32; 2],
) -> Option<([f32; 2], f32, Baseline)> {
    let mut path = Vec::<[f32; 3]>::new();
    let mut longest = 2.;
    let mut result = None;
    for [x, y] in points.take(4096) {
        let Some(&[a, b, s]) = path.last() else {
            path.push([x, y, 0.]);
            continue;
        };
        let length = (x - a).hypot(y - b);
        if length < 0.001 {
            continue;
        }
        path.push([x, y, s + length]);
        let Some([[u, v], [i, j]]) = clip([[a, b], [x, y]], size) else {
            continue;
        };
        let visible = (i - u).hypot(j - v);
        if visible > longest {
            longest = visible;
            result = Some((path.len() - 1, s + (u - a).hypot(v - b) + visible * 0.5));
        }
    }
    let (index, origin) = result?;
    let [x, y, _] = path[index];
    let [a, b, _] = path[index - 1];
    let angle = (y - b).atan2(x - a);
    let (sin, cos) = angle.sin_cos();
    let straight = |i: usize| {
        let [x, y, s] = path[i];
        let [a, b, d] = path[i - 1];
        (x - a) * cos + (y - b) * sin > 0.77 * (s - d)
    };
    let mut start = index - 1;
    let mut end = index;
    while start > 0 && index - start < 32 && straight(start) {
        start -= 1;
    }
    while end + 1 < path.len() && end - index < 32 && straight(end + 1) {
        end += 1;
    }
    let forward = a <= x;
    let mut line: Vec<_> = path[start..=end]
        .iter()
        .map(|&[u, v, d]| [u, v, if forward { d - origin } else { origin - d }])
        .collect();
    if !forward {
        line.reverse();
    }
    let road = Baseline(line);
    let heading = if forward { angle } else { (b - y).atan2(a - x) };
    Some((road.point(0.), heading, road))
}

impl Mesh {
    pub(crate) fn detail(self, pixels: &[u32]) -> Self {
        if let Some(&c) = pixels.first()
            && !self.indices.is_empty()
            && self
                .indices
                .iter()
                .all(|&i| self.vertices[i as usize].1 == c)
            && pixels.iter().all(|&p| p == c)
        {
            return Self::default();
        }
        self
    }

    pub(crate) fn clipped(mut self) -> Self {
        let inside = |p: [f32; 2]| p.into_iter().all(|v| (0.0..=256.0).contains(&v));
        if self.vertices.iter().all(|&(p, _)| inside(p)) {
            return self;
        }
        let mut output = Vec::with_capacity(self.indices.len());
        let mut a = Vec::with_capacity(8);
        let mut b = Vec::with_capacity(8);
        for triangle in self.indices.chunks_exact(3) {
            let points =
                [triangle[0], triangle[1], triangle[2]].map(|i| self.vertices[i as usize].0);
            if points.iter().copied().all(inside) {
                output.extend_from_slice(triangle);
                continue;
            }
            a.clear();
            a.extend(points);
            for axis in [0, 1] {
                for limit in [0., 256.] {
                    let Some(&mut_start) = a.last() else { break };
                    let distance = |p: [f32; 2]| {
                        if limit == 0. {
                            p[axis]
                        } else {
                            limit - p[axis]
                        }
                    };
                    let mut start = mut_start;
                    b.clear();
                    for &p in &a {
                        let (u, v) = (distance(start), distance(p));
                        if (u < 0.) != (v < 0.) {
                            let mut q =
                                std::array::from_fn(|i| start[i] + (p[i] - start[i]) * u / (u - v));
                            q[axis] = limit;
                            b.push(q);
                        }
                        if v >= 0. {
                            b.push(p)
                        }
                        start = p;
                    }
                    std::mem::swap(&mut a, &mut b);
                }
            }
            if a.len() < 3 {
                continue;
            }
            let colour = self.vertices[triangle[0] as usize].1;
            let first = self.vertices.len() as u32;
            for &p in &a {
                self.vertices.push((p, colour))
            }
            for i in 2..a.len() as u32 {
                output.extend([first, first + i - 1, first + i]);
            }
        }
        let mut packed = Vec::new();
        let mut remap = vec![u32::MAX; self.vertices.len()];
        for i in &mut output {
            let dst = &mut remap[*i as usize];
            if *dst == u32::MAX {
                *dst = packed.len() as u32;
                packed.push(self.vertices[*i as usize]);
            }
            *i = *dst;
        }
        Self {
            vertices: packed,
            indices: output,
        }
    }

    pub(crate) fn path(&mut self, p: &tiny_skia::Path, colour: [u8; 4], width: f32) -> bool {
        let r = p.bounds();
        if self.vertices.len() > 12000 {
            return false;
        }
        if r.right() + width < 0.
            || r.left() - width > 256.
            || r.bottom() + width < 0.
            || r.top() - width > 256.
        {
            return true;
        }
        let mut path = Path::builder();
        let mut open = false;
        for s in p.segments() {
            match s {
                PathSegment::MoveTo(a) => {
                    if open {
                        path.end(false)
                    }
                    path.begin(point(a.x, a.y));
                    open = true;
                }
                PathSegment::LineTo(a) => {
                    path.line_to(point(a.x, a.y));
                }
                PathSegment::QuadTo(a, b) => {
                    path.quadratic_bezier_to(point(a.x, a.y), point(b.x, b.y));
                }
                PathSegment::CubicTo(a, b, c) => {
                    path.cubic_bezier_to(point(a.x, a.y), point(b.x, b.y), point(c.x, c.y));
                }
                PathSegment::Close => {
                    path.end(true);
                    open = false;
                }
            }
        }
        if open {
            path.end(false)
        }
        let path = path.build();
        let mut output: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
        let ok = if width > 0. {
            StrokeTessellator::new().tessellate_path(
                &path,
                &StrokeOptions::default()
                    .with_line_width(width)
                    .with_line_cap(LineCap::Round)
                    .with_line_join(LineJoin::Round),
                &mut BuffersBuilder::new(&mut output, |v: StrokeVertex| v.position().to_array()),
            )
        } else {
            FillTessellator::new().tessellate_path(
                &path,
                &FillOptions::default(),
                &mut BuffersBuilder::new(&mut output, |v: FillVertex| v.position().to_array()),
            )
        };
        if ok.is_err() || output.vertices.len() > 16000 {
            return false;
        }
        let colour = u32::from_le_bytes(colour) | 0xff000000;
        let start = self.vertices.len() as u32;
        self.vertices
            .extend(output.vertices.into_iter().map(|p| (p, colour)));
        self.indices
            .extend(output.indices.into_iter().map(|i| i + start));
        true
    }
}

struct Outline {
    path: PathBuilder,
    x: f32,
    scale: f32,
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path
            .move_to(self.x + x * self.scale, 128. - y * self.scale)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path
            .line_to(self.x + x * self.scale, 128. - y * self.scale)
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.path.quad_to(
            self.x + a * self.scale,
            128. - b * self.scale,
            self.x + x * self.scale,
            128. - y * self.scale,
        )
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.path.cubic_to(
            self.x + a * self.scale,
            128. - b * self.scale,
            self.x + c * self.scale,
            128. - d * self.scale,
            self.x + x * self.scale,
            128. - y * self.scale,
        )
    }
    fn close(&mut self) {
        self.path.close()
    }
}

fn outline(name: &str, size: f32) -> Outline {
    let font = ttf_parser::Face::parse(
        include_bytes!("../../../institute/assets/fonts/Lato/Lato-Bold.ttf"),
        0,
    )
    .expect("bundled Lato");
    let mut out = Outline {
        path: PathBuilder::new(),
        x: 0.,
        scale: size / f32::from(font.units_per_em()),
    };
    for ch in name.chars().take(64) {
        if let Some(g) = font.glyph_index(ch) {
            font.outline_glyph(g, &mut out);
            out.x += f32::from(font.glyph_hor_advance(g).unwrap_or(0)) * out.scale;
        }
    }
    out
}

pub struct Caption {
    pub texels: Arc<[u32]>,
    pub em: [f64; 2],
}

pub fn caption(name: &str, text: u32, halo: u32) -> Option<Caption> {
    use tiny_skia::{Color, FillRule, Paint, Pixmap, Stroke, Transform};
    let out = outline(name, 32.);
    let width = ((out.x.ceil() as u32 + 16).next_multiple_of(8)).min(1024);
    if width > 1016 || out.x == 0. {
        return None;
    }
    let mut image = Pixmap::new(width, 48)?;
    let path = out.path.finish()?;
    let paint = |v: u32| {
        let [r, g, b, _] = v.to_le_bytes();
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(r, g, b, 255));
        p
    };
    let at = Transform::from_translate((width as f32 - out.x) * 0.5, 35. - 128.);
    image.stroke_path(
        &path,
        &paint(halo),
        &Stroke {
            width: 5.6,
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        },
        at,
        None,
    );
    image.fill_path(&path, &paint(text), FillRule::Winding, at, None);
    Some(Caption {
        texels: image
            .data()
            .chunks_exact(4)
            .map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
            .collect(),
        em: [f64::from(width) / 32., 1.5],
    })
}

pub fn lettering(name: &str) -> Mesh {
    let out = outline(name, 24.);
    let mut mesh = Mesh::default();
    if let Some(path) = out.path.finish() {
        mesh.path(&path, [255; 4], 0.);
        for (p, _) in &mut mesh.vertices {
            p[0] = (p[0] - out.x * 0.5) / 24.;
            p[1] = (p[1] - 120.) / 24.;
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caption_keeps_antialiasing_halo_and_true_advances() {
        let label = caption("Avenida Ipiranga", 0xffff_feff, 0xff1e_1713).unwrap();
        assert!(label.texels.iter().any(|p| (1..255).contains(&(p >> 24))));
        assert!(label.texels.contains(&0xff1e_1713));
        assert!(label.texels.contains(&0xffff_feff));
        assert!(caption("WWW", 0, 0).unwrap().em[0] > caption("iii", 0, 0).unwrap().em[0]);
        assert_eq!(label.texels.len() % 384, 0);
    }

    #[test]
    fn solid_water_has_only_one_surface_and_subpixel_features_survive() {
        let tile = |c| Mesh {
            vertices: vec![([0., 0.], c), ([256., 0.], c), ([256., 256.], c)],
            indices: vec![0, 1, 2],
        };
        let water = 0xff754624;
        let pixels = [water; 4];
        assert!(tile(water).detail(&pixels).indices.is_empty());
        assert_eq!(tile(1).detail(&pixels).indices.len(), 3);
        assert_eq!(tile(water).detail(&[water, 1]).indices.len(), 3);
    }

    #[test]
    fn strokes_are_cut_at_the_true_crossing_of_each_tile_edge() {
        let mesh = Mesh {
            vertices: vec![([-4., 0.], 5), ([4., 8.], 5), ([0., 12.], 5)],
            indices: vec![0, 1, 2],
        }
        .clipped();
        assert!(mesh.vertices.iter().any(|&(p, _)| p == [0., 4.]));
        assert!(mesh.vertices.iter().all(|&(p, c)| p[0] >= 0. && c == 5));
        assert!(
            mesh.indices
                .iter()
                .all(|&i| (i as usize) < mesh.vertices.len())
        );
    }

    #[test]
    fn lettering_follows_curves_in_either_direction_and_stops_before_a_corner() {
        let points = [
            [5., 90.],
            [50., 70.],
            [150., 70.],
            [190., 80.],
            [190., 220.],
        ];
        for reverse in [false, true] {
            let mut path = points;
            if reverse {
                path.reverse()
            }
            let (at, angle, road) = label_position(path.into_iter(), [180, 256]).unwrap();
            let label = Label {
                name: "Bend".into(),
                at,
                road,
                angle,
                symbol: false,
                rank: 3,
            };
            assert!((at[0] - 100.).abs() < 0.001 && (at[1] - 70.).abs() < 0.001);
            assert!(label.road.fits(75.));
            assert!(!label.road.fits(96.));
            assert!(label.offset(-70., 0., 10.)[1] > 76.);
            assert!(label.offset(70., 0., 10.)[1] > 74.);
            let [x, y] = label.offset(0., 3., 10.);
            assert!((x - 100.).abs() < 0.001 && (y - 73.).abs() < 0.001);
        }
    }

    #[test]
    fn labels_follow_the_visible_piece_of_a_road() {
        let pts = [[-10., -10.], [300., 300.]];
        let (at, angle, _) = label_position(pts.into_iter(), [256; 2]).unwrap();
        assert!(
            at.into_iter()
                .all(|n| (n - 128.).abs() <= 256. * f32::EPSILON)
        );
        assert!((angle - std::f32::consts::FRAC_PI_4).abs() < 1e-5);
        let text = lettering("Avenida Ipiranga");
        assert!(text.indices.len() > 90);
        assert!(text.vertices.iter().all(|(p, _)| p[1].abs() < 1.));
    }
}
