//! An inspection identifies both the physical module and the particular
//! fitting. A later fit at the same time still has its own ordinal.
use crate::{
    acceptance::campaign::{self, label, name},
    session::Session,
};
use lince_ailuros_package::manifest::Role;
use serde::{Deserialize, Serialize};

pub const ROOT: &str = "evidence/service/";
pub(crate) const SCHEMA: &str = "ailuros.maintenance/1";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Visit {
    pub id: String,
    pub serial: String,
    pub installation: String,
    pub from: u64,
    pub at: u64,
    pub material: String,
    pub mount: String,
    pub inspection: String,
    pub repair: Option<String>,
    pub downtime_s: u64,
    pub capacity_wh: Option<f64>,
    pub connector_cycles: Option<u64>,
    pub surface_loss_mm: Option<f64>,
    pub drift: Option<(f64, String)>,
}
impl Visit {
    pub fn path(id: &str) -> String {
        format!("{ROOT}{id}.json")
    }
    pub fn validate(&self) -> Result<(), String> {
        name(&self.id)?;
        for (field, value) in [
            ("serial", &self.serial),
            ("installation", &self.installation),
            ("material revision", &self.material),
            ("mount revision", &self.mount),
            ("inspection", &self.inspection),
        ] {
            label(field, value)?;
        }
        if self.from == 0 || self.at < self.from || self.downtime_s > self.at - self.from {
            return Err("Record the observation and service time within this installation.".into());
        }
        if let Some(text) = &self.repair {
            label("repair", text)?
        }
        if [self.capacity_wh, self.surface_loss_mm]
            .into_iter()
            .flatten()
            .any(|v| !v.is_finite() || v < 0.)
        {
            return Err("Enter nonnegative capacity and surface loss.".into());
        }
        if let Some((v, u)) = &self.drift {
            if !v.is_finite() {
                return Err("Measure finite drift.".into());
            }
            label("drift unit", u)?;
        }
        Ok(())
    }
    pub(crate) fn admit(&self, s: &Session) -> Result<(), String> {
        self.validate()?;
        let (key, start) = fitting(s, &self.serial)?;
        if key != self.installation || self.from != start {
            return Err("Review the changed installation.".into());
        }
        let mut last_end = start;
        for (_, prior) in history(s, &self.serial)? {
            if prior.installation != key {
                continue;
            }
            if prior.material != self.material || prior.mount != self.mount {
                return Err(
                    "Record a new fitting for a changed material or mount revision.".into(),
                );
            }
            last_end = last_end.max(prior.at);
            if let (Some(prev), Some(next)) = (prior.connector_cycles, self.connector_cycles)
                && prev > next
            {
                return Err("The cumulative cycle count decreased during this fitting.".into());
            }
        }
        if self.at - self.downtime_s < last_end {
            return Err("Service time overlaps an earlier observation.".into());
        }
        Ok(())
    }
    pub fn record(&self, s: &mut Session) -> Result<String, String> {
        self.admit(s)?;
        campaign::keep(s, &Self::path(&self.id), SCHEMA, Role::Evidence, self)?;
        Ok(self.line())
    }
    pub fn line(&self) -> String {
        let mut text = format!(
            "{} · {} · {} · at {} · material {} · mount {} · {} · service {} s",
            self.id,
            self.serial,
            self.installation,
            self.at,
            self.material,
            self.mount,
            self.inspection,
            self.downtime_s
        );
        if let Some(n) = self.connector_cycles {
            text.push_str(&format!(" · {n} cycles"))
        }
        if let Some(v) = self.capacity_wh {
            text.push_str(&format!(" · {v} Wh"))
        }
        if let Some(v) = self.surface_loss_mm {
            text.push_str(&format!(" · {v} mm lost"))
        }
        if let Some((v, u)) = &self.drift {
            text.push_str(&format!(" · drift {v} {u}"))
        }
        if let Some(r) = &self.repair {
            text.push_str(&format!(" · repaired {r}"))
        }
        text
    }
}
pub fn fitting(s: &Session, serial: &str) -> Result<(String, u64), String> {
    let slot = s
        .scene()
        .installed_at(serial)
        .ok_or("Choose a fitted module, including one powered down for service.")?;
    let (start, index) = s
        .installation_key(slot)
        .ok_or("Missing installation history.")?;
    Ok((format!("{slot}/{start}/{index}"), start))
}
pub fn read(s: &Session, id: &str) -> Result<(Visit, String), String> {
    name(id)?;
    let (v, d) = campaign::read::<Visit>(s, &Visit::path(id), SCHEMA, Role::Evidence)?;
    v.validate()?;
    if v.id != id {
        return Err("The maintenance record name does not match its path.".into());
    }
    Ok((v, d))
}
pub fn history(s: &Session, serial: &str) -> Result<Vec<(String, Visit)>, String> {
    let mut records = Vec::new();
    for id in campaign::ids(s, ROOT) {
        let (v, d) = read(s, id)?;
        if v.serial == serial {
            records.push((d, v))
        }
    }
    records.sort_by_key(|(_, v)| v.at);
    Ok(records)
}

