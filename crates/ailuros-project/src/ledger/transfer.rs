//! A physical handoff: the issuer records retirement before the recipient
//! can attach the exact handoff. Repeating either half is idempotent.
use super::maintenance::{self, Visit};
use crate::{
    acceptance::campaign::{self, label, name},
    service::Phase,
    session::{Session, sha256_hex},
};
use lince_ailuros_package::manifest::Role;
use lince_scene::ids::SlotId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const ROOT: &str = "evidence/reassignment/";
pub(crate) const SCHEMA: &str = "ailuros.reassignment/1";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Handoff {
    pub id: String,
    pub serial: String,
    pub source: String,
    pub installation: String,
    pub removed: u64,
    pub destination: String,
    pub slot: String,
    pub mount: String,
    pub calibrate: bool,
    /// One-way references used only to reject reuse of a retired enrollment.
    pub retired: BTreeSet<String>,
    pub visits: Vec<Visit>,
}
impl Handoff {
    pub fn path(id: &str) -> String {
        format!("{ROOT}{id}.json")
    }
    pub fn plan(
        s: &Session,
        id: String,
        serial: String,
        destination: String,
        slot: String,
        mount: String,
        calibrate: bool,
        mut retired: BTreeSet<String>,
        allowed: &[String],
    ) -> Result<Self, String> {
        let m = s.confirmed_recovery(&serial).map_err(|e| e.to_string())?;
        let mut visits = Vec::new();
        for id in allowed {
            let (v, _) = maintenance::read(s, id)?;
            if v.serial != serial || v.at > m.at_s {
                return Err(format!("Inspection {id} does not belong to this recovery."));
            }
            visits.push(v)
        }
        if let Some(prior) = available(s, &serial)? {
            retired.extend(prior.retired);
        }
        let sensitive = s
            .scene()
            .history_of(&serial)
            .iter()
            .any(|(_, v)| v.calibration.is_some())
            || maintenance::history(s, &serial)?
                .iter()
                .any(|(_, v)| v.drift.is_some());
        let t = Self {
            id,
            serial,
            source: s.project().0.clone(),
            installation: m.installation,
            removed: m.at_s,
            destination,
            slot,
            mount,
            calibrate: calibrate || sensitive,
            retired,
            visits,
        };
        t.validate()?;
        Ok(t)
    }
    pub fn validate(&self) -> Result<(), String> {
        name(&self.id)?;
        for (key, v) in [
            ("serial", &self.serial),
            ("original computer", &self.source),
            ("original fitting", &self.installation),
            ("destination computer", &self.destination),
            ("new placement", &self.slot),
            ("new mount revision", &self.mount),
        ] {
            label(key, v)?
        }
        if self.source == self.destination
            || self.removed == 0
            || self
                .retired
                .iter()
                .any(|h| h.len() != 64 || !h.bytes().all(|x| x.is_ascii_hexdigit()))
        {
            return Err("Choose two different computers and an observed removal.".into());
        }
        let mut seen = BTreeSet::new();
        for v in &self.visits {
            v.validate()?;
            if v.serial != self.serial || v.at > self.removed || !seen.insert(&v.id) {
                return Err("Choose distinct inspections from the recovered module.".into());
            }
        }
        Ok(())
    }
    pub fn summary(&self) -> String {
        let mut text = format!(
            "{} · {} from {} at {} → {} / {} · mount {} · {} · {} approved inspections · no grants or binding transferred",
            self.id,
            self.serial,
            self.source,
            self.installation,
            self.destination,
            self.slot,
            self.mount,
            if self.calibrate {
                "calibrate before return"
            } else {
                "mount independent"
            },
            self.visits.len()
        );
        for v in &self.visits {
            text.push_str(&format!("\n{}", v.line()))
        }
        text
    }
    pub fn target(&self, s: &Session) -> Result<SlotId, String> {
        self.validate()?;
        if self.destination != s.project().0 || s.scene().installed_at(&self.serial).is_some() {
            return Err("Choose the named recipient without a fitting for this serial.".into());
        }
        let (slot, p) = s
            .scene()
            .placements
            .iter()
            .find(|(id, _)| id.to_string() == self.slot)
            .ok_or("Select an actual placement on the receiving computer.")?;
        if p.installed().is_some()
            || !matches!(
                s.service_phase(*slot).map_err(|e| e.to_string())?,
                Some(Phase::PoweredDown | Phase::Removed)
            )
        {
            return Err(
                "Confirm power off and clear the destination placement in Physical units.".into(),
            );
        }
        Ok(*slot)
    }
    pub(crate) fn admit(&self, s: &Session) -> Result<(), String> {
        self.validate()?;
        if let Some(last) = latest(s, &self.serial)? {
            if last.removed >= self.removed {
                return Err("A newer or coincident handoff already exists for this serial.".into());
            }
            if !last.retired.is_subset(&self.retired) {
                return Err("Carry forward previously retired device identities.".into());
            }
        }
        if self.source == s.project().0 {
            let m = s
                .confirmed_recovery(&self.serial)
                .map_err(|e| e.to_string())?;
            if m.installation != self.installation || m.at_s != self.removed {
                return Err("Review the changed removal record.".into());
            }
            for v in &self.visits {
                if &maintenance::read(s, &v.id)?.0 != v {
                    return Err("The released evidence differs from the inspection.".into());
                }
            }
        } else {
            self.target(s)?;
        }
        Ok(())
    }
    fn keep(&self, s: &mut Session) -> Result<(), String> {
        if s.bytes_of(&Self::path(&self.id)).is_some() {
            if read(s, &self.id)? == *self {
                return Ok(());
            }
            return Err("This handoff name already refers to another assignment.".into());
        }
        campaign::keep(s, &Self::path(&self.id), SCHEMA, Role::Evidence, self)
    }
    pub fn release(&self, source: &mut Session) -> Result<(), String> {
        if source.project().0 != self.source {
            return Err("Return to the issuing project.".into());
        }
        if source.bytes_of(&Self::path(&self.id)).is_some()
            && latest(source, &self.serial)?.as_ref() != Some(self)
        {
            return Err("This assignment has been superseded. Review the latest handoff.".into());
        }
        self.keep(source)
    }
    /// Check the recipient before retiring the issuer's access. A completed
    /// handoff must never retire a binding acquired after the new fitting.
    pub fn needs_receipt(&self, dest: &Session) -> Result<bool, String> {
        if self.destination != dest.project().0 {
            return Err("Choose the named receiving computer.".into());
        }
        if dest.bytes_of(&Self::path(&self.id)).is_some() {
            if read(dest, &self.id)? != *self {
                return Err("The receiving project already uses this assignment name.".into());
            }
            return Ok(false);
        }
        self.admit(dest)?;
        Ok(true)
    }
    pub fn receive(&self, source: &Session, dest: &mut Session) -> Result<(), String> {
        if self.destination != dest.project().0
            || source.project().0 != self.source
            || latest(source, &self.serial)?.as_ref() != Some(self)
        {
            return Err("Confirm retirement on the original computer first.".into());
        }
        if self.needs_receipt(dest)? {
            self.keep(dest)?;
        }
        Ok(())
    }
}
pub fn read(s: &Session, id: &str) -> Result<Handoff, String> {
    name(id)?;
    let (t, _) = campaign::read::<Handoff>(s, &Handoff::path(id), SCHEMA, Role::Evidence)?;
    t.validate()?;
    if t.id != id || (s.project().0 != t.destination && s.project().0 != t.source) {
        return Err("This handoff names another computer.".into());
    }
    Ok(t)
}
pub fn latest(s: &Session, serial: &str) -> Result<Option<Handoff>, String> {
    let mut found: Option<Handoff> = None;
    for id in campaign::ids(s, ROOT) {
        let t = read(s, id)?;
        if t.serial == serial && found.as_ref().is_none_or(|prev| prev.removed < t.removed) {
            found = Some(t)
        }
    }
    Ok(found)
}
pub fn available(s: &Session, serial: &str) -> Result<Option<Handoff>, String> {
    let handoff = latest(s, serial)?;
    if let Some(t) = &handoff
        && t.source == s.project().0
    {
        return Err(format!(
            "{serial} was reassigned to {}. Confirm a new handoff first.",
            t.destination
        ));
    }
    Ok(handoff)
}
pub fn may_bind(s: &Session, serial: &str, uid: Option<&str>) -> Result<(), String> {
    if let Some(t) = available(s, serial)? {
        if uid.is_some_and(|id| t.retired.contains(&sha256_hex(id.as_bytes()))) {
            return Err("Enroll this unit under a new device identity.".into());
        }
        let fitting = s
            .scene()
            .installed_at(serial)
            .and_then(|id| s.scene().placements[&id].installed())
            .filter(|i| i.from >= t.removed)
            .ok_or("Fit the recovered unit on this computer first.")?;
        if t.calibrate && fitting.calibration.is_none() {
            return Err("Calibrate this recovered module on its new mount.".into());
        }
    }
    Ok(())
}
