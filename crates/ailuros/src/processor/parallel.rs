//! A paired experiment over the same measured row-major pair8 trace.
//! Estimates include staging and returning the tile. The selected kernel
//! cannot authorize a replacement or confer a timing claim on a device.
mod kernel;
mod schedule;
use lince_mixed_signal::hdl::sv::pixels::Vector;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
    Vector { vlen_bits: u32 },
    Array { warp: u32 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Policy {
    RoundRobin,
    Oldest,
}
/// Dynamic coefficients are incremental on top of whole-module idle power.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cost {
    pub idle_mw: f64,
    pub lane_pj: f64,
    pub shared_pj: f64,
    pub link_pj: f64,
    pub issue_pj: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub engine: Engine,
    pub mhz: u32,
    pub lanes: u32,
    pub residents: u32,
    pub banks: u32,
    pub stride: u32,
    pub shared_bytes: u32,
    pub link_bytes: u32,
    pub setup_cycles: u32,
    pub policy: Policy,
    pub energy: Cost,
}
impl Device {
    pub fn group(&self) -> Result<usize, String> {
        let width = match self.engine {
            Engine::Vector { vlen_bits }
                if vlen_bits.is_power_of_two() && (128..=65536).contains(&vlen_bits) =>
            {
                vlen_bits / 8
            }
            Engine::Array { warp } if warp.is_power_of_two() && (4..=128).contains(&warp) => warp,
            _ => {
                return Err(
                    "Use a power-of-two VLEN of 128–65536 bits or a warp of 4–128 threads.".into(),
                );
            }
        };
        let c = self.energy;
        if [c.idle_mw, c.lane_pj, c.shared_pj, c.link_pj, c.issue_pj]
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1e12).contains(v))
            || c.idle_mw == 0.
        {
            return Err(
                "Give positive whole-module idle power and nonnegative dynamic costs in pJ.".into(),
            );
        }
        if !(1..=10000).contains(&self.mhz)
            || !(1..=width.min(128)).contains(&self.lanes)
            || !(1..=32).contains(&self.residents)
            || !(1..=128).contains(&self.banks)
            || !(1..=256).contains(&self.stride)
            || !(1..=4096).contains(&self.link_bytes)
            || self.setup_cycles > 1_000_000
            || self.shared_bytes > 16 * 1024 * 1024
        {
            return Err("Choose 1–10000 MHz, up to 128 active lanes within one group, 1–32 resident groups, 1–128 banks, stride 1–256, a 1–4096 byte link, up to 1M setup cycles and at most 16 MiB shared.".into());
        }
        let need = 2 * width * self.stride;
        if self.shared_bytes < need {
            return Err(format!(
                "At least {need} bytes are needed for a complete group."
            ));
        }
        Ok(width as usize)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    pub first: usize,
    pub count: usize,
    pub slot: usize,
    pub ready: u64,
    /// Inbound link, dispatch, shared read, lanes, shared write, outbound link.
    pub phases: [[u64; 2]; 6],
    pub input_wait: u64,
    pub queues: [u64; 4],
    pub conflicts: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Profile {
    pub groups: Vec<Group>,
    pub residents: usize,
    pub bytes: u64,
    pub link_cycles: u64,
    pub shared_cycles: u64,
    pub compute_cycles: u64,
    pub slot_wait: u64,
    pub queue_cycles: [u64; 4],
    pub bank_conflicts: u64,
    pub elapsed_cycles: u64,
    pub elapsed_ns: f64,
    pub idle_nj: f64,
    pub dynamic_nj: f64,
    pub saturated: usize,
    pub vxsat: Option<bool>,
    pub values: Vec<u8>,
    pub first_difference: Option<usize>,
}
impl Profile {
    pub fn energy_nj(&self) -> f64 {
        self.idle_nj + self.dynamic_nj
    }
    pub fn group_at(&self, n: usize) -> Option<&Group> {
        self.groups
            .iter()
            .find(|g| n >= g.first && n - g.first < g.count)
    }
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Comparison {
    pub vector: Profile,
    pub array: Profile,
}
pub fn compare(
    input: &[Vector],
    tolerance: u8,
    vector: Device,
    array: Device,
) -> Result<Comparison, String> {
    if !matches!(vector.engine, Engine::Vector { .. })
        || !matches!(array.engine, Engine::Array { .. })
    {
        return Err("Compare one RISC-V vector unit with one GPU-style array.".into());
    }
    if input.is_empty()
        || input.len() > 100_000
        || input.windows(2).any(|s| s[0].ns >= s[1].ns)
        || input.last().is_some_and(|s| s.ns > 86_400_000_000_000)
    {
        return Err(
            "Choose 1–100000 pixels in strictly increasing time across at most one day.".into(),
        );
    }
    Ok(Comparison {
        vector: schedule::simulate(input, tolerance, vector)?,
        array: schedule::simulate(input, tolerance, array)?,
    })
}
