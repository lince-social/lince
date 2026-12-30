use lince_components::lynx::Palette;

pub(super) struct Window {
    palette: Palette,
    sky: Vec<[u8; 3]>,
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    std::array::from_fn(|i| (a[i] as f32 * (1. - t) + b[i] as f32 * t).round() as u8)
}

fn outdoors(p: Palette, x: f32, y: f32) -> [u8; 3] {
    let dusk = mix(p.dark, p.accent, 0.33);
    let horizon = mix(dusk, p.light, 0.56);
    let mut sky = mix(dusk, horizon, (y * 1.45).min(1.));
    let d = (x - 0.78).hypot(y - 0.22);
    if d < 0.069 {
        sky = p.light;
    } else if d < 0.26 {
        sky = mix(sky, horizon, (0.26 - d) * 1.8);
    }
    for (i, (x0, base, h)) in [(0.17, 0.31, 0.63), (0.88, 0.4, 0.49), (0.68, 0.54, 0.62)]
        .into_iter()
        .enumerate()
    {
        let side = (x - x0).abs();
        let slope = side * h;
        let crest = base + slope;
        if y >= crest {
            sky = mix(
                dusk,
                horizon,
                if y < crest + 0.027 + 0.04 * (side * 39.).sin().abs() && i != 2 {
                    0.9
                } else if x < x0 {
                    0.47
                } else {
                    0.29
                },
            );
        }
    }
    for (n, floor) in [(19., 0.73), (12., 0.82)] {
        let tree = (x * n).floor();
        let tip = floor - 0.06 - 0.16 * (tree * 13.72).sin().abs();
        let dx = ((x * n).fract() - 0.5).abs();
        if y >= floor || (y > tip && dx < (y - tip) * 2.4 + 0.09 * ((y - tip) * 20.).fract()) {
            sky = mix(p.dark, dusk, if n > 15. { 0.86 } else { 0.36 });
        }
    }
    if y > 0.825 {
        return mix(
            p.dark,
            horizon,
            if y < 0.84 {
                0.86
            } else if y < 0.956 {
                0.53
            } else {
                0.15
            },
        );
    }
    if (x - 0.49).abs() < 0.011
        || (y - 0.367).abs() < 0.01
        || !(0.016..0.984).contains(&x)
        || y < 0.016
    {
        return mix(p.dark, dusk, 0.32);
    }
    sky
}

pub(super) fn composite(
    cache: &mut Option<Window>,
    palette: Palette,
    edge: usize,
    frame: &mut [u8],
) {
    let len = edge * edge;
    if cache
        .as_ref()
        .is_some_and(|c| c.palette != palette || c.sky.len() != len)
    {
        *cache = None;
    }
    let window = cache.get_or_insert_with(|| Window {
        palette,
        sky: (0..len)
            .map(|k| {
                outdoors(
                    palette,
                    (k % edge) as f32 / edge as f32,
                    (k / edge) as f32 / edge as f32,
                )
            })
            .collect(),
    });
    for (pixel, behind) in frame.as_chunks_mut::<4>().0.iter_mut().zip(&window.sky) {
        let through = 255 - u16::from(pixel[3]);
        for (front, &back) in pixel[..3].iter_mut().zip(behind) {
            *front = front.saturating_add(((u16::from(back) * through + 127) / 255) as u8);
        }
        pixel[3] = 255;
    }
}

#[test]
fn window_stays_behind_the_resident_and_follows_theme_and_size() {
    let mut sky = None;
    let mut pixels = vec![0; 256];
    pixels[..4].copy_from_slice(&[70, 12, 4, 255]);
    composite(&mut sky, Palette::default(), 8, &mut pixels);
    assert_eq!(pixels[..4], [70, 12, 4, 255]);
    assert!(pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    let next = Palette {
        dark: [50, 60, 80],
        ..Default::default()
    };
    composite(&mut sky, next, 4, &mut pixels[..64]);
    let sky = sky.unwrap();
    assert_eq!(sky.palette, next);
    assert_eq!(sky.sky.len(), 16);
}
