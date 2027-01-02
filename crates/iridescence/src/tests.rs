use super::*;
use crate::render::Scene;
#[test]
fn matches_reference_and_preserves_opaque_edges() {
    let mut r = Recipe::seeded(42);
    r.colors = vec![0xff3456, 0x5599aa, 0x440088, 0xffeebb];
    let map = PixelMap::Square(64);
    for all in 0..2 {
        if all == 1 {
            for (i, s) in r.settings.iter_mut().enumerate() {
                s.value = ((i * 11 % 201) as i16 - 100) as i8
            }
        }
        let f = r.frame();
        let pixels = render(&f, &map);
        let scene = Scene::prepare(&f);
        let cpu = super::render::cpu(&scene, &map);
        eprintln!("Renderer {}", backend());
        for (kind, i, expected) in [
            (0, 2, [13, 9, 27]),
            (0, 1422, [58, 50, 69]),
            (0, 1555, [127, 113, 129]),
            (0, 1951, [222, 211, 189]),
            (0, 1777, [231, 213, 195]),
            (0, 3898, [40, 13, 16]),
            (1, 2, [14, 15, 15]),
            (1, 1422, [13, 15, 15]),
            (1, 1555, [16, 17, 17]),
            (1, 1951, [35, 36, 35]),
            (1, 1777, [80, 86, 87]),
            (1, 3898, [85, 97, 88]),
        ] {
            if kind != all {
                continue;
            }
            for output in [&cpu, &pixels] {
                let actual = &output[i * 4..i * 4 + 3];
                assert!(
                    actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) < 6),
                    "{kind}, {i}, {actual:?}, {expected:?}"
                );
            }
        }
        assert!(pixels.chunks_exact(4).all(|c| c[3] == 255));
        let err = pixels
            .iter()
            .zip(cpu.iter())
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum::<u64>();
        assert!(err < 2 * pixels.len() as u64, "{err}");
    }
}
#[test]
fn queue_ranges_and_locks() {
    let mut r = Recipe::seeded(44);
    let s = &mut r.settings[0];
    s.range(20, 24);
    s.set(22);
    assert_eq!(s.sweep().collect::<Vec<_>>(), [22, 21, 23, 20, 24]);
    s.range(-100, 100);
    s.set(-100);
    r.settings[1].set(100);
    r.max_move = 200;
    r.draw_ms = 500000;
    let mut m = Motion::new(r.seed);
    m.targets[0] = Some(100);
    m.targets[1] = Some(-100);
    m.advance(&mut r, 50500);
    assert_eq!(m.sample(&r).weights[1], 49.5);
    r.settings[1].locked = true;
    m.advance(&mut r, 150000);
    assert_eq!(r.settings[1].value, 50);
    assert_eq!(r.settings[0].value, 100);
    assert_eq!(m.active(), 0);
    for v in &mut r.settings {
        v.locked = true
    }
    r.draw_ms = 1;
    m.advance(&mut r, 1000);
    assert_eq!(m.active(), 0);
    let saved = serde_json::to_value(&r).unwrap();
    assert_eq!(Recipe::read(&saved), Some(r));
}

