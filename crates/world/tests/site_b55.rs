//! B55 uses one-metre cells in a local east/north frame.
use lince_world::site::{HeightGrid, Proxy, SunHours, Water, sun_direction};
use std::sync::Arc;

const SIDE: usize = 512;
const MARCH_20_2024: f64 = 2_460_389.5;

fn grid(height: impl Fn(usize, usize) -> f64) -> Arc<HeightGrid> {
    let ground = (0..SIDE * SIDE)
        .map(|i| height(i % SIDE, i / SIDE))
        .collect();
    Arc::new(HeightGrid::new(SIDE, SIDE, 1.0, ground).unwrap())
}

#[test]
fn noon_wall_on_north_rising_plane() {
    let plane = grid(|_, y| 0.1 * (y as f64 + 0.5));
    // One midpoint sample isolates 12:00 UTC for the shadow-length proof.
    let mut layer = SunHours::compute(plane, 45.0, 1.8, MARCH_20_2024, 1, 1).unwrap();
    let wall = Proxy {
        min: [80, 199],
        end: [430, 200],
        roof_m: 40.0,
    };
    layer.set_proxy(1, Some(wall)).unwrap();
    let noon = sun_direction(MARCH_20_2024 + 0.5, 45.0, 1.8).unwrap();
    // This location is near apparent noon on the equinox. Check the solar
    // direction independently before using it in the plane intersection.
    assert!(noon[0].abs() < 0.01 && (noon[2] - 45f64.to_radians().sin()).abs() < 0.01);
    let length = 20.0 / (0.1 + noon[2] / -noon[1]);
    let field: Vec<_> = layer.hours().collect();
    let shadow = (200..SIDE)
        .take_while(|&y| field[y * SIDE + 255] == 0.0)
        .count();
    assert!((shadow as f64 - length).abs() <= 1.0);
}

#[test]
fn day_and_incremental_building_move() {
    let plane = grid(|_, y| 0.1 * y as f64);
    let start = std::time::Instant::now();
    let mut layer = SunHours::compute(plane.clone(), 45.0, 1.8, MARCH_20_2024, 1, 48).unwrap();
    eprintln!("B55 day, 512 x 512, 48 samples: {:?}", start.elapsed());
    let clear: Vec<_> = layer.hours().collect();
    let old = Proxy {
        min: [198, 120],
        end: [210, 130],
        roof_m: 20.0,
    };
    let new = Proxy {
        min: [266, 135],
        end: [278, 145],
        roof_m: 20.0,
    };
    assert!(layer.set_proxy(7, Some(old)).unwrap() > 0);
    let changed = layer.set_proxy(7, Some(new)).unwrap();
    assert!(changed > 0 && changed < SIDE * SIDE / 4);
    assert_eq!(layer.set_proxy(7, Some(new)), Ok(0));
    let mut rebuilt = SunHours::compute(plane, 45.0, 1.8, MARCH_20_2024, 1, 48).unwrap();
    rebuilt.set_proxy(7, Some(new)).unwrap();
    assert!(layer.hours().eq(rebuilt.hours()));
    assert_eq!(layer.set_proxy(8, Some(new)), Ok(0));
    assert_eq!(layer.set_proxy(7, None), Ok(0));
    assert!(layer.hours().eq(rebuilt.hours()));
    layer.set_proxy(8, None).unwrap();
    assert!(layer.hours().eq(clear));
}

#[test]
fn valley_drains_to_the_low_end_of_its_line() {
    let mid = SIDE / 2;
    let valley = grid(|x, y| 2.0 * x.abs_diff(mid) as f64 + 0.25 * y as f64);
    let water = Water::derive(&valley);
    for y in 1..SIDE {
        let i = y * SIDE + mid;
        assert_eq!(water.downstream[i], Some(i - SIDE));
        assert!(water.accumulation[i] < water.accumulation[i - SIDE]);
    }
    assert_eq!(water.accumulation[mid], SIDE * SIDE);
    assert_eq!(water.channels(SIDE * SIDE).collect::<Vec<_>>(), vec![mid]);
    assert!(water.fill_depth_m.iter().all(|d| *d == 0.0));
}

#[test]
fn depression_fills_to_spill_and_flats_drain() {
    let mut elevations = vec![5.0; 25];
    elevations[12] = 0.0;
    elevations[17] = 2.0;
    elevations[22] = 3.0; // open-edge spill
    let water = Water::derive(&HeightGrid::new(5, 5, 1.0, elevations).unwrap());
    assert_eq!(water.fill_depth_m[12], 3.0);
    assert_eq!(water.fill_depth_m[17], 1.0);
    assert_eq!(water.downstream[12], Some(17));
    assert_eq!(water.downstream[17], Some(22));
    let outlets: usize = water
        .downstream
        .iter()
        .zip(&water.accumulation)
        .filter_map(|(next, area)| next.is_none().then_some(*area))
        .sum();
    assert_eq!(outlets, 25);
}

#[test]
fn polar_season_integrates_multiple_days_and_nights() {
    let flat = Arc::new(HeightGrid::new(1, 1, 1.0, vec![0.0]).unwrap());
    for (lat, hours) in [(90.0, 30.0 * 24.0), (-90.0, 0.0)] {
        let layer =
            SunHours::compute(flat.clone(), lat, 0.0, MARCH_20_2024 + 80.0, 30, 24).unwrap();
        assert_eq!(layer.hours().next(), Some(hours));
    }
}

#[test]
fn terrain_ridge_shades_receivers_without_buildings() {
    let mut z = vec![0.0; 16 * 16];
    z[6 * 16..7 * 16].fill(4.0);
    let plot = Arc::new(HeightGrid::new(16, 16, 1.0, z).unwrap());
    let layer = SunHours::compute(plot, 45.0, 1.8, MARCH_20_2024, 1, 1).unwrap();
    let field: Vec<_> = layer.hours().collect();
    assert!(field[5 * 16 + 8] > 0.0);
    assert_eq!(field[8 * 16 + 8], 0.0);
    assert!(field[12 * 16 + 8] > 0.0);
}

#[test]
fn oversized_season_is_refused_before_raster_work() {
    let plane = grid(|_, _| 0.0);
    assert!(SunHours::compute(plane, 45.0, 0.0, MARCH_20_2024, u16::MAX, u16::MAX).is_err());
}
