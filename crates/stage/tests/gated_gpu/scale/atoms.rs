//! Orthographic atom probes. The World target and image primitive are both
//! 440 × 220 with integer origins. No UI controls overlap this single layer.
//! The colour of a winning atom identifies the result of the depth test.
use super::*;

#[cfg(feature = "measure")]
#[path = "orbit.rs"]
mod orbit;

const SIZE: [u32; 2] = [440, 220];
const PITCH: f64 = 110.; // pixels per Å

/// Independent of the rasterizer: for each quantised grid coordinate, find
/// the distance to its nearest sample on each axis. Bound the count at the
/// silhouette by allowing for rounding in the f32 viewport transform.
pub(super) fn grid_sample_bounds() -> (u32, u32) {
    let distance = |n: f64| {
        (0..1000u32)
            .map(|i| {
                let q = f64::from(i * 65535 / 999);
                let x = n / 2. + 480. * (q / 65535. - 0.5);
                (x.fract() - 0.5).powi(2)
            })
            .collect::<Vec<_>>()
    };
    let (xs, ys) = (distance(960.), distance(480.));
    let radius = 0.42_f64 * 0.48;
    let (mut lo, mut hi) = (0, 0);
    for x in xs {
        for y in &ys {
            lo += u32::from(x + y < (radius - 0.00015).powi(2));
            hi += u32::from(x + y <= (radius + 0.00015).powi(2));
        }
    }
    (lo, hi)
}

fn frame(
    stage: &mut DeviceStage,
    content: &mut Content,
    atoms: AtomCloud,
    previous: u64,
    name: &str,
) -> (atom_visibility::Visibility, Vec<u8>) {
    let count = atoms.positioned;
    let indices = atoms.rows.len() as u64 * 6;
    let view = Arc::new(ScaleView {
        atoms: Some(atoms),
        root: 0,
        metres_per_unit: 1e-10,
        cell: [0; 3],
        off: [0.; 3],
        projection: [
            [0.5, 0., 0., 0.],
            [0., 1., 0., 0.],
            [0., 0., 0.25, 0.],
            [0., 0., 0.5, 1.],
        ],
        near: 0.05,
        size: SIZE,
        tiles: Default::default(),
        instances: Default::default(),
    });
    submit(content, 0, view.clone());
    let probe = submitted_after(stage, 1, previous);
    let (slot, serial, _, committed) = &probe.views[0];
    assert_eq!(*slot, FIRST);
    assert_eq!(committed, view.as_ref());
    let [(slot, sites, references, _)] = probe.atoms.as_slice() else {
        panic!("one atom layer expected")
    };
    assert_eq!((*slot, *sites, *references), (FIRST, count, indices));
    let stats = atom_visibility::measure(committed).unwrap();
    assert_eq!((stats.serial, stats.positioned), (*serial, count));
    let image = settled(stage, name);
    eprintln!("{name}: {indices} index references, {stats:?}");
    (stats, image)
}

fn sample(image: &[u8], x: u32, y: u32) -> [u8; 3] {
    px(image, (W - SIZE[0]) / 2 + x, (H - SIZE[1]) / 2 + y)
}

