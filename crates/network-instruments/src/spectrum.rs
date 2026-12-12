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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Setup, Trigger};

    fn tone(n: usize, hz: f64) -> Capture {
        let setup = Setup {
            channels: vec![0],
            source: 0,
            trigger: Trigger::Level {
                above: true,
                level: 0.,
            },
            period_ns: 125_000,
            pre: 0,
            post: n - 1,
            window_ns: 125_000,
        };
        let mut capture = Capture::arm(setup, 0).unwrap();
        for i in 0..n {
            let v = 0.75 * (TAU * hz * i as f64 / 8000.).sin();
            capture.sample(i as u64 * 125_000, vec![v], v);
        }
        assert_eq!(capture.phase(), Phase::Done);
        capture
    }

    #[test]
    fn periodic_hann_corrects_the_peak_and_spreads_into_adjacent_bins() {
        let input = tone(1024, 500.);
        let rect = analyse(&input, 0, Window::Rectangular, || false).unwrap();
        let hann = analyse(&input, 0, Window::PeriodicHann, || false).unwrap();
        assert_eq!(rect.rate, 8000.);
        assert_eq!(rect.gain, 1.);
        assert!((hann.gain - 0.5).abs() < 1e-12);
        assert!((rect.amplitudes[64] / 0.75 - 1.).abs() <= 1e-8);
        for (bin, expected) in [(63, 0.375), (64, 0.75), (65, 0.375)] {
            assert!((hann.amplitudes[bin] / expected - 1.).abs() <= 1e-8);
        }
        let alias = analyse(&tone(1024, 4500.), 0, Window::Rectangular, || false).unwrap();
        assert!((alias.amplitudes[448] / 0.75 - 1.).abs() <= 1e-8);
    }

    #[test]
    fn cancellation_and_invalid_lengths_leave_the_capture_reusable() {
        let capture = tone(1024, 500.);
        let compute = |input: &Capture| analyse(input, 0, Window::Rectangular, || false);
        let completed = compute(&capture).unwrap();
        assert_eq!(
            analyse(&capture, 0, Window::Rectangular, || true).err(),
            Some("Cancelled")
        );
        for n in [1023, 65537] {
            assert!(
                matches!(compute(&tone(n, 500.)), Err(reason) if reason.contains("power-of-two"))
            );
        }
        assert_eq!(compute(&capture).unwrap().amplitudes, completed.amplitudes);
    }
}
