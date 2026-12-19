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
//! The record also carries the CPU clock the firmware runs at, the revision of the evidence it was
//! read from, the buses the firmware drives through the board's pins (each line on a pin-map
//! signal), and, for a project with a sheet, the symbol that stands for the board and the name of
//! its connector (Ailuros 02). The Ailuros project's Inspector (`Board binding`) writes it as
//! `firmware/<folder>/revision.json`; a project folder on disk carries it beside `board.json`.
//!
//! [`conflicts`] follows every signal of the pin map through the package pin and the pad to its
//! net and its connector, and collects **every** conflict, each named by the signal and the object
//! it collides with. [`bind`] refuses with all of them. It runs while the build is still being
//! described ([`super::c3::build_request`]), so conflicts are explained before anything compiles;
//! [`check`] answers the same list for Karma's "Check board binding".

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

/// The highest CPU clock a controller's datasheet allows: 160 MHz for the ESP32-C3, 240 MHz for
/// the ESP32-S3.
pub fn max_cpu_hz(chip: Chip) -> u32 {
    match chip {
        Chip::Esp32C3 => 160_000_000,
        Chip::Esp32S3 => 240_000_000,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BusKind {
    I2c,
    Spi,
    Uart,
}

impl BusKind {
    /// The lines a bus of this kind must name.
    fn lines(self) -> &'static [&'static str] {
        match self {
            BusKind::I2c => &["scl", "sda"],
            BusKind::Spi => &["sclk", "mosi", "miso"],
            BusKind::Uart => &["tx", "rx"],
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            BusKind::I2c => "i2c",
            BusKind::Spi => "spi",
            BusKind::Uart => "uart",
        }
    }

    pub fn parse(text: &str) -> Option<BusKind> {
        [BusKind::I2c, BusKind::Spi, BusKind::Uart]
            .into_iter()
            .find(|kind| kind.word() == text)
    }

    /// Whether a pin mapped as `role` can be `line` of a bus of this kind: I²C lines are open
    /// drain (or read), a clock or an output line is driven, a line read is an input.
    fn fits(self, line: &str, role: PinRole) -> bool {
        match (self, line) {
            (BusKind::I2c, _) => matches!(role, PinRole::OpenDrain | PinRole::Input),
            (BusKind::Spi, "sclk") => matches!(role, PinRole::Clock | PinRole::Output),
            (BusKind::Spi, "miso") | (BusKind::Uart, "rx") => role == PinRole::Input,
            _ => role == PinRole::Output,
        }
    }
}

/// One bus the firmware drives through the board's pins, and the pin-map signal on each line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bus {
    /// `i2c0`.
    pub name: String,
    pub kind: BusKind,
    /// Line → signal of `pins.json`: `{"scl": "scl", "sda": "sda"}`.
    pub lines: BTreeMap<String, String>,
}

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
    /// The revision of that document or photograph, from 1.
    pub evidence_revision: u32,
    /// The crystal the board fits.
    pub crystal_hz: u32,
    /// The CPU clock the firmware runs at.
    pub cpu_hz: u32,
    /// Flash and PSRAM the module carries.
    pub flash_bytes: u32,
    pub psram_bytes: u32,
    /// Supply domains by name, in volts.
    pub domains: BTreeMap<String, f64>,
    /// Buses the board itself wires to on-board parts, by name, with the GPIOs they occupy.
    pub buses: BTreeMap<String, Vec<u8>>,
    /// Every pad the record describes.
    pub pads: Vec<Pad>,
    /// Buses the firmware drives through the board's pins, each line on a pin-map signal.
    #[serde(default)]
    pub firmware_buses: Vec<Bus>,
    /// The reference designator of the symbol standing for this board on the project's sheet,
    /// when the project has one: its pin numbers are the package pins.
    #[serde(default)]
    pub symbol: Option<String>,
    /// The connector of the controller's design (Ailuros 02) the board's pads reach, when it has
    /// more than one.
    #[serde(default)]
    pub connector: Option<String>,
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
        if self.evidence_revision == 0 {
            return Err(format!(
                "Board revision `{}` is not verified: name the revision, from 1, of the document \
                 or photograph it was checked against",
                self.label()
            ));
        }
        if self.cpu_hz == 0 || self.cpu_hz > max_cpu_hz(chip) {
            return Err(format!(
                "`{}` records a {} Hz CPU clock; the {} runs at most at {} Hz",
                self.label(),
                self.cpu_hz,
                chip.id(),
                max_cpu_hz(chip)
            ));
        }
        if let Some(symbol) = &self.symbol {
            text("symbol", symbol, 32)?;
        }
        if let Some(connector) = &self.connector {
            text("connector", connector, 32)?;
        }
        let mut names = BTreeSet::new();
        for bus in &self.firmware_buses {
            text("bus", &bus.name, 32)?;
            if !names.insert(bus.name.as_str()) {
                return Err(format!("`{}` names bus `{}` twice", self.label(), bus.name));
            }
            let lines = bus.kind.lines();
            for line in lines {
                if !bus.lines.contains_key(*line) {
                    return Err(format!(
                        "Bus `{}` is {}: name the signal on its {line} line",
                        bus.name,
                        bus.kind.word()
                    ));
                }
            }
            if let Some(extra) = bus.lines.keys().find(|l| !lines.contains(&l.as_str())) {
                return Err(format!(
                    "Bus `{}` is {}, which has no {extra} line",
                    bus.name,
                    bus.kind.word()
                ));
            }
        }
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

    /// A record from its bytes, wherever they are kept, validated.
    pub fn parse(bytes: &[u8]) -> Result<Revision> {
        if bytes.len() > 65536 {
            return Err("A board revision record exceeds 64 KiB".into());
        }
        let record: Revision =
            serde_json::from_slice(bytes).map_err(|_| "Invalid board revision record")?;
        record.validate()?;
        Ok(record)
    }

    /// The record's bytes. Validation happens first, so an unverified record is never written.
    pub fn bytes(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// One line a builder reads: what is bound, and from where.
    pub fn line(&self) -> String {
        format!(
            "{} ({}, {}){} · {} MiB flash, {} · {} MHz crystal, {} MHz CPU · {} domain(s), {} \
             pad(s), {} firmware bus(es) · verified by {}, revision {}",
            self.label(),
            self.module,
            self.chip,
            self.symbol
                .as_ref()
                .map(|symbol| format!(" as {symbol}"))
                .unwrap_or_default(),
            self.flash_bytes / (1024 * 1024),
            if self.psram_bytes == 0 {
                "no PSRAM".to_owned()
            } else {
                format!("{} MiB PSRAM", self.psram_bytes / (1024 * 1024))
            },
            self.crystal_hz / 1_000_000,
            self.cpu_hz / 1_000_000,
            self.domains.len(),
            self.pads.len(),
            self.firmware_buses.len(),
            self.evidence,
            self.evidence_revision
        )
    }
}

