// non-lean-yet

//! The virtual controller for `bench_firmware`.
//!
//! A 3.3 V supply drives a 10 kΩ track. An ideal unloaded wiper reaches the
//! Laboratory converter, which reports `round(V × 4095 / 3.3)`. The firmware
//! samples on request, encodes the four bytes with the same portable
//! [`crate::project::c3::controller_source`] logic and sets a virtual output
//! high for counts of at least 2048.
//!
//! Everything here is host-only. It starts no device, performs no
//! installation, does no board calibration and makes no claim about C3
//! timing. The Laboratory RV32I loop and this virtual path cannot certify a
//! C3 image or its peripherals; compare against the wired target separately.

use crate::Result;

/// The bench supply.
pub const SUPPLY_MILLIVOLTS: u32 = 3300;
/// The converter is 12-bit: 0..=4095.
pub const FULL_SCALE: u16 = 4095;
/// Counts at or above this set the output high.
pub const HIGH_COUNTS: u16 = 2048;

/// The modeled output level. The pad and its load are observed separately
/// from this register value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Low,
    High,
}

/// What the converter reported. A detached wiper is not zero counts: it is
/// not determined at all unless an explicit bias model says otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    Counts(u16),
    Unavailable,
}

/// The Laboratory conversion on the integer millivolt grid:
/// `round(mV × 4095 / 3300)`.
pub fn convert(millivolts: u32) -> Result<u16> {
    if millivolts > SUPPLY_MILLIVOLTS {
        return Err(format!(
            "Converter input {millivolts} mV exceeds the {SUPPLY_MILLIVOLTS} mV supply"
        ));
    }
    let scaled = u64::from(millivolts) * u64::from(FULL_SCALE) + u64::from(SUPPLY_MILLIVOLTS) / 2;
    u16::try_from(scaled / u64::from(SUPPLY_MILLIVOLTS)).map_err(|_| "Conversion overflow".into())
}

/// The ideal unloaded wiper voltage at `numerator / denominator` of travel.
pub fn wiper_millivolts(numerator: u32, denominator: u32) -> Result<u32> {
    if denominator == 0 || numerator > denominator {
        return Err("Wiper travel must be a fraction between zero and one".into());
    }
    Ok(SUPPLY_MILLIVOLTS * numerator / denominator)
}

/// The portable four-byte encoding: a 16-bit sequence number then the 12-bit
/// counts, little-endian. Raw counts stay independent of voltage calibration.
pub fn sample(sequence: u16, counts: u16) -> Option<[u8; 4]> {
    if counts > FULL_SCALE {
        return None;
    }
    let [s0, s1] = sequence.to_le_bytes();
    let [c0, c1] = counts.to_le_bytes();
    Some([s0, s1, c0, c1])
}

/// The virtual output the program sets from the counts it sampled.
pub fn output(counts: u16) -> Level {
    if counts >= HIGH_COUNTS {
        Level::High
    } else {
        Level::Low
    }
}

/// One sampling request and everything observable from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub sequence: u16,
    pub millivolts: u32,
    pub reading: Reading,
    pub bytes: Option<[u8; 4]>,
    pub output: Level,
}

/// An unsupported peripheral access, refused with its address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnsupportedAccess {
    pub address: u32,
}

/// The Laboratory extension page, deliberately outside the chip register map.
pub const LAB_IO: u32 = 0x7ff0_0000;
/// The registers this virtual run admits: the two converter results, the
/// timer interval, the tick counter, the PWM compare and the output level.
pub const ADMITTED_REGISTERS: [u32; 6] = [
    LAB_IO,
    LAB_IO + 4,
    LAB_IO + 8,
    LAB_IO + 12,
    LAB_IO + 16,
    LAB_IO + 20,
];

/// Refuse an access outside the admitted registers, naming the address.
pub fn admits_access(address: u32) -> std::result::Result<(), UnsupportedAccess> {
    if ADMITTED_REGISTERS.contains(&address) {
        return Ok(());
    }
    Err(UnsupportedAccess { address })
}

