//! The computer assembled from modules (Ailuros 15, **System** and **Plan exchange**).
//!
//! **One inventory from three owners** ([`inventory`]). Each placement of the assembly is joined
//! by its name across what the project already keeps:
//!
//! - the **device bound there** in 03 (`bench/devices.json`): its unit, profile, Karma device or
//!   camera, session and the observations the placement expects ([`crate::bench_devices`]);
//! - the **identities installed there** in 14 (`firmware/<folder>/installation.json` and
//!   `enrollment.json`): the chip, its MAC, the installed artifact and the enrolled device
//!   ([`crate::firmware_records`]);
//! - the **power limits** of 12 (`bench/power.json`): the part of the supply network the module
//!   is, stated in this record ([`PowerLink`]) and read with its demand, idle draw, startup peak,
//!   least rail and current limits, an unstated one said as unknown.
//!
//! **This record keeps what no other owner does** ([`SystemRecord`], `assembly/system.json`): the
//! host the project runs on, which power part each placement is, the services and where each
//! runs, and a proposed exchange. It names no key, token, grant or credential.
//!
//! **Each module is an independently replaceable part** ([`Part`]): a host, removable storage, a
//! display, a sensor head, a network adapter or a drive controller, described by its processor
//! architecture, usable memory, what it boots from, its storage capacity, its drivers, its link
//! capabilities and whether it keeps running when the host stops. A fact nobody stated is shown
//! as unknown, never assumed.
//!
//! **Nothing goes offline unannounced** ([`offline`]). Before a unit is taken offline its loss is
//! previewed: its own observations; every module the power network feeds through it, found from
//! the 12 account's converters and source; and every service that runs on, or needs, any of them.
//! A consequence the project cannot work out (no power account) is said as unknown.

pub mod placement;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
pub use ailuros_protocol::modules::Requirement;

use lince_ailuros_package::manifest::Role;

use crate::bench_devices::{self, Binding, Interface, Profile};
use crate::firmware_records::{self, Enrollment, Installation};
use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::power::account::Account;
use crate::power::record::{Figure, PowerRecord};
use crate::session::Session;
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId};

/// The record's package path.
pub const PATH: &str = "assembly/system.json";
/// The schema this build reads and writes.
pub const SCHEMA: &str = "lince.system/1";
/// What a part boots from when it needs no other part: the firmware it holds itself.
pub const OWN_FIRMWARE: &str = "own firmware";
/// Where a service runs when it runs on the host rather than on a module.
pub const HOST: &str = "host";

/// The most services, and the most power links, one record may state.
const MAX_ROWS: usize = 1024;
/// The longest name a record keeps.
const MAX_NAME: usize = 200;

fn refuse(why: String) -> Error {
    Error::Refused(format!("{PATH}: {why}"))
}

fn name(what: &str, text: &str) -> Result<String, Error> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_NAME || text.chars().any(char::is_control) {
        return Err(refuse(format!(
            "{what} is one line of 1 to {MAX_NAME} characters"
        )));
    }
    Ok(text.to_owned())
}

/// The computer the project runs on, as the builder states it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Host {
    pub name: String,
    /// Its processor architecture, as Rust names it: `x86_64`, `riscv64`, `aarch64`.
    pub architecture: String,
    /// Its operating system, as Rust names it: `linux`, `macos`.
    pub os: String,
}

/// Which part of the supply network (12) a placement's module is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerLink {
    pub placement: String,
    /// A load, converter or source part of `bench/power.json`.
    pub part: String,
}

/// One service and where it runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub service: String,
    /// [`HOST`], or the placement of the module it runs on.
    pub runs_on: String,
    /// The placements whose modules it cannot work without.
    #[serde(default)]
    pub needs: Vec<String>,
}

/// What kind of replaceable part a module is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PartKind {
    Host,
    RemovableStorage,
    Display,
    SensorHead,
    NetworkAdapter,
    DriveController,
}

