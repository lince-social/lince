mod sun;
mod water;

pub use sun::{Proxy, SunHours, sun_direction};
pub use water::Water;

#[derive(Clone, Debug)]
pub struct HeightGrid {
    width: usize,
    height: usize,
    cell_m: f64,
    ground: Vec<f64>,
}

impl HeightGrid {
    pub fn new(
        width: usize,
        height: usize,
        cell_m: f64,
        ground: Vec<f64>,
    ) -> Result<Self, &'static str> {
        if ground.len() > 4_194_304 {
            return Err("plot exceeds the four-megacell worker limit");
        }
        if width == 0 || height == 0 || width.checked_mul(height) != Some(ground.len()) {
            return Err("height grid dimensions must match the cells");
        }
        if !cell_m.is_finite() || cell_m <= 0.0 || !ground.iter().all(|h| h.is_finite()) {
            return Err("expected a positive cell size and finite elevations");
        }
        Ok(Self {
            width,
            height,
            cell_m,
            ground,
        })
    }
}
