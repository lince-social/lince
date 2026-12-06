//! Products per changed brick (FLD.T02): a render mesh and a collision product, extracted by
//! Surface Nets with a one-sample halo.
//!
//! A brick owns the cells and the edges that start at its samples. A cell's vertex is a function
//! of the cell's global coordinates and its eight corner samples alone, so two bricks that both
//! use a cell on their border give it the same bits: borders have no cracks. An edge whose ends
//! differ in sign gives one quad of the four cells around it, wound so that its front faces the
//! outside (DECISIONS.md W-04: `(b − a) × (c − a)` points out).
//!
//! Collider swaps are queued per brick and taken at a physics step boundary
//! ([`Products::take_swaps`]).

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Brick, BrickKey, DistanceField, KeyMap, SIDE};
use crate::bvh::TriBvh;
use crate::gpu::Vertex;
use crate::math::Vec3;
use crate::mesh::{MeshData, vertex};

/// The clay colour of extracted meshes (linear RGBA).
pub const COLOUR: [f32; 4] = [0.62, 0.42, 0.30, 1.0];

/// Samples along a brick's side with its halo: one before and one after.
const H: usize = SIDE + 2;

/// What one brick gives.
#[derive(Clone, Debug)]
pub struct BrickProduct {
    /// The render mesh, in the field's coordinates (metres).
    pub mesh: MeshData,
    /// The global cell of each vertex: the same cell is the same vertex in every brick.
    pub cells: Vec<[i32; 3]>,
    /// The collision product.
    pub collider: Arc<TriBvh>,
    /// Which extraction made it.
    pub generation: u64,
}

impl BrickProduct {
    /// Its triangles' positions.
    pub fn triangles(&self) -> impl Iterator<Item = [Vec3; 3]> + '_ {
        let p = |i: u32| Vec3::from_array(self.mesh.vertices[i as usize].pos);
        self.mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(move |t| [p(t[0]), p(t[1]), p(t[2])])
    }
}

/// A collider change for the physics thread: the brick's new collision product, or `None` when
/// the brick has none any more.
#[derive(Clone, Debug)]
pub struct Swap {
    pub key: BrickKey,
    pub collider: Option<Arc<TriBvh>>,
}

/// What one update extracted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extraction {
    /// Every brick extracted again, sorted.
    pub extracted: Vec<BrickKey>,
    /// Bricks whose products went.
    pub removed: Vec<BrickKey>,
    pub elapsed: Duration,
}

/// A field's products, per brick.
#[derive(Clone, Debug, Default)]
pub struct Products {
    bricks: KeyMap<BrickProduct>,
    generation: u64,
    swaps: Vec<Swap>,
}

impl Products {
    pub fn new() -> Products {
        Products::default()
    }

    /// Products made of bricks given (a simplified copy of another field's products, stage 033):
    /// no collider swap is queued.
    pub fn from_bricks(bricks: KeyMap<BrickProduct>) -> Products {
        let generation = bricks.values().map(|b| b.generation).max().unwrap_or(0);
        Products {
            bricks,
            generation,
            swaps: Vec::new(),
        }
    }

    /// The products held, by brick.
    pub fn bricks(&self) -> &KeyMap<BrickProduct> {
        &self.bricks
    }

    pub fn get(&self, key: BrickKey) -> Option<&BrickProduct> {
        self.bricks.get(&key)
    }

    /// Extracts again every brick the field marked, and queues their collider swaps.
    pub fn update(&mut self, field: &mut DistanceField) -> Extraction {
        let started = Instant::now();
        let keys = field.take_dirty();
        let mut removed = Vec::new();
        for &key in &keys {
            match extract(field, key) {
                Some((mesh, cells, tris)) => {
                    self.generation += 1;
                    let collider = Arc::new(TriBvh::build(tris));
                    self.swaps.push(Swap {
                        key,
                        collider: Some(collider.clone()),
                    });
                    self.bricks.insert(
                        key,
                        BrickProduct {
                            mesh,
                            cells,
                            collider,
                            generation: self.generation,
                        },
                    );
                }
                None => {
                    if self.bricks.remove(&key).is_some() {
                        removed.push(key);
                        self.swaps.push(Swap {
                            key,
                            collider: None,
                        });
                    }
                }
            }
        }
        Extraction {
            extracted: keys,
            removed,
            elapsed: started.elapsed(),
        }
    }

