//! Editable scenarios for arbitrary selected scenes. Operations have one
//! implementation shared by direct callers, model jobs and replay. All changes
//! are private until the host publishes a fully validated generation.
mod capture;
mod catchment;
mod controls;
mod corrections;
mod evidence;
mod estimator;
mod exchange;
mod generation;
mod geometry;
mod ground;
mod homestead;
mod inventory;
mod measured;
mod photos;
mod planning;
mod publication;
mod ranking;
mod scenario;
mod terrain;
mod worker;
pub use capture::*;
pub use catchment::*;
pub use controls::*;
pub use corrections::*;
pub use evidence::*;
pub use estimator::*;
pub use exchange::*;
pub use generation::*;
pub use geometry::*;
pub use ground::*;
pub use homestead::*;
pub use inventory::*;
pub use measured::*;
pub use photos::*;
pub use planning::*;
pub use publication::{DesignCommand, Finish, NativeReview, OccupiedReview, Verified};
pub use ranking::*;
pub use scenario::*;
pub use terrain::*;
pub use worker::{METHOD, run};

use super::{
    Digest, digest,
    stock::{Balance, Change, Component, Ledger},
};
use crate::geist::{control::store::Snapshot, fingerprint, scenarios::portable};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Named and positional arguments checked against their native variants.
pub fn operation_arguments() -> serde_json::Value {
    let named = crate::geist_owner_arguments!(Operation {
        "InspectPart" => InspectPart {part:u64},
        "InspectLot" => InspectLot {lot:u64},
        "Revert" => Revert {camera:String,subject:u64},
        "Generate" => Generate {request:Box<Generation>},
        "Reserve" => Reserve {expected:u64,at_s:u64,change:Change},
        "Release" => Release {transaction:u64,holder:u64},
        "Expire" => Expire {at_s:u64},
        "Post" => Post {expected:Option<u64>,at_s:u64,change:Change,edit:Geometry},
        "Upstream" => Upstream {outlet:usize,slices:u16},
        "Build" => Build {study:Box<super::Study>,select:Option<Digest>},
        "Replan" => Replan {prior:Box<super::Study>,study:Box<super::Study>,select:Option<Digest>},
    });
    crate::geist_owner_arguments!(tuple Operation {
        "IdentifySource" => IdentifySource(source:Box<Source>),
        "Observe" => Observe(input:Box<Observation>),
        "ReconcileCapture" => ReconcileCapture(input:Box<Reconciliation>),
        "Promote" => Promote(promotion:Promotion),
        "SurveyInventory" => SurveyInventory(input:Box<Inventory>),
        "Reweigh" => Reweigh(item:Box<MeasuredItem>),
        "CorrectStock" => CorrectStock(correction:Box<Correction>),
        "StockModel" => StockModel(input:Box<ModelInventory>),
        "Edit" => Edit(geometry:Geometry),
        "SurveyTerrain" => SurveyTerrain(input:Box<SiteSurvey>),
        "Terrain" => Terrain(grade:Box<Grade>),
        "Plan" => Plan(brief:Box<Brief>),
        "PlanFromParts" => PlanFromParts(brief:Box<PartBrief>),
        "FromSurvey" => FromSurvey(study:Box<super::Study>),
        "Rank" => Rank(rank:Box<Rank>),
        "Offer" => Offer(fields:Vec<Field>),
        "Drive" => Drive(input:Box<Drive>),
        "Simulate" => Simulate(input:Box<portable::Drawing>),
        "Compare" => Compare(input:Box<portable::Experiment>),
        "CompareSite" => CompareSite(input:Box<SiteExperiment>),
    } in named)
}

const INPUT_LIMIT: u64 = 16 << 20;
const OUTPUT_LIMIT: u64 = 24 << 20;
const MAX_OPERATIONS: usize = 256;
const MAX_PARTS: usize = 8192;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    pub name: String,
    /// The ledger stores grams. The density interval permits volume
    /// conversion and propagates uncertainty outside the exact integer fold.
    pub density_kg_m3: [f64; 2],
    pub evidence: Digest,
    pub tolerance_g: u64,
}

