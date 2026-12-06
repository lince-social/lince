//! Exact zero-order-hold transfer of a passive first-order RC over one sample.
//! Input index k is held over [k/Fs,(k+1)/Fs); output k is its end voltage.
pub const METHOD: &str = "audio-rc-zoh/1";
#[derive(Debug)]
pub struct Filter {
    alpha: f64,
    volts: f64,
}
impl Filter {
    pub fn new(rate: u32, tau: f64) -> Result<Self, &'static str> {
        if !(8000..=96000).contains(&rate) || !tau.is_finite() || tau <= 0. {
            return Err("Require 8–96 kHz and finite positive RC");
        }
        Ok(Self {
            alpha: -(-1. / (rate as f64 * tau)).exp_m1(),
            volts: 0.,
        })
    }
    pub fn block(&mut self, input: &[f64], output: &mut [f64]) -> Result<(), &'static str> {
        if input.len() != output.len()
            || input.len() > 1024
            || input.iter().any(|v| !(-1.0..=1.).contains(v))
        {
            return Err("Invalid mono voltage block");
        }
        for (&vin, out) in input.iter().zip(output) {
            self.volts += self.alpha * (vin - self.volts);
            *out = self.volts
        }
        Ok(())
    }
}
pub fn preflight() -> Result<(), &'static str> {
    let half = 1. / (48000. * std::f64::consts::LN_2);
    for (input, expected) in [
        ([1.; 4], [0.5, 0.75, 0.875, 0.9375]),
        ([1., 0., 0., 0.], [0.5, 0.25, 0.125, 0.0625]),
    ] {
        let mut f = Filter::new(48000, half)?;
        let mut y = [0.; 4];
        f.block(&input[..2], &mut y[..2])?;
        f.block(&input[2..], &mut y[2..])?;
        if y.iter().zip(expected).any(|(a, b)| (a - b).abs() > 1e-10) {
            return Err("Offline reference preflight failed");
        }
    }
    Ok(())
}