/// Read [`REVISION`]. A project without one has bound no revision yet, which is not an error.
pub fn read(root: &Path) -> Result<Option<Revision>> {
    let path = root.join(REVISION);
    if !path.exists() {
        return Ok(None);
    }
    Revision::parse(&regular_bytes(&path, 65536)?).map(Some)
}

/// Follow every signal through the package pin and the pad to its net and its connector, on one
/// board revision, and collect every conflict, each naming the signal or the record and what it
/// collides with. The traces are the signals followed without a conflict. `Err` only when the
/// record itself is unusable ([`Revision::validate`]).
pub fn conflicts(
    profile: &BoardProfile,
    target: &TargetDescriptor,
    pins: &PinBindings,
    revision: &Revision,
) -> Result<(Vec<Trace>, Vec<String>)> {
    revision.validate()?;
    let label = revision.label();
    let mut found = Vec::new();
    if revision.board != target.board {
        found.push(format!(
            "The project selects board `{}`; the revision record describes `{}`",
            target.board, revision.board
        ));
    }
    if revision.chip != profile.chip || revision.chip != target.chip {
        found.push(format!(
            "`{label}` carries an {}; the project selects an {}",
            revision.chip, profile.chip
        ));
    }
    if revision.flash_bytes < profile.minimum_flash_bytes {
        found.push(format!(
            "`{label}` carries {} bytes of flash; the board profile needs at least {}",
            revision.flash_bytes, profile.minimum_flash_bytes
        ));
    }
    if profile.psram.is_some() && revision.psram_bytes == 0 {
        found.push(format!(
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
        let Some(pad) = revision.pads.iter().find(|pad| pad.gpio == pin.gpio) else {
            found.push(unlisted(signal, pin.gpio, &label));
            continue;
        };
        let before = found.len();
        let at = format!(
            "GPIO{} (pad {}, package pin {})",
            pin.gpio, pad.pad, pad.package_pin
        );
        if let Some(used) = &pad.board_use {
            found.push(format!(
                "Signal `{signal}` on {at} conflicts with the board's own {used} on `{label}`"
            ));
        }
        if let Some(bus) = buses.get(&pin.gpio) {
            found.push(format!(
                "Signal `{signal}` on {at} is wired to the board's `{bus}` bus on `{label}`"
            ));
        }
        if pad.connector.is_none() {
            found.push(format!(
                "Signal `{signal}` on {at} reaches no connector on `{label}`"
            ));
        }
        let volts = revision.domains[&pad.domain];
        if !(IO_VOLTS.0..=IO_VOLTS.1).contains(&volts) {
            found.push(format!(
                "Signal `{signal}` on {at} sits in supply domain `{}` at {volts} V; the {} I/O \
                 pads need {}–{} V",
                pad.domain, revision.chip, IO_VOLTS.0, IO_VOLTS.1
            ));
        }
        if pin.net.is_none() {
            found.push(format!(
                "Signal `{signal}` on {at} reaches connector {} but names no net from 10",
                pad.connector.as_deref().unwrap_or("none")
            ));
        }
        if let (true, Some(connector), Some(net)) =
            (found.len() == before, &pad.connector, &pin.net)
        {
            traces.push(Trace {
                signal: signal.clone(),
                role: pin.role,
                gpio: pin.gpio,
                package_pin: pad.package_pin,
                pad: pad.pad.clone(),
                domain: pad.domain.clone(),
                volts,
                net: net.clone(),
                connector: connector.clone(),
            });
        }
    }
    let mut used: BTreeMap<&str, &str> = BTreeMap::new();
    for bus in &revision.firmware_buses {
        for (line, signal) in &bus.lines {
            let Some(pin) = pins.by_signal.get(signal) else {
                found.push(format!(
                    "Bus `{}` puts its {line} line on `{signal}`, which the pin map does not have",
                    bus.name
                ));
                continue;
            };
            if let Some(other) = used.insert(signal.as_str(), bus.name.as_str()) {
                found.push(format!(
                    "Signal `{signal}` is a line of two buses, `{other}` and `{}`",
                    bus.name
                ));
            }
            if !bus.kind.fits(line, pin.role) {
                found.push(format!(
                    "Signal `{signal}` is the {line} line of `{}` ({}) but is mapped as {:?}",
                    bus.name,
                    bus.kind.word(),
                    pin.role
                ));
            }
        }
    }
    Ok((traces, found))
}

/// The conflict of a signal whose GPIO the record lists no pad for.
pub fn unlisted(signal: &str, gpio: u8, label: &str) -> String {
    format!("Signal `{signal}` uses GPIO{gpio}, which `{label}` lists no pad for")
}

/// Every signal followed to its connector on one board revision, or every conflict, explained
/// together ([`conflicts`]).
pub fn bind(
    profile: &BoardProfile,
    target: &TargetDescriptor,
    pins: &PinBindings,
    revision: &Revision,
) -> Result<Vec<Trace>> {
    let (traces, found) = conflicts(profile, target, pins, revision)?;
    if found.is_empty() {
        Ok(traces)
    } else {
        Err(found.join("\n"))
    }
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

/// Every conflict of the project at `root` with its recorded revision, for Karma's "Check board
/// binding": `Ok(None)` when no revision is recorded yet.
pub fn check(root: &Path) -> Result<Option<(Revision, Vec<String>)>> {
    let Some(revision) = read(root)? else {
        return Ok(None);
    };
    let (_, found) = conflicts(
        &super::board(root)?,
        &descriptor(root)?,
        &bindings(root)?,
        &revision,
    )?;
    Ok(Some((revision, found)))
}

/// Supply domains as a builder types them, `;` between domains: `VDD3P3_CPU 3.3; VDD_SPI 1.8`.
pub fn parse_domains(text: &str) -> Result<BTreeMap<String, f64>> {
    let mut domains = BTreeMap::new();
    for entry in text.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let mut words = entry.split_whitespace();
        let (Some(name), Some(volts), None) = (words.next(), words.next(), words.next()) else {
            return Err(format!(
                "`{entry}` is not a supply domain: a name and its volts, such as VDD3P3_CPU 3.3"
            ));
        };
        let volts: f64 = volts
            .parse()
            .map_err(|_| format!("`{volts}` is not a number of volts"))?;
        if domains.insert(name.to_owned(), volts).is_some() {
            return Err(format!("Supply domain `{name}` is given twice"));
        }
    }
    Ok(domains)
}

/// GPIOs as a builder types them: single numbers and ranges, `5,6` or `12-17`.
fn parse_gpios(text: &str) -> Result<Vec<u8>> {
    let mut gpios = Vec::new();
    for part in text.split(',') {
        let (low, high) = part.split_once('-').unwrap_or((part, part));
        let (Ok(low), Ok(high)) = (low.parse::<u8>(), high.parse::<u8>()) else {
            return Err(format!("`{part}` is not a GPIO or a range such as 12-17"));
        };
        if low > high {
            return Err(format!("The range {part} runs backwards"));
        }
        gpios.extend(low..=high);
    }
    Ok(gpios)
}

/// The board's own buses as a builder types them, `;` between buses: `flash 12-17; i2c0 5,6`.
pub fn parse_board_buses(text: &str) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut buses = BTreeMap::new();
    for entry in text.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let mut words = entry.split_whitespace();
        let (Some(name), Some(gpios), None) = (words.next(), words.next(), words.next()) else {
            return Err(format!(
                "`{entry}` is not a board bus: a name and its GPIOs, such as i2c0 5,6"
            ));
        };
        if buses.insert(name.to_owned(), parse_gpios(gpios)?).is_some() {
            return Err(format!("Board bus `{name}` is given twice"));
        }
    }
    Ok(buses)
}

