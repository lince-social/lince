//! The verified board revision a firmware occurrence binds to (Ailuros 14, "Bind the selected
//! occurrence to the verified board revision, pin map, bus, clock, memory and voltage domains").
//!
//! `board.json` names a board family and the memory it must at least carry. It does not say which
//! revision was bought, which package pin a GPIO leaves the controller on, which connector pin the
//! board brings it out to, which supply domain powers it, or what the board itself already wires
//! to it. Those facts belong to one physical revision, so they live in their own record,
//! [`REVISION`], written by the builder from the board they hold and the documentation for exactly
//! that revision. Nothing here assumes a purchase: no revision is built in, and a record without
//! verification evidence is refused.
//!
//! [`bind`] follows every signal of the pin map through the package pin and the pad to its net and
//! its connector, and explains each conflict by the signal and the object it collides with. It
//! runs while the build is still being described ([`super::c3::build_request`]), so a conflict is
//! explained before anything compiles.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
    Result,
    profile::{BoardProfile, Chip},
};

use super::c3::{PinBindings, PinRole, TargetDescriptor, bindings, descriptor, highest_gpio};
use super::{digest, regular_bytes};

/// The schema a board revision record declares.
pub const REVISION_SCHEMA: &str = "lince.board-revision/1";
/// The record, in the firmware project root beside `board.json` and `pins.json`.
pub const REVISION: &str = "revision.json";

/// The crystal both supported controllers run from. The ESP32-C3 and ESP32-S3 datasheets name a
/// 40 MHz crystal and no other.
pub const CRYSTAL_HZ: u32 = 40_000_000;
/// The supply range of the digital I/O domains on both controllers, in volts (VDD3P3_CPU and
/// VDD3P3_RTC in the datasheets).
pub const IO_VOLTS: (f64, f64) = (3.0, 3.6);

/// One physical board revision, as the builder verified it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    pub schema: String,
    /// The board `target.json` selects.
    pub board: String,
    /// The revision printed on the board or named by its documentation, such as `v1.0`.
    pub revision: String,
    /// The module or bare package the controller sits in, such as `ESP32-C3-MINI-1`.
    pub module: String,
    pub chip: String,
    /// Who verified this record, against which document or photograph. Empty is unverified.
    pub evidence: String,
    /// The crystal the board fits.
    pub crystal_hz: u32,
    /// Flash and PSRAM the module carries.
    pub flash_bytes: u32,
    pub psram_bytes: u32,
    /// Supply domains by name, in volts.
    pub domains: BTreeMap<String, f64>,
    /// Buses the board itself wires to on-board parts, by name, with the GPIOs they occupy.
    pub buses: BTreeMap<String, Vec<u8>>,
    /// Every pad the record describes.
    pub pads: Vec<Pad>,
}

/// One controller pad and where the board takes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pad {
    pub gpio: u8,
    /// The pin number on the module or chip package.
    pub package_pin: u16,
    /// The pad name in the controller datasheet, such as `MTMS` or `GPIO2`.
    pub pad: String,
    /// The supply domain that powers the pad, a key of [`Revision::domains`].
    pub domain: String,
    /// The connector pin the board brings the pad out to, such as `J1.4`. Absent when the pad
    /// stays on the board.
    pub connector: Option<String>,
    /// What the board itself drives or reads on this pad: an LED, a button, a strap.
    pub board_use: Option<String>,
}

/// One signal followed from the source to the connector.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Trace {
    pub signal: String,
    pub role: PinRole,
    pub gpio: u8,
    pub package_pin: u16,
    pub pad: String,
    pub domain: String,
    pub volts: f64,
    pub net: String,
    pub connector: String,
}

/// The board revision an artifact was built for, by its record's label and digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bound {
    /// `<board> <revision>`, for a person reading the artifact.
    pub label: String,
    /// The digest of the record as it was read, so any later edit is a different revision.
    pub sha384: String,
}

fn text(field: &str, value: &str, limit: usize) -> Result<()> {
    if value.trim().is_empty() || value.len() > limit || value.chars().any(char::is_control) {
        return Err(format!(
            "Board revision `{field}` must be non-empty text of at most {limit} bytes"
        ));
    }
    Ok(())
}

