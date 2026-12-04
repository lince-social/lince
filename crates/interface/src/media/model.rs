//! Orbitable flat-view model preview. Only embedded geometry is opened, on a worker. The
//! triangle budget bounds both the imported scene and the work of each user-requested view.
use base64::Engine as _;
use glam::{Mat4, Vec3};
use std::sync::Arc;
const MAX: usize = 20_000;
#[derive(Default)]
pub struct Mesh {
    triangles: Vec<([Vec3; 3], [f32; 3])>,
}

impl Mesh {
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let file = gltf::Gltf::from_slice(bytes).map_err(|e| e.to_string())?;
        let mut buffers = Vec::new();
        for buffer in file.buffers() {
            let slice = match buffer.source() {
                gltf::buffer::Source::Bin => file.blob.clone().ok_or("Missing binary geometry")?,
                gltf::buffer::Source::Uri(uri) => {
                    let (kind, encoded) = uri
                        .split_once(',')
                        .filter(|(k, _)| k.starts_with("data:") && k.ends_with(";base64"))
                        .ok_or("Embed this model's buffers in its glTF")?;
                    let _ = kind;
                    base64::engine::general_purpose::STANDARD
                        .decode(encoded)
                        .map_err(|e| e.to_string())?
                }
            };
            if slice.len() < buffer.length() {
                return Err("Incomplete glTF geometry".into());
            }
            buffers.push(slice);
        }
        if file.images().any(|i| matches!(i.source(), gltf::image::Source::Uri { uri, .. } if !uri.starts_with("data:"))) { return Err("Embed this model's textures in its glTF".into()); }
        let scene = file
            .default_scene()
            .or_else(|| file.scenes().next())
            .ok_or("No scene in this model")?;
        let mut mesh = Self::default();
        let mut stack: Vec<_> = scene.nodes().map(|n| (n, Mat4::IDENTITY)).collect();
        let mut visits = 0;
        while let Some((node, parent)) = stack.pop() {
            visits += 1;
            if visits > 65_536 {
                return Err("The model has too many nodes".into());
            }
            let matrix = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
            stack.extend(node.children().map(|n| (n, matrix)));
            let Some(part) = node.mesh() else { continue };
            for p in part
                .primitives()
                .filter(|p| p.mode() == gltf::mesh::Mode::Triangles)
            {
                let reader = p.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
                let positions = reader.read_positions().ok_or("Missing model positions")?;
                if positions.len() > 1_000_000 {
                    return Err("The model has too many vertices".into());
                }
                let vertices: Vec<_> = positions
                    .map(|v| matrix.transform_point3(Vec3::from_array(v)))
                    .collect();
                let indices: Box<dyn Iterator<Item = u32> + '_> = match reader.read_indices() {
                    Some(indices) => Box::new(indices.into_u32()),
                    None => Box::new(0..vertices.len() as u32),
                };
                let mut indices = indices;
                let [r, g, b, _] = p.material().pbr_metallic_roughness().base_color_factor();
                while let (Some(a), Some(bi), Some(c)) =
                    (indices.next(), indices.next(), indices.next())
                {
                    if mesh.triangles.len() >= MAX {
                        return Err("The inline preview is limited to 20,000 triangles".into());
                    }
                    let mut face = [Vec3::ZERO; 3];
                    for (out, i) in face.iter_mut().zip([a, bi, c]) {
                        *out = *vertices.get(i as usize).ok_or("Invalid model triangle")?;
                    }
                    if face.iter().all(|v| v.is_finite()) {
                        mesh.triangles.push((face, [r, g, b]));
                    }
                }
            }
        }
        if mesh.triangles.is_empty() {
            return Err("No triangles in this model".into());
        }
        let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for (f, _) in &mesh.triangles {
            for &v in f {
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        let center = (lo + hi) * 0.5;
        let scale = (hi - lo).length().max(0.0001);
        for (f, _) in &mut mesh.triangles {
            for v in f {
                *v = (*v - center) / scale;
            }
        }
        Ok(mesh)
    }

    pub fn render(&self, view: [f32; 5]) -> Result<Arc<[u8]>, String> {
        let (width, height) = (336u32, 224u32);
        let mut image = image::RgbaImage::from_pixel(width, height, image::Rgba([32, 34, 38, 255]));
        let mut depth = vec![f32::NEG_INFINITY; (width * height) as usize];
        let rotation = Mat4::from_rotation_x(view[1]) * Mat4::from_rotation_y(view[0]);
        let edge =
            |a: Vec3, b: Vec3, x: f32, y: f32| (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x);
        let mut work = 0;
        for (face, color) in &self.triangles {
            let verts = face.map(|p| rotation.transform_point3(p));
            let normal = (verts[1] - verts[0])
                .cross(verts[2] - verts[0])
                .normalize_or_zero();
            let shade = 0.24 + 0.76 * normal.dot(Vec3::new(-0.35, 0.50, 0.79)).abs();
            let pixel = image::Rgba([
                (color[0] * shade * 255.) as u8,
                (color[1] * shade * 255.) as u8,
                (color[2] * shade * 255.) as u8,
                255,
            ]);
            let [a, b, c] = verts.map(|p| {
                Vec3::new(
                    168. + p.x * view[2] * 200. + view[3],
                    112. - p.y * view[2] * 200. + view[4],
                    p.z,
                )
            });
            let area = edge(a, b, c.x, c.y);
            if area.abs() < 0.01 {
                continue;
            }
            let lo = a.min(b).min(c);
            let hi = a.max(b).max(c);
            let x0 = lo.x.max(0.) as u32;
            let y0 = lo.y.max(0.) as u32;
            let x1 = hi.x.ceil().clamp(0., width as f32) as u32;
            let y1 = hi.y.ceil().clamp(0., height as f32) as u32;
            work += u64::from(x1.saturating_sub(x0)) * u64::from(y1.saturating_sub(y0));
            if work > 48_000_000 {
                return Err("Too much overlapping geometry for an inline preview".into());
            }
            for y in y0..y1 {
                for x in x0..x1 {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let u = edge(b, c, px, py) / area;
                    let v = edge(c, a, px, py) / area;
                    let w = 1. - u - v;
                    if u.min(v).min(w) < 0. {
                        continue;
                    }
                    let z = a.z * u + b.z * v + c.z * w;
                    let k = (y * width + x) as usize;
                    if z > depth[k] {
                        depth[k] = z;
                        image.put_pixel(x, y, pixel);
                    }
                }
            }
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        Ok(png.into_inner().into())
    }
}