/// Pads as a builder types them, `;` between pads: the GPIO, the package pin, the datasheet pad
/// name, the supply domain, the connector pin (`-` when the pad stays on the board) and, after
/// them, what the board itself does with it: `3 8 GPIO3 VDD3P3_CPU J1.5; 9 15 GPIO9 VDD3P3_CPU
/// J3.5 BOOT button`.
pub fn parse_pads(text: &str) -> Result<Vec<Pad>> {
    let mut pads = Vec::new();
    for entry in text.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let mut words = entry.split_whitespace();
        let (Some(gpio), Some(package_pin), Some(pad), Some(domain), Some(connector)) = (
            words.next(),
            words.next(),
            words.next(),
            words.next(),
            words.next(),
        ) else {
            return Err(format!(
                "`{entry}` is not a pad: GPIO, package pin, pad, domain and connector pin (- for \
                 none), such as 3 8 GPIO3 VDD3P3_CPU J1.5"
            ));
        };
        let gpio: u8 = gpio
            .trim_start_matches("GPIO")
            .parse()
            .map_err(|_| format!("`{gpio}` is not a GPIO number"))?;
        let package_pin: u16 = package_pin
            .parse()
            .map_err(|_| format!("`{package_pin}` is not a package pin number"))?;
        let board_use = words.collect::<Vec<_>>().join(" ");
        pads.push(Pad {
            gpio,
            package_pin,
            pad: pad.to_owned(),
            domain: domain.to_owned(),
            connector: (connector != "-").then(|| connector.to_owned()),
            board_use: (!board_use.is_empty()).then_some(board_use),
        });
    }
    Ok(pads)
}