    /// Every product extracted afresh from `field` (a reopened field): the field's marks are
    /// dropped, the products of bricks no longer held go.
    pub fn rebuild(&mut self, field: &mut DistanceField) -> Extraction {
        let started = Instant::now();
        let _ = field.take_dirty();
        let mut keys: Vec<BrickKey> = field.bricks().keys().copied().collect();
        keys.sort_unstable();
        let mut removed: Vec<BrickKey> = self
            .bricks
            .keys()
            .filter(|k| field.brick(**k).is_none())
            .copied()
            .collect();
        removed.sort_unstable();
        self.bricks.clear();
        self.swaps.clear();
        for &key in &keys {
            if let Some((mesh, cells, tris)) = extract(field, key) {
                self.generation += 1;
                let collider = Arc::new(TriBvh::build(tris));
                self.swaps.push(Swap {
                    key,
                    collider: Some(collider.clone()),
                });
                self.bricks.insert(
                    key,
                    BrickProduct {
                        mesh,
                        cells,
                        collider,
                        generation: self.generation,
                    },
                );
            }
        }
        Extraction {
            extracted: keys,
            removed,
            elapsed: started.elapsed(),
        }
    }

    /// The collider swaps queued since the last call, for a physics step boundary (stage 032's
    /// path): applied all at once between two steps, never during one.
    pub fn take_swaps(&mut self) -> Vec<Swap> {
        std::mem::take(&mut self.swaps)
    }

    /// Triangles over every brick.
    pub fn triangle_count(&self) -> usize {
        self.bricks.values().map(|b| b.mesh.indices.len() / 3).sum()
    }

    /// The surface's area, square metres.
    pub fn area(&self) -> f64 {
        self.bricks
            .values()
            .flat_map(|b| b.triangles())
            .map(|t| f64::from((t[1] - t[0]).cross(t[2] - t[0]).length()) * 0.5)
            .sum()
    }

    /// The border check (B50): every edge of the surface, its ends named by their global cells,
    /// is shared by an even number of triangles (a crack would leave an edge alone), and every
    /// cell has the same position in every brick that uses it. The number of faults (0: no
    /// crack).
    pub fn border_faults(&self) -> usize {
        use std::collections::HashMap;
        let mut at: HashMap<[i32; 3], [u32; 3]> = HashMap::new();
        let mut edges: HashMap<([i32; 3], [i32; 3]), u32> = HashMap::new();
        let mut faults = 0;
        for b in self.bricks.values() {
            for (v, cell) in b.mesh.vertices.iter().zip(&b.cells) {
                let bits = v.pos.map(f32::to_bits);
                if *at.entry(*cell).or_insert(bits) != bits {
                    faults += 1;
                }
            }
            for t in b.mesh.indices.as_chunks::<3>().0 {
                for (x, y) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    let (a, c) = (b.cells[x as usize], b.cells[y as usize]);
                    *edges
                        .entry(if a < c { (a, c) } else { (c, a) })
                        .or_insert(0) += 1;
                }
            }
        }
        faults + edges.values().filter(|n| **n % 2 == 1).count()
    }
}

/// One brick's extraction: its mesh, each vertex's global cell, its triangles.
type Extracted = (MeshData, Vec<[i32; 3]>, Vec<[Vec3; 3]>);

/// A cell's vertex and normal from its corners (bit 0: +x, bit 1: +y, bit 2: +z), in the
/// field's coordinates: the mean of the crossings on its edges, and the corners' gradient.
fn cell_vertex(c: &[f32; 8], cell: [i32; 3], h: f32) -> (Vec3, Vec3) {
    let corner = |i: usize| Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32);
    let mut sum = Vec3::ZERO;
    let mut n = 0u32;
    for (a, &va) in c.iter().enumerate() {
        for bit in [1usize, 2, 4] {
            if a & bit != 0 {
                continue;
            }
            let b = a | bit;
            let vb = c[b];
            if (va < 0.0) != (vb < 0.0) {
                let t = va / (va - vb);
                sum += corner(a).lerp(corner(b), t);
                n += 1;
            }
        }
    }
    let m = if n > 0 {
        sum * (1.0 / n as f32)
    } else {
        Vec3::splat(0.5)
    };
    let pos = Vec3::new(
        (cell[0] as f32 + m.x) * h,
        (cell[1] as f32 + m.y) * h,
        (cell[2] as f32 + m.z) * h,
    );
    let g = Vec3::new(
        (c[1] - c[0]) + (c[3] - c[2]) + (c[5] - c[4]) + (c[7] - c[6]),
        (c[2] - c[0]) + (c[3] - c[1]) + (c[6] - c[4]) + (c[7] - c[5]),
        (c[4] - c[0]) + (c[5] - c[1]) + (c[6] - c[2]) + (c[7] - c[3]),
    );
    (pos, g.normalize_or_zero())
}