/// The virtual bench: a wiper, a converter and one output pin.
#[derive(Clone, Copy, Debug)]
pub struct Bench {
    sequence: u16,
    attached: bool,
    bias_millivolts: Option<u32>,
    output: Level,
}

impl Default for Bench {
    fn default() -> Self {
        Self::new()
    }
}

impl Bench {
    pub const fn new() -> Self {
        Self {
            sequence: 0,
            attached: true,
            bias_millivolts: None,
            output: Level::Low,
        }
    }

    /// Detach the wiper. Readings become unavailable unless an explicit bias
    /// model determines them.
    pub fn detach_wiper(&mut self) {
        self.attached = false;
    }

    pub fn attach_wiper(&mut self) {
        self.attached = true;
        self.bias_millivolts = None;
    }

    /// Declare the bias a detached input settles to. Without this the reading
    /// stays unavailable rather than reading as zero.
    pub fn bias_model(&mut self, millivolts: u32) -> Result<()> {
        convert(millivolts)?;
        self.bias_millivolts = Some(millivolts);
        Ok(())
    }

    /// The last output level the program drove.
    pub fn output(&self) -> Level {
        self.output
    }

    pub fn sequence(&self) -> u16 {
        self.sequence
    }

    /// Sample on request at a wiper voltage. The sequence number advances only
    /// for a determined reading.
    pub fn request(&mut self, millivolts: u32) -> Result<Step> {
        let effective = if self.attached {
            Some(millivolts)
        } else {
            self.bias_millivolts
        };
        let Some(effective) = effective else {
            self.output = Level::Low;
            return Ok(Step {
                sequence: self.sequence,
                millivolts,
                reading: Reading::Unavailable,
                bytes: None,
                output: Level::Low,
            });
        };
        let counts = convert(effective)?;
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or("Bench sequence numbers are exhausted; restart the run")?;
        self.output = output(counts);
        Ok(Step {
            sequence: self.sequence,
            millivolts: effective,
            reading: Reading::Counts(counts),
            bytes: sample(self.sequence, counts),
            output: self.output,
        })
    }

    /// Sample at a fraction of track travel.
    pub fn request_travel(&mut self, numerator: u32, denominator: u32) -> Result<Step> {
        let millivolts = wiper_millivolts(numerator, denominator)?;
        self.request(millivolts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_third_and_two_thirds_travel_give_1365_then_2730() {
        let mut bench = Bench::new();
        let first = bench.request_travel(1, 3).unwrap();
        assert_eq!(first.millivolts, 1100);
        assert_eq!(first.reading, Reading::Counts(1365));
        assert_eq!(first.bytes, Some([0x01, 0x00, 0x55, 0x05]));
        assert_eq!(first.output, Level::Low);
        let second = bench.request_travel(2, 3).unwrap();
        assert_eq!(second.millivolts, 2200);
        assert_eq!(second.reading, Reading::Counts(2730));
        assert_eq!(second.bytes, Some([0x02, 0x00, 0xaa, 0x0a]));
        assert_eq!(second.output, Level::High);
    }

    #[test]
    fn a_detached_wiper_is_unavailable_and_an_unknown_register_names_its_address() {
        let mut bench = Bench::new();
        bench.detach_wiper();
        let step = bench.request(1100).unwrap();
        assert_eq!(step.reading, Reading::Unavailable);
        assert_eq!(step.bytes, None);
        assert_eq!(bench.sequence(), 0);
        bench.bias_model(0).unwrap();
        assert_eq!(bench.request(1100).unwrap().reading, Reading::Counts(0));
        assert!(bench.bias_model(5000).is_err());
        admits_access(LAB_IO).unwrap();
        assert_eq!(
            admits_access(0x6000_4004).unwrap_err(),
            UnsupportedAccess {
                address: 0x6000_4004
            }
        );
        assert!(convert(3301).is_err());
        assert_eq!(sample(1, 4096), None);
    }
}