impl PartKind {
    pub const ALL: [PartKind; 6] = [
        PartKind::Host,
        PartKind::RemovableStorage,
        PartKind::Display,
        PartKind::SensorHead,
        PartKind::NetworkAdapter,
        PartKind::DriveController,
    ];

    /// Its name, as the record and the controls write it.
    pub fn id(self) -> &'static str {
        match self {
            PartKind::Host => "host",
            PartKind::RemovableStorage => "removable-storage",
            PartKind::Display => "display",
            PartKind::SensorHead => "sensor-head",
            PartKind::NetworkAdapter => "network-adapter",
            PartKind::DriveController => "drive-controller",
        }
    }

    /// The kind named `id`.
    pub fn parse(id: &str) -> Result<PartKind, Error> {
        PartKind::ALL
            .into_iter()
            .find(|k| k.id() == id.trim())
            .ok_or_else(|| {
                let ids: Vec<&str> = PartKind::ALL.iter().map(|k| k.id()).collect();
                refuse(format!("{id:?} is no kind of part: {}", ids.join(", ")))
            })
    }
}

/// One module described as an independently replaceable part. `None` and an empty list are
/// unknown, and are shown as unknown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub placement: String,
    pub kind: PartKind,
    /// Its processor architecture, as Rust names it; a part with no processor states `none`.
    #[serde(default)]
    pub architecture: Option<String>,
    /// Its usable memory, bytes.
    #[serde(default)]
    pub memory_bytes: Option<u64>,
    /// What it needs to boot: the placements of other parts, or [`OWN_FIRMWARE`].
    #[serde(default)]
    pub boot: Vec<String>,
    /// Its storage capacity, bytes.
    #[serde(default)]
    pub storage_bytes: Option<u64>,
    /// The drivers it needs on the host, by name.
    #[serde(default)]
    pub drivers: Vec<String>,
    /// Its link capabilities: `USB 2.0 480 Mbit/s`, `Wi-Fi 802.11n`, `UART 115200`.
    #[serde(default)]
    pub links: Vec<String>,
    /// Whether it keeps running when the host stops; `None` is unknown.
    #[serde(default)]
    pub keeps_running: Option<bool>,
    /// Where the description came from.
    pub source: String,
}

impl Part {
    /// The description in words, each unknown fact said as unknown.
    pub fn text(&self) -> String {
        let or = |v: Option<String>| v.unwrap_or_else(|| "unknown".to_owned());
        let list = |l: &[String]| {
            if l.is_empty() {
                "unknown".to_owned()
            } else {
                l.join(", ")
            }
        };
        format!(
            "{} · architecture {} · memory {} · boots from {} · storage {} · drivers {} · links              {} · {} · ({})",
            self.kind.id(),
            or(self.architecture.clone()),
            or(self.memory_bytes.map(bytes)),
            list(&self.boot),
            or(self.storage_bytes.map(bytes)),
            list(&self.drivers),
            list(&self.links),
            match self.keeps_running {
                Some(true) => "keeps running when the host stops",
                Some(false) => "stops when the host stops",
                None => "whether it keeps running without the host is unknown",
            },
            self.source
        )
    }
}

/// A byte count in words: `8 GiB`, `512 KiB`, `300 B`.
fn bytes(n: u64) -> String {
    const UNITS: [(&str, u64); 4] = [
        ("TiB", 1 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ];
    for (unit, size) in UNITS {
        if n >= size {
            let value = n as f64 / size as f64;
            return format!("{} {unit}", (value * 100.0).round() / 100.0);
        }
    }
    format!("{n} B")
}

/// A proposed replacement, planned with the power off.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exchange {
    /// The placement whose module goes out.
    pub outgoing: String,
    /// The serial of the unit that comes in.
    pub incoming_unit: String,
    /// The profile of the unit that comes in, as 03 names profiles.
    pub incoming_profile: String,
    pub reason: String,
}

