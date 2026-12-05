//! Calibrated one-sided peak spectrum of one uniformly sampled scope channel.
use crate::{Capture, Phase, ProbeId};
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug)]
pub enum Window {
    Rectangular,
    PeriodicHann,
}
pub struct Spectrum {
    pub rate: f64,
    pub gain: f64,
    pub start_ns: u64,
    pub amplitudes: Vec<f64>,
}
pub fn analyse(
    cap: &Capture,
    channel: ProbeId,
    window: Window,
    stop: impl Fn() -> bool,
) -> Result<Spectrum, &'static str> {
    let n = cap.len();
    if cap.phase() != Phase::Done || !(8..=65536).contains(&n) || !n.is_power_of_two() {
        return Err("Require a finished power-of-two capture of 8–65536 samples");
    }
    let channel = cap
        .setup()
        .channels
        .iter()
        .position(|id| *id == channel)
        .ok_or("Unknown capture channel")?;
    let samples = cap.samples();
    let dt = cap.setup().period_ns;
    if samples
        .windows(2)
        .any(|pair| pair[1].time_ns.checked_sub(pair[0].time_ns) != Some(dt))
    {
        return Err("Nonuniform sample timestamps");
    }
    let mut values = vec![(0., 0.); n];
    let mut weight = 0.;
    for (i, s) in samples.iter().enumerate() {
        let value = *s.values.get(channel).ok_or("Missing channel value")?;
        if !value.is_finite() {
            return Err("Nonfinite sample");
        }
        let w = match window {
            Window::Rectangular => 1.,
            Window::PeriodicHann => 0.5 - 0.5 * (TAU * i as f64 / n as f64).cos(),
        };
        values[i.reverse_bits() >> (usize::BITS - n.ilog2())] = (value * w, 0.);
        weight += w;
    }
    let mut size = 2;
    while size <= n {
        if stop() {
            return Err("Cancelled");
        }
        let half = size / 2;
        for (j, (s, c)) in (0..half).map(|j| (j, (-TAU * j as f64 / size as f64).sin_cos())) {
            for chunk in values.chunks_exact_mut(size) {
                let (a, b) = chunk[j];
                let (x, y) = chunk[j + half];
                let u = x * c - y * s;
                let v = x * s + y * c;
                chunk[j] = (a + u, b + v);
                chunk[j + half] = (a - u, b - v);
            }
        }
        size *= 2;
    }
    let amplitudes = values[..=n / 2]
        .iter()
        .enumerate()
        .map(|(i, (x, y))| {
            let factor = if i == 0 || i == n / 2 { 1. } else { 2. };
            factor * x.hypot(*y) / weight
        })
        .collect();
    Ok(Spectrum {
        rate: 1e9 / dt as f64,
        gain: weight / n as f64,
        start_ns: samples[0].time_ns,
        amplitudes,
    })
}