impl Revision {
    pub fn label(&self) -> String {
        format!("{} {}", self.board, self.revision)
    }

    /// The record on its own: well formed, verified, and consistent with the controller.
    pub fn validate(&self) -> Result<()> {
        if self.schema != REVISION_SCHEMA {
            return Err(format!(
                "Board revision record must declare `{REVISION_SCHEMA}`"
            ));
        }
        let chip = Chip::parse(&self.chip)?;
        text("board", &self.board, 64)?;
        text("revision", &self.revision, 32)?;
        text("module", &self.module, 64)?;
        if self.evidence.trim().is_empty() {
            return Err(format!(
                "Board revision `{}` is not verified: record who checked it against which \
                 document or photograph of this revision",
                self.label()
            ));
        }
        text("evidence", &self.evidence, 1024)?;
        if self.crystal_hz != CRYSTAL_HZ {
            return Err(format!(
                "The {} runs from a 40 MHz crystal; `{}` records {} Hz",
                chip.id(),
                self.label(),
                self.crystal_hz
            ));
        }
        for (name, volts) in &self.domains {
            text("domain", name, 32)?;
            if !volts.is_finite() || *volts <= 0. || *volts > 5.5 {
                return Err(format!(
                    "Supply domain `{name}` of `{}` records {volts} V",
                    self.label()
                ));
            }
        }
        let mut gpios = BTreeSet::new();
        let mut package_pins = BTreeSet::new();
        let mut connectors = BTreeMap::new();
        for pad in &self.pads {
            text("pad", &pad.pad, 32)?;
            if pad.gpio > highest_gpio(chip) {
                return Err(format!(
                    "`{}` lists GPIO{}, which the {} does not have",
                    self.label(),
                    pad.gpio,
                    chip.id()
                ));
            }
            if !gpios.insert(pad.gpio) {
                return Err(format!(
                    "`{}` lists GPIO{} twice",
                    self.label(),
                    pad.gpio
                ));
            }
            if !package_pins.insert(pad.package_pin) {
                return Err(format!(
                    "`{}` puts two pads on package pin {}",
                    self.label(),
                    pad.package_pin
                ));
            }
            if !self.domains.contains_key(&pad.domain) {
                return Err(format!(
                    "Pad {} of `{}` names supply domain `{}`, which the record does not list",
                    pad.pad,
                    self.label(),
                    pad.domain
                ));
            }
            if let Some(connector) = &pad.connector {
                text("connector", connector, 32)?;
                if let Some(other) = connectors.insert(connector.as_str(), pad.gpio) {
                    return Err(format!(
                        "`{}` brings GPIO{other} and GPIO{} out to the same connector pin {connector}",
                        self.label(),
                        pad.gpio
                    ));
                }
            }
            if let Some(used) = &pad.board_use {
                text("board_use", used, 128)?;
            }
        }
        let mut occupied = BTreeMap::new();
        for (bus, lines) in &self.buses {
            text("bus", bus, 32)?;
            for gpio in lines {
                if !gpios.contains(gpio) {
                    return Err(format!(
                        "Bus `{bus}` of `{}` occupies GPIO{gpio}, which the record lists no pad for",
                        self.label()
                    ));
                }
                if let Some(other) = occupied.insert(*gpio, bus.as_str()) {
                    return Err(format!(
                        "`{}` wires GPIO{gpio} to both bus `{other}` and bus `{bus}`",
                        self.label()
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn sha384(&self) -> Result<String> {
        Ok(digest(
            &serde_json::to_vec(self).map_err(|e| e.to_string())?,
        ))
    }

    pub fn bound(&self) -> Result<Bound> {
        Ok(Bound {
            label: self.label(),
            sha384: self.sha384()?,
        })
    }
}

/// Read [`REVISION`]. A project without one has bound no revision yet, which is not an error.
pub fn read(root: &Path) -> Result<Option<Revision>> {
    let path = root.join(REVISION);
    if !path.exists() {
        return Ok(None);
    }
    let record: Revision = serde_json::from_slice(&regular_bytes(&path, 65536)?)
        .map_err(|_| "Invalid board revision record")?;
    record.validate()?;
    Ok(Some(record))
}

/// Follow every signal through the package pin and the pad to its net and its connector, on one
/// board revision. The first conflict is returned, naming the signal and what it collides with.
pub fn bind(
    profile: &BoardProfile,
    target: &TargetDescriptor,
    pins: &PinBindings,
    revision: &Revision,
) -> Result<Vec<Trace>> {
    revision.validate()?;
    let label = revision.label();
    if revision.board != target.board {
        return Err(format!(
            "The project selects board `{}`; the revision record describes `{}`",
            target.board, revision.board
        ));
    }
    if revision.chip != profile.chip || revision.chip != target.chip {
        return Err(format!(
            "`{label}` carries an {}; the project selects an {}",
            revision.chip, profile.chip
        ));
    }
    if revision.flash_bytes < profile.minimum_flash_bytes {
        return Err(format!(
            "`{label}` carries {} bytes of flash; the board profile needs at least {}",
            revision.flash_bytes, profile.minimum_flash_bytes
        ));
    }
    if profile.psram.is_some() && revision.psram_bytes == 0 {
        return Err(format!(
            "The board profile needs PSRAM; `{label}` carries none"
        ));
    }
    let buses: BTreeMap<u8, &str> = revision
        .buses
        .iter()
        .flat_map(|(bus, lines)| lines.iter().map(move |gpio| (*gpio, bus.as_str())))
        .collect();
    let mut traces = Vec::new();
    for (signal, pin) in &pins.by_signal {
        let pad = revision
            .pads
            .iter()
            .find(|pad| pad.gpio == pin.gpio)
            .ok_or_else(|| {
                format!(
                    "Signal `{signal}` uses GPIO{}, which `{label}` lists no pad for",
                    pin.gpio
                )
            })?;
        let at = format!(
            "GPIO{} (pad {}, package pin {})",
            pin.gpio, pad.pad, pad.package_pin
        );
        if let Some(used) = &pad.board_use {
            return Err(format!(
                "Signal `{signal}` on {at} conflicts with the board's own {used} on `{label}`"
            ));
        }
        if let Some(bus) = buses.get(&pin.gpio) {
            return Err(format!(
                "Signal `{signal}` on {at} is wired to the board's `{bus}` bus on `{label}`"
            ));
        }
        let connector = pad.connector.clone().ok_or_else(|| {
            format!("Signal `{signal}` on {at} reaches no connector on `{label}`")
        })?;
        let volts = revision.domains[&pad.domain];
        if !(IO_VOLTS.0..=IO_VOLTS.1).contains(&volts) {
            return Err(format!(
                "Signal `{signal}` on {at} sits in supply domain `{}` at {volts} V; the {} I/O \
                 pads need {}–{} V",
                pad.domain, revision.chip, IO_VOLTS.0, IO_VOLTS.1
            ));
        }
        let net = pin.net.clone().ok_or_else(|| {
            format!(
                "Signal `{signal}` on {at} reaches connector {connector} but names no net from 10"
            )
        })?;
        traces.push(Trace {
            signal: signal.clone(),
            role: pin.role,
            gpio: pin.gpio,
            package_pin: pad.package_pin,
            pad: pad.pad.clone(),
            domain: pad.domain.clone(),
            volts,
            net,
            connector,
        });
    }
    Ok(traces)
}

/// The binding a build of this project carries, read from its own files.
///
/// A bench exercise — no pin names a net yet and no revision is recorded — binds nothing and
/// builds as before. A pin map that names a net is a wired build, and a wired build needs a
/// verified revision to follow its signals to. A recorded revision is always followed, so its
/// conflicts are explained before compiling.
pub fn binding(root: &Path) -> Result<Option<(Bound, Vec<Trace>)>> {
    let pins = bindings(root)?;
    let Some(revision) = read(root)? else {
        if let Some((signal, _)) = pins.by_signal.iter().find(|(_, pin)| pin.net.is_some()) {
            return Err(format!(
                "Signal `{signal}` names a net, so this is a wired build: record the verified \
                 board revision in {REVISION} before compiling"
            ));
        }
        return Ok(None);
    };
    let traces = bind(&super::board(root)?, &descriptor(root)?, &pins, &revision)?;
    Ok(Some((revision.bound()?, traces)))
}
