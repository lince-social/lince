//! A caller picks the exact fields to expose. This same private feature
//! works with local, learned and service controllers, recordings and the
//! training UI. Quantities involving conservation are read-only. The owner
//! applies material and terrain changes through reservation-backed steps.
use super::{Component, Digest, Geometry, World, digest, identity};
use crate::geist::control::{
    Channel, Command, Controller, Decision, Deployment, Feature, Mode, Schema, store::Snapshot,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Quantity {
    Centre { part: u64, axis: usize },
    Extent { part: u64, axis: usize },
    Available { lot: u64, component: Component },
    OnHand { lot: u64, component: Component },
    Reserved { lot: u64, component: Component },
    Uncertainty { lot: u64 },
    Mass { lot: u64 },
    StandardWeight { part: u64 },
    Inertia { part: u64, axis: usize },
    Height { cell: usize },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub quantity: Quantity,
    pub name: String,
    /// None grants observation only. Commands are absolute, in the
    /// observation's units. The output order skips read-only fields.
    pub write: Option<[f64; 2]>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drive {
    pub fields: Vec<Field>,
    pub deployment: Deployment,
    pub ticks: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Move {
    pub at_ns: u64,
    pub decision: Decision,
    pub inputs: Vec<f64>,
    pub commands: Vec<Command>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Trial {
    pub deployment: Digest,
    pub trace: Vec<Move>,
    pub after: Snapshot,
    pub changed: Vec<u64>,
}

/// A sparse editable copy. Only selected values cross the feature boundary.
/// Effects persist in this design copy after release. A host must call
/// review() against the same source to turn the result into an Edit.
#[derive(Clone)]
pub struct Surface {
    fields: Vec<Field>,
    writable: Vec<usize>,
    start: Snapshot,
    current: Snapshot,
    source: Digest,
}

impl World {
    pub fn feature(&self, fields: &[Field]) -> Result<Surface, String> {
        if fields.is_empty() || fields.len() > 4096 {
            return Err("select between one and 4096 fields".into());
        }
        let mut inputs = Vec::new();
        let mut outputs = Vec::new();
        let mut values = Vec::new();
        let mut writable = Vec::new();
        let mut seen = BTreeSet::new();
        let mut topology = Vec::new();
        for (i, f) in fields.iter().enumerate() {
            if !seen.insert(f.quantity) {
                return Err("duplicate scenario field".into());
            }
            let (value, port, editable, semantics) = match f.quantity {
                Quantity::Centre { part, axis } | Quantity::Extent { part, axis } => {
                    let p = self.parts.get(&part).ok_or("missing selected part")?;
                    let stamp = digest(&(p.parent, p.stock, &p.origin, &p.name))?;
                    if axis >= 3 {
                        return Err("invalid field axis".into());
                    }
                    if matches!(f.quantity, Quantity::Centre { .. }) {
                        (
                            p.centre_m[axis],
                            Channel::real(&f.name, "m", -1e9, 1e9),
                            true,
                            stamp,
                        )
                    } else {
                        (
                            p.extent_m[axis],
                            Channel::real(&f.name, "m", 1e-9, 1e7),
                            p.stock.is_none()
                                && !matches!(p.origin, super::Origin::Document { .. }),
                            stamp,
                        )
                    }
                }
                Quantity::StandardWeight { part } | Quantity::Inertia { part, .. } => {
                    let reading = self.inspect_part(part)?;
                    let lot = reading.stock.ok_or("weigh the selected part first")?;
                    let stamp = digest(&(lot, &self.parts[&part].origin, self.parts[&part].extent_m))?;
                    if let Quantity::Inertia { axis, .. } = f.quantity {
                        let moments = reading.inertia_kg_m2.ok_or("unknown inertia")?;
                        (
                            *moments.get(axis).ok_or("invalid inertia axis")?,
                            Channel::real(&f.name, "kg*m^2", 0., 1e32),
                            false,
                            stamp,
                        )
                    } else {
                        (
                            reading.standard_weight_n.ok_or("unknown weight")?,
                            Channel::real(&f.name, "N", 0., 1e18),
                            false,
                            stamp,
                        )
                    }
                }
                Quantity::Available { lot, .. } | Quantity::Mass { lot }
                | Quantity::OnHand { lot, .. } | Quantity::Reserved { lot, .. }
                | Quantity::Uncertainty { lot } => {
                    let ledger = self.ledger.as_ref().ok_or("missing inventory")?;
                    let stock = ledger.lot(lot).ok_or("missing lot")?;
                    let grams = match f.quantity {
                        Quantity::Available { component, .. } | Quantity::OnHand { component, .. }
                        | Quantity::Reserved { component, .. } => {
                            let on_hand = *stock.grams.get(&component).ok_or("unknown lot component")?;
                            match f.quantity {
                                Quantity::Reserved { .. } => on_hand.checked_sub(ledger.available(lot, component))
                                    .ok_or("invalid held balance")?,
                                Quantity::Available { .. } if self.standing(lot) => 0,
                                Quantity::Available { .. } => ledger.available(lot, component),
                                _ => on_hand,
                            }
                        }
                        Quantity::Uncertainty { .. } => ledger.portion_uncertainty_g(stock,stock.mass()?)?,
                        _ => stock.mass()?,
                    };
                    (
                        grams as f64 * 0.001,
                        Channel::real(&f.name, "kg", 0., 1e17),
                        false,
                        digest(&(ledger.branch(), stock.at, &stock.name))?,
                    )
                }
                Quantity::Height { cell } => {
                    let t = self.terrain.as_ref().ok_or("missing terrain")?;
                    (
                        *t.heights_m.get(cell).ok_or("unknown terrain cell")?,
                        Channel::real(&f.name, "m", -1e6, 1e6),
                        false,
                        digest(&(t.size, t.origin_m, t.cell_m))?,
                    )
                }
            };
            if let Some([min, max]) = f.write {
                if !editable || !port.accepts(min) || !port.accepts(max) || min > max {
                    return Err("read-only field or invalid write grant".into());
                }
                writable.push(i);
                outputs.push(Channel::real(&f.name, &port.unit, min, max));
            }
            inputs.push(port);
            values.push(Some(value));
            topology.push(semantics);
        }
        let key = digest(&(&self.owner, &self.frame, fields))?;
        let schema = Schema {
            identity: format!("site/{}", blake3::Hash::from_bytes(key)),
            revision: identity(&(self.grant_epoch, topology))?,
            inputs,
            outputs,
        };
        let start = Snapshot { schema, values };
        start.validate()?;
        Ok(Surface {
            fields: fields.to_vec(),
            writable,
            current: start.clone(),
            start,
            source: digest(self)?,
        })
    }

    pub(super) fn drive(&mut self, spec: Drive, stop: &dyn Fn() -> bool) -> Result<Trial, String> {
        let mut feature = self.feature(&spec.fields)?;
        let d = spec.deployment;
        let cost = d
            .binding
            .senses
            .len()
            .saturating_add(d.binding.actions.len() * 3 + 32);
        if !(1..=10000).contains(&spec.ticks) || cost.saturating_mul(spec.ticks as usize) > 256000 {
            return Err("reduce scenario decision horizon or mapping size".into());
        }
        let deployment = digest(&d)?;
        let mut controller = Controller::new(&d, &feature, Mode::Live)?;
        let mut trace = Vec::with_capacity(spec.ticks as usize);
        let mut due = 0;
        for _ in 0..spec.ticks {
            if stop() {
                return Err("scenario cancelled".into());
            }
            let decision = controller.tick(&mut feature, due)?;
            trace.push(Move {
                at_ns: due,
                decision,
                inputs: controller.input().to_vec(),
                commands: controller.commands().to_vec(),
            });
            let next = controller.next_deadline();
            if next <= due {
                return Err("invalid decision clock".into());
            }
            due = next;
        }
        controller.release(&mut feature)?;
        let changed = if let Some(edit) = feature.review(self)? {
            self.edit(edit, None)?
        } else {
            vec![]
        };
        Ok(Trial {
            deployment,
            trace,
            after: feature.current,
            changed,
        })
    }
}

impl Feature for Surface {
    fn schema(&self) -> Result<Schema, String> {
        Ok(self.start.schema.clone())
    }
    fn identity(&self) -> Option<&str> {
        Some(&self.start.schema.identity)
    }
    fn stamp(&self) -> Option<u64> {
        Some(self.start.schema.revision)
    }
    fn read(&self, index: usize) -> Option<f64> {
        self.current.values.get(index).copied().flatten()
    }
    fn apply(&mut self, commands: &[Command]) -> Result<(), String> {
        if commands.windows(2).any(|p| p[0].port >= p[1].port)
            || commands.iter().any(|p| {
                self.start
                    .schema
                    .outputs
                    .get(p.port)
                    .is_none_or(|c| !c.accepts(p.value))
            })
        {
            return Err("unavailable field, ambiguous or out-of-range command".into());
        }
        for c in commands {
            self.current.values[self.writable[c.port]] = Some(c.value);
        }
        Ok(())
    }
    fn release(&mut self) -> Result<(), String> {
        Ok(())
    }
}

impl Surface {
    pub fn review(&self, world: &World) -> Result<Option<Geometry>, String> {
        self.review_pinned(world, digest(world)?)
    }

    /// A comparison can evaluate many controllers on the same immutable
    /// snapshot. Hash the source once for that group.
    pub(super) fn review_pinned(
        &self,
        world: &World,
        source: Digest,
    ) -> Result<Option<Geometry>, String> {
        if self.source != source {
            return Err("scenario changed while the policy was active".into());
        }
        let mut changed = BTreeMap::new();
        let mut remove = BTreeMap::new();
        for &i in &self.writable {
            if self.start.values[i] == self.current.values[i] {
                continue;
            }
            let field = self.fields[i].quantity;
            let (id, axis) = match field {
                Quantity::Centre { part, axis } | Quantity::Extent { part, axis } => (part, axis),
                _ => return Err("unavailable write".into()),
            };
            let old = world.parts.get(&id).ok_or("missing selected part")?;
            let next = changed.entry(id).or_insert_with(|| old.clone());
            next.revision = old
                .revision
                .checked_add(1)
                .ok_or("part revision overflow")?;
            let value = self.current.values[i].ok_or("missing command value")?;
            if matches!(field, Quantity::Centre { .. }) {
                next.centre_m[axis] = value;
            } else {
                next.extent_m[axis] = value;
            }
            remove.insert(id, old.revision);
        }
        Ok((!changed.is_empty()).then(|| Geometry {
            remove,
            put: changed.into_values().collect(),
        }))
    }
}