/// `assembly/system.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemRecord {
    pub schema: String,
    #[serde(default)]
    pub host: Option<Host>,
    /// In placement order.
    #[serde(default)]
    pub power: Vec<PowerLink>,
    /// In service order.
    #[serde(default)]
    pub services: Vec<Service>,
    #[serde(default)]
    pub exchange: Option<Exchange>,
    /// In placement order.
    #[serde(default)]
    pub parts: Vec<Part>,
    /// A description of the sockets on the intended computer, never a grant.
    #[serde(default)]
    pub sockets: Vec<Requirement>,
    #[serde(default)]
    pub execution: placement::Plan,
}

impl Default for SystemRecord {
    fn default() -> SystemRecord {
        SystemRecord {
            schema: SCHEMA.to_owned(),
            host: None,
            power: Vec::new(),
            services: Vec::new(),
            exchange: None,
            parts: Vec::new(),
            sockets: Vec::new(),
            execution: placement::Plan::default(),
        }
    }
}

/// The profile 03 names `id`.
pub fn profile(id: &str) -> Result<Profile, Error> {
    serde_json::from_value(serde_json::Value::String(id.trim().to_owned())).map_err(|_| {
        refuse(format!(
            "{id:?} is no device profile: usb-camera, esp32c3, esp32s3 or goouuu-esp32s3-cam-v1.5"
        ))
    })
}

impl SystemRecord {
    /// The record `bytes` hold, or an empty one when the project has none yet.
    pub fn read(bytes: Option<&[u8]>) -> Result<SystemRecord, Error> {
        let Some(bytes) = bytes else {
            return Ok(SystemRecord::default());
        };
        let record: SystemRecord =
            serde_json::from_slice(bytes).map_err(|e| refuse(format!("does not read: {e}")))?;
        if record.schema != SCHEMA {
            return Err(refuse(format!(
                "declares {:?}; this build reads {SCHEMA}",
                record.schema
            )));
        }
        record.validate()?;
        Ok(record)
    }

    pub fn bytes(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let mut out = serde_json::to_vec_pretty(self)
            .map_err(|e| refuse(format!("cannot be written: {e}")))?;
        out.push(b'\n');
        Ok(out)
    }

    /// Every name is plain text, each placement linked to one power part, each service stated
    /// once, and an exchange names a known profile.
    pub fn validate(&self) -> Result<(), Error> {
        ailuros_protocol::modules::validate(&self.sockets).map_err(refuse)?;
        self.execution.validate(self)?;
        let mut described = BTreeSet::new();
        for part in &self.parts {
            name("a part's placement", &part.placement)?;
            if part.placement == HOST || !described.insert(part.placement.as_str()) {
                return Err(refuse(format!(
                    "placement {} is described twice, or is the word host",
                    part.placement
                )));
            }
            if let Some(a) = &part.architecture {
                name("an architecture", a)?;
            }
            for text in part.boot.iter().chain(&part.drivers).chain(&part.links) {
                name("a boot dependency, driver or link", text)?;
            }
            if part.memory_bytes == Some(0) || part.storage_bytes == Some(0) {
                return Err(refuse(format!(
                    "{}: a stated memory or storage is more than nothing; leave it unknown instead",
                    part.placement
                )));
            }
            name("where the description came from", &part.source)?;
        }
        if self.power.len() > MAX_ROWS
            || self.services.len() > MAX_ROWS
            || self.parts.len() > MAX_ROWS
        {
            return Err(refuse(format!(
                "states more than {MAX_ROWS} services or power links"
            )));
        }
        if let Some(host) = &self.host {
            name("the host's name", &host.name)?;
            name("the host's architecture", &host.architecture)?;
            name("the host's operating system", &host.os)?;
        }
        let mut placements = BTreeSet::new();
        for link in &self.power {
            name("a placement", &link.placement)?;
            name("a power part", &link.part)?;
            if link.placement == HOST || !placements.insert(link.placement.as_str()) {
                return Err(refuse(format!(
                    "placement {} is linked to a power part twice, or is the host",
                    link.placement
                )));
            }
        }
        let mut services = BTreeSet::new();
        for s in &self.services {
            name("a service", &s.service)?;
            name("where a service runs", &s.runs_on)?;
            if !services.insert(s.service.as_str()) {
                return Err(refuse(format!("service {} is stated twice", s.service)));
            }
            for need in &s.needs {
                name("a placement a service needs", need)?;
            }
        }
        if let Some(x) = &self.exchange {
            name("the outgoing placement", &x.outgoing)?;
            name("the incoming unit", &x.incoming_unit)?;
            name("the reason for the exchange", &x.reason)?;
            profile(&x.incoming_profile)?;
            if x.outgoing == HOST {
                return Err(refuse(
                    "a host exchange is a transfer of the Cell's writer, not a module exchange"
                        .to_owned(),
                ));
            }
        }
        Ok(())
    }

