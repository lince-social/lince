//! Beginning a physical inventory requires a separate measured mass for
//! every counted item. Image scale and a class label never authorize stock.
use super::{Digest, Fidelity, Ledger, Material, Origin, StockRef, World};
use crate::geist::site::{
    stock::{Location, Lot},
    survey::Capture,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeasuredItem {
    pub part: u64,
    pub revision: u64,
    pub capture: Digest,
    /// Digest of the independent scale or survey report, including units.
    pub evidence: Digest,
    pub lot: Lot,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub branch: u64,
    pub geometry: u64,
    pub locations: BTreeMap<u64, Location>,
    #[serde(default)]
    pub materials: BTreeMap<u64, Material>,
    #[serde(default)]
    pub items: Vec<MeasuredItem>,
    #[serde(default)]
    pub loose: Vec<Lot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Weighing {
    pub item: MeasuredItem,
    pub pin: Capture,
    pub subject: u64,
    pub extent_m: [f64; 3],
    pub centre_m: [f64; 3],
    pub sigma_m: f64,
    /// Reconfirmation appends evidence. It never changes the opening mass
    /// or creates another lot for the same observed occurrence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confirmations: Vec<Confirmation>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Confirmation {
    pub evidence: Digest,
    pub pin: Capture,
    pub part_revision: u64,
    pub sigma_m: f64,
    pub centre_m: [f64; 3],
    pub extent_m: [f64; 3],
}

impl Weighing {
    pub(super) fn latest(&self) -> (&Capture, [f64; 3], [f64; 3], f64) {
        self.confirmations.last().map_or(
            (&self.pin, self.centre_m, self.extent_m, self.sigma_m),
            |r| (&r.pin, r.centre_m, r.extent_m, r.sigma_m),
        )
    }

    fn validate_confirmations(&self) -> Result<(), String> {
        if self.confirmations.len() > 256 {
            return Err("archive older site measurements before continuing".into());
        }
        let mut last = &self.pin;
        let mut rev = self.item.revision;
        let mut evidence = BTreeSet::from([self.item.evidence]);
        for r in &self.confirmations {
            let pin = &r.pin;
            if pin.camera != last.camera
                || pin.domain != last.domain
                || pin.calibration < last.calibration
                || pin.received_ns < last.received_ns
                || pin.interval().ok_or("invalid survey clock")?[1]
                    <= last.interval().ok_or("invalid prior clock")?[1]
                || !pin.current(pin.calibration, last.grant, pin.received_ns, u64::MAX)
                || r.part_revision <= rev
                || r.evidence == [0; 32]
                || !evidence.insert(r.evidence)
                || !(0.0..=1e6).contains(&r.sigma_m)
                || r.centre_m.iter().any(|n| !(-1e9..=1e9).contains(n))
                || (0..3).any(|axis| {
                    !(1e-9..=1e7).contains(&r.extent_m[axis])
                        || (r.extent_m[axis] - self.extent_m[axis]).abs()
                            > 3. * (self.sigma_m + r.sigma_m)
                })
            {
                return Err("stale or conflicting survey. Reconcile actual material changes through a posting".into());
            }
            last = pin;
            rev = r.part_revision;
        }
        Ok(())
    }
}

impl World {
    pub(super) fn measure_inventory(&mut self, inventory: Inventory) -> Result<(), String> {
        if self.ledger.is_some()
            || !self.measured.is_empty()
            || !self.weighed_models.is_empty()
            || !(1..=8192).contains(&inventory.items.len().saturating_add(inventory.loose.len()))
        {
            return Err("Supply opening measurements on a branch without stock".into());
        }
        for (id, m) in inventory.materials {
            if self.materials.insert(id, m).is_some() {
                return Err("Duplicate material".into());
            }
        }
        let mut opening = inventory.loose;
        for item in inventory.items {
            let part = self
                .parts
                .get_mut(&item.part)
                .filter(|p| p.revision == item.revision && p.stock.is_none())
                .ok_or("Choose a current, uncounted part")?;
            let Origin::Observation { camera, subject } = &part.origin else {
                return Err("Promote a surveyed object first".into());
            };
            let layer = self
                .observations
                .get(camera)
                .filter(|l| l.pin.digest == item.capture)
                .ok_or("The survey changed")?;
            let track = layer
                .tracks
                .get(subject)
                .filter(|t| t.promoted && t.visible && t.fidelity != Fidelity::Appearance)
                .ok_or("A visible metric reconstruction or survey is required")?;
            if part.centre_m != track.at_m || part.extent_m != track.extent_m {
                return Err(
                    "Measure the observed item before moving or resizing the private proxy".into(),
                );
            }
            opening.push(item.lot.clone());
            part.stock = Some(StockRef {
                lot: item.lot.id,
                location: item.lot.at,
            });
            part.revision = part.revision.checked_add(1).ok_or("Revision overflow")?;
            self.measured.insert(
                item.lot.id,
                Weighing {
                    item,
                    pin: layer.pin.clone(),
                    subject: *subject,
                    extent_m: part.extent_m,
                    centre_m: part.centre_m,
                    sigma_m: track.sigma_m,
                    confirmations: Vec::new(),
                },
            );
        }
        self.ledger = Some(Ledger::new(
            inventory.branch,
            inventory.geometry,
            inventory.locations,
            opening,
        )?);
        self.validate()
    }

    pub(super) fn reweigh(&mut self, item: MeasuredItem) -> Result<(), String> {
        let part = self
            .parts
            .get(&item.part)
            .filter(|p| {
                p.revision == item.revision && p.stock.is_some_and(|s| s.lot == item.lot.id)
            })
            .ok_or("choose the current occurrence and stock reference")?;
        let opening = self
            .measured
            .get(&item.lot.id)
            .ok_or("missing original weighing")?;
        let Origin::Observation { camera, subject } = &part.origin else {
            return Err("select a measured observation".into());
        };
        if opening.item.part != part.id
            || *subject != opening.subject
            || self.ledger.as_ref().and_then(|l| l.lot(item.lot.id)) != Some(&item.lot)
            || opening.item.lot.grams != item.lot.grams
            || opening.item.lot.uncertainty_g != item.lot.uncertainty_g
        {
            return Err("a changed balance requires a material posting".into());
        }
        let layer = self
            .observations
            .get(camera)
            .filter(|l| l.pin.digest == item.capture)
            .ok_or("survey changed")?;
        let track = layer
            .tracks
            .get(subject)
            .filter(|t| t.visible && t.promoted && t.fidelity != Fidelity::Appearance)
            .ok_or("reconfirm against a current metric capture")?;
        let reading = Confirmation {
            evidence: item.evidence,
            pin: layer.pin.clone(),
            part_revision: item.revision,
            sigma_m: track.sigma_m,
            centre_m: track.at_m,
            extent_m: track.extent_m,
        };
        self.release_affected(|p| p.id == item.part)?;
        let w = self
            .measured
            .get_mut(&item.lot.id)
            .ok_or("missing original weighing")?;
        w.confirmations.push(reading);
        w.validate_confirmations()?;
        self.parts
            .get_mut(&item.part)
            .ok_or("missing measured occurrence")?
            .revision = item
            .revision
            .checked_add(1)
            .ok_or("part revision overflow")?;
        Ok(())
    }

    pub(super) fn validate_measurements(&self) -> Result<(), String> {
        if self.measured.is_empty() {
            return Ok(());
        }
        let opening = self
            .ledger
            .as_ref()
            .ok_or("Measurements need an opening inventory")?
            .opening();
        let mut subjects = BTreeSet::new();
        let mut source = BTreeSet::new();
        let mut counted = 0;
        for lot in opening {
            let Some(w) = self.measured.get(&lot.id) else {
                continue;
            };
            counted += 1;
            if w.item.evidence == [0; 32]
                || w.item.capture != w.pin.digest
                || w.pin.interval().is_none()
                || w.item.lot != *lot
                || w.item.part == 0
                || w.item.revision == 0
                || w.subject == 0
                || !subjects.insert((&w.pin.camera, w.subject))
                || !source.insert(w.item.part)
                || !(0.0..=1e6).contains(&w.sigma_m)
                || w.extent_m.iter().any(|n| !(1e-9..=1e7).contains(n))
                || w.centre_m.iter().any(|n| !(-1e9..=1e9).contains(n))
            {
                return Err("Missing, duplicate or inconsistent stock evidence".into());
            }
            self.measured_volume(lot, w.extent_m.iter().product())?;
            w.validate_confirmations()?;
        }
        if counted != self.measured.len() {
            return Err("Unmatched stock measurement".into());
        }
        Ok(())
    }

    /// Return every source's recorded weighing, even after the original
    /// geometry has been cut or consumed.
    pub fn trace_mass(&self, lot: u64) -> Result<Vec<&Weighing>, String> {
        let inventory = self.ledger.as_ref().ok_or("No stock")?;
        let mut keys = inventory.origins(lot);
        keys.push(lot);
        keys.sort_unstable();
        keys.dedup();
        Ok(keys.iter().filter_map(|id| self.measured.get(id)).collect())
    }
}
