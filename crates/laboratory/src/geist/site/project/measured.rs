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
}

impl World {
    pub(super) fn measure_inventory(&mut self, inventory: Inventory) -> Result<(), String> {
        if self.ledger.is_some()
            || !self.measured.is_empty()
            || !(1..=8192).contains(&inventory.items.len())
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
