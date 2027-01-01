use super::{MAX_INDICES, ScaleInstance, ScaleMesh, Vertex};
use std::sync::{Arc, OnceLock};

const COLS: usize = 16;
const ROWS: usize = 8;
const COUNT: usize = COLS * ROWS;
const NATIVE: usize = 192;
const GRID: usize = 12;
const STRIDE: usize = COLS * GRID + 1;
const FIRST: u32 = u32::MAX - 256;

fn image() -> &'static image::RgbImage {
    static IMAGE: OnceLock<image::RgbImage> = OnceLock::new();
    IMAGE.get_or_init(|| {
        let rgb = image::load_from_memory(include_bytes!(
            "../../../../../map/data/earth/blue-marble.jpg"
        ))
        .expect("Blue Marble")
        .into_rgb8();
        assert_eq!(
            rgb.dimensions(),
            ((COLS * NATIVE) as u32, (ROWS * NATIVE) as u32)
        );
        rgb
    })
}

pub(in crate::workspace::space) fn marble(lat: f64, lon: f64) -> u32 {
    let map = image();
    let x = ((lon / 360. + 0.5).rem_euclid(1.) * f64::from(map.width())) as u32;
    let y = ((0.5 - lat / 180.).clamp(0., 1.) * f64::from(map.height())) as u32;
    let [r, g, b] = map
        .get_pixel(x.min(map.width() - 1), y.min(map.height() - 1))
        .0;
    u32::from_be_bytes([0, r, g, b])
}

pub(super) fn is_page(index: u32) -> bool {
    (FIRST..FIRST + COUNT as u32).contains(&index)
}

fn page(tile: usize, level: usize) -> Arc<[u32]> {
    static CACHE: [OnceLock<Arc<[u32]>>; COUNT * 4] = [const { OnceLock::new() }; COUNT * 4];
    CACHE[tile * 4 + level]
        .get_or_init(|| {
            let size = NATIVE >> level;
            let step = 1 << level;
            let w = COLS * NATIVE;
            let h = ROWS * NATIVE;
            let origin = (tile % COLS * NATIVE + w - step, tile / COLS * NATIVE);
            let map = image().as_raw();
            let mut pixels = Vec::with_capacity((size + 2).pow(2));
            for v in 0..size + 2 {
                for u in 0..size + 2 {
                    let x = (origin.0 + u * step) % w;
                    let y = (origin.1 + v * step).saturating_sub(step).min(h - step);
                    let mut sum = [0u32; 3];
                    for j in y..y + step {
                        let offset = (j * w + x) * 3;
                        for rgb in map[offset..offset + step * 3].chunks_exact(3) {
                            sum[0] += u32::from(rgb[0]);
                            sum[1] += u32::from(rgb[1]);
                            sum[2] += u32::from(rgb[2]);
                        }
                    }
                    let [r, g, b] = sum.map(|a| (a >> (2 * level)) as u8);
                    pixels.push(u32::from_le_bytes([r, g, b, 255]));
                }
            }
            pixels.into()
        })
        .clone()
}

pub(super) fn append(
    instances: &mut Vec<ScaleInstance>,
    mesh: ScaleMesh,
    half: [f64; 2],
    height: u32,
    regional: bool,
) {
    let fixed = &instances[0].mesh;
    if fixed.indices.len() + mesh.indices.len() > MAX_INDICES {
        return;
    }
    let mut tiles: [Vec<u32>; COUNT] = std::array::from_fn(|_| Vec::new());
    let [hx, hy] = half.map(|v| v as f32);
    let outside = |v: &Vertex| {
        let [x, y, z] = v.pos;
        u8::from(z >= 0.)
            | (u8::from(x < z * hx) << 1)
            | (u8::from(x > -z * hx) << 2)
            | (u8::from(y < z * hy) << 3)
            | (u8::from(y > -z * hy) << 4)
    };
    for cell in mesh.indices.chunks_exact(12) {
        if cell[..6]
            .iter()
            .fold(31, |flags, &i| flags & outside(&mesh.vertices[i as usize]))
            != 0
        {
            continue;
        }
        let a = cell[0] as usize;
        let x = a % STRIDE / GRID;
        let y = a / STRIDE / GRID;
        let first = (x + y * STRIDE) * GRID;
        tiles[x + y * COLS].extend(cell.iter().map(|&i| {
            let k = i as usize - first;
            (k % STRIDE + k / STRIDE * (GRID + 1)) as u32
        }));
    }
    let words = |level: usize| ((NATIVE >> level) + 2).pow(2).div_ceil(7);
    let base = (GRID + 1).pow(2) + words(3);
    let visible = tiles.iter().filter(|t| !t.is_empty()).count();
    let mut remaining = if regional { 133000usize } else { 290000usize };
    let Some(free) = remaining.checked_sub(fixed.vertices.len() + base * visible) else {
        return;
    };
    remaining = free;
    let mut upgrades = Vec::new();
    for (k, faces) in tiles.iter().enumerate() {
        if faces.is_empty() {
            continue;
        }
        let first = (k % COLS + k / COLS * STRIDE) * GRID;
        let point = |i: usize| {
            let [x, y, z] = mesh.vertices[first + i].pos;
            [x / (-z).max(1e-7), y / (-z).max(1e-7)]
        };
        let chord = |i, j| {
            let [x, y] = point(i);
            let [a, b] = point(j);
            (x - a).hypot(y - b) * height as f32 / (2. * hy)
        };
        let centre = GRID / 2;
        let px = chord(centre * STRIDE, centre * STRIDE + GRID)
            .max(chord(centre, centre + GRID * STRIDE));
        for level in (0..3).rev() {
            let ratio = px / (NATIVE >> level) as f32;
            if ratio < 0.63 {
                break;
            }
            upgrades.push((ratio, k, level));
        }
    }
    upgrades.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut lod = [3; COUNT];
    for (_, k, level) in upgrades {
        let cost = words(level) - words(level + 1);
        if cost <= remaining && lod[k] == level + 1 {
            remaining -= cost;
            lod[k] = level;
        }
    }
    for (k, faces) in tiles.into_iter().enumerate() {
        if faces.is_empty() {
            continue;
        }
        let first = (k % COLS + k / COLS * STRIDE) * GRID;
        let size = (NATIVE >> lod[k]) as f32;
        let mut vertices = Vec::with_capacity((GRID + 1).pow(2));
        for v in 0..=GRID {
            for u in 0..=GRID {
                let mut vert = mesh.vertices[first + v * STRIDE + u];
                vert.uv = [u, v].map(|s| (1. + s as f32 * size / GRID as f32) / (size + 2.));
                vertices.push(vert);
            }
        }
        instances.push(ScaleInstance {
            texels: page(k, lod[k]),
            mesh: Arc::new(ScaleMesh {
                vertices: vertices.into(),
                indices: faces.into(),
            }),
            index: FIRST + k as u32,
            ..instances[0].clone()
        });
    }
}

#[test]
fn gutters_match_across_greenwich_and_the_antimeridian() {
    for k in [7, 15] {
        for level in 0..4 {
            let a = page(k, level);
            let b = page((k + 1) % COLS, level);
            let size = (NATIVE >> level) + 2;
            for (l, r) in a.chunks_exact(size).zip(b.chunks_exact(size)) {
                assert_eq!(&l[size - 2..], &r[..2]);
            }
        }
    }
}