    fn with(&self, change: impl FnOnce(&mut SystemRecord)) -> Result<SystemRecord, Error> {
        let mut next = self.clone();
        change(&mut next);
        next.validate()?;
        Ok(next)
    }

    /// States the host.
    pub fn set_host(&mut self, host: Host) -> Result<(), Error> {
        let host = Host {
            name: name("the host's name", &host.name)?,
            architecture: name("the host's architecture", &host.architecture)?,
            os: name("the host's operating system", &host.os)?,
        };
        *self = self.with(|r| r.host = Some(host))?;
        Ok(())
    }

    /// Links `placement` to the power part `part`, replacing an earlier link.
    pub fn link_power(&mut self, placement: &str, part: &str) -> Result<(), Error> {
        let link = PowerLink {
            placement: name("a placement", placement)?,
            part: name("a power part", part)?,
        };
        *self = self.with(|r| {
            r.power.retain(|l| l.placement != link.placement);
            r.power.push(link);
            r.power.sort_by(|a, b| a.placement.cmp(&b.placement));
        })?;
        Ok(())
    }

    /// Assigns `service` to run on `runs_on`, replacing an earlier assignment of it.
    pub fn assign(&mut self, service: Service) -> Result<(), Error> {
        let service = Service {
            service: name("a service", &service.service)?,
            runs_on: name("where a service runs", &service.runs_on)?,
            needs: service
                .needs
                .iter()
                .map(|n| name("a placement a service needs", n))
                .collect::<Result<Vec<_>, Error>>()?,
        };
        *self = self.with(|r| {
            r.services.retain(|s| s.service != service.service);
            r.services.push(service);
            r.services.sort_by(|a, b| a.service.cmp(&b.service));
        })?;
        Ok(())
    }

    /// Removes `service`. Refused when no such service is stated.
    pub fn unassign(&mut self, service: &str) -> Result<(), Error> {
        if !self.services.iter().any(|s| s.service == service.trim()) {
            return Err(refuse(format!("states no service {:?}", service.trim())));
        }
        *self = self.with(|r| {
            r.services.retain(|s| s.service != service.trim());
            r.execution.demand.remove(service.trim());
        })?;
        Ok(())
    }

    /// Proposes `exchange`, replacing an earlier proposal.
    pub fn plan(&mut self, exchange: Exchange) -> Result<(), Error> {
        *self = self.with(|r| r.exchange = Some(exchange))?;
        Ok(())
    }

    /// Describes the module at `part.placement` as a replaceable part, replacing an earlier
    /// description of it.
    pub fn describe(&mut self, part: Part) -> Result<(), Error> {
        let clean = |l: Vec<String>| -> Vec<String> {
            l.into_iter()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        };
        let part = Part {
            placement: part.placement.trim().to_owned(),
            architecture: part
                .architecture
                .map(|a| a.trim().to_owned())
                .filter(|a| !a.is_empty()),
            boot: clean(part.boot),
            drivers: clean(part.drivers),
            links: clean(part.links),
            source: part.source.trim().to_owned(),
            ..part
        };
        *self = self.with(|r| {
            r.parts.retain(|p| p.placement != part.placement);
            r.parts.push(part);
            r.parts.sort_by(|a, b| a.placement.cmp(&b.placement));
        })?;
        Ok(())
    }