/// Brick `key`'s products: its mesh, each vertex's cell and its triangles; `None` when it has no
/// surface (only a brick of the band can have one: a sample beyond the band is farther than one
/// sample from any change of sign).
fn extract(field: &DistanceField, key: BrickKey) -> Option<Extracted> {
    if !matches!(field.brick(key), Some(Brick::Band(_))) {
        return None;
    }
    let o = key.origin();
    // The samples −1 ..= 8 on each axis, from the brick and its 26 neighbours.
    let mut halo = [0f32; H * H * H];
    let at = |i: usize, j: usize, k: usize| i + H * (j + H * k);
    for k in 0..H {
        for j in 0..H {
            for i in 0..H {
                let s = [
                    o[0] + i as i32 - 1,
                    o[1] + j as i32 - 1,
                    o[2] + k as i32 - 1,
                ];
                halo[at(i, j, k)] = field.metres(field.value(s));
            }
        }
    }
    let h = field.sample();
    // Cells −1 ..= 7 on each axis: index c + 1.
    const C: usize = SIDE + 1;
    let mut vertex_of = [u32::MAX; C * C * C];
    let mut vertices: Vec<Vertex> = Vec::new();
    let mut cells: Vec<[i32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut vert = |ci: [usize; 3], vertices: &mut Vec<Vertex>, cells: &mut Vec<[i32; 3]>| -> u32 {
        let slot = ci[0] + C * (ci[1] + C * ci[2]);
        if vertex_of[slot] == u32::MAX {
            let mut c = [0f32; 8];
            for (n, v) in c.iter_mut().enumerate() {
                *v = halo[at(
                    ci[0] + (n & 1),
                    ci[1] + ((n >> 1) & 1),
                    ci[2] + ((n >> 2) & 1),
                )];
            }
            let cell = [
                o[0] + ci[0] as i32 - 1,
                o[1] + ci[1] as i32 - 1,
                o[2] + ci[2] as i32 - 1,
            ];
            let (pos, normal) = cell_vertex(&c, cell, h);
            vertex_of[slot] = vertices.len() as u32;
            vertices.push(vertex(pos, normal, [0.0, 0.0], COLOUR));
            cells.push(cell);
        }
        vertex_of[slot]
    };
    for k in 0..SIDE {
        for j in 0..SIDE {
            for i in 0..SIDE {
                // Sample (i, j, k) of the brick is halo (i + 1, j + 1, k + 1); its cell index is
                // also i + 1 (cell c starts at sample c).
                let p = [i + 1, j + 1, k + 1];
                let v0 = halo[at(p[0], p[1], p[2])];
                for axis in 0..3 {
                    let mut q = p;
                    q[axis] += 1;
                    let v1 = halo[at(q[0], q[1], q[2])];
                    if (v0 < 0.0) == (v1 < 0.0) {
                        continue;
                    }
                    let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
                    let mut c00 = p;
                    c00[b] -= 1;
                    c00[c] -= 1;
                    let mut c10 = p;
                    c10[c] -= 1;
                    let c11 = p;
                    let mut c01 = p;
                    c01[b] -= 1;
                    let quad = [
                        vert(c00, &mut vertices, &mut cells),
                        vert(c10, &mut vertices, &mut cells),
                        vert(c11, &mut vertices, &mut cells),
                        vert(c01, &mut vertices, &mut cells),
                    ];
                    // In this order the quad faces +axis: right when the inside is behind it.
                    if v0 < 0.0 {
                        indices.extend_from_slice(&[quad[0], quad[1], quad[2]]);
                        indices.extend_from_slice(&[quad[0], quad[2], quad[3]]);
                    } else {
                        indices.extend_from_slice(&[quad[0], quad[2], quad[1]]);
                        indices.extend_from_slice(&[quad[0], quad[3], quad[2]]);
                    }
                }
            }
        }
    }
    if indices.is_empty() {
        return None;
    }
    let tris = indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let p = |i: u32| Vec3::from_array(vertices[i as usize].pos);
            [p(t[0]), p(t[1]), p(t[2])]
        })
        .collect();
    Some((MeshData::single(vertices, indices), cells, tris))
}