/// Group by real fitting, then by the declared revisions, counting elapsed time
/// once even when several inspections saw the same connector.
pub fn comparison(s: &Session) -> Result<String, String> {
    use std::collections::BTreeMap;
    #[derive(Default)]
    struct Life {
        through: u64,
        service: u64,
        inspections: u64,
        repairs: u64,
    }
    let mut by_fit = BTreeMap::<String, (Visit, Life)>::new();
    for id in campaign::ids(s, ROOT) {
        let (v, _) = read(s, id)?;
        let (first, l) = by_fit
            .entry(v.installation.clone())
            .or_insert_with(|| (v.clone(), Life::default()));
        if first.serial != v.serial
            || first.material != v.material
            || first.mount != v.mount
            || first.from != v.from
        {
            return Err(format!("Conflicting identity for {}.", v.installation));
        }
        l.through = l.through.max(v.at);
        l.service = l
            .service
            .checked_add(v.downtime_s)
            .ok_or("Service duration overflow.")?;
        l.inspections += 1;
        l.repairs += u64::from(v.repair.is_some());
    }
    #[derive(Default)]
    struct Totals {
        n: u64,
        closed: u64,
        seconds: u128,
        down: u128,
        repairs: u64,
    }
    let mut totals = BTreeMap::<(String, String), Totals>::new();
    let mut lines = Vec::new();
    let mut index = BTreeMap::new();
    for (slot, p) in &s.scene().placements {
        for (i, item) in p.service.earlier.iter().chain(p.installed()).enumerate() {
            index.insert(format!("{slot}/{}/{i}", item.from), item);
        }
    }
    for (id, (v, l)) in by_fit {
        let Some(used) = index.get(&id).filter(|i| &*i.unit == v.serial.as_str()) else {
            return Err(format!("Cannot locate the installation for {id}."));
        };
        let until = used.to.unwrap_or(l.through);
        if used.from != v.from
            || until < used.from
            || l.through > until
            || l.service > until - used.from
        {
            return Err(format!("Review date and service duration at {id}."));
        }
        let seconds = until - used.from;
        lines.push(format!(
            "{} · {} · {} s installed · {} s service · {} inspections · {}",
            v.serial,
            id,
            seconds,
            l.service,
            l.inspections,
            if used.to.is_some() {
                "removed"
            } else {
                "observed through last inspection"
            }
        ));
        let g = totals.entry((v.material, v.mount)).or_default();
        g.n += 1;
        g.closed += u64::from(used.to.is_some());
        g.repairs += l.repairs;
        g.seconds += u128::from(seconds);
        g.down += u128::from(l.service);
    }
    if totals.is_empty() {
        return Err("Record a unit inspection to compare service time.".into());
    }
    let mut result = Vec::new();
    for ((material, mount), t) in totals {
        result.push(format!("{material} · {mount} · {} installations, {} closed · {:.2} h mean observed lifetime · {:.2} h mean service time · {} repairs over {:.2} h outside service work",
            t.n,t.closed,t.seconds as f64/(3600.*t.n as f64),t.down as f64/(3600.*t.n as f64),t.repairs,(t.seconds-t.down) as f64/3600.));
    }
    result.extend(lines);
    Ok(result.join("\n"))
}
