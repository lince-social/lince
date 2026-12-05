//! SI thermal across/through model. The single-section ladder is a capacity connected
//! to two identical end-face film resistances in parallel, with constant source power.
use crate::{
    Error,
    transition::{Fidelity, Load, Occurrence},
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
    let dt = target_ns.checked_sub(start_ns).ok_or(Error::PastTime)?;
    if !film_w_k.is_finite() || film_w_k <= 0. {
        return Err(Error::InvalidModel);
    }
    // Measure the across variable relative to the captured mean. The initial capacitor
    // voltage is exactly zero; restoring the origin makes it absolute temperature again.
    let equilibrium = ambient + power / film_w_k;
    let mut occurrence = Occurrence::new(
        writer,
        revision,
        1. / film_w_k,
        equilibrium - p.kelvin,
        Load::Capacitor { farads: p.capacity },
        0,
        0,
        None,
    )?;
    // Validate the same captured boundary used by the electrical transition path and
    // return to M6 for integration. The capture carries one writer and one stored scalar.
    occurrence.transfer(occurrence.boundary(), Fidelity::Reduced, 1)?;
    occurrence.transfer(occurrence.boundary(), Fidelity::Detailed, 4)?;
    occurrence.advance(dt)?;
    Ok(p.kelvin + occurrence.boundary().storage)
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
