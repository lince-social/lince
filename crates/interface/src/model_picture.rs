//! A 3D model on a flat canvas, seen from above (the old flat canvas drew a model where it stood,
//! looking down on it: the Showoff's sculpture showed as a cyan square with a violet diamond and a
//! yellow centre in release rolling-271-1).
//!
//! - **The picture** is drawn once, on a worker, from the model's file in the asset folder, read by
//!   the World's own importer (`lince_world::model::import`: the same triangles, materials and
//!   axes as the model in 3D): every triangle seen straight down, the nearest on top, in its
//!   material's colour (an unlit material as it is; a lit one lit from above), transparent around
//!   the model. Its box is the model's bounds seen from above, at the placement's scale.
//! - **Shown** as the model's element while its canvas is flat; in a 3D view the World draws the
//!   model and the element shows nothing. Nothing runs per frame.
//! - **The element's size**: a model placed from now on is as large as its picture
//!   ([`footprint`]), as the old one stood on the canvas at its scale.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use lince_content::image::{ImageFit, ImageKey};
use lince_content::reactive::RtExt;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look;
use lince_world::math::{Vec3, oct_decode};
use lince_world::model::ModelAsset;

/// The longest side of a picture, px; the shortest drawn.
pub const PICTURE_MAX: u32 = 1024;
const PICTURE_MIN: u32 = 16;
/// Where a lit material's light comes from (above, a little from the upper left), and how much
/// of its colour shows in the dark.
const LIGHT: [f32; 3] = [-0.3, -0.4, 0.87];
const AMBIENT: f32 = 0.35;

/// The model's box seen from above, x and y in the model's units: lowest and highest corners.
pub(crate) fn bounds(model: &ModelAsset) -> Option<([f32; 2], [f32; 2])> {
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for m in &model.meshes {
        let level = m.data.levels.first()?;
        let (a, b) = (level.indices.0 as usize, level.indices.1 as usize);
        for &i in m.data.indices.get(a..b)? {
            let v = m
                .data
                .vertices
                .get(level.first_vertex as usize + i as usize)?;
            for k in 0..2 {
                lo[k] = lo[k].min(v.pos[k]);
                hi[k] = hi[k].max(v.pos[k]);
            }
        }
    }
    (lo.iter().chain(&hi).all(|v| v.is_finite()) && hi[0] > lo[0] && hi[1] > lo[1])
        .then_some((lo, hi))
}

/// A model's size seen from above, in canvas units at `scale`: what its element is placed at.
/// `None` for bytes that do not import or hold no triangles.
pub fn footprint(bytes: &[u8], scale: f32) -> Option<[f32; 2]> {
    let model = lince_world::model::import(bytes, None).ok()?;
    let (lo, hi) = bounds(&model)?;
    Some([(hi[0] - lo[0]) * scale, (hi[1] - lo[1]) * scale])
}

/// `model` seen from above as a PNG whose longest side is `longest` px (within [`PICTURE_MAX`]).
pub fn draw(model: &ModelAsset, longest: f32) -> Result<Arc<[u8]>, String> {
    let (lo, hi) = bounds(model).ok_or("The model has no triangles to draw.")?;
    let size = [hi[0] - lo[0], hi[1] - lo[1]];
    let fit = longest.clamp(PICTURE_MIN as f32, PICTURE_MAX as f32) / size[0].max(size[1]);
    let px = size.map(|s| ((s * fit).round() as u32).clamp(PICTURE_MIN, PICTURE_MAX));
    let (width, height) = (px[0], px[1]);
    let to_px = [
        width as f32 / (hi[0] - lo[0]),
        height as f32 / (hi[1] - lo[1]),
    ];
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    let mut depth = vec![f32::NEG_INFINITY; width as usize * height as usize];
    let light = Vec3::new(LIGHT[0], LIGHT[1], LIGHT[2]).normalize_or_zero();
    let edge = |a: [f32; 3], b: [f32; 3], x: f32, y: f32| {
        (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
    };
    for m in &model.meshes {
        let material = model.materials.get(m.material);
        let (lit, base) = material.map_or((true, [0.8, 0.8, 0.8]), |mat| {
            (mat.lit, [mat.colour[0], mat.colour[1], mat.colour[2]])
        });
        let Some(level) = m.data.levels.first() else {
            continue;
        };
        let first = level.first_vertex as usize;
        let Some(indices) = m
            .data
            .indices
            .get(level.indices.0 as usize..level.indices.1 as usize)
        else {
            continue;
        };
        for t in indices.chunks_exact(3) {
            let Some(vs) = t
                .iter()
                .map(|&i| m.data.vertices.get(first + i as usize))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let p: Vec<[f32; 3]> = vs
                .iter()
                .map(|v| {
                    [
                        (v.pos[0] - lo[0]) * to_px[0],
                        (v.pos[1] - lo[1]) * to_px[1],
                        v.pos[2],
                    ]
                })
                .collect();
            let (a, b, c) = (p[0], p[1], p[2]);
            let area = edge(a, b, c[0], c[1]);
            if !area.is_finite() || area.abs() < 1e-6 {
                continue;
            }
            let colour = |k: usize| {
                let v = vs[k];
                let tint = [
                    v.colour & 0xFF,
                    (v.colour >> 8) & 0xFF,
                    (v.colour >> 16) & 0xFF,
                ]
                .map(|c| c as f32 / 255.0);
                let shade = if lit {
                    AMBIENT + (1.0 - AMBIENT) * oct_decode(v.normal).dot(light).max(0.0)
                } else {
                    1.0
                };
                [
                    base[0] * tint[0] * shade,
                    base[1] * tint[1] * shade,
                    base[2] * tint[2] * shade,
                ]
            };
            let (ca, cb, cc) = (colour(0), colour(1), colour(2));
            let x0 = a[0].min(b[0]).min(c[0]).floor().clamp(0.0, width as f32) as u32;
            let x1 = a[0].max(b[0]).max(c[0]).ceil().clamp(0.0, width as f32) as u32;
            let y0 = a[1].min(b[1]).min(c[1]).floor().clamp(0.0, height as f32) as u32;
            let y1 = a[1].max(b[1]).max(c[1]).ceil().clamp(0.0, height as f32) as u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let u = edge(b, c, px, py) / area;
                    let v = edge(c, a, px, py) / area;
                    let w = 1.0 - u - v;
                    if u.min(v).min(w) < 0.0 {
                        continue;
                    }
                    let z = a[2] * u + b[2] * v + c[2] * w;
                    let k = y as usize * width as usize + x as usize;
                    let Some(nearest) = depth.get_mut(k) else {
                        continue;
                    };
                    if z > *nearest {
                        *nearest = z;
                        let Some(out) = rgba.get_mut(k * 4..k * 4 + 4) else {
                            continue;
                        };
                        for (o, i) in out.iter_mut().zip(0..3usize) {
                            *o = ((ca[i] * u + cb[i] * v + cc[i] * w).clamp(0.0, 1.0) * 255.0)
                                .round() as u8;
                        }
                        out[3] = 255;
                    }
                }
            }
        }
    }
    let image =
        image::RgbaImage::from_raw(width, height, rgba).ok_or("The picture could not be made.")?;
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(png.into_inner().into())
}

