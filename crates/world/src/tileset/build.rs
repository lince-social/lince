//! Products made from a layer for one tile: the work a build job does on the pool.
//!
//! - **Height tiles**: a 33 × 33 grid of the layer's height over the tile, two triangles a quad,
//!   ordered by the child quadrant each lies in (so a parent can be drawn with quadrants left
//!   out), normals from the layer, and two 32 × 32 textures: the ground's colour by height and
//!   slope as BC7 and the normal's x and y as BC5.
//! - **Mesh tiles**: the triangles whose centres lie in the tile, simplified as far as the tile's
//!   geometric error allows (leaves are exact), the vertices they share with other tiles kept in
//!   place so neighbouring tiles of one level meet, ordered by the child octant each lies in.

use super::id::TileId;
use super::payload::{PackedVertex, Product, QuantBox, oct8};
use super::source::{Data, HEIGHT_GRID, Layer, MeshSource, height_samples};
use super::texture::{encode_bc5, encode_bc7};
use crate::math::{DVec3, Vec3, linear_to_srgb};

/// Texels along each side of a height tile's textures.
pub const TEXTURE_SIDE: u32 = 32;
/// The smallest triangle count a mesh tile is simplified towards.
const MIN_TRIANGLES: usize = 16;

/// The product of `tile` from `layer` as the layer is now; `None` for a tile the layer does not
/// have.
pub fn build(layer: &Layer, tile: TileId) -> Option<Product> {
    if !layer.tileset.available(tile) {
        return None;
    }
    match &*layer.data {
        Data::Height(_) => Some(height_product(layer, tile)),
        Data::Mesh(m) => mesh_product(layer, m, tile),
    }
}

fn height_product(layer: &Layer, tile: TileId) -> Product {
    let t = &layer.tileset;
    let b = t.bounds_of(tile);
    let n = HEIGHT_GRID;
    let h = height_samples(layer, &b);
    let step = [
        (b.max.x - b.min.x) / (n - 1) as f64,
        (b.max.y - b.min.y) / (n - 1) as f64,
    ];
    let point = |i: usize, j: usize| {
        DVec3::new(
            b.min.x + step[0] * i as f64,
            b.min.y + step[1] * j as f64,
            h[j * n + i],
        )
    };
    let normal = |i: usize, j: usize| {
        let (x, y) = (b.min.x + step[0] * i as f64, b.min.y + step[1] * j as f64);
        let dx = (layer.height(x + step[0], y) - layer.height(x - step[0], y)) / (2.0 * step[0]);
        let dy = (layer.height(x, y + step[1]) - layer.height(x, y - step[1])) / (2.0 * step[1]);
        Vec3::new(-dx as f32, -dy as f32, 1.0).normalize_or_zero()
    };
    let bounds = QuantBox::around((0..n * n).map(|k| point(k % n, k / n)));
    let mut vertices = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            let uv = |k: usize| ((k as f64 / (n - 1) as f64) * 65535.0).round() as u16;
            vertices.push(PackedVertex {
                pos: bounds.quantise(point(i, j)),
                normal: oct8(normal(i, j)),
                uv: [uv(i), uv(j)],
            });
        }
    }
    // Quadrants in child order: x is the low bit, y the high bit.
    let half = (n - 1) / 2;
    let mut indices = Vec::with_capacity((n - 1) * (n - 1) * 6);
    let mut parts = Vec::with_capacity(4);
    for q in 0..4usize {
        let (qx, qy) = (q & 1, q >> 1);
        let start = indices.len();
        for j in qy * half..(qy + 1) * half {
            for i in qx * half..(qx + 1) * half {
                let v00 = (j * n + i) as u32;
                let v10 = v00 + 1;
                let v01 = v00 + n as u32;
                let v11 = v01 + 1;
                indices.extend_from_slice(&[v00, v10, v01, v10, v11, v01]);
            }
        }
        parts.push((indices.len() - start) as u32);
    }
    let textures = height_textures(layer, &b);
    Product {
        layer: layer.id.0,
        tile,
        revision: layer.revision,
        bounds,
        uv_box: [0.0, 0.0, 1.0, 1.0],
        vertices,
        indices,
        parts,
        error: t.geometric_error(tile) as f32,
        textures,
    }
}

