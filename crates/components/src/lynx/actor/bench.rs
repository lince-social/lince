use super::*;
use std::{env, fmt::Write as _, fs, hint::black_box, io::Write as _, path::Path, time::Instant};

fn measure(name: &str, rounds: usize, mut draw: impl FnMut(usize), report: &mut String) {
    for i in 0..5 {
        draw(i);
    }
    let mut times: Vec<_> = (0..rounds)
        .map(|i| {
            let t = Instant::now();
            draw(i);
            t.elapsed().as_secs_f64() * 1000.
        })
        .collect();
    times.sort_unstable_by(f64::total_cmp);
    let p50 = times[rounds / 2];
    let p95 = times[(rounds * 95) / 100];
    let mean = times.iter().sum::<f64>() / rounds as f64;
    writeln!(
        report,
        "{name}  {rounds} frames  mean {mean:.3} ms  median {p50:.3} ms  p95 {p95:.3} ms"
    )
    .unwrap();
}

fn save(path: &Path, tag: &str, edge: usize, rgba: &[u8]) {
    let mut file = fs::File::create(path.join(format!("{tag}.ppm"))).unwrap();
    write!(&mut file, "P6\n{edge} {edge}\n255\n").unwrap();
    let mut rgb = Vec::with_capacity(edge * edge * 3);
    for (i, p) in rgba.as_chunks::<4>().0.iter().enumerate() {
        let bg = (118. + (i / edge) as f32 / edge as f32 * 91.) * (1. - p[3] as f32 / 255.);
        for k in 0..3 {
            rgb.push((p[k] as f32 + bg * (0.937 + 0.043 * k as f32)) as u8);
        }
    }
    file.write_all(&rgb).unwrap();
}

#[test]
#[ignore]
fn rendering_cost() {
    let Some(folder) = env::var_os("LYNX_OUTPUT") else {
        return;
    };
    let path = Path::new(&folder);
    fs::create_dir_all(path).unwrap();
    let mut report = String::new();
    let mut solo = Lynx::default();
    let m = solo.model;
    writeln!(report,"{} joints, {} surface samples, {} shared guides, {} body triangles, {} motion detail triangles, {} still detail triangles",m.joints.len(),m.shapes.len(),m.roots.len(),m.triangles.len(),m.preview.1.len(),m.features.len()).unwrap();
    let mut bytes = vec![0; 512 * 512 * 4];
    let dt = Duration::from_secs_f64(1. / m.fps as f64);
    for (tag, action, total) in [
        ("walk", Action::Walk, 96),
        ("portrait", Action::Portrait, 48),
        ("still portrait", Action::Pause, 24),
        ("still body", Action::Portrait, 24),
    ] {
        solo.act(action);
        measure(
            &format!("512 x 512 {tag}"),
            total,
            |_| {
                if solo.paused() {
                    solo.act(Action::Right);
                }
                solo.advance(dt);
                solo.draw(512, &mut bytes);
                black_box(&bytes);
            },
            &mut report,
        );
    }
    for n in [10, 100, 1000] {
        solo.act(Action::Group);
        assert_eq!(solo.viewer.population, n);
        measure(
            &format!("512 x 512 group of {n}"),
            240,
            |_| {
                solo.advance(dt);
                solo.draw(512, &mut bytes);
                black_box(&bytes);
            },
            &mut report,
        );
        save(path, &format!("group-{n}"), 512, &bytes);
    }
    let edge = 1440;
    let mut canvas = vec![0; edge * edge * 4];
    let mut walkers = Vec::with_capacity(1000);
    for n in [100, 1000] {
        measure(
            &format!("{edge} x {edge} group of {n}"),
            120,
            |index| {
                canvas.fill(0);
                crowd::roam(&mut walkers, n, index as f32 / 24., -1.32, edge);
                draw_walkers(&walkers, edge, edge, &mut canvas);
                black_box(&canvas);
            },
            &mut report,
        );
        save(path, &format!("large-{n}"), edge, &canvas);
    }
    fs::write(path.join("timings.txt"), &report).unwrap();
    println!("{report}");
    for name in ["walk", "rest", "leap", "sit", "swat", "reach"] {
        solo.act(Action::Reference);
        for tag in ["body", "face"] {
            solo.draw(512, &mut bytes);
            save(path, &format!("{name}-{tag}"), 512, &bytes);
            solo.act(Action::Portrait);
        }
        solo.act(Action::Pause);
        solo.draw(512, &mut bytes);
        save(path, &format!("{name}-moving"), 512, &bytes);
    }
    solo.seek(109);
    for turn in 0..12 {
        solo.set_orbit((turn as f32 * 30.).to_radians(), 0.075);
        solo.draw(512, &mut bytes);
        save(path, &format!("turn-{turn:02}"), 512, &bytes);
    }
}