/// Firmware buses as a builder types them, `;` between buses: `i2c0 i2c scl=scl sda=sda`, the
/// name, the kind and each line's pin-map signal.
pub fn parse_buses(text: &str) -> Result<Vec<Bus>> {
    let mut buses = Vec::new();
    for entry in text.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let mut words = entry.split_whitespace();
        let (Some(name), Some(kind)) = (words.next(), words.next()) else {
            return Err(format!(
                "`{entry}` is not a bus: name, kind and lines, such as i2c0 i2c scl=scl sda=sda"
            ));
        };
        let kind = BusKind::parse(kind)
            .ok_or_else(|| format!("`{kind}` is not a bus kind: i2c, spi or uart"))?;
        let mut lines = BTreeMap::new();
        for line in words {
            let (line, signal) = line
                .split_once('=')
                .ok_or_else(|| format!("`{line}` is not line=signal, such as scl=scl"))?;
            lines.insert(line.to_owned(), signal.to_owned());
        }
        buses.push(Bus {
            name: name.to_owned(),
            kind,
            lines,
        });
    }
    Ok(buses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::c3::{self, Pin};

    /// A record as a builder types it, for one board in hand (the values are the test's own).
    fn typed() -> Revision {
        Revision {
            schema: REVISION_SCHEMA.into(),
            board: c3::BOARD.into(),
            revision: "v1.0".into(),
            module: "ESP32-C3-MINI-1".into(),
            chip: "esp32c3".into(),
            evidence: "board silkscreen and its v1.0 schematic".into(),
            evidence_revision: 1,
            crystal_hz: 40_000_000,
            cpu_hz: 160_000_000,
            flash_bytes: 4 * 1024 * 1024,
            psram_bytes: 0,
            domains: parse_domains("VDD3P3_CPU 3.3; VDD_SPI 1.8").unwrap(),
            buses: BTreeMap::new(),
            pads: parse_pads(
                "3 8 GPIO3 VDD3P3_CPU J1.5; 4 9 MTMS VDD3P3_CPU J3.11; 5 10 MTDI VDD3P3_CPU J3.10; \
                 8 14 GPIO8 VDD3P3_CPU J3.6; 9 15 GPIO9 VDD3P3_CPU J3.5 BOOT button",
            )
            .unwrap(),
            firmware_buses: parse_buses("i2c0 i2c scl=scl sda=sda").unwrap(),
            symbol: Some("U1".into()),
            connector: None,
        }
    }

    fn pins(sda: PinRole, indicator: u8) -> PinBindings {
        let pin = |gpio, role, net: &str| Pin {
            gpio,
            net: Some(net.to_owned()),
            role,
        };
        PinBindings {
            by_signal: BTreeMap::from([
                ("scl".to_owned(), pin(4, PinRole::OpenDrain, "SCL")),
                ("sda".to_owned(), pin(5, sda, "SDA")),
                ("indicator".to_owned(), pin(indicator, PinRole::Output, "LAMP")),
            ]),
        }
    }

    fn profile() -> BoardProfile {
        crate::profile::builtin(crate::profile::C3_BOARD).unwrap()
    }

    /// What a builder types reads as the record's own fields, and a malformed entry is named.
    #[test]
    fn typed_domains_pads_and_buses_read() {
        let record = typed();
        assert_eq!(record.domains["VDD_SPI"], 1.8);
        assert_eq!(
            parse_board_buses("flash 12-17; i2c 5,6").unwrap()["flash"],
            vec![12, 13, 14, 15, 16, 17]
        );
        assert_eq!(record.pads[0].connector.as_deref(), Some("J1.5"));
        assert_eq!(record.pads[4].board_use.as_deref(), Some("BOOT button"));
        assert_eq!(parse_pads("2 6 GPIO2 VDD3P3_CPU -").unwrap()[0].connector, None);
        assert_eq!(record.firmware_buses[0].lines["sda"], "sda");
        assert!(parse_pads("3 8 GPIO3").unwrap_err().contains("is not a pad"));
        assert!(parse_board_buses("flash 17-12").unwrap_err().contains("backwards"));
        assert!(parse_domains("VDD 3.3; VDD 1.8").unwrap_err().contains("twice"));
        assert!(parse_buses("can0 can tx=a").unwrap_err().contains("not a bus kind"));
        assert_eq!(Revision::parse(&record.bytes().unwrap()).unwrap(), record);
    }

    /// A matching record has no conflict. A record that disagrees in many ways explains every
    /// way at once, by name: a GPIO with no pad, the board's own button, an I²C line mapped
    /// push-pull, too little flash and another board; `bind` refuses with all of them.
    #[test]
    fn every_conflict_is_collected_before_compiling() {
        let target = TargetDescriptor::default();
        let (traces, found) =
            conflicts(&profile(), &target, &pins(PinRole::OpenDrain, 8), &typed()).unwrap();
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(traces.len(), 3);

        let mut other = typed();
        other.flash_bytes = 2 * 1024 * 1024;
        other.board = "esp32-c3-supermini".into();
        let (traces, found) =
            conflicts(&profile(), &target, &pins(PinRole::Output, 9), &other).unwrap();
        for expected in [
            "The project selects board `esp32-c3-devkitm-1`; the revision record describes \
             `esp32-c3-supermini`",
            "carries 2097152 bytes of flash; the board profile needs at least 4194304",
            "Signal `indicator` on GPIO9 (pad GPIO9, package pin 15) conflicts with the board's \
             own BOOT button",
            "Signal `sda` is the sda line of `i2c0` (i2c) but is mapped as Output",
        ] {
            assert!(found.iter().any(|c| c.contains(expected)), "{expected}: {found:?}");
        }
        assert_eq!(found.len(), 4, "{found:?}");
        assert_eq!(traces.len(), 2, "scl and sda still reach their connectors");
        let refused = bind(&profile(), &target, &pins(PinRole::Output, 9), &other).unwrap_err();
        assert_eq!(refused.lines().count(), 4, "{refused}");

        let (_, found) =
            conflicts(&profile(), &target, &pins(PinRole::OpenDrain, 10), &typed()).unwrap();
        assert_eq!(
            found,
            ["Signal `indicator` uses GPIO10, which `esp32-c3-devkitm-1 v1.0` lists no pad for"]
        );
    }

    /// The record itself: unverified without the evidence's revision, a CPU clock above the
    /// chip's and a bus missing a line are refused by name.
    #[test]
    fn an_unverified_or_impossible_record_is_refused() {
        let mut unsourced = typed();
        unsourced.evidence_revision = 0;
        assert!(unsourced.validate().unwrap_err().contains("is not verified"));
        let mut fast = typed();
        fast.cpu_hz = 240_000_000;
        assert!(fast.validate().unwrap_err().contains("runs at most at 160000000 Hz"));
        let mut half = typed();
        half.firmware_buses[0].lines.remove("sda");
        assert!(half.validate().unwrap_err().contains("name the signal on its sda line"));
    }

    /// What Karma's "Check board binding" answers for a project folder: nothing before a record,
    /// then every conflict of the starter pin map with it.
    #[test]
    fn a_project_folder_is_checked_against_its_revision() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("head");
        c3::export(&root, crate::profile::C3_BOARD).unwrap();
        assert_eq!(check(&root).unwrap(), None);
        let mut record = typed();
        record.firmware_buses.clear();
        std::fs::write(root.join(REVISION), record.bytes().unwrap()).unwrap();
        let (read, found) = check(&root).unwrap().expect("a record");
        assert_eq!(read, record);
        // The starter map names no net, so each of its three signals is explained; GPIO3, 4 and
        // 8 all have pads.
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found.iter().all(|c| c.contains("names no net from 10")), "{found:?}");
    }
}