#[test]
fn sparse_samples_match_square_and_probe() {
    let mut r = Recipe::seeded(316);
    r.colors = vec![
        0x413086, 0x28e778, 0xff441b, 0x90ee98, 0x66eebb, 0x003ddd, 0xabcdef, 0x123456,
    ];
    r.drift = 0.9375;
    for (i, s) in r.settings.iter_mut().enumerate() {
        s.value = (i as i16 * 47 % 201 - 100) as i8
    }
    let n = 96;
    let all = render(&r.frame(), &PixelMap::Square(n));
    let positions = [0, n - 1, n * n - n, n * n - 1, 3050, 3602, 8723];
    let coords = positions.map(|i| [(i % n) as f32, (i / n) as f32].map(|x| (x + 0.5) / n as f32));
    let surface = render(
        &r.frame(),
        &PixelMap::Surface(coords.map(PixelMap::point).into()),
    );
    let pair = PixelMap::Pair(n, coords.map(PixelMap::point).into());
    let both = render(&r.frame(), &pair);
    assert_eq!(&both[..all.len()], all.as_ref());
    assert_eq!(&both[all.len()..], surface.as_ref());
    let cpu = super::render::cpu(&Scene::prepare(&r.frame()), &pair);
    for (j, i) in positions.into_iter().enumerate() {
        for k in 0..4 {
            assert!(cpu[all.len() + 4 * j + k].abs_diff(surface[4 * j + k]) < 10)
        }
        let p = probe(&r.frame(), coords[j]);
        assert!((p.shares.iter().sum::<f32>() - 1.).abs() < 0.01);
        for k in 0..4 {
            assert!(p.rgb[k].abs_diff(all[i * 4 + k]) < 6);
            assert!(surface[j * 4 + k].abs_diff(all[i * 4 + k]) < 10);
        }
    }
}
#[test]
fn shared_playback_caps_the_rate_and_retains_slower_settings() {
    let mut fast = Recipe::seeded(25);
    fast.tick_ms = 10;
    fast.draw_ms = 24;
    let capped = fast.clone().applied();
    assert_eq!((capped.tick_ms, capped.draw_ms), (1000, 3000));
    assert_eq!(fast.frame(), capped.frame());
    let mut slow = fast;
    slow.tick_ms = 2048;
    slow.draw_ms = 16000;
    assert_eq!(slow.clone().applied(), slow);
    let (edge, first) = first_preview(&slow.frame());
    let accurate = render(&slow.frame(), &PixelMap::Square(edge));
    assert_eq!(first.len(), accurate.len());
    for (a, b) in first.iter().zip(accurate.iter()).step_by(1507) {
        assert!(a.abs_diff(*b) < 8);
    }
}
#[test]
fn opposite_moves_cross_the_full_interval_after_retiming() {
    let mut r = Recipe::seeded(45);
    r.settings[0].set(-100);
    r.settings[1].set(100);
    r.max_move = 200;
    r.tick_ms = 100;
    r.draw_ms = 30000;
    let mut m = Motion::new(r.seed);
    m.targets[0] = Some(100);
    m.targets[1] = Some(-100);
    m.advance(&mut r, 10000);
    assert_eq!((r.settings[0].value, r.settings[1].value), (0, 0));
    r.tick_ms = 20;
    m.advance(&mut r, 1980);
    assert_eq!((r.settings[0].value, r.settings[1].value), (99, -99));
    m.advance(&mut r, 20);
    assert_eq!((r.settings[0].value, r.settings[1].value), (100, -100));
    assert_eq!(m.active(), 0);
}
#[test]
fn ranges_roundtrip_and_lock() {
    for (lo, hi) in [(-100, 100), (-6, -2), (33, 40), (99, 99)] {
        let mut r = Recipe::seeded(0);
        r.settings[5].range(lo, hi);
        r.settings[5].locked = true;
        let v = r.settings[5];
        let values = v.sweep().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(values, (lo..=hi).collect());
        r.randomize();
        assert_eq!(v, r.settings[5]);
        assert!(r.valid());
        r.version += 1;
        assert!(!r.valid());
    }
}
#[test]
#[cfg(not(debug_assertions))]
fn playback_cost() {
    let mut r = Recipe::seeded(42);
    r.tick_ms = 10;
    r.max_move = 200;
    r.draw_ms = 3000;
    let mut m = Motion::new(r.seed);
    for (i, t) in m.targets.iter_mut().take(12).enumerate() {
        *t = Some(if i % 2 == 0 { 100 } else { -100 })
    }
    let map = PixelMap::Square(256);
    let f = r.frame();
    let _ = render(&f, &map);
    let _ = super::render::cpu(&Scene::prepare(&f), &map);
    let mut frames = Vec::new();
    for _ in 0..6 {
        m.advance(&mut r, 500);
        frames.push(m.sample(&r))
    }
    let measure = |gpu: bool| {
        let start = std::time::Instant::now();
        for frame in &frames {
            let result = if gpu {
                render(frame, &map)
            } else {
                super::render::cpu(&Scene::prepare(frame), &map)
            };
            assert_eq!(result.len(), 4 * map.count());
            std::hint::black_box(result);
        }
        start.elapsed()
    };
    let gpu = measure(true);
    let cpu = measure(false);
    eprintln!(
        "{} {gpu:?}, CPU {cpu:?} for {} shaded pixels across {} queue keyframes, 300 logical ticks",
        backend(),
        frames.len() * map.count(),
        frames.len()
    );
    let points = (0..32768)
        .map(|i| PixelMap::point([(i % 256) as f32 / 256., (i / 256) as f32 / 128.]))
        .collect::<std::sync::Arc<[_]>>();
    let coat = PixelMap::Surface(points.clone());
    let pair = PixelMap::Pair(256, points);
    let measure_pair = |split| {
        let start = std::time::Instant::now();
        for frame in &frames {
            if split {
                std::hint::black_box(render(frame, &map));
                std::hint::black_box(render(frame, &coat));
            } else {
                let joined = render(frame, &pair);
                std::hint::black_box(std::sync::Arc::<[u8]>::from(&joined[..4 * map.count()]));
            }
        }
        start.elapsed()
    };
    let _ = measure_pair(false);
    let (mut split, mut joined) = (Vec::new(), Vec::new());
    for _ in 0..5 {
        split.push(measure_pair(true));
        joined.push(measure_pair(false))
    }
    split.sort();
    joined.sort();
    eprintln!(
        "Six pairs, separate {:?}, together {:?}",
        split[2], joined[2]
    );
}
