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
    extent_report(m, &mut report);
    glint_proof(path, &mut report);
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
    for i in 0..29 {
        solo.seek(507 + i);
        solo.set_orbit(-1.57, 0.068);
        solo.draw(512, &mut bytes);
        save(path, &format!("flank-{i:02}"), 512, &bytes);
    }
    solo.seek(109);
    for turn in 0..12 {
        solo.set_orbit((turn as f32 * 30.).to_radians(), 0.075);
        solo.draw(512, &mut bytes);
        save(path, &format!("turn-{turn:02}"), 512, &bytes);
    }
}

fn extent_report(model: &Model, out: &mut String) {
    let mut skin = Vec::new();
    let mut worst = (0.0f32, 0usize, 0., 0.);
    let mut outside = 0;
    let mut total = 0;
    let mut points = Vec::new();
    for frame in 0..model.starts[10] {
        points.clear();
        model.surface(frame, &mut skin);
        points.extend(
            skin.iter()
                .zip(&model.base)
                .map(|(v, k)| v.point + v.normal * k.depth),
        );
        let joints = model.transforms(frame);
        for hair in &model.strands {
            if hair[2] == 1 {
                let offset = hair.len() - 6;
                let p = math::V::packed(&hair[offset..], 1. / 32767.);
                points.push(joints[hair[0] as usize].apply(p));
            }
        }
        for heading in 0..24 {
            let azimuth = 15.0 * heading as f32;
            for pitch in [-0.214, 0.078, 0.392] {
                let view = optics::Camera::new(
                    model,
                    frame,
                    azimuth.to_radians(),
                    pitch,
                    0.,
                    512,
                    Framing::Animal,
                );
                let mut max = 0.0f32;
                for p in &points {
                    let q = view.project(*p);
                    max = max.max((q.0 - view.center).abs().max((q.1 - view.center).abs()) / 256.);
                }
                if max > worst.0 {
                    worst = (max, frame + 1, azimuth, pitch)
                }
                if max >= 1. {
                    outside += 1;
                }
                total += 1;
            }
        }
    }
    writeln!(out,"{} of {} full-body projections outside frame, largest extent {:.4} at frame {} yaw {} pitch {:.2}",outside,total,worst.0,worst.1,worst.2,worst.3).unwrap();
}
fn glint_proof(path: &Path, out: &mut String) {
    let mut lynx = Lynx::default();
    let mut color = vec![0; 4 * 512 * 512];
    let mut silver = color.clone();
    for series in ["turn", "key", "walk"] {
        let mut record = Vec::new();
        let mut previous = Vec::new();
        let mut last = Vec::new();
        let mut changes = Vec::new();
        for i in 0..7 {
            let step = i as f32 - 3.;
            let yaw = -73. + if series == "turn" { step * 9. } else { 0. };
            let light = -64. + if series == "key" { step * 26. } else { 0. };
            lynx.seek(if series == "walk" { 511 + i } else { 109 });
            lynx.set_orbit(yaw.to_radians(), 0.105);
            lynx.set_key_light(light.to_radians());
            lynx.set_reflection(0.);
            lynx.draw(512, &mut silver);
            lynx.set_reflection(1.);
            lynx.draw(512, &mut color);
            let mut count = 0;
            let mut covered = 0;
            let mut changed = 0;
            last.clear();
            for (index, (a, b)) in color
                .as_chunks::<4>()
                .0
                .iter()
                .zip(silver.as_chunks::<4>().0)
                .enumerate()
            {
                assert_eq!(a[3], b[3]);
                let chroma = |q: &[u8; 4]| 0.77 * q[2] as f32 + 0.23 * q[0] as f32 - q[1] as f32;
                let visible = a[3] > 235;
                let sheen = visible
                    && chroma(a) - chroma(b) > 6.
                    && a[2] as i16 - a[1] as i16 > 9
                    && a[0] as i16 - a[1] as i16 > 3;
                covered += usize::from(visible);
                count += usize::from(sheen);
                if !previous.is_empty() && previous[index] != sheen {
                    changed += 1;
                }
                last.push(sheen);
            }
            std::mem::swap(&mut previous, &mut last);
            if i != 0 {
                changes.push(changed);
            }
            record.push(format!("{:.2}", 100. * count as f64 / covered as f64));
            save(path, &format!("shine-{series}-{i}"), 512, &color);
            if series == "turn" && i == 3 {
                save(path, "silver", 512, &silver);
                let again = color.clone();
                lynx.draw(512, &mut color);
                assert_eq!(again, color);
            }
        }
        writeln!(
            out,
            "{series} visible violet % {} / changed pixels {changes:?}",
            record.join(" ")
        )
        .unwrap();
    }
}