    /// Withdraws the proposal.
    pub fn withdraw(&mut self) {
        self.exchange = None;
    }
}

/// One module of the assembly, by its placement, joined across 03, 14 and 12.
#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub placement: String,
    /// The device bound there (03).
    pub binding: Option<Binding>,
    /// What the placement expects of whatever unit stands in it (03).
    pub interface: Option<Interface>,
    /// What was installed on it (14), by record path.
    pub installations: Vec<(String, Installation)>,
    /// Which unit was enrolled there (14), by record path.
    pub enrollments: Vec<(String, Enrollment)>,
    /// The power part it is (12) and its limits in words, unknown ones said as unknown.
    pub power: Option<(String, Vec<String>)>,
    /// It as a replaceable part: host, storage, display, sensor head, adapter or controller.
    pub part: Option<Part>,
    /// What does not fit together: a power part the record does not state, firmware with no
    /// bound device.
    pub findings: Vec<String>,
}

impl Module {
    /// The module in one line.
    pub fn line(&self) -> String {
        let mut parts = vec![self.placement.clone()];
        parts.push(self.part.as_ref().map_or_else(
            || "not described as a replaceable part".to_owned(),
            Part::text,
        ));
        match &self.binding {
            Some(b) => parts.push(format!(
                "unit {} ({}, {}{}, session {})",
                b.unit,
                b.profile.id(),
                match (&b.device, &b.camera) {
                    (Some(device), _) => format!("Karma device {device}"),
                    (None, Some(camera)) => format!("camera {camera}"),
                    (None, None) => "no device named".to_owned(),
                },
                b.signal
                    .as_ref()
                    .map_or_else(String::new, |s| format!(", signal {s}")),
                b.session
            )),
            None => parts.push("no device bound".to_owned()),
        }
        if let Some(i) = &self.interface {
            parts.push(format!(
                "expects {} {} at most {} ms old",
                kind(i.kind),
                i.content_type,
                i.max_age_ms
            ));
        }
        for (path, i) in &self.installations {
            parts.push(format!(
                "installed {} on {} {} ({path})",
                i.artifact_fingerprint, i.chip, i.device_mac
            ));
        }
        for (path, e) in &self.enrollments {
            parts.push(format!(
                "enrolled {} revision {} ({path})",
                e.device_uid, e.device_revision
            ));
        }
        match &self.power {
            Some((part, limits)) => parts.push(format!("power {part}: {}", limits.join(", "))),
            None => parts.push("power part unknown".to_owned()),
        }
        parts.extend(self.findings.iter().cloned());
        parts.join(" · ")
    }
}

fn kind(k: bench_devices::Kind) -> &'static str {
    match k {
        bench_devices::Kind::Camera => "camera frames",
        bench_devices::Kind::Scalar => "scalar readings",
    }
}

/// The assembly's modules, by placement.
#[derive(Clone, Debug, PartialEq)]
pub struct Inventory {
    pub modules: Vec<Module>,
}

impl Inventory {
    /// The inventory entry of the module at `placement`.
    pub fn module(&self, placement: &str) -> Option<&Module> {
        self.modules.iter().find(|m| m.placement == placement)
    }
}

fn figure(f: &Option<Figure>, what: &str, unit: &str) -> String {
    f.as_ref().map_or_else(
        || format!("{what} unknown"),
        |f| format!("{what} {}", f.text(unit)),
    )
}

