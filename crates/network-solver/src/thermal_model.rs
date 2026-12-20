//! SI thermal across/through model. The single-section ladder is a capacity connected
//! to two identical end-face film resistances in parallel, with constant source power.
use crate::{
    Error,
    transition::{Boundary, Occurrence},
};
#[derive(Clone, Copy)]
pub struct Projection {
    pub kelvin: f64,
    pub capacity: f64,
    pub energy_j: f64,
    pub max_error_k: f64,
    pub biot: f64,
}
pub fn project(
    nodes: &[f64],
    capacity: f64,
    biot: f64,
    max_deviation: f64,
) -> Result<Projection, &'static str> {
    if nodes.len() < 3
        || nodes.len() > 257
        || !nodes.iter().all(|t| (0.0..=10000.).contains(t))
        || !capacity.is_finite()
        || capacity <= 0.
        || !max_deviation.is_finite()
        || max_deviation < 0.
    {
        return Err("invalid field, capacity or allowed error");
    }
    if !(0.0..0.1).contains(&biot) {
        return Err("Biot number must be below 0.1 for this lumped slab");
    }
    let n = nodes.len() - 1;
    let kelvin = (nodes.iter().sum::<f64>() - 0.5 * (nodes[0] + nodes[n])) / n as f64;
    let error = nodes.iter().map(|x| (kelvin - x).abs()).fold(0., f64::max);
    if error > max_deviation {
        return Err("spatial gradient exceeds the declared mapping tolerance");
    }
    Ok(Projection {
        kelvin,
        capacity,
        energy_j: capacity * kelvin,
        max_error_k: error,
        biot,
    })
}
impl Projection {
    /// Exact solution over one held heat input. The parallel film
    /// conductance may vanish for an insulated body. Never infer a
    /// temperature profile from this scalar state.
    pub fn held(self, start_ns: u64, end_ns: u64, film_w_k: f64, ambient: f64, power: f64)
        -> Result<Self, &'static str>
    {
        if end_ns <= start_ns || !film_w_k.is_finite() || film_w_k < 0.
            || !(0.0..=10000.).contains(&ambient) || !power.is_finite()
            || !(self.capacity.is_finite() && self.capacity > 0.)
            || !(0.0..0.1).contains(&self.biot) || !(0.0..=10000.).contains(&self.kelvin)
        {
            return Err("invalid lumped slab time, power, capacity, Biot number or film");
        }
        let dt = (end_ns - start_ns) as f64 * 1e-9;
        let rate = film_w_k / self.capacity;
        let gain = if rate == 0. { dt } else { -(-rate * dt).exp_m1() / rate };
        let kelvin = self.kelvin
            + (power / self.capacity + rate * (ambient - self.kelvin)) * gain;
        let energy_j = self.capacity * kelvin;
        if !(0.0..=10000.).contains(&kelvin) || !energy_j.is_finite() {
            return Err("lumped temperature or storage outside range");
        }
        Ok(Self { kelvin, energy_j, ..self })
    }
}

pub fn advance(
    writer: u64,
    revision: u64,
    start_ns: u64,
    target_ns: u64,
    p: Projection,
    film_w_k: f64,
    ambient: f64,
    power: f64,
) -> Result<f64, Error> {
    if !film_w_k.is_finite() || film_w_k <= 0. {
        return Err(Error::InvalidModel);
    }
    let captured = Boundary {
        writer,
        revision,
        time_ns: start_ns,
        storage: p.kelvin,
        deadline_ns: None,
        delivered: 0,
    };
    let mut occurrence = Occurrence::resume_dc_capacity(
        captured,
        1. / film_w_k,
        ambient + power / film_w_k,
        p.capacity,
    )?;
    occurrence.advance(target_ns)?;
    Ok(occurrence.boundary().storage)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conserve_and_refuse() {
        let p = project(&[300., 302., 300.], 10., 0.01, 2.).unwrap();
        assert_eq!(p.energy_j, 3010.);
        assert!(project(&[300.; 3], 10., 0.1, 2.).is_err());
        let t = advance(1, 1, 10, 1_000_000_010, p, 2., 300., 4.).unwrap();
        assert!((t - (302. - (-0.2_f64).exp())).abs() < 0.005);
    }
}