#[test]
fn v2000_submission_preserves_disc_radii_and_oxygen_selection_across_reordering() {
    let Some((mut stage, mut content)) = layers(1) else {
        return;
    };
    // Read the actual three atom records, independently of the interface's
    // format reader and picker. This fixture lies along x in the z=0 plane.
    let mut lines = include_str!("../../../../specimen/tests/data/example.sdf")
        .lines()
        .skip(3);
    let counts = lines.next().unwrap();
    assert!(counts.starts_with("  3  2") && counts.ends_with("V2000"));
    let sites: [_; 3] = std::array::from_fn(|_| {
        let mut fields = lines.next().unwrap().split_whitespace();
        let x = fields.next().unwrap().parse::<f64>().unwrap();
        assert_eq!(fields.next(), Some("0.0000"));
        assert_eq!(fields.next(), Some("0.0000"));
        let (species, radius) = match fields.next().unwrap() {
            "C" => (6u32, 0.42),
            "O" => (8, 0.38),
            "N" => (7, 0.40),
            element => panic!("unexpected fixture element {element}"),
        };
        (x, species, radius)
    });
    let mut rows =
        sites.map(|(x, species, _)| [((x + 1.1) / 2.3 * 65535.).round() as u32, species << 16]);
    let cloud = |rows: [[u32; 2]; 3], selected| AtomCloud {
        origin: [-1.1, 0., 0.],
        extent: [2.3, 0., 0.],
        rows: Arc::from(rows),
        selected,
        positioned: 3,
        submitted: Default::default(),
    };
    let (stats, image) = frame(&mut stage, &mut content, cloud(rows, 0..0), 0, "v2000");
    assert_eq!((stats.visible, stats.occluded, stats.unsampled), (3, 0, 0));
    let sky = sample(&image, 8, 8);
    let mid = SIZE[1] / 2;
    for (x, species, radius) in sites {
        let cx = (SIZE[0] / 2) as f64 + PITCH * x;
        let centre = cx.round() as u32;
        let [r, g, b] = sample(&image, centre, mid);
        assert!(
            match species {
                6 => b > g && g > r,
                8 => r > g && r > b,
                7 => b > r && b > g,
                _ => false,
            },
            "site {species} centre: {r} {g} {b}"
        );
        for sign in [-1., 1.] {
            for horizontal in [true, false] {
                let edge = (0..60)
                    .find(|&offset| {
                        let delta = sign * f64::from(offset);
                        let (x, y) = if horizontal {
                            ((cx + delta) as u32, mid)
                        } else {
                            (centre, (f64::from(mid) + delta) as u32)
                        };
                        near(sample(&image, x, y), sky, 3)
                    })
                    .expect("the ray leaves the atom");
                assert!(
                    (f64::from(edge) - radius * PITCH).abs() <= 2.,
                    "site {species}: edge {edge}"
                );
            }
        }
    }
    let (selected, before) = frame(
        &mut stage,
        &mut content,
        cloud(rows, 1..2),
        stats.serial,
        "v2000_selected",
    );
    assert_eq!(selected.pixels, stats.pixels);
    rows.swap(0, 1);
    let (reordered, after) = frame(
        &mut stage,
        &mut content,
        cloud(rows, 0..1),
        selected.serial,
        "v2000_reordered",
    );
    assert_eq!(reordered.pixels, stats.pixels);
    for (x, species, _) in sites {
        let column = (220. + PITCH * x).round() as u32;
        let colour = sample(&after, column, mid);
        assert_eq!(colour, sample(&before, column, mid));
        assert_eq!(colour != sample(&image, column, mid), species == 8);
    }
    stop(stage);
}