/// The limits 12 states for `part`, in words, each unknown one said as unknown; `None` when the
/// power record does not state the part.
fn limits(power: &PowerRecord, part: &str) -> Option<Vec<String>> {
    if let Some(l) = power.load_of(part) {
        return Some(vec![
            format!("load drawing {} A", l.amps),
            l.min_volts.map_or_else(
                || "least rail unknown".to_owned(),
                |v| format!("least rail {v} V"),
            ),
            figure(&l.idle_amps, "idle draw", "A"),
            figure(&l.startup_amps, "startup peak", "A"),
        ]);
    }
    if let Some(c) = power.converter(part) {
        return Some(vec![
            format!("{} converter holding {} V", c.kind.label(), c.volts),
            figure(&c.max_amps, "output limit", "A"),
            figure(&c.idle_amps, "idle draw", "A"),
            figure(&c.startup_amps, "startup peak", "A"),
        ]);
    }
    let s = power.supply.as_ref().filter(|s| s.plus.part == part)?;
    let mut out = vec![
        format!("{} of {} V", s.kind.label(), s.volts),
        figure(&s.max_amps, "current limit", "A"),
    ];
    if s.kind == crate::power::record::SourceKind::Battery {
        out.push(figure(&s.usable_wh, "usable energy", "Wh"));
    }
    Some(out)
}

/// Every module of `session`'s assembly, each placement joined across the devices bound in 03,
/// the identities installed in 14 and the power limits of 12.
pub fn inventory(session: &Session, system: &SystemRecord) -> Result<Inventory, Error> {
    let devices = match session.bytes_of(bench_devices::PATH) {
        Some(bytes) => bench_devices::read(bench_devices::PATH, bytes)?,
        None => bench_devices::Devices {
            bindings: Vec::new(),
            interfaces: Vec::new(),
        },
    };
    let record = PowerRecord::read(session.bytes_of(crate::power::record::PATH))?;
    let mut installations: BTreeMap<String, Vec<(String, Installation)>> = BTreeMap::new();
    let mut enrollments: BTreeMap<String, Vec<(String, Enrollment)>> = BTreeMap::new();
    for (path, staged) in session.sources() {
        if !path.starts_with("firmware/") {
            continue;
        }
        if path.ends_with(&format!("/{}", firmware_records::INSTALLATION)) {
            let i = firmware_records::read_installation(path, &staged.bytes)?;
            installations
                .entry(i.placement.clone())
                .or_default()
                .push((path.clone(), i));
        } else if path.ends_with(&format!("/{}", firmware_records::ENROLLMENT)) {
            let e = firmware_records::read_enrollment(path, &staged.bytes)?;
            enrollments
                .entry(e.placement.clone())
                .or_default()
                .push((path.clone(), e));
        }
    }
    let mut placements: BTreeSet<String> = BTreeSet::new();
    placements.extend(devices.bindings.iter().map(|b| b.placement.clone()));
    placements.extend(installations.keys().cloned());
    placements.extend(enrollments.keys().cloned());
    placements.extend(system.power.iter().map(|l| l.placement.clone()));
    placements.extend(system.sockets.iter().filter(|p|p.placement != HOST).map(|p|p.placement.clone()));
    placements.extend(system.parts.iter().map(|p| p.placement.clone()));
    let modules = placements
        .into_iter()
        .map(|placement| {
            let binding = devices
                .bindings
                .iter()
                .find(|b| b.placement == placement)
                .cloned();
            let interface = devices
                .interfaces
                .iter()
                .find(|i| i.placement == placement)
                .cloned();
            let installations = installations.remove(&placement).unwrap_or_default();
            let enrollments = enrollments.remove(&placement).unwrap_or_default();
            let mut findings = Vec::new();
            let power = system
                .power
                .iter()
                .find(|l| l.placement == placement)
                .map(|l| match limits(&record, &l.part) {
                    Some(limits) => (l.part.clone(), limits),
                    None => {
                        findings.push(format!(
                            "power part {} is not stated in {}",
                            l.part,
                            crate::power::record::PATH
                        ));
                        (l.part.clone(), vec!["limits unknown".to_owned()])
                    }
                });
            if binding.is_none() && !(installations.is_empty() && enrollments.is_empty()) {
                findings.push("firmware is recorded here but no device is bound".to_owned());
            }
            let part = system
                .parts
                .iter()
                .find(|p| p.placement == placement)
                .cloned();
            for boot in part.iter().flat_map(|p| &p.boot) {
                if boot != OWN_FIRMWARE && !system.parts.iter().any(|p| &p.placement == boot) {
                    findings.push(format!(
                        "it boots from {boot}, which is no described part"
                    ));
                }
            }
            Module {
                placement,
                part,
                binding,
                interface,
                installations,
                enrollments,
                power,
                findings,
            }
        })
        .collect();
    Ok(Inventory { modules })
}