/// The ground's colour by height and slope (BC7) and its normal's x and y (BC5) over box `b`.
fn height_textures(layer: &Layer, b: &super::tree::Aabb) -> Vec<super::texture::Texture> {
    let side = TEXTURE_SIDE as usize;
    let (lo, hi) = (layer.tileset.bounds.min.z, layer.tileset.bounds.max.z);
    let span = (hi - lo).max(1e-6);
    let mut rgba = Vec::with_capacity(side * side * 4);
    let mut rg = Vec::with_capacity(side * side * 2);
    let dx = (b.max.x - b.min.x) / side as f64;
    let dy = (b.max.y - b.min.y) / side as f64;
    for j in 0..side {
        for i in 0..side {
            let (x, y) = (
                b.min.x + dx * (i as f64 + 0.5),
                b.min.y + dy * (j as f64 + 0.5),
            );
            let z = layer.height(x, y);
            let gx = (layer.height(x + dx, y) - layer.height(x - dx, y)) / (2.0 * dx);
            let gy = (layer.height(x, y + dy) - layer.height(x, y - dy)) / (2.0 * dy);
            let n = Vec3::new(-gx as f32, -gy as f32, 1.0).normalize_or_zero();
            let t = ((z - lo) / span).clamp(0.0, 1.0) as f32;
            let steep = (1.0 - n.z).clamp(0.0, 1.0) * 3.0;
            let grass = [0.20, 0.36, 0.16];
            let rock = [0.42, 0.38, 0.33];
            let snow = [0.92, 0.93, 0.95];
            let mut c = [0.0f32; 3];
            for (k, v) in c.iter_mut().enumerate() {
                let ground = grass[k] + (snow[k] - grass[k]) * (t * t);
                *v = ground + (rock[k] - ground) * steep.min(1.0);
            }
            for v in c {
                rgba.push((linear_to_srgb(v) * 255.0).round() as u8);
            }
            rgba.push(255);
            let q = |v: f32| ((v * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            rg.push(q(n.x));
            rg.push(q(n.y));
        }
    }
    let mut out = Vec::with_capacity(2);
    if let Some(t) = encode_bc7(&rgba, TEXTURE_SIDE, TEXTURE_SIDE) {
        out.push(t);
    }
    if let Some(t) = encode_bc5(&rg, TEXTURE_SIDE, TEXTURE_SIDE) {
        out.push(t);
    }
    out
}

fn mesh_product(layer: &Layer, m: &MeshSource, tile: TileId) -> Option<Product> {
    let t = &layer.tileset;
    let b = t.bounds_of(tile);
    let closed = t.closed_faces(tile);
    let total = m.triangles();
    let mut inside = Vec::new();
    let mut outside_vertex = vec![false; m.positions.len()];
    for k in 0..total {
        let tri = &m.indices[k * 3..k * 3 + 3];
        if b.holds(m.centroid(k), closed) {
            inside.push(k);
        } else {
            for &v in tri {
                outside_vertex[v as usize] = true;
            }
        }
    }
    if inside.is_empty() {
        return None;
    }
    // Local vertices: the ones the tile's triangles use.
    let mut local = vec![u32::MAX; m.positions.len()];
    let mut source: Vec<u32> = Vec::new();
    let mut indices: Vec<u32> = Vec::with_capacity(inside.len() * 3);
    for &k in &inside {
        for &v in &m.indices[k * 3..k * 3 + 3] {
            if local[v as usize] == u32::MAX {
                local[v as usize] = source.len() as u32;
                source.push(v);
            }
            indices.push(local[v as usize]);
        }
    }
    let mut positions: Vec<Vec3> = source.iter().map(|&v| m.positions[v as usize]).collect();
    let error = t.geometric_error(tile) as f32;
    let mut measured = 0.0f32;
    if error > 0.0 && inside.len() > MIN_TRIANGLES {
        // Vertices shared with triangles of other tiles are locked: the simplifier keeps a vertex
        // in place when another one stands on the same point, so each gets an unused twin.
        let n = positions.len();
        for (i, &v) in source.iter().enumerate() {
            if outside_vertex[v as usize] {
                positions.push(positions[i]);
            }
        }
        let mut targets = Vec::new();
        let mut want = inside.len() / 2;
        while want >= MIN_TRIANGLES {
            targets.push(want);
            want /= 2;
        }
        let levels = crate::simplify::chain(&positions, &indices, &targets, error);
        positions.truncate(n);
        if let Some(coarsest) = levels.into_iter().last() {
            measured = coarsest.error;
            indices = coarsest.indices;
        }
    }
    // Keep only the vertices the (simplified) triangles use, in first-use order.
    let mut remap = vec![u32::MAX; positions.len()];
    let mut kept: Vec<u32> = Vec::new();
    for i in indices.iter_mut() {
        let r = &mut remap[*i as usize];
        if *r == u32::MAX {
            *r = kept.len() as u32;
            kept.push(*i);
        }
        *i = *r;
    }
    // Order the triangles by child octant (x the low bit, then y, then z).
    let c = b.centre();
    let octant = |tri: &[u32]| -> usize {
        let p = tri
            .iter()
            .map(|&i| positions[kept[i as usize] as usize].as_dvec3())
            .fold(DVec3::ZERO, |a, p| a + p)
            * (1.0 / 3.0);
        ((p.x >= c.x) as usize) | (((p.y >= c.y) as usize) << 1) | (((p.z >= c.z) as usize) << 2)
    };
    let leaf = !t.has_children(tile);
    let mut parts = Vec::new();
    if !leaf {
        let mut by_octant: Vec<Vec<u32>> = vec![Vec::new(); 8];
        for tri in indices.chunks_exact(3) {
            by_octant[octant(tri)].extend_from_slice(tri);
        }
        indices = Vec::with_capacity(indices.len());
        for list in by_octant {
            parts.push(list.len() as u32);
            indices.extend(list);
        }
    }
    let world = |i: u32| positions[kept[i as usize] as usize].as_dvec3();
    let bounds = QuantBox::around((0..kept.len() as u32).map(world));
    let (mut u0, mut v0, mut u1, mut v1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &k in &kept {
        let uv = m.uvs[source[k as usize] as usize];
        u0 = u0.min(uv[0]);
        v0 = v0.min(uv[1]);
        u1 = u1.max(uv[0]);
        v1 = v1.max(uv[1]);
    }
    let (du, dv) = ((u1 - u0).max(1e-6), (v1 - v0).max(1e-6));
    let vertices = kept
        .iter()
        .enumerate()
        .map(|(i, &k)| {
            let s = source[k as usize] as usize;
            let uv = m.uvs[s];
            let q = |v: f32, lo: f32, d: f32| {
                (((v - lo) / d) * 65535.0).round().clamp(0.0, 65535.0) as u16
            };
            PackedVertex {
                pos: bounds.quantise(world(i as u32)),
                normal: oct8(m.normals[s]),
                uv: [q(uv[0], u0, du), q(uv[1], v0, dv)],
            }
        })
        .collect();
    Some(Product {
        layer: layer.id.0,
        tile,
        revision: layer.revision,
        bounds,
        uv_box: [u0, v0, du, dv],
        vertices,
        indices,
        parts,
        error: measured,
        textures: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tileset::payload::{decode, encode};
    use crate::tileset::source::{HeightGrid, Sources};

    #[test]
    fn a_height_tile_is_a_grid_in_four_quadrants_with_both_textures() {
        let n = 65;
        let heights = (0..n * n)
            .map(|k| ((k % n) as f32 * 0.2).sin() * 3.0)
            .collect();
        let mut s = Sources::new();
        let id = s
            .publish(
                "ground",
                DVec3::ZERO,
                Data::Height(HeightGrid::new(1.0, [n, n], heights).unwrap()),
            )
            .unwrap();
        let l = s.layer(id).unwrap();
        let p = build(l, l.tileset.root()).unwrap();
        assert_eq!(p.vertices.len(), HEIGHT_GRID * HEIGHT_GRID);
        assert_eq!(p.parts, vec![32 * 32 * 6 / 4; 4]);
        assert_eq!(p.textures.len(), 2);
        assert_eq!(decode(&encode(&p)).unwrap(), p);
        // Every vertex lies within the quantisation tolerance of the layer's height.
        // (the height at a quantised x and y: the slope times the horizontal tolerance too)
        let tol = 0.01;
        for v in &p.vertices {
            let at = p.local_position(v).as_dvec3() + p.bounds.origin;
            assert!((at.z - l.height(at.x, at.y)).abs() <= tol);
        }
        assert!(
            build(
                l,
                TileId::from_coords(l.tileset.subdivision, 5, [0, 0, 0]).unwrap()
            )
            .is_none()
        );
    }
}