impl Material {
    pub fn mass_bounds_g(&self, volume_m3: f64) -> Result<[u64; 2], String> {
        let [lo, hi] = self.density_kg_m3;
        if !label(&self.name)
            || !(1e-9..=1e8).contains(&lo)
            || !(lo..=1e8).contains(&hi)
            || self.evidence == [0; 32]
            || !(0.0..=1e7).contains(&volume_m3)
        {
            return Err("invalid material, density interval or volume".into());
        }
        Ok([
            ((lo * volume_m3 * 1000.).floor() as u64).saturating_sub(self.tolerance_g),
            ((hi * volume_m3 * 1000.).ceil() as u64)
                .checked_add(self.tolerance_g)
                .ok_or("material uncertainty overflow")?,
        ])
    }
}

/// Captured, private state. The grant epoch is a dependency, never authority
/// supplied by a worker. The host rechecks the actual grant when publishing.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct World {
    pub owner: String,
    pub frame: String,
    pub grant_epoch: u64,
    pub revision: u64,
    pub parts: BTreeMap<u64, Part>,
    pub observations: BTreeMap<String, Layer>,
    pub materials: BTreeMap<u64, Material>,
    /// Original mass observations survive cutting, moving and consumption.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub measured: BTreeMap<u64, Weighing>,
    /// Independent scale readings for authored or imported occurrences.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub weighed_models: BTreeMap<u64, ModelWeighing>,
    pub ledger: Option<Ledger>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub corrections: BTreeMap<u64, Adjustment>,
    /// Opening observations, plan and posted dependencies survive subsequent
    /// edits whose receipt list contains only the most recent operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub construction: Option<Box<Installed>>,
    pub terrain: Option<Terrain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_source: Option<SiteSource>,
    pub reservations: BTreeMap<u64, Digest>,
    pub retired: BTreeSet<u64>,
}

fn label(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 256 && !name.contains(char::is_control)
}

impl World {
    fn measured_volume(&self, lot: &super::stock::Lot, volume_m3: f64) -> Result<(), String> {
        if lot.grams.len() != 1 {
            return Ok(());
        }
        if let Some((&Component::Custom(id), &grams)) = lot.grams.first_key_value() {
            let material = self
                .materials
                .get(&id)
                .ok_or("missing material definition")?;
            let [min, max] = material.mass_bounds_g(volume_m3)?;
            if grams.saturating_add(lot.uncertainty_g) < min
                || grams.saturating_sub(lot.uncertainty_g) > max
            {
                return Err(format!(
                    "{} mass and volume disagree with measured density",
                    lot.name
                ));
            }
        }
        Ok(())
    }

