mod ambient;
mod buffer;
mod math;
mod model;
mod optics;
mod render;
mod tiles;

use model::Model;
use render::{Pass, Raster, View};
use std::{
    env,
    f32::consts::TAU,
    fs,
    io::{self, BufWriter, Write},
};
use tiles::{LEVELS, POSES, ROTATIONS, SIGNATURE, STEPS};

fn downsample(bytes: &[u8], size: usize) -> Vec<u8> {
    let step = size * 4;
    let mut out = Vec::with_capacity(size * size);
    for pair in bytes.chunks_exact(step * 2) {
        let (a, b) = pair.split_at(step);
        for (x, y) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
            for k in 0..4 {
                out.push(
                    ((x[k] as u16 + x[k + 4] as u16 + y[k] as u16 + y[k + 4] as u16 + 2) / 4) as u8,
                )
            }
        }
    }
    out
}

fn save(out: &mut impl Write, bytes: &[u8], size: usize) -> io::Result<()> {
    let mut left = size;
    let mut right = 0;
    let mut bottom = 0;
    let mut top = size;
    for (index, p) in bytes.as_chunks::<4>().0.iter().enumerate() {
        if p[3] > 0 {
            let x = index % size;
            let y = index / size;
            left = left.min(x);
            right = right.max(x + 1);
            top = top.min(y);
            bottom = bottom.max(y + 1);
        }
    }
    assert!(left < right && top < bottom);
    out.write_all(&[
        left as u8,
        top as u8,
        (right - left) as u8,
        (bottom - top) as u8,
    ])?;
    for row in bytes.chunks_exact(size * 4).take(bottom).skip(top) {
        out.write_all(&row[left * 4..right * 4])?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let filename = env::args_os()
        .nth(1)
        .expect("Pass an atlas output filename");
    let file = fs::File::create(&filename)?;
    let mut out = BufWriter::new(file);
    let model = Model::get();
    let mut raster = Raster::default();
    assert_eq!(model.fps, 24);
    assert_eq!(model.starts[9] + 56, tiles::STRIDE_START);
    assert!(tiles::STRIDE_METERS > 0.);
    assert!(model.starts[5] <= 249 && 249 < model.starts[6]);
    let [a, b] = model.joint(tiles::STRIDE_START, "forepaw_L").unwrap();
    assert!(a.into_iter().chain(b).all(f32::is_finite));
    assert_ne!(a, b);
    out.write_all(SIGNATURE)?;
    out.write_all(&[
        ROTATIONS as u8,
        POSES as u8,
        LEVELS.len() as u8,
        LEVELS[0] as u8,
    ])?;
    for offset in 0..POSES {
        let frame = match offset {
            STEPS => 0,
            t if t == STEPS + 1 => 249,
            t => tiles::STRIDE_START + (t * tiles::STRIDE_LENGTH + STEPS / 2) / STEPS,
        };
        for orientation in 0..ROTATIONS {
            let yaw = TAU * orientation as f32 / ROTATIONS as f32;
            let view = View {
                yaw,
                pitch: 0.158,
                pass: Pass::Atlas,
                ..View::default()
            };
            let edge = LEVELS[0];
            let mut bytes = vec![0; 4 * edge * edge];
            raster.draw(model, frame, view, edge, &mut bytes);
            for size in LEVELS {
                save(&mut out, &bytes, size)?;
                if size > LEVELS[LEVELS.len() - 1] {
                    bytes = downsample(&bytes, size);
                }
            }
        }
    }
    out.flush()?;
    println!(
        "{} bytes for {} orientations, {} poses and {} resolutions",
        fs::metadata(filename)?.len(),
        ROTATIONS,
        POSES,
        LEVELS.len()
    );
    Ok(())
}
