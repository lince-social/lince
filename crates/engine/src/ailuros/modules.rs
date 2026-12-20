//! Writer admission for the installed Cell and reconnecting module sessions.
use crate::{Engine, EngineError};
pub use ailuros_protocol::modules::{Requirement, identifier, validate};
use chrono::{DateTime, Utc};
use nucleus::{Fact, NewFact};
pub use store::writer::Ticket;

impl Engine {
    pub fn module_writer(&self) -> Result<Option<Ticket>, EngineError> {
        self.store.writer_ticket().map_err(|_|EngineError::Conflict{code:"module_writer_stopped",message:"This Cell has stopped accepting edits. Inspect the module transfer on the current host.".into()})
    }
    pub(crate) fn ensure_writer(&self, origin: Option<&Ticket>) -> Result<(), EngineError> {
        if let Some(old) = origin {
            let current = self.module_writer()?;
            if current.as_ref() != Some(old) {
                return Err(EngineError::Conflict {
                    code: "retired_module_writer",
                    message: format!(
                        "Rejected an edit from retired writer {} generation {}",
                        old.endpoint, old.generation.0
                    ),
                });
            }
        } else if self.store.pool.is_closed() {
            self.module_writer()?;
        }
        Ok(())
    }
    /// A delayed edit retains its issuing ticket through transport retries.
    pub async fn append_from_module(
        &self,
        origin: &Ticket,
        new: NewFact,
        now: DateTime<Utc>,
    ) -> Result<Vec<Fact>, EngineError> {
        self.ensure_writer(Some(origin))?;
        self.append(new, now).await
    }
}

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Link {
    BuiltIn,
    Wired,
    Network,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub identity: Option<String>,
    pub port: String,
    pub link: Link,
    pub capabilities: BTreeSet<String>,
    pub drivers: BTreeSet<String>,
    pub kbps: Option<u64>,
    /// Functions observed running, never inferred from the intended assignment.
    pub running: BTreeSet<String>,
}
fn words(list: &BTreeSet<String>) -> String {
    if list.is_empty() {
        "none".into()
    } else {
        list.iter().cloned().collect::<Vec<_>>().join(", ")
    }
}
impl Device {
    pub fn line(&self) -> String {
        format!(
            "{:?} · {} on {} · {} · drivers {} · {} · running {}",
            self.link,
            self.identity.as_deref().unwrap_or("unidentified"),
            self.port,
            words(&self.capabilities),
            if self.drivers.len() > 12 {
                format!("{} loaded", self.drivers.len())
            } else {
                words(&self.drivers)
            },
            self.kbps
                .map_or_else(|| "rate unknown".into(), |k| format!("{k} kbit/s")),
            words(&self.running)
        )
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub devices: Vec<Device>,
    pub unavailable: Vec<String>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reconciliation {
    pub compatible: BTreeMap<String, Device>,
    pub findings: Vec<String>,
}
impl Inventory {
    pub fn display(&self) -> String {
        let mut lines = self.unavailable.clone();
        lines.extend(self.devices.iter().map(Device::line));
        if lines.is_empty() {
            "No devices observed".into()
        } else {
            lines.join(" | ")
        }
    }
    /// Match identity and endpoint together. Even a genuine device on the
    /// wrong port needs deliberate reconciliation. Never pick the first of two.
    pub fn reconcile(&self, wanted: &[Requirement]) -> Result<Reconciliation, String> {
        validate(wanted)?;
        if self.devices.len() > 4096 {
            return Err("Inventory exceeds the number of supported devices".into());
        }
        let mut report = Reconciliation::default();
        let mut identities = BTreeMap::<&str, usize>::new();
        let mut ports = BTreeMap::<&str, usize>::new();
        for d in &self.devices {
            if let Some(id) = d.identity.as_deref() {
                *identities.entry(id).or_default() += 1;
            }
            *ports.entry(&d.port).or_default() += 1;
        }
        for (what, counts) in [("identity", &identities), ("port", &ports)] {
            for (name, count) in counts {
                if *count > 1 {
                    report
                        .findings
                        .push(format!("Duplicate {what} {name} · {count} sightings"));
                }
            }
        }
        for d in &self.devices {
            if !wanted
                .iter()
                .any(|s| Some(&s.identity) == d.identity.as_ref())
            {
                report.findings.push(format!("Unexpected {}", d.line()));
            }
        }
        for req in wanted {
            let Some(d) = self
                .devices
                .iter()
                .find(|d| d.identity.as_ref() == Some(&req.identity))
            else {
                report.findings.push(format!(
                    "Missing {} · {} on {}",
                    req.placement, req.identity, req.port
                ));
                continue;
            };
            let mut reasons = Vec::new();
            if identities[req.identity.as_str()] != 1 || ports[d.port.as_str()] != 1 {
                reasons.push("ambiguous identity or port".into());
            }
            if d.port != req.port {
                reasons.push(format!("connected on {} instead of {}", d.port, req.port));
            }
            for function in req.capabilities.difference(&d.capabilities) {
                reasons.push(format!("missing capability {function}"));
            }
            for driver in req.drivers.difference(&d.drivers) {
                reasons.push(format!("missing driver {driver}"));
            }
            if req.minimum_kbps > 0 && d.kbps.unwrap_or_default() < req.minimum_kbps {
                reasons.push(format!(
                    "link {} · needs {} kbit/s",
                    d.kbps
                        .map_or("unmeasured".into(), |v| format!("{v} kbit/s")),
                    req.minimum_kbps
                ));
            }
            if reasons.is_empty() {
                report.compatible.insert(req.placement.clone(), d.clone());
            } else {
                report.findings.push(format!(
                    "Incompatible {} · {}",
                    req.placement,
                    reasons.join(", ")
                ));
            }
        }
        Ok(report)
    }
}

/// Only the authenticated ingress updates this cache. No address or previous
/// save is evidence that the device is currently on a link.
#[derive(Default, Debug)]
pub(crate) struct Seen(Mutex<BTreeMap<String, Contact>>);
#[derive(Debug, Clone)]
struct Contact {
    device: Device,
    epoch: i64,
    first: Instant,
    last: Instant,
    bytes: u64,
}
const FRESH: Duration = Duration::from_secs(15);
impl Seen {
    pub(crate) fn network(
        &self,
        id: &str,
        signal: &str,
        epoch: i64,
        capability: &str,
        size: usize,
    ) {
        let Ok(mut seen) = self.0.lock() else { return };
        Self::received(
            &mut seen,
            id,
            signal,
            epoch,
            capability,
            size,
            Instant::now(),
        );
    }

    fn received(
        seen: &mut BTreeMap<String, Contact>,
        id: &str,
        signal: &str,
        epoch: i64,
        capability: &str,
        size: usize,
        now: Instant,
    ) {
        let port = format!("signal:{signal}");
        if seen.get(id).is_some_and(|c| {
            c.epoch != epoch
                || c.device.port != port
                || now.saturating_duration_since(c.last) > FRESH
        }) {
            seen.remove(id);
        }
        let continuing = seen.contains_key(id);
        if !continuing && seen.len() >= 1024 {
            seen.retain(|_, c| now.saturating_duration_since(c.last) <= FRESH);
            if seen.len() >= 1024 {
                return;
            }
        }
        let c = seen.entry(id.into()).or_insert_with(|| Contact {
            epoch,
            first: now,
            last: now,
            bytes: 0,
            device: Device {
                identity: Some(id.into()),
                port,
                link: Link::Network,
                capabilities: ["network".into(), "sensor".into()].into(),
                drivers: ["signal".into()].into(),
                kbps: None,
                running: BTreeSet::new(),
            },
        });
        c.device.capabilities.insert(capability.into());
        c.device.running.insert(format!("{} input", capability));
        // The first publication starts the timer. Its bytes arrived before
        // the measured interval and cannot count toward the observed rate.
        if !continuing {
            return;
        }
        c.device.running.insert("Device loop".into());
        c.last = now;
        c.bytes = c.bytes.saturating_add(size as u64);
        // A measured lower bound, never the advertised speed of an address.
        let interval = now.saturating_duration_since(c.first);
        if interval >= Duration::from_secs(1) {
            let kbps = u128::from(c.bytes) * 8_000_000 / interval.as_nanos();
            c.device.kbps = Some(u64::try_from(kbps).unwrap_or(u64::MAX));
            c.first = now;
            c.bytes = 0;
        }
    }
}
impl Engine {
    pub async fn authorized_modules(&self) -> Result<Vec<Device>, EngineError> {
        let entries = {
            let mut recent = self
                .observed_modules
                .0
                .lock()
                .map_err(|_| EngineError::Conflict {
                    code: "module_cache",
                    message: "Receiver inventory unavailable".into(),
                })?;
            recent.retain(|_, c| c.last.elapsed() <= FRESH);
            recent.clone()
        };
        let mut out = Vec::new();
        let mut conn = self.store.pool.acquire().await?;
        let now = nucleus::execution::now().timestamp();
        for (id, contact) in entries {
            if let Some(ep) = store::signal_endpoints::get_on(&mut conn, &id).await?
                && ep.enabled
                && ep.expires_at > now
                && ep.credential_epoch == contact.epoch
                && format!("signal:{}", ep.signal_uid) == contact.device.port
                && store::signal_endpoints::signal_available_on(&mut conn, &ep.signal_uid).await?
                && contact.last.elapsed() <= FRESH
            {
                out.push(contact.device);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sight(id: &str, port: &str) -> Device {
        Device {
            identity: Some(id.into()),
            port: port.into(),
            link: Link::Wired,
            capabilities: ["frames".into()].into(),
            drivers: ["uvcvideo".into()].into(),
            kbps: Some(480_000),
            running: BTreeSet::new(),
        }
    }
    #[test]
    fn measured_link_counts_only_payload_received_inside_the_current_interval() {
        let start = Instant::now();
        let mut seen = BTreeMap::new();
        let frame = |seen: &mut BTreeMap<String, Contact>, after, epoch, size| {
            Seen::received(
                seen,
                "eye",
                "frames",
                epoch,
                "frames",
                size,
                start + Duration::from_millis(after),
            );
            seen["eye"].device.kbps
        };
        assert_eq!(frame(&mut seen, 0, 1, 200_000), None);
        assert_eq!(frame(&mut seen, 500, 1, 1500), None);
        assert_eq!(frame(&mut seen, 1000, 1, 1000), Some(20));
        assert!(seen["eye"].device.running.contains("Device loop"));
        assert_eq!(frame(&mut seen, 2000, 1, 1000), Some(8));
        assert_eq!(frame(&mut seen, 2100, 2, 9999), None);
        assert!(!seen["eye"].device.running.contains("Device loop"));
        assert_eq!(frame(&mut seen, 4100, 2, 500), Some(2));
        assert_eq!(frame(&mut seen, 20000, 2, 500), None);
    }

    #[test]
    fn same_connector_does_not_identify_or_enable_a_device() {
        let mut i = Inventory::default();
        let req = Requirement {
            placement: "camera".into(),
            identity: "A".into(),
            port: "usb:1-2".into(),
            capabilities: ["frames".into()].into(),
            permitted: Default::default(),
            drivers: ["uvcvideo".into()].into(),
            minimum_kbps: 100_000,
        };
        let check = |i: &Inventory| i.reconcile(std::slice::from_ref(&req)).unwrap();
        i.devices.push(sight("B", "usb:1-2"));
        assert_eq!(check(&i).findings.len(), 2);
        i.devices.push(sight("A", "usb:1-3"));
        assert!(check(&i).compatible.is_empty());
        i.devices[0] = sight("A", "usb:1-2");
        assert!(
            check(&i)
                .findings
                .iter()
                .any(|s| s.contains("Duplicate identity"))
        );
        i.devices.pop();
        assert_eq!(check(&i).compatible["camera"], i.devices[0]);
        assert!(req.permitted.is_empty() && i.devices[0].running.is_empty());
        i.devices[0].drivers.clear();
        i.devices[0].kbps = Some(12_000);
        let report = check(&i);
        assert!(
            report.compatible.is_empty()
                && report.findings[0].contains("missing driver uvcvideo")
                && report.findings[0].contains("12000 kbit/s")
        );
    }
}