    pub fn empty(owner: impl Into<String>, frame: impl Into<String>, grant_epoch: u64) -> Self {
        Self {
            owner: owner.into(),
            frame: frame.into(),
            grant_epoch,
            revision: 1,
            parts: BTreeMap::new(),
            observations: BTreeMap::new(),
            materials: BTreeMap::new(),
            measured: BTreeMap::new(),
            weighed_models: BTreeMap::new(),
            ledger: None,
            corrections: BTreeMap::new(),
            construction: None,
            terrain: None,
            site_source: None,
            reservations: BTreeMap::new(),
            retired: BTreeSet::new(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !label(&self.owner)
            || !label(&self.frame)
            || self.grant_epoch == 0
            || self.revision == 0
            || self.parts.len() > MAX_PARTS
            || self.observations.len() > 64
            || self.retired.len() > MAX_PARTS * 4
            || self.retired.contains(&0)
            || self.materials.len() > 1024
        {
            return Err("invalid scene identity, revision or world size".into());
        }
        for (&id, mat) in &self.materials {
            if id == 0 {
                return Err("material identity required".into());
            }
            mat.mass_bounds_g(1.)?;
        }
        if let Some(terrain) = &self.terrain {
            terrain.validate()?;
        }
        if let Some(source) = &self.site_source {
            source.validate(self)?;
        }
        self.validate_layers()?;
        self.validate_parts()?;
        self.validate_measurements()?;
        self.validate_model_weighings()?;
        self.validate_corrections()?;
        self.validate_installation()?;
        match &self.ledger {
            Some(ledger) => {
                ledger.audit()?;
                let keys: BTreeSet<_> = ledger.pending().map(|c| c.transaction).collect();
                if keys != self.reservations.keys().copied().collect() {
                    return Err("scenario and material reservation sets differ".into());
                }
                for key in ledger.balances()?.keys() {
                    if let Component::Custom(id) = key
                        && !self.materials.contains_key(id)
                    {
                        return Err("missing material definition".into());
                    }
                }
            }
            None if !self.reservations.is_empty() => return Err("missing inventory".into()),
            None => {}
        }
        Ok(())
    }

    /// Dependencies of an outstanding stock reservation. Authority is
    /// checked again by the owner separately from this geometry comparison.
    fn pin(&self, change: &Change) -> Result<Digest, String> {
        let stock = self.ledger.as_ref().ok_or("missing inventory")?;
        // A second hold on a different portion of the same loose lot may
        // settle first. The ledger tracks those quantities. Only re-pin the
        // specific custody, materials and installed geometry used here.
        let inputs: BTreeSet<_> = change.inputs.iter().map(|p| p.lot).collect();
        let mut places = BTreeMap::new();
        for at in inputs
            .iter()
            .filter_map(|id| stock.lot(*id).map(|l| l.at))
            .chain(change.outputs.iter().map(|p| p.lot.at))
        {
            places.insert(
                at,
                stock
                    .location(at)
                    .ok_or("missing reservation destination")?,
            );
        }
        let mut materials = BTreeMap::new();
        for c in change.inputs.iter().map(|v| v.component).chain(
            change
                .outputs
                .iter()
                .flat_map(|p| p.lot.grams.keys().copied()),
        ) {
            if let Component::Custom(id) = c {
                materials.insert(
                    id,
                    self.materials
                        .get(&id)
                        .ok_or("missing material definition")?,
                );
            }
        }
        let mut geometry = BTreeMap::new();
        let mut evidence = BTreeMap::new();
        // A cut, move or reassembly can outlive the original proxy. Bind
        // every contributing weighing, including those behind loose stock.
        let mut measurements = BTreeMap::new();
        let mut model_measurements = BTreeMap::new();
        if !self.measured.is_empty() || !self.weighed_models.is_empty() {
            for lot in stock.origins_of(inputs.iter().copied()) {
                if let Some(weighing) = self.measured.get(&lot) {
                    measurements.insert(lot, weighing);
                }
                if let Some(reading) = self.weighed_models.get(&lot) {
                    model_measurements.insert(lot, reading);
                }
            }
        }
        for p in self
            .parts
            .values()
            .filter(|p| p.stock.is_some_and(|r| inputs.contains(&r.lot)))
        {
            let mut at = Some(p.id);
            while let Some(id) = at {
                let part = self.parts.get(&id).ok_or("missing part parent")?;
                if geometry.insert(id, part).is_some() {
                    break;
                }
                if let Origin::Observation { camera, subject } = &part.origin {
                    let layer = self
                        .observations
                        .get(camera)
                        .ok_or("missing source camera")?;
                    let track = layer.tracks.get(subject).ok_or("missing source evidence")?;
                    evidence.insert(id, (&layer.pin, track));
                }
                at = part.parent;
            }
        }
        let base = digest(&(
            &self.owner,
            &self.frame,
            self.grant_epoch,
            stock.branch(),
            stock.geometry(),
            change,
            geometry,
            evidence,
            measurements,
            places,
            materials,
        ))?;
        if model_measurements.is_empty() {
            return Ok(base);
        }
        digest(&(base, model_measurements))
    }

    /// A changed source or support invalidates the private holds that read
    /// it. Traverse installed geometry once, independently of lease count.
    fn release_affected(&mut self, affected: impl Fn(&Part) -> bool) -> Result<(), String> {
        if self.reservations.is_empty() {
            return Ok(());
        }
        let lots: BTreeSet<_> = self
            .parts
            .values()
            .filter_map(|part| {
                let lot = part.stock?.lot;
                let mut next = Some(part);
                while let Some(p) = next {
                    if affected(p) {
                        return Some(lot);
                    }
                    next = p.parent.and_then(|id| self.parts.get(&id));
                }
                None
            })
            .collect();
        if lots.is_empty() {
            return Ok(());
        }
        let stale: Vec<_> = self
            .stock()?
            .pending()
            .filter(|change| change.inputs.iter().any(|input| lots.contains(&input.lot)))
            .map(|change| (change.transaction, change.holder))
            .collect();
        for (transaction, holder) in stale {
            self.stock()?.abandon(transaction, holder)?;
            self.reservations.remove(&transaction);
        }
        Ok(())
    }

    pub fn fork(&self, owner: impl Into<String>, branch: u64) -> Result<Self, String> {
        self.validate()?;
        let mut next = self.clone();
        next.owner = owner.into();
        if next.owner == self.owner || !label(&next.owner) {
            return Err("a fork needs a fresh owner".into());
        }
        next.revision = 1;
        next.reservations.clear();
        next.ledger = self.ledger.as_ref().map(|l| l.fork(branch)).transpose()?;
        for part in next.parts.values_mut() {
            part.behavior = None;
        }
        Ok(next)
    }

    fn stock(&mut self) -> Result<&mut Ledger, String> {
        self.ledger
            .as_mut()
            .ok_or_else(|| "operation requires an opening inventory".into())
    }

    fn lease(&mut self, revision: u64, at_s: u64, change: Change) -> Result<(), String> {
        if change.inputs.iter().any(|i| self.standing(i.lot)) {
            return Err("A standing tree is retained site evidence. Choose a revised harvest plan before cutting it".into());
        }
        let key = change.transaction;
        let pin = self.pin(&change)?;
        if self.reservations.get(&key).is_some_and(|p| p != &pin) {
            return Err("reservation measurements are stale".into());
        }
        self.stock()?.reserve(revision, at_s, change)?;
        if self.stock()?.pending().any(|c| c.transaction == key) {
            self.reservations.insert(key, pin);
        }
        Ok(())
    }

    fn post(&mut self, at_s: u64, change: &Change, edit: Geometry) -> Result<(), String> {
        let pin = self.pin(change)?;
        if self.reservations.get(&change.transaction) != Some(&pin) {
            return Err("reservation missing or affected scene changed".into());
        }
        let drawn: BTreeSet<_> = change.inputs.iter().map(|c| c.lot).collect();
        if self.parts.values().any(|p| {
            p.stock.is_some_and(|r| drawn.contains(&r.lot)) && !edit.remove.contains_key(&p.id)
        }) {
            return Err("a posting from installed stock must update its part".into());
        }
        let ledger = self.stock()?;
        ledger.commit(change, ledger.geometry(), at_s)?;
        self.reservations.remove(&change.transaction);
        self.edit(edit, Some(change))?;
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Operation {
    IdentifySource(Box<Source>),
    Observe(Box<Observation>),
    ReconcileCapture(Box<Reconciliation>),
    Promote(Promotion),
    InspectPart {
        part: u64,
    },
    SurveyInventory(Box<Inventory>),
    Reweigh(Box<MeasuredItem>),
    CorrectStock(Box<Correction>),
    StockModel(Box<ModelInventory>),
    InspectLot {
        lot: u64,
    },
    Revert {
        camera: String,
        subject: u64,
    },
    Edit(Geometry),
    Generate {
        request: Box<Generation>,
    },
    Reserve {
        expected: u64,
        at_s: u64,
        change: Change,
    },
    Release {
        transaction: u64,
        holder: u64,
    },
    Expire {
        at_s: u64,
    },
    /// Commit a previous reservation, or reserve and commit at one boundary
    /// when expected contains the starting ledger revision.
    Post {
        expected: Option<u64>,
        at_s: u64,
        change: Change,
        edit: Geometry,
    },
    SurveyTerrain(Box<SiteSurvey>),
    Terrain(Box<Grade>),
    Upstream {
        outlet: usize,
        slices: u16,
    },
    Plan(Box<Brief>),
    PlanFromParts(Box<PartBrief>),
    FromSurvey(Box<super::Study>),
    Build {
        study: Box<super::Study>,
        select: Option<Digest>,
    },
    Replan {
        prior: Box<super::Study>,
        study: Box<super::Study>,
        select: Option<Digest>,
    },
    Rank(Box<Rank>),
    /// Obtain an exact training and control schema without changing the world.
    Offer(Vec<Field>),
    Drive(Box<Drive>),
    Drawings,
    Simulate(Box<portable::Drawing>),
    Compare(Box<portable::Experiment>),
    CompareSite(Box<SiteExperiment>),
    Audit,
}

/// Public operation names match the externally tagged wire representation.
pub fn operations() -> &'static [&'static str] {
    &[
        "IdentifySource",
        "Observe",
        "ReconcileCapture",
        "Promote",
        "InspectPart",
        "SurveyInventory",
        "Reweigh",
        "CorrectStock",
        "StockModel",
        "InspectLot",
        "Revert",
        "Edit",
        "Generate",
        "Reserve",
        "Release",
        "Expire",
        "Post",
        "SurveyTerrain",
        "Terrain",
        "Upstream",
        "Plan",
        "PlanFromParts",
        "FromSurvey",
        "Build",
        "Replan",
        "Rank",
        "Offer",
        "Drive",
        "Drawings",
        "Simulate",
        "Compare",
        "CompareSite",
        "Audit",
    ]
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: u64,
    pub after: BTreeSet<u64>,
    pub operation: Operation,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u16,
    pub world: World,
    pub steps: Vec<Step>,
}

impl Request {
    /// A preview with a source frame must be replayed from the caller's
    /// original input. The editable branch only keeps derived observations.
    pub fn contains_frames(&self) -> bool {
        self.steps.iter().any(|step| match &step.operation {
            Operation::IdentifySource(source) => source.contains_frames(),
            Operation::Observe(obs) => obs.source.contains_frames(),
            Operation::ReconcileCapture(rec) => rec.incoming.source.contains_frames(),
            Operation::SurveyTerrain(survey) => matches!(&survey.elevations,
                Elevations::Ground { source, .. } if source.contains_frames()),
            _ => false,
        })
    }

    pub fn new(world: World, operations: Vec<Operation>) -> Self {
        let steps = operations
            .into_iter()
            .enumerate()
            .map(|(i, operation)| Step {
                id: i as u64 + 1,
                after: if i == 0 {
                    BTreeSet::new()
                } else {
                    BTreeSet::from([i as u64])
                },
                operation,
            })
            .collect();
        Self {
            version: 1,
            world,
            steps,
        }
    }

    /// Ready to edit in Laboratory. Every part, constraint, identity and
    /// action is in the request. The dispatcher never sees a study name.
    pub fn example() -> Self {
        let part = Part::proxy(1, "Canopy", [3., 2., 1.8], [4., 2., 0.2]);
        Self::new(
            World::empty("new scenario", "local east north up metres", 1),
            vec![
                Operation::Edit(Geometry::place(part)),
                Operation::Compare(Box::new(portable::Experiment::example())),
                Operation::Audit,
            ],
        )
    }

    /// Return all invalidated steps, preserving independent work and IDs.
    pub fn affected(&self, changed: &BTreeSet<u64>) -> Result<BTreeSet<u64>, String> {
        let mut stale = changed.clone();
        for i in self.order()? {
            let step = &self.steps[i];
            if !step.after.is_disjoint(&stale) {
                stale.insert(step.id);
            }
        }
        Ok(stale)
    }

    fn order(&self) -> Result<Vec<usize>, String> {
        if self.version != 1 || self.steps.is_empty() || self.steps.len() > MAX_OPERATIONS {
            return Err("unsupported project version or step count".into());
        }
        let mut indices = BTreeMap::new();
        for (i, step) in self.steps.iter().enumerate() {
            if step.id == 0 || indices.insert(step.id, i).is_some() {
                return Err("duplicate or missing step identity".into());
            }
        }
        let mut done = BTreeSet::new();
        let mut order = Vec::new();
        while order.len() < self.steps.len() {
            let (&id, &i) = indices
                .iter()
                .find(|(key, i)| !done.contains(*key) && self.steps[**i].after.is_subset(&done))
                .ok_or("unresolved or cyclic project dependency")?;
            done.insert(id);
            order.push(i);
        }
        Ok(order)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Outcome {
    Identified(Digest),
    Generated(GenerationPreview),
    Observed(Review),
    Inspected(Inspection),
    Traced(LotHistory),
    Corrected {
        adjustment: Adjustment,
        posted: bool,
    },
    Geometry {
        parts: Vec<u64>,
    },
    Stock {
        revision: u64,
        transaction: Option<u64>,
    },
    Surveyed(SiteSource),
    Terrain(Grading),
    Upstream(Catchment),
    Plan(Alternatives),
    Study(Box<super::Study>),
    Construction(Construction),
    Ranked(Ranking),
    Offered(Snapshot),
    Driven(Trial),
    Drawings(Vec<portable::Drawing>),
    Compared(portable::Report),
    ComparedSite(SiteComparison),
    Audit(BTreeMap<Component, Balance>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub step: u64,
    pub operation: Digest,
    pub revision: u64,
    pub outcome: Outcome,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub source: Digest,
    pub world: World,
    pub receipts: Vec<Receipt>,
}

/// Shared Cell and native owner candidate envelope. Hash the complete
/// envelope when saving it. It carries no authority to publish.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub parent: Option<Digest>,
    pub branch: String,
    pub input: Request,
    pub reply: Reply,
}

impl Reply {
    pub fn next(&self, operations: Vec<Operation>) -> Request {
        Request::new(self.world.clone(), operations)
    }
}

/// Deterministic private evaluation. No side effects escape a failed step.
pub fn execute(request: Request, stop: impl Fn() -> bool) -> Result<Reply, String> {
    let source = fingerprint(&request, INPUT_LIMIT)?.0;
    let order = request.order()?;
    let Request {
        mut world, steps, ..
    } = request;
    world.validate()?;
    let mut receipts = Vec::with_capacity(steps.len());
    let mut remaining = OUTPUT_LIMIT;
    let mut steps: Vec<_> = steps.into_iter().map(Some).collect();
    for i in order {
        if stop() {
            return Err("project cancelled".into());
        }
        let step = steps[i].take().ok_or("duplicate project step")?;
        let operation = digest(&step)?;
        let outcome = world
            .apply(step.operation, &step.after, &receipts, &stop)
            .map_err(|e| format!("step {} · {e}", step.id))?;
        let changed = match &outcome {
            Outcome::Audit(_)
            | Outcome::Study(_)
            | Outcome::Identified(_)
            | Outcome::Ranked(_)
            | Outcome::Traced(_)
            | Outcome::Inspected(_)
            | Outcome::Upstream(_)
            | Outcome::Compared(_)
            | Outcome::Offered(_)
            | Outcome::Drawings(_) => false,
            Outcome::Driven(t) => !t.changed.is_empty(),
            Outcome::Generated(g) => g.recipe.is_some(),
            Outcome::Corrected { posted, .. } => *posted,
            Outcome::ComparedSite(t) => !t.changed.is_empty(),
            Outcome::Plan(p) => p.installed.is_some(),
            Outcome::Construction(p) => p.selected.is_some(),
            Outcome::Observed(r) => r.accepted,
            _ => true,
        };
        if changed {
            world.revision = world
                .revision
                .checked_add(1)
                .ok_or("scene revision overflow")?;
        }
        let receipt = Receipt {
            step: step.id,
            operation,
            revision: world.revision,
            outcome,
        };
        remaining -= fingerprint(&receipt, remaining)?.1;
        receipts.push(receipt);
    }
    world.validate()?;
    let reply = Reply {
        source,
        world,
        receipts,
    };
    fingerprint(&reply, OUTPUT_LIMIT)?;
    Ok(reply)
}

impl World {
    fn apply(
        &mut self, op: Operation, after: &BTreeSet<u64>, receipts: &[Receipt], stop: &dyn Fn() -> bool,
    ) -> Result<Outcome, String> {
        let transaction = match op {
            Operation::IdentifySource(source) => {
                return source.fingerprint().map(Outcome::Identified);
            }
            Operation::Observe(obs) => return self.observe(*obs, stop).map(Outcome::Observed),
            Operation::ReconcileCapture(resolution) => {
                return self
                    .reconcile_capture(*resolution, stop)
                    .map(Outcome::Observed);
            }
            Operation::InspectPart { part } => {
                return self.inspect_part(part).map(Outcome::Inspected);
            }
            Operation::Promote(p) => {
                let id = self.promote(p)?;
                return Ok(Outcome::Geometry { parts: vec![id] });
            }
            Operation::SurveyInventory(inventory) => {
                self.measure_inventory(*inventory)?;
                None
            }
            Operation::Reweigh(item) => {
                self.reweigh(*item)?;
                None
            }
            Operation::CorrectStock(correction) => {
                let (adjustment, posted) = self.correct(*correction)?;
                return Ok(Outcome::Corrected { adjustment, posted });
            }
            Operation::StockModel(inventory) => {
                self.stock_model(*inventory)?;
                None
            }
            Operation::InspectLot { lot } => {
                return self.inspect_lot(lot, stop).map(Outcome::Traced);
            }
            Operation::Revert { camera, subject } => {
                self.revert(&camera, subject)?;
                return Ok(Outcome::Geometry {
                    parts: vec![subject],
                });
            }
            Operation::Edit(edit) => {
                return self
                    .edit(edit, None)
                    .map(|parts| Outcome::Geometry { parts });
            }
            Operation::Generate { request } => {
                return self.generate(*request, stop).map(Outcome::Generated);
            }
            Operation::Reserve {
                expected,
                at_s,
                change,
            } => {
                let key = change.transaction;
                self.lease(expected, at_s, change)?;
                Some(key)
            }
            Operation::Release {
                transaction,
                holder,
            } => {
                self.stock()?.abandon(transaction, holder)?;
                self.reservations.remove(&transaction);
                Some(transaction)
            }
            Operation::Expire { at_s } => {
                let ledger = self.stock()?;
                ledger.expire(at_s)?;
                let active: BTreeSet<_> = ledger.pending().map(|c| c.transaction).collect();
                self.reservations.retain(|id, _| active.contains(id));
                None
            }
            Operation::Post {
                expected,
                at_s,
                change,
                edit,
            } => {
                if let Some(rev) = expected {
                    self.lease(rev, at_s, change.clone())?;
                }
                self.post(at_s, &change, edit)?;
                Some(change.transaction)
            }
            Operation::SurveyTerrain(survey) => {
                return self.survey_terrain(*survey, stop).map(Outcome::Surveyed);
            }
            Operation::Terrain(edit) => return self.grade(*edit).map(Outcome::Terrain),
            Operation::Upstream { outlet, slices } => {
                return self
                    .contributors(outlet, slices, stop)
                    .map(Outcome::Upstream);
            }
            Operation::Plan(brief) => return self.plan(*brief, stop).map(Outcome::Plan),
            Operation::PlanFromParts(brief) => {
                return self.plan_from_parts(*brief, stop).map(Outcome::Plan);
            }
            Operation::FromSurvey(brief) => {
                return self.study_from_capture(&brief).map(Box::new).map(Outcome::Study);
            }
            Operation::Build { study, select } => {
                return self.build(None, &study, select, stop).map(Outcome::Construction);
            }
            Operation::Replan { prior, study, select } => {
                return self.build(Some(&prior), &study, select, stop).map(Outcome::Construction);
            }
            Operation::Rank(rank) => {
                return rank.rank(self.revision, after, receipts, stop).map(Outcome::Ranked);
            }
            Operation::Offer(fields) => {
                return Snapshot::capture(&self.feature(&fields)?).map(Outcome::Offered);
            }
            Operation::Drive(drive) => return self.drive(*drive, stop).map(Outcome::Driven),
            Operation::Drawings => return portable::drawings().map(Outcome::Drawings),
            Operation::Simulate(drawing) => {
                return portable::run(&drawing.resolve()?, stop).map(Outcome::Compared);
            }
            Operation::Compare(experiment) => {
                return portable::run(&experiment, stop).map(Outcome::Compared);
            }
            Operation::CompareSite(experiment) => {
                return self
                    .compare_site(*experiment, stop)
                    .map(Outcome::ComparedSite);
            }
            Operation::Audit => {
                return Ok(Outcome::Audit(
                    self.ledger
                        .as_ref()
                        .map(Ledger::balances)
                        .transpose()?
                        .unwrap_or_default(),
                ));
            }
        };
        Ok(Outcome::Stock {
            revision: self.stock()?.revision(),
            transaction,
        })
    }
}

#[cfg(test)]
mod reconstruction;
#[cfg(test)]
mod tests;