#[test]
fn spherical_depth_and_first_row_ties_match_an_independent_ray_test() {
    let Some((mut stage, mut content)) = layers(1) else {
        return;
    };
    // Two coincident carbon rows. Select only the later row to detect a
    // GREATER_OR_EQUAL depth test. Hydrogen is 0.2 Å nearer but smaller,
    // so its front hemisphere wins the centre and loses inside its own rim.
    let cloud = AtomCloud {
        origin: [0.; 3],
        extent: [0., 0., 1.],
        rows: Arc::from([
            [0, 6 << 16],
            [0, 6 << 16],
            [0, (1 << 16) | 13107],
            [0, 1 << 31],
        ]),
        selected: 1..2,
        positioned: 3,
        submitted: Default::default(),
    };
    let (stats, image) = frame(&mut stage, &mut content, cloud, 0, "atom_depth");
    assert_eq!((stats.visible, stats.occluded, stats.missing), (2, 1, 1));
    let sky = sample(&image, 8, 8);
    let mut by_id = [0u32; 3];
    let mut boundary = 0;
    for y in 0..SIZE[1] {
        for x in 0..SIZE[0] {
            let u = (f64::from(x) + 0.5 - 220.) / PITCH;
            let v = (f64::from(y) + 0.5 - 110.) / PITCH;
            let d2 = u * u + v * v;
            let carbon = (0.42_f64.powi(2) - d2).sqrt();
            let hydrogen = 0.2 + (0.24_f64.powi(2) - d2).sqrt();
            let expected = if carbon.is_nan() {
                None
            } else if hydrogen > carbon {
                Some(2)
            } else {
                Some(0)
            };
            let rgb @ [r, g, b] = sample(&image, x, y);
            let seen = if near(rgb, sky, 3) {
                None
            } else if r.abs_diff(b) <= 3 {
                Some(2)
            } else if r > g && g > b {
                Some(1)
            } else {
                Some(0)
            };
            if let Some(id) = seen {
                by_id[id] += 1;
            }
            // Device subpixel rounding can change exact silhouette samples.
            if (d2.sqrt() - 0.42).abs() * PITCH < 0.01 {
                boundary += 1;
            } else {
                assert_eq!(seen, expected, "pixel ({x},{y}) {rgb:?}");
            }
        }
    }
    assert_eq!(by_id[1], 0);
    assert!(by_id[0] > 0 && by_id[2] > 0);
    assert!(stats.pixels.abs_diff(by_id.iter().sum()) <= boundary);
    eprintln!("winning pixels per atom {by_id:?}, {boundary} silhouette samples");
    stop(stage);
}

#[test]
fn disjoint_bands_match_the_ordered_image_including_ties_selection_and_tail() {
    let Some((mut stage, mut content)) = layers(1) else {
        return;
    };
    let mut rows = Vec::new();
    for band in 0..64u32 {
        let y = (band * 1024) << 16;
        // Coincident carbon and oxygen must keep the first row. Select the
        // nitrogen at the right of the middle band, and include a tail site.
        rows.extend([
            [y | 32768, 6 << 16],
            [y | 32768, 8 << 16],
            [y | 65535, 7 << 16],
        ]);
    }
    rows.push([32768 << 16, 8 << 16]);
    let cloud = AtomCloud {
        origin: [-1., -32., 0.],
        extent: [2., 64., 0.],
        rows: rows.clone().into(),
        selected: 98..99,
        positioned: 193,
        submitted: Default::default(),
    };
    let (stats, image) = frame(&mut stage, &mut content, cloud.clone(), 0, "atom_bands");
    // A missing row with its own Y breaks the bands without changing any
    // visible site. Shift the selection by the same single row.
    rows.insert(0, [1 << 16, 1 << 31]);
    let reference = AtomCloud {
        rows: rows.into(),
        submitted: Default::default(),
        selected: 99..100,
        ..cloud
    };
    let (control, ordered) = frame(
        &mut stage,
        &mut content,
        reference,
        stats.serial,
        "atom_ordered",
    );
    // The bands centred at ±1 Å also cover half-discs at the two edges.
    // Three bands each show the first carbon and the nitrogen, plus the tail.
    assert_eq!((stats.visible, stats.occluded, stats.clipped), (7, 3, 183));
    assert_eq!(
        (stats.visible, stats.pixels),
        (control.visible, control.pixels)
    );
    for y in 0..SIZE[1] {
        for x in 0..SIZE[0] {
            assert_eq!(
                sample(&image, x, y),
                sample(&ordered, x, y),
                "pixel {x},{y}"
            );
        }
    }
    let [r, g, b] = sample(&image, 220, 110);
    assert!(b > g && g > r);
    let [r, g, b] = sample(&image, 330, 110);
    assert!(r > g && g > b);
    let [r, g, b] = sample(&image, 110, 110);
    assert!(r > g && r > b);
    stop(stage);
}
