//! Registered orthographic pixel centres sampled onto known terrain. Missing height, coverage
//! or alpha removes the cell. Colours are stored on the mesh for the ordinary glTF loader.
use crate::place_form::Form;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::RgbaImage;
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_wire::scale::{ScaleMesh, ScaleView};
use lince_world::model::ModelAsset;
use lince_world::registration::{Control, Point, Scale, register};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    io::Write,
    path::Path,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};
const FORM: Form = Form {
    fields: &[
        ("Image path", ""),
        ("Terrain JSON path", ""),
        (
            "Pixel-to-ground affine [xx,xy,x0,yx,yy,y0], or controls",
            "[1,0,0,0,1,0]",
        ),
        ("Controls [pixel x,y, ground x,y, sigma m]", "[]"),
        ("Withheld checks in the same format", "[]"),
        ("New glTF candidate path", ""),
        (
            "Photographic landmark pixels in withheld order [[x,y], …]",
            "[]",
        ),
    ],
    actions: &[
        "Preview drape",
        "Save candidate",
        "Cancel",
        "Discard preview",
        "Reopen candidate",
    ],
    apply: |_, _| Err("Choose a drape operation.".into()),
};
#[derive(Deserialize)]
struct Grid {
    origin: [f64; 2],
    spacing: [f64; 2],
    width: usize,
    height: usize,
    metres: Vec<Option<f64>>,
}
impl Grid {
    fn check(&self) -> Result<(), String> {
        if self.width < 2
            || self.height < 2
            || self.width.checked_mul(self.height) != Some(self.metres.len())
            || self.metres.len() > 2_000_000
            || self.spacing.iter().any(|s| !s.is_finite() || *s <= 0.)
        {
            return Err("Invalid terrain grid".into());
        }
        Ok(())
    }
    fn sample(&self, x: f64, y: f64) -> Option<f64> {
        let x = (x - self.origin[0]) / self.spacing[0];
        let y = (y - self.origin[1]) / self.spacing[1];
        if !(0.0..=self.width as f64 - 1.).contains(&x)
            || !(0.0..=self.height as f64 - 1.).contains(&y)
        {
            return None;
        }
        let i = (x.floor() as usize).min(self.width - 2);
        let j = (y.floor() as usize).min(self.height - 2);
        let (u, v) = (x - i as f64, y - j as f64);
        let k = j * self.width + i;
        let mut z = 0.;
        for (idx, w) in [
            (k, (1. - u) * (1. - v)),
            (k + 1, u * (1. - v)),
            (k + self.width, (1. - u) * v),
            (k + self.width + 1, u * v),
        ] {
            if w > 0. {
                z += self.metres[idx]? * w
            }
        }
        Some(z)
    }
}
fn controls(s: &str) -> Result<Vec<Control>, String> {
    let rows: Vec<[f64; 5]> = serde_json::from_str(s).map_err(|e| e.to_string())?;
    Ok(rows
        .into_iter()
        .map(|[x, y, a, b, sigma_m]| Control {
            local: Point::new(x, y, 0.),
            target_m: Point::new(a, b, 0.),
            sigma_m,
        })
        .collect())
}
fn transform(v: &[String]) -> Result<([f64; 6], Vec<f64>), String> {
    let held = controls(&v[4])?;
    let m: [f64; 6] = if v[2].trim() == "controls" {
        let r = register(&controls(&v[3])?, &held, Scale::Estimate)?;
        let f = r.estimate;
        let c = f.apply(Point::zeros());
        let a = f.apply(Point::x()) - c;
        let b = f.apply(Point::y()) - c;
        [a.x, b.x, c.x, a.y, b.y, c.y]
    } else {
        serde_json::from_str(&v[2]).map_err(|e| e.to_string())?
    };
    if (m[0] * m[4] - m[1] * m[3]).abs() < 1e-12 {
        return Err("Degenerate image-to-ground transform".into());
    }
    let residual = held
        .iter()
        .map(|c| {
            (m[0] * c.local.x + m[1] * c.local.y + m[2] - c.target_m.x)
                .hypot(m[3] * c.local.x + m[4] * c.local.y + m[5] - c.target_m.y)
        })
        .collect();
    Ok((m, residual))
}
fn candidate(
    image: &RgbaImage,
    g: &Grid,
    m: [f64; 6],
    cancelled: impl Fn() -> bool,
) -> Result<(Value, usize), String> {
    g.check()?;
    let (w, h) = (image.width() as usize, image.height() as usize);
    if w < 2 || h < 2 || w * h > 262144 {
        return Err("Select 2–262144 pixels on a two-dimensional image".into());
    }
    let mut slots = vec![None; w * h];
    let mut positions = Vec::new();
    let mut colors = Vec::new();
    let mut indices = Vec::new();
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for j in 0..h {
        if cancelled() {
            return Err("Drape cancelled".into());
        }
        for i in 0..w {
            let x = m[0] * i as f64 + m[1] * j as f64 + m[2];
            let y = m[3] * i as f64 + m[4] * j as f64 + m[5];
            let px = image.get_pixel(i as u32, j as u32).0;
            if px[3] == 0 {
                continue;
            }
            let Some(z) = g.sample(x, y) else { continue };
            let local = [(x - g.origin[0]) as f32, z as f32, (y - g.origin[1]) as f32];
            if local.iter().any(|v| !v.is_finite()) {
                return Err("Terrain coordinate outside glTF range".into());
            }
            slots[j * w + i] = Some((positions.len() / 12) as u32);
            for (k, p) in local.into_iter().enumerate() {
                positions.extend(p.to_le_bytes());
                min[k] = min[k].min(p);
                max[k] = max[k].max(p)
            }
            for (k, c) in px.into_iter().enumerate() {
                let s = f32::from(c) / 255.;
                let linear = if k == 3 {
                    s
                } else if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                };
                colors.extend(linear.to_le_bytes());
            }
        }
    }
    for j in 0..h - 1 {
        if cancelled() {
            return Err("Drape cancelled".into());
        }
        for i in 0..w - 1 {
            let a = j * w + i;
            let [Some(a), Some(b), Some(c), Some(d)] =
                [slots[a], slots[a + 1], slots[a + w], slots[a + w + 1]]
            else {
                continue;
            };
            let winding = if m[0] * m[4] - m[1] * m[3] > 0. {
                [a, c, b, b, c, d]
            } else {
                [a, b, c, b, d, c]
            };
            for n in winding {
                indices.extend(n.to_le_bytes());
            }
        }
    }
    let count = indices.len() / 4;
    if count == 0 {
        return Err("No complete terrain-covered image cell".into());
    }
    let nv = positions.len() / 12;
    let c = positions.len();
    let ix = c + colors.len();
    positions.extend(colors);
    positions.extend(indices);
    let len = positions.len();
    let uri = format!(
        "data:application/octet-stream;base64,{}",
        STANDARD.encode(positions)
    );
    let file = json!({"asset":{"version":"2.0","generator":"Lince registered terrain drape 1"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"buffers":[{"byteLength":len,"uri":uri}],
"bufferViews":[{"buffer":0,"byteLength":c},{"buffer":0,"byteOffset":c,"byteLength":ix-c},{"buffer":0,"byteOffset":ix,"byteLength":len-ix}],
"accessors":[{"bufferView":0,"componentType":5126,"count":nv,"type":"VEC3","min":min,"max":max},{"bufferView":1,"componentType":5126,"count":nv,"type":"VEC4"},{"bufferView":2,"componentType":5125,"count":count,"type":"SCALAR"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0,"COLOR_0":1},"indices":2}]}],"extras":{"terrain_origin_m":g.origin,"pixel_to_ground":m,"method":"registered-image-known-height","no_data":"omit incomplete cell"}});
    Ok((file, count / 3))
}
const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const COMMITTING: u8 = 2;
struct Product {
    report: String,
    picture: Arc<ScaleView>,
}
fn preview(asset: ModelAsset) -> Result<Arc<ScaleView>, String> {
    let centre = asset.bounds.centre.as_dvec3();
    let r = f64::from(asset.bounds.radius).max(0.05);
    let mut scene = crate::driver::spatial_sample::Scene::default();
    let mut available = 131072usize;
    let mut vertices = 196608usize;
    for mesh in &asset.meshes {
        let data = &mesh.data;
        let level = data
            .levels
            .iter()
            .find(|l| l.indices.1 as usize <= available)
            .ok_or("Choose a smaller drape for the Stage preview.")?;
        let (first, count) = level.indices;
        available -= count as usize;
        let mut remap = std::collections::HashMap::new();
        let mut v = Vec::new();
        let mut ix = Vec::new();
        for &id in &data.indices[first as usize..(first + count) as usize] {
            ix.push(*remap.entry(id).or_insert_with(|| {
                v.push(data.vertices[(id + level.first_vertex) as usize]);
                v.len() as u32 - 1
            }));
        }
        vertices = vertices
            .checked_sub(v.len())
            .ok_or("Too many drape vertices")?;
        scene.add(
            Arc::new(ScaleMesh {
                vertices: v.into(),
                indices: ix.into(),
            }),
            [0.; 3],
            [1.; 3],
            0xffffffff,
        );
    }
    Ok(scene.view(
        [640, 360],
        [centre.x, centre.y + 1.7 * r, centre.z + 2.1 * r],
        centre.to_array(),
        0.86,
    ))
}

