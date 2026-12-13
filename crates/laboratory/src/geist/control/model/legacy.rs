//! The two original policy families keep distinct decoders. A discrete Pass
//! from a swing policy must never turn into an applied zero torque.

use super::Requirements;
use crate::geist::learning::{karma, package, swing};
use crate::geist::runtime::Motion;

pub(super) enum Policy {
    Wind(Box<karma::Controller>),
    Swing(package::Prepared),
}

pub(super) fn prepare(
    bytes: &[u8],
    budget: &mut Requirements,
) -> Result<(usize, usize, Policy), String> {
    let (inputs, outputs, period, policy) = if package::is_wind(bytes) {
        let vm = package::offline_rule(bytes)?;
        budget.reserve(2, 128, 0)?;
        (
            2 + usize::from(vm.rule().reads_wind_nm),
            1,
            vm.rule().period_ns,
            Policy::Wind(Box::new(vm)),
        )
    } else {
        let vm = package::Prepared::open(bytes)?;
        let report = vm.compatibility(package::Binding {
            step_ns: 1,
            ..Default::default()
        })?;
        let n = match report.inputs {
            package::Inputs::BottomRadians | package::Inputs::TopClockwiseDegrees => 2,
            package::Inputs::SinCosRateTarget => 3,
            package::Inputs::SinCosRateTargetElapsedAvailable => 5,
        };
        let parameters = report.parameters_bytes.div_ceil(size_of::<f32>());
        budget.reserve(parameters, parameters + 128, report.scratch_bytes)?;
        (n, 2, report.period_ns, Policy::Swing(vm))
    };
    if budget.period_ns.is_some_and(|p| p != period) {
        return Err("legacy policies need different sampling intervals".into());
    }
    budget.period_ns = Some(period);
    Ok((inputs, outputs, policy))
}

impl Policy {
    pub fn run(&self, x: &[f64], output: &mut [f64]) -> Result<(), String> {
        match self {
            Self::Wind(vm) => {
                output[0] = vm
                    .torque(x[0], x[1], x.get(2).copied())
                    .ok_or("Karma declined the input")?;
            }
            Self::Swing(vm) => {
                let (elapsed_ns, available) = if x.len() == 5 {
                    if x[3] < 0. || (x[4] != 0. && x[4] != 1.) {
                        return Err(
                            "expected nonnegative elapsed seconds and a 0/1 availability flag"
                                .into(),
                        );
                    }
                    // The original observation encoder saturates at 5 seconds.
                    (Some((x[3].min(5.) * 1e9).round() as u64), x[4] == 1.)
                } else {
                    (None, true)
                };
                let pulse = vm.choose(swing::Observation {
                    motion: Motion {
                        angle: x[0],
                        rate: x[1],
                    },
                    target_rad: x.get(2).copied().unwrap_or(0.),
                    elapsed_ns,
                    mask: [true, available, available],
                })?;
                output[0] = pulse.torque();
                output[1] = f64::from(u8::from(pulse != swing::Pulse::Pass));
            }
        }
        Ok(())
    }
}
