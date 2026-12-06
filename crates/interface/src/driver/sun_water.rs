//! The Laboratory's sun and water bench (Workspace stage 091a): the plot operators of
//! `lince_world::site` (fixture B55) on one-metre cells in a local east/north frame.
//!
//! A 20 m wall on a plane rising 10% to the north at noon UTC of 20 March 2024 (45° N, 1.8° E):
//! the shaded strip against the analytic intersection of the sun's ray with the plane. A day of
//! 48 samples on 512 × 512 cells, a building placed and moved: only the receivers whose shadow
//! changes are recomputed, the result equals a fresh computation, and moving it to the same
//! bounds changes nothing. A synthetic valley drains along its line to one outlet; a depression
//! fills to its spill; the poles' month of day and night; a request past the worker's budget is
//! refused before any raster work.

use std::sync::Arc;

use lince_world::site::{HeightGrid, Proxy, SunHours, Water, sun_direction};

/// The panel's button.
pub const BENCH: &str = "Sun and water";
/// The status while the run is under way.
pub const WORKING: &str = "Sun and water: computing the plot's sun hours and water…";
/// The status when the run's thread could not start.
pub const NO_THREAD: &str = "Sun and water: the run could not start.";

const SIDE: usize = 512;
const MARCH_20_2024: f64 = 2_460_389.5;

fn grid(height: impl Fn(usize, usize) -> f64) -> Result<Arc<HeightGrid>, String> {
    let ground = (0..SIDE * SIDE)
        .map(|i| height(i % SIDE, i / SIDE))
        .collect();
    Ok(Arc::new(HeightGrid::new(SIDE, SIDE, 1.0, ground)?))
}

/// The run: the status line and the lines under it. Blocks its thread (call it off the Content
/// thread).
pub fn showcase() -> (String, Vec<String>) {
    let mut lines = Vec::new();
    match run(&mut lines) {
        Ok(status) => (status, lines),
        Err(e) => (format!("{BENCH}: {e}"), lines),
    }
}

fn run(lines: &mut Vec<String>) -> Result<String, String> {
    // The noon shadow of a wall on a north-rising plane.
    let plane = grid(|_, y| 0.1 * (y as f64 + 0.5))?;
    let mut noon = SunHours::compute(plane, 45.0, 1.8, MARCH_20_2024, 1, 1)?;
    noon.set_proxy(
        1,
        Some(Proxy {
            min: [80, 199],
            end: [430, 200],
            roof_m: 40.0,
        }),
    )?;
    let sun = sun_direction(MARCH_20_2024 + 0.5, 45.0, 1.8)?;
    let analytic = 20.0 / (0.1 + sun[2] / -sun[1]);
    let field: Vec<f64> = noon.hours().collect();
    let shadow = (200..SIDE)
        .take_while(|&y| field[y * SIDE + 255] == 0.0)
        .count();
    let off = (shadow as f64 - analytic).abs();
    lines.push(format!(
        "Noon wall · 20 m on a 10% north-rising plane · sun {:.2}° up · shaded strip {shadow} cells · analytic {analytic:.2} m · {}",
        sun[2].asin().to_degrees(),
        if off <= 1.0 {
            "within one cell"
        } else {
            "more than one cell apart"
        }
    ));

    // A day on 512 × 512 cells and one building moved.
    let plane = grid(|_, y| 0.1 * y as f64)?;
    let mut day = SunHours::compute(plane.clone(), 45.0, 1.8, MARCH_20_2024, 1, 48)?;
    let clear: Vec<f64> = day.hours().collect();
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
    let placed = day.set_proxy(7, Some(old))?;
    let moved = day.set_proxy(7, Some(new))?;
    let again = day.set_proxy(7, Some(new))?;
    let mut fresh = SunHours::compute(plane, 45.0, 1.8, MARCH_20_2024, 1, 48)?;
    fresh.set_proxy(7, Some(new))?;
    let equal = day.hours().eq(fresh.hours());
    lines.push(format!(
        "Day · 48 samples on {} cells · building placed: {placed} cells recomputed · moved: {moved} cells recomputed · equal to a fresh computation: {} · moved to the same bounds: {again} cells",
        SIDE * SIDE,
        if equal { "yes" } else { "no" }
    ));
    day.set_proxy(7, None)?;
    let restored = day.hours().eq(clear.iter().copied());
    lines.push(format!(
        "Building removed · the clear day back: {}",
        if restored { "yes" } else { "no" }
    ));

    // Water on a valley and in a depression.
    let mid = SIDE / 2;
    let valley = grid(|x, y| 2.0 * x.abs_diff(mid) as f64 + 0.25 * y as f64)?;
    let water = Water::derive(&valley);
    let along = (1..SIDE).all(|y| {
        let i = y * SIDE + mid;
        water.downstream[i] == Some(i - SIDE)
    });
    let channels: Vec<usize> = water.channels(SIDE * SIDE).collect();
    lines.push(format!(
        "Valley · the valley line drains to its southern neighbours: {} · {} of {} cells reach the outlet · channel cells at full area {:?} · filled depressions {}",
        if along { "yes" } else { "no" },
        water.accumulation[mid],
        SIDE * SIDE,
        channels,
        water.fill_depth_m.iter().filter(|d| **d > 0.0).count()
    ));
    let mut pit = vec![5.0; 25];
    pit[12] = 0.0;
    pit[17] = 2.0;
    pit[22] = 3.0;
    let water = Water::derive(&HeightGrid::new(5, 5, 1.0, pit)?);
    let outlets: usize = water
        .downstream
        .iter()
        .zip(&water.accumulation)
        .filter_map(|(next, area)| next.is_none().then_some(*area))
        .sum();
    lines.push(format!(
        "Depression · the pit filled {} m and its neighbour {} m to the 3 m spill · outlets drain {outlets} of 25 cells",
        water.fill_depth_m[12], water.fill_depth_m[17]
    ));

    // The poles over a month, and a request past the budget.
    let flat = Arc::new(HeightGrid::new(1, 1, 1.0, vec![0.0])?);
    let pole = |lat: f64| -> Result<f64, String> {
        Ok(
            SunHours::compute(flat.clone(), lat, 0.0, MARCH_20_2024 + 80.0, 30, 24)?
                .hours()
                .next()
                .unwrap_or(-1.0),
        )
    };
    lines.push(format!(
        "Polar month from 8 June 2024 · 90° N {} h of sun · 90° S {} h",
        pole(90.0)?,
        pole(-90.0)?
    ));
    let refused = match SunHours::compute(
        grid(|_, _| 0.0)?,
        45.0,
        0.0,
        MARCH_20_2024,
        u16::MAX,
        u16::MAX,
    ) {
        Ok(_) => "accepted".to_string(),
        Err(e) => format!("refused: {e}"),
    };
    lines.push(format!("A season of 65535 × 65535 samples · {refused}"));
    Ok(format!(
        "{BENCH}: the noon shadow {} the analytic one, a moved building recomputed {moved} of {} cells, the valley drains along its line",
        if off <= 1.0 {
            "within a cell of"
        } else {
            "more than a cell from"
        },
        SIDE * SIDE
    ))
}