/// The model file of asset `asset` in folder `assets`, as the asset folder keeps it.
fn file(assets: &Path, asset: &str) -> Option<PathBuf> {
    if !lince_scene::spatial::is_asset_id(asset) {
        return None;
    }
    ["glb", "gltf"]
        .into_iter()
        .map(|e| assets.join(asset).join(format!("source.{e}")))
        .find(|p| p.is_file())
}

/// Whether the canvas shows its workspace flat.
fn flat(w: &mut World) -> bool {
    let Some(p) = w.ext::<crate::store::Placing>() else {
        return true;
    };
    let canvas = p.canvas.get();
    !w.get(p.workspace.model().spatial)
        .get(&canvas)
        .copied()
        .unwrap_or(false)
}

/// Declares model `item` (asset `asset`, of folder `assets`, its element `size` units): its
/// picture from above, drawn on a worker at about a px a unit, filling the element while the
/// canvas is flat.
pub fn declare(
    w: &mut World,
    item: ItemId,
    title: &str,
    assets: PathBuf,
    asset: &str,
    size: [f32; 2],
) {
    let longest = size[0].max(size[1]);
    let kept = w.kept_scope(item);
    let picture = w.within(kept, |w| w.signal(None::<ImageKey>));
    if let Some(path) = file(&assets, asset) {
        w.job(
            move || {
                let model = lince_world::model::import_file(&path).map_err(|e| e.to_string())?;
                draw(&model, longest)
            },
            move |w: &mut World, drawn: Result<Arc<[u8]>, String>| {
                if let Ok(bytes) = drawn
                    && w.rt.signal_alive(picture.id)
                {
                    let key = w.image_from_bytes(bytes);
                    w.set(picture, Some(key));
                }
            },
        );
    }
    w.add_item(
        item,
        title,
        Rc::new(move |w: &mut World, _item, root| {
            w.set_layout(
                root,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0)),
            );
            look::keyed(
                w,
                root,
                move |w| {
                    if flat(w) {
                        w.get(picture).into_iter().collect()
                    } else {
                        Vec::new()
                    }
                },
                |w, parent, key: &ImageKey| {
                    w.image(
                        parent,
                        LayoutStyle::default()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fill(1.0)),
                        lince_content::style::Visual::NONE,
                        *key,
                        ImageFit::Contain,
                    )
                },
            );
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Showoff's sculpture from above: the cyan base fills the box, the violet diamond's
    /// corner is at the middle of the base's edge, the yellow top at the centre, transparent past
    /// the diamond's tips at the box's corners.
    #[test]
    fn the_sculpture_seen_from_above() {
        let bytes = include_bytes!("../fixtures/showoff.glb");
        let size = footprint(bytes, 100.0).expect("its footprint");
        assert!(
            (size[0] - 260.0).abs() < 0.5 && (size[1] - 260.0).abs() < 0.5,
            "{size:?}"
        );
        let model = lince_world::model::import(bytes, None).expect("imports");
        let png = draw(&model, 260.0).expect("draws");
        let image = image::load_from_memory(&png).expect("a PNG").to_rgba8();
        assert_eq!(image.dimensions(), (260, 260));
        let at = |x, y| image.get_pixel(x, y).0;
        assert_eq!(
            at(130, 130),
            [255, 218, 124, 255],
            "the yellow top, unlit, in sRGB"
        );
        assert_eq!(at(5, 5), [118, 211, 237, 255], "the cyan base");
        assert_eq!(at(130, 20), [206, 160, 247, 255], "the violet diamond");
    }
}