/// The `Current host` line: the stated host beside the computer running Lince now.
pub fn host_line(system: &SystemRecord) -> String {
    let (arch, os) = (std::env::consts::ARCH, std::env::consts::OS);
    match &system.host {
        None => format!("no host stated · Lince runs here on {arch} {os}"),
        Some(h) if h.architecture == arch && h.os == os => {
            format!("{} ({} {}) · Lince runs here on the same", h.name, h.architecture, h.os)
        }
        Some(h) => format!(
            "{} ({} {}) · Lince runs here on {arch} {os}, not the stated host",
            h.name, h.architecture, h.os
        ),
    }
}

/// The `Service assignments` line.
pub fn services_line(system: &SystemRecord) -> String {
    if system.services.is_empty() {
        return "no service assigned".to_owned();
    }
    system
        .services
        .iter()
        .map(|s| {
            let needs = if s.needs.is_empty() {
                String::new()
            } else {
                format!(", needs {}", s.needs.join(", "))
            };
            format!("{} runs on {}{needs}", s.service, s.runs_on)
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The `Proposed replacement` line: who goes out, who comes in, and whether the incoming
/// profile observes what the placement expects.
pub fn exchange_line(system: &SystemRecord, inventory: &Inventory) -> String {
    let Some(x) = &system.exchange else {
        return "no exchange planned".to_owned();
    };
    let module = inventory.module(&x.outgoing);
    let out = module
        .and_then(|m| m.binding.as_ref())
        .map_or_else(
            || "no bound unit".to_owned(),
            |b| format!("unit {} ({})", b.unit, b.profile.id()),
        );
    let fits = match (profile(&x.incoming_profile), module.and_then(|m| m.interface.as_ref())) {
        (Ok(p), Some(i)) if p.kind() == i.kind => {
            format!("it observes {} as the placement expects", kind(i.kind))
        }
        (Ok(p), Some(i)) => format!(
            "it observes {} where the placement expects {}: the interface must change too",
            kind(p.kind()),
            kind(i.kind)
        ),
        (Ok(_), None) => "the placement states no expected interface".to_owned(),
        (Err(why), _) => why.to_string(),
    };
    let missing = if module.is_none() {
        " · the assembly has no module at this placement"
    } else {
        ""
    };
    format!(
        "{}: {out} out, unit {} ({}) in, with the power off · because {} · {fits}{missing}",
        x.outgoing, x.incoming_unit, x.incoming_profile, x.reason
    )
}

/// What stops working while the module at `placement` is offline: its own observations, every
/// module the power network feeds through it, and every service that runs on or needs any of
/// them. `account` is 12's account of the bench, or why there is none: then the power
/// consequences are said as unknown.
pub fn offline(
    system: &SystemRecord,
    inventory: &Inventory,
    power: &PowerRecord,
    account: Result<&Account, &str>,
    placement: &str,
) -> Result<Vec<String>, Error> {
    let placement = placement.trim();
    if placement != HOST && inventory.module(placement).is_none() {
        return Err(Error::Refused(format!(
            "the assembly has no module at {placement:?}"
        )));
    }
    let mut lost: Vec<String> = Vec::new();
    let mut down: BTreeSet<String> = BTreeSet::from([placement.to_owned()]);
    let host_down = placement == HOST
        || system
            .parts
            .iter()
            .any(|p| p.placement == placement && p.kind == PartKind::Host);
    if host_down {
        down.insert(HOST.to_owned());
        // A part that keeps running when the host stops stays up; one that stops, or of which
        // nobody knows, is taken down with it and said so.
        for part in system
            .parts
            .iter()
            .filter(|p| p.placement != placement && p.kind != PartKind::Host)
        {
            match part.keeps_running {
                Some(true) => (),
                Some(false) => {
                    if down.insert(part.placement.clone()) {
                        lost.push(format!("{}: stops when the host stops", part.placement));
                    }
                }
                None => lost.push(format!(
                    "{}: whether it keeps running without the host is unknown",
                    part.placement
                )),
            }
        }
    }
    let part_of = |p: &str| {
        system
            .power
            .iter()
            .find(|l| l.placement == p)
            .map(|l| l.part.clone())
    };
    let placement_of = |part: &str| {
        system
            .power
            .iter()
            .find(|l| l.part == part)
            .map(|l| l.placement.clone())
    };
    match account {
        Ok(account) => {
            // Each module down takes with it every load fed through its part.
            let mut queue: Vec<String> = down.iter().cloned().collect();
            while let Some(p) = queue.pop() {
                let Some(part) = part_of(&p) else { continue };
                let source = power.supply.as_ref().is_some_and(|s| s.plus.part == part);
                for load in &account.loads {
                    if !(source || load.via.contains(&part)) || load.part == part {
                        continue;
                    }
                    let Some(fed) = placement_of(&load.part) else {
                        lost.push(format!(
                            "load {} loses power through {part}; no placement is linked to it",
                            load.part
                        ));
                        continue;
                    };
                    if down.insert(fed.clone()) {
                        lost.push(format!("{fed}: loses power through {part} ({p})"));
                        queue.push(fed);
                    }
                }
            }
        }
        Err(why) => lost.push(format!(
            "which modules lose power with it is unknown: {why}"
        )),
    }
    for p in &down {
        match inventory.module(p) {
            Some(m) => match (&m.interface, &m.binding) {
                (Some(i), _) => lost.push(format!(
                    "{p}: its {} ({}) stop",
                    kind(i.kind),
                    i.content_type
                )),
                (None, Some(b)) => {
                    lost.push(format!("{p}: unit {}'s observations stop", b.unit))
                }
                (None, None) => (),
            },
            None => (),
        }
    }
    for s in &system.services {
        if down.contains(&s.runs_on) {
            lost.push(format!("service {}: runs on {}", s.service, s.runs_on));
        } else if let Some(need) = s.needs.iter().find(|n| down.contains(*n)) {
            lost.push(format!("service {}: needs {need}", s.service));
        }
    }
    for (service, cause) in system.execution.blocked(system,&down) {
        if !lost.iter().any(|s|s.starts_with(&format!("service {service}:"))) {
            lost.push(format!("service {service}: {cause}"));
        }
    }
    if lost.is_empty() {
        lost.push(format!("nothing else depends on {placement}"));
    }
    Ok(lost)
}

/// The family `assembly/system.json` belongs to, written whole through `Edit::Source`.
pub static SYSTEM: Family = Family {
    id: "system",
    directory: "assembly/",
    extensions: &["system.json"],
    role: Role::Source,
    operations: &[
        "read",
        "set-host",
        "link-power",
        "assign-service",
        "remove-service",
        "plan-exchange",
        "withdraw-exchange",
    ],
};

/// The source handler of [`SYSTEM`].
pub struct SystemSource;

impl SourceHandler for SystemSource {
    fn family(&self) -> &'static Family {
        &SYSTEM
    }

    fn validate(&self, _path: &str, bytes: &[u8]) -> Result<(), Error> {
        SystemRecord::read(Some(bytes)).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let object = ObjectRef::new(project.clone(), Vec::new(), Discipline::Bench, key.clone())?;
        if !matches!(key, ObjectKey::Source { .. }) {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "the system record resolves itself".to_owned(),
            });
        }
        SystemRecord::read(Some(bytes))?;
        Ok(Resolved {
            object,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match SystemRecord::read(Some(bytes)) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}
