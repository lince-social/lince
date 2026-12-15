//! Bind independently weighed stock to existing editable models without
//! manufacturing a camera observation. Follow a lot through every cut,
//! transformation, reservation and installation in the private branch.
use super::{Component, Digest, Inventory, Origin, StockRef, Weighing, World, digest};
use crate::geist::site::stock::{Boundary, Location, Lot, Portion};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelReading {
    pub part: u64,
    pub revision: u64,
    /// Select a lot supplied once in Inventory.loose.
    pub lot: u64,
    pub evidence: Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelInventory {
    pub inventory: Inventory,
    pub bindings: Vec<ModelReading>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelWeighing {
    pub reading: ModelReading,
    pub original: Digest,
    pub extent_m: [f64; 3],
    pub lot: Digest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LotRecord {
    pub issued: Lot,
    pub current: Option<Lot>,
    pub revision: Option<Digest>,
    pub available_g: BTreeMap<Component, u64>,
    pub installed: Option<(u64, u64)>,
    pub source: Option<Weighing>,
    pub model: Option<ModelWeighing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timber: Option<super::Timber>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LotEvent {
    pub transaction: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<Digest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correction: Option<super::Adjustment>,
    pub holder: u64,
    pub posted_s: Option<u64>,
    pub until_s: u64,
    pub boundary: Boundary,
    pub inputs: Vec<Portion>,
    /// Only edges belonging to this material family. A joint operation
    /// can also have independent inputs and outputs outside the selection.
    pub products: BTreeMap<u64, Vec<Portion>>,
    pub destinations: BTreeMap<u64, u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LotHistory {
    pub lot: u64,
    pub ledger_revision: u64,
    pub origins: Vec<u64>,
    pub destinations: Vec<u64>,
    /// Includes intermediate and fully consumed lots and sibling offcuts.
    pub records: BTreeMap<u64, LotRecord>,
    pub locations: BTreeMap<u64, Location>,
    pub events: Vec<LotEvent>,
}

impl World {
    pub(super) fn stock_model(&mut self, input: ModelInventory) -> Result<(), String> {
        if input.bindings.is_empty() || input.bindings.len() > input.inventory.loose.len() {
            return Err("Select independently weighed lots and their model occurrences".into());
        }
        self.measure_inventory(input.inventory)?;
        let ledger = self.ledger.as_ref().ok_or("missing opening inventory")?;
        for reading in input.bindings {
            let lot = ledger.lot(reading.lot).ok_or("unknown opening lot")?;
            let part = self
                .parts
                .get_mut(&reading.part)
                .filter(|p| p.revision == reading.revision && p.stock.is_none())
                .ok_or("choose a current, uncounted occurrence")?;
            if matches!(part.origin, Origin::Observation { .. }) {
                return Err("Use the capture and measured item for an observed part".into());
            }
            if reading.evidence == [0; 32]
                || self.measured.contains_key(&lot.id)
                || self.weighed_models.contains_key(&lot.id)
            {
                return Err("missing evidence or duplicate opening lot".into());
            }
            self.weighed_models.insert(
                lot.id,
                ModelWeighing {
                    reading,
                    original: digest(part)?,
                    extent_m: part.extent_m,
                    lot: digest(lot)?,
                },
            );
            part.stock = Some(StockRef {
                lot: lot.id,
                location: lot.at,
            });
            part.revision = part.revision.checked_add(1).ok_or("revision overflow")?;
        }
        self.validate()
    }

    pub(super) fn validate_model_weighings(&self) -> Result<(), String> {
        if self.weighed_models.is_empty() {
            return Ok(());
        }
        let opening = self.ledger.as_ref().ok_or("missing inventory")?.opening();
        let mut seen: BTreeSet<_> = self.measured.values().map(|w| w.item.part).collect();
        let mut count = 0;
        for lot in opening {
            let Some(w) = self.weighed_models.get(&lot.id) else {
                continue;
            };
            let r = &w.reading;
            if r.lot != lot.id
                || r.evidence == [0; 32]
                || r.part == 0
                || r.revision == 0
                || w.original == [0; 32]
                || w.lot != digest(lot)?
                || !seen.insert(r.part)
                || self.measured.contains_key(&lot.id)
                || w.extent_m.iter().any(|e| !(1e-9..=1e7).contains(e))
            {
                return Err("inconsistent scale reading or repeated occurrence".into());
            }
            self.measured_volume(lot, w.extent_m.iter().product())?;
            count += 1;
        }
        if count != self.weighed_models.len() {
            return Err("unmatched model weighing".into());
        }
        Ok(())
    }

    pub fn inspect_lot(&self, lot: u64, stop: &dyn Fn() -> bool) -> Result<LotHistory, String> {
        let ledger = self.ledger.as_ref().ok_or("open an inventory first")?;
        let origins = ledger.origins(lot);
        if origins.is_empty() {
            return Err("unknown lot".into());
        }
        // The append-only ledger issues each product once. One forward pass
        // from the source leaves reaches the selected lot and all its siblings.
        let mut family: BTreeSet<_> = origins.iter().copied().collect();
        let mut issued: BTreeMap<_, _> = ledger.opening().iter().map(|l| (l.id, l)).collect();
        for receipt in ledger.postings() {
            if stop() {
                return Err("inventory trace cancelled".into());
            }
            for p in &receipt.change.outputs {
                // A complete relocation may preserve the lot identity.
                issued.entry(p.lot.id).or_insert(&p.lot);
                if p.from.iter().any(|v| family.contains(&v.lot)) {
                    family.insert(p.lot.id);
                }
            }
        }
        let mut events = Vec::new();
        let mut holds = BTreeMap::<(u64, Component), u64>::new();
        let mut places = BTreeSet::new();
        for (c, receipt) in ledger
            .postings()
            .iter()
            .map(|r| (&r.change, Some(r)))
            .chain(ledger.pending().map(|c| (c, None)))
        {
            let posted_s = receipt.map(|r| r.at_s);
            if stop() {
                return Err("inventory trace cancelled".into());
            }
            let inputs: Vec<_> = c
                .inputs
                .iter()
                .filter(|p| family.contains(&p.lot))
                .copied()
                .collect();
            let products: BTreeMap<_, _> = c
                .outputs
                .iter()
                .filter(|p| {
                    family.contains(&p.lot.id) || p.from.iter().any(|v| family.contains(&v.lot))
                })
                .map(|p| (p.lot.id, p.from.clone()))
                .collect();
            if inputs.is_empty() && products.is_empty() {
                continue;
            }
            let destinations: BTreeMap<_, _> = c
                .outputs
                .iter()
                .filter(|p| products.contains_key(&p.lot.id))
                .map(|p| (p.lot.id, p.lot.at))
                .collect();
            places.extend(destinations.values().copied());
            if posted_s.is_none() {
                for p in &inputs {
                    let reserved = holds.entry((p.lot, p.component)).or_default();
                    *reserved = reserved.checked_add(p.grams).ok_or("held mass overflow")?;
                }
            }
            events.push(LotEvent {
                transaction: c.transaction,
                receipt: receipt.map(digest).transpose()?,
                correction: self.corrections.get(&c.transaction).cloned(),
                holder: c.holder,
                posted_s,
                until_s: c.until_s,
                boundary: c.boundary.clone(),
                inputs,
                products,
                destinations,
            });
        }
        let installed: BTreeMap<_, _> = self
            .parts
            .values()
            .filter_map(|p| Some((p.stock?.lot, (p.id, p.revision))))
            .collect();
        let mut records = BTreeMap::new();
        for key in family {
            if stop() {
                return Err("inventory trace cancelled".into());
            }
            let issue = *issued.get(&key).ok_or("missing stock origin")?;
            let current = ledger.lot(key);
            let mut available_g = BTreeMap::new();
            if let Some(stock) = current {
                for (&component, &g) in &stock.grams {
                    let held = holds.get(&(key, component)).copied().unwrap_or(0);
                    let available = g.checked_sub(held).ok_or("overdrawn hold")?;
                    available_g.insert(component, if self.standing(key) { 0 } else { available });
                }
            }
            places.insert(issue.at);
            records.insert(
                key,
                LotRecord {
                    issued: issue.clone(),
                    current: current.cloned(),
                    revision: current.map(digest).transpose()?,
                    available_g,
                    installed: installed.get(&key).copied(),
                    source: self.measured.get(&key).cloned(),
                    model: self.weighed_models.get(&key).cloned(),
                    timber: self.construction.as_deref().and_then(|c|c.timber.get(&key)).cloned(),
                },
            );
        }
        let mut locations = BTreeMap::new();
        for at in places {
            locations.insert(at, ledger.location(at).ok_or("missing location")?.clone());
        }
        Ok(LotHistory {
            lot,
            ledger_revision: ledger.revision(),
            origins,
            destinations: ledger.destinations(lot),
            records,
            locations,
            events,
        })
    }
}