fn run(action: &str, v: &[String], gate: &AtomicU8) -> Result<Product, String> {
    run_checked(action, v, gate, || {
        gate.load(Ordering::Acquire) == CANCELLED
    })
}

fn run_checked(
    action: &str,
    v: &[String],
    gate: &AtomicU8,
    cancelled: impl Fn() -> bool,
) -> Result<Product, String> {
    if cancelled() {
        return Err("Drape cancelled".into());
    }
    if action == "Reopen candidate" {
        let model = lince_world::model::import_file(&crate::place_form::path(&v[5]))
            .map_err(|e| e.to_string())?;
        return Ok(Product {
            report: format!(
                "Opened {} triangles through the desktop model importer.",
                model.triangles
            ),
            picture: preview(model)?,
        });
    }
    let grid_path = &crate::place_form::path(&v[1]);
    if std::fs::metadata(grid_path)
        .map_err(|e| e.to_string())?
        .len()
        > 32 << 20
    {
        return Err("Terrain source exceeds 32 MiB".into());
    }
    let g: Grid =
        serde_json::from_reader(std::fs::File::open(grid_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let mut reader =
        image::ImageReader::open(crate::place_form::path(&v[0])).map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(32 << 20);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| e.to_string())?.to_rgba8();
    let (m, residual) = transform(v)?;
    let (mut file, n) = candidate(&img, &g, m, &cancelled)?;
    file["extras"]["withheld_m"] = json!(&residual);
    let pixels: Vec<[f64; 2]> = serde_json::from_str(&v[6]).map_err(|e| e.to_string())?;
    let held = controls(&v[4])?;
    if !pixels.is_empty() && held.len() != pixels.len() {
        return Err("Supply one photographic point per withheld landmark.".into());
    }
    let photos: Vec<_> = pixels
        .iter()
        .zip(&held)
        .map(|(&[x, y], c)| {
            let east = m[0] * x + m[1] * y + m[2];
            let north = m[3] * x + m[4] * y + m[5];
            if !(0.0..=f64::from(img.width() - 1)).contains(&x)
                || !(0.0..=f64::from(img.height() - 1)).contains(&y)
                || img.get_pixel(x.round() as u32, y.round() as u32)[3] == 0
                || g.sample(east, north).is_none()
            {
                return Err("Choose photographic landmarks on visible, terrain-covered pixels.");
            }
            Ok((east - c.target_m.x).hypot(north - c.target_m.y))
        })
        .collect::<Result<_, _>>()?;
    file["extras"]["photo_withheld_m"] = json!(&photos);
    if cancelled() {
        return Err("Drape cancelled".into());
    }
    let bytes = serde_json::to_vec(&file).map_err(|e| e.to_string())?;
    let picture = preview(lince_world::model::import(&bytes, None).map_err(|e| e.to_string())?)?;
    if cancelled() {
        return Err("Drape cancelled".into());
    }
    if action == "Save candidate" {
        let path = &crate::place_form::path(&v[5]);
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        for block in bytes.chunks(65536) {
            temp.write_all(block).map_err(|e| e.to_string())?;
            if cancelled() {
                return Err("Drape cancelled".into());
            }
        }
        temp.flush()
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        gate.compare_exchange(RUNNING, COMMITTING, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "Drape cancelled")?;
        temp.persist_noclobber(path).map_err(|e| e.to_string())?;
    }
    Ok(Product {
        picture,
        report: format!(
            "{n} registered terrain triangles. Withheld residuals in metres {residual:?}. Photographic residuals {photos:?}. Origin {:?}.",
            g.origin
        ),
    })
}

/// A cancelled worker may return after its replacement has already started.
fn take_current(current: &mut Option<Arc<AtomicU8>>, gate: &Arc<AtomicU8>) -> bool {
    if !current.as_ref().is_some_and(|g| Arc::ptr_eq(g, gate)) {
        return false;
    }
    current.take();
    gate.load(Ordering::Acquire) != CANCELLED
}

fn bind(
    w: &mut World,
    body: NodeIdx,
    fields: Rc<Vec<NodeIdx>>,
    data: crate::place_form::Accepted,
    status: Signal<Arc<str>>,
) {
    let current = Rc::new(RefCell::new(None::<Arc<AtomicU8>>));
    let job = current.clone();
    w.on_cleanup(move |_| {
        if let Some(g) = job.borrow_mut().take() {
            let _ = g.compare_exchange(RUNNING, CANCELLED, Ordering::AcqRel, Ordering::Acquire);
        }
    });
    let picture = w.signal(None::<Arc<ScaleView>>);
    let row = look::wrap_row(w, body);
    for &action in FORM.actions {
        let (current, fields, data) = (current.clone(), fields.clone(), data.clone());
        look::button(w, row, action, move |w| {
            if matches!(action, "Cancel" | "Discard preview") {
                if let Some(gate) = current.borrow().as_ref()
                    && gate
                        .compare_exchange(RUNNING, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                {
                    w.set(status, "Publication already started.".into());
                    return;
                }
                current.borrow_mut().take();
                if action == "Discard preview" {
                    w.set(picture, None);
                }
                w.set(
                    status,
                    if action == "Cancel" {
                        "Drape cancelled".into()
                    } else {
                        "Preview discarded".into()
                    },
                );
                return;
            }
            if current.borrow().is_some() {
                w.set(status, "Cancel the current drape first.".into());
                return;
            }
            let values = fields
                .iter()
                .map(|&n| look::field_text(w, n))
                .collect::<Vec<_>>();
            let gate = Arc::new(AtomicU8::new(RUNNING));
            *current.borrow_mut() = Some(gate.clone());
            let (current, data, worker) = (current.clone(), data.clone(), gate.clone());
            w.set(status, format!("{action}…").into());
            w.job(
                move || {
                    let result = run(action, &values, &worker);
                    (values, result)
                },
                move |w, (values, result)| {
                    if !take_current(&mut current.borrow_mut(), &gate) || w.peek(status).is_none() {
                        return;
                    }
                    match result {
                        Ok(done) => {
                            w.set(picture, Some(done.picture));
                            w.set(status, done.report.clone().into());
                            *data.borrow_mut() = (values, done.report);
                        }
                        Err(e) => w.set(status, e.into()),
                    }
                },
            );
        });
    }
    look::keyed(
        w,
        body,
        move |w| w.get(picture).map(|_| ()).into_iter().collect(),
        move |w, parent, _| {
            let layer = w.scale_layer(parent, [640, 360]);
            w.effect(move |w| {
                if let Some(scene) = w.get(picture) {
                    w.update_scale_view(layer, scene)
                }
            });
            layer
        },
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture(path: &Path) -> Vec<String> {
        let mut v: Vec<String> = FORM.fields.iter().map(|(_, s)| s.to_string()).collect();
        v[0] = concat!(env!("CARGO_MANIFEST_DIR"), "/src/terrain_fixture/ortho.png").into();
        v[1] = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/terrain_fixture/terrain.json"
        )
        .into();
        v[2] = "[0.5,0,0,0,0.5,0]".into();
        v[4] = "[[4,4,2,2,0.05],[30,20,15,10.5,0.05]]".into();
        v[5] = path.to_string_lossy().into_owned();
        v[6] = "[[4.5,4],[30,21]]".into();
        v
    }

    #[test]
    fn photo_checks_on_the_saved_mesh_exclude_holes_and_uncovered_ground() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = fixture(&dir.path().join("drape.gltf"));
        run("Preview drape", &v, &AtomicU8::new(RUNNING)).unwrap();
        assert!(!Path::new(&v[5]).exists());
        run("Save candidate", &v, &AtomicU8::new(RUNNING)).unwrap();
        let bytes = fs::read(&v[5]).unwrap();
        let file: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(file["extras"]["withheld_m"], json!([0., 0.5]));
        let photo: Vec<f64> =
            serde_json::from_value(file["extras"]["photo_withheld_m"].clone()).unwrap();
        assert_eq!(photo, [0.25, 0.]);
        assert!(photo.iter().all(|&r| r <= 0.5));
        assert_eq!(
            lince_world::model::import_file(Path::new(&v[5]))
                .unwrap()
                .triangles,
            1824
        );
        assert!(run("Save candidate", &v, &AtomicU8::new(RUNNING)).is_err());
        assert_eq!(fs::read(&v[5]).unwrap(), bytes);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        // Transparent image block, missing height, outside the DEM and outside the image.
        for xy in [[21, 11], [10, 10], [39, 12], [-1, 2]] {
            v[6] = json!([xy, [30, 21]]).to_string();
            assert!(matches!(run("Preview drape", &v, &AtomicU8::new(RUNNING)),
                Err(e) if e.contains("terrain-covered pixels")));
        }
    }

    #[test]
    fn cancel_during_preview_and_after_a_partial_save_rejects_late_overlays() {
        let dir = tempfile::tempdir().unwrap();
        let v = fixture(&dir.path().join("cancel.gltf"));
        let preview = Arc::new(AtomicU8::new(RUNNING));
        let rows = std::cell::Cell::new(0);
        let result = run_checked("Preview drape", &v, &preview, || {
            rows.set(rows.get() + 1);
            if rows.get() == 5 {
                preview.store(CANCELLED, Ordering::Release);
            }
            preview.load(Ordering::Acquire) == CANCELLED
        });
        assert!(matches!(result, Err(e) if e == "Drape cancelled"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        let save = Arc::new(AtomicU8::new(RUNNING));
        let mut current = Some(save.clone());
        assert!(!take_current(&mut current, &preview));
        assert!(Arc::ptr_eq(current.as_ref().unwrap(), &save));
        let result = run_checked("Save candidate", &v, &save, || {
            if fs::read_dir(dir.path())
                .unwrap()
                .any(|entry| entry.unwrap().metadata().unwrap().len() > 0)
            {
                save.store(CANCELLED, Ordering::Release);
            }
            save.load(Ordering::Acquire) == CANCELLED
        });
        assert!(matches!(result, Err(e) if e == "Drape cancelled"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        assert!(!take_current(&mut current, &save));
        assert!(current.is_none());
    }

    #[test]
    fn holes_and_cancel_then_reopen() {
        let mut image = RgbaImage::from_pixel(3, 2, image::Rgba([100, 20, 10, 255]));
        image.get_pixel_mut(0, 0).0[3] = 0;
        let g = Grid {
            origin: [0.; 2],
            spacing: [1.; 2],
            width: 3,
            height: 2,
            metres: vec![Some(1.); 6],
        };
        let m = [1., 0., 0., 0., 1., 0.];
        assert!(candidate(&image, &g, m, || true).is_err());
        let (doc, n) = candidate(&image, &g, m, || false).unwrap();
        assert_eq!(n, 2);
        assert_eq!(
            lince_world::model::import(&serde_json::to_vec(&doc).unwrap(), None)
                .unwrap()
                .triangles,
            2
        );
    }
}

crate::place_form::declare_form!(
    "terrain_drape",
    "Drape a registered terrain image",
    "Map actual image samples onto supplied terrain and reopen the candidate in the ordinary glTF loader.",
    Some(bind)
);
