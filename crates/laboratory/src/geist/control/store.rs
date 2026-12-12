//! Reuse the private Laboratory branch for recordings and atomic, reversible
//! controller installation. Policy exports never bundle demonstrations.
use super::{
    Binding, Channel, Command, Controller, Decision, Deployment, Digest, Feature, Mode, Reply,
    Response, Router, Schema, train::Example,
};
use crate::geist::{
    adoption::{Branch, Product, Proposal},
    digest, encode, fingerprint,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub schema: Schema,
    pub values: Vec<Option<f64>>,
}

impl Snapshot {
    pub fn capture(feature: &(impl Feature + ?Sized)) -> Result<Self, String> {
        let schema = feature.schema()?;
        let values = (0..schema.inputs.len()).map(|p| feature.read(p)).collect();
        let out = Self { schema, values };
        out.validate()?;
        Ok(out)
    }
    pub fn validate(&self) -> Result<(), String> {
        self.schema.validate()?;
        if self.values.len() != self.schema.inputs.len()
            || self
                .values
                .iter()
                .zip(&self.schema.inputs)
                .any(|(x, c)| x.is_some_and(|v| !c.accepts(v)))
        {
            return Err("Snapshot has invalid or missing channel slots".into());
        }
        Ok(())
    }
}

impl Feature for Snapshot {
    fn schema(&self) -> Result<Schema, String> {
        self.validate()?;
        Ok(self.schema.clone())
    }
    fn read(&self, i: usize) -> Option<f64> {
        self.values.get(i).copied().flatten()
    }
    fn apply(&mut self, _: &[Command]) -> Result<(), String> {
        Err("A snapshot can only preview. Return to the owner to apply".into())
    }
    fn release(&mut self) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recording {
    pub snapshot: Snapshot,
    /// Examples in full owner coordinates.
    pub rows: Vec<Example>,
}
impl Recording {
    pub fn mapped(&self, binding: &Binding) -> Result<Vec<Example>, String> {
        let schema = &self.snapshot.schema;
        binding.validate(schema)?;
        if self
            .rows
            .len()
            .saturating_mul(binding.senses.len() + binding.outputs)
            > 8 << 20
        {
            return Err("Reduce the mapped demonstration size".into());
        }
        let mut times = BTreeMap::<u64, u64>::new();
        self.rows
            .iter()
            .map(|r| {
                let mut input = vec![0.; binding.senses.len()];
                let t = times.entry(r.episode).or_default();
                binding.observe(schema, |i| r.input.get(i).copied(), *t, &mut input)?;
                *t = t
                    .checked_add(binding.period_ns)
                    .ok_or("Demonstration time overflow")?;
                Ok(Example {
                    episode: r.episode,
                    input,
                    target: binding.targets_validated(schema, &r.target)?,
                })
            })
            .collect()
    }
}

fn actor() -> Digest {
    digest(b"geist/controls/local/v1")
}
fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|e| e.to_string())
}
fn key(hash: Digest) -> String {
    blake3::Hash::from_bytes(hash).to_string()
}

fn publish(
    branch: &mut Branch<'_>,
    source: Digest,
    products: BTreeMap<Product, Vec<u8>>,
    stop: impl Fn() -> bool,
) -> Result<Digest, String> {
    let parent = branch.head()?;
    let ids = products
        .iter()
        .map(|(k, v)| (*k, digest(v)))
        .collect::<Vec<_>>();
    let transaction = digest(&encode(&(actor(), parent, source, ids))?);
    branch.publish(
        &Proposal {
            source,
            parent,
            transaction,
            actor: actor(),
            reservations: BTreeMap::new(),
            products,
        },
        |_| {
            if stop() {
                Err("Publication cancelled".into())
            } else {
                Ok(())
            }
        },
    )
}

fn validate_row(ports: &[Channel], values: &[f64]) -> bool {
    values.len() == ports.len() && values.iter().zip(ports).all(|(&x, c)| c.accepts(x))
}

/// The head always names a complete offer and all its demonstrations.
/// Keep one recording per schema even when moving between benches.
fn update(
    dir: &Path,
    snapshot: &Snapshot,
    row: Option<Example>,
    clear: bool,
    motion: Option<Vec<u8>>,
) -> Result<(), String> {
    snapshot.validate()?;
    let id = snapshot.schema.digest()?;
    let dir = dir.join("offers");
    let mut branch = Branch::open(&dir)?;
    let mut index = BTreeMap::<String, Digest>::new();
    if let Some(head) = branch.head()? {
        index = decode(&branch.product(head, Product::Selection)?)?;
        index.insert(key(branch.manifest(head)?.source), head);
    }
    let mut rows = match index.get(&key(id)) {
        Some(h) if !clear => decode::<Vec<Example>>(&branch.product(*h, Product::Feedback)?)?,
        _ => Vec::new(),
    };
    index.remove(&key(id));
    if let Some(r) = row {
        if !validate_row(&snapshot.schema.inputs, &r.input)
            || !validate_row(&snapshot.schema.outputs, &r.target)
        {
            return Err("Demonstration differs from the offered interface".into());
        }
        if rows.len() >= 65536 {
            return Err("Export the demonstrations and clear this recording".into());
        }
        rows.push(r);
    }
    fingerprint(&rows, 32 << 20)?;
    let mut products = BTreeMap::from([
        (Product::State, encode(snapshot)?),
        (Product::Feedback, encode(&rows)?),
        (Product::Selection, encode(&index)?),
        (Product::Evidence, encode(&(1, id, rows.len()))?),
    ]);
    if let Some(motion) = motion {
        products.insert(Product::Scene, motion);
    }
    publish(&mut branch, id, products, || false)?;
    Ok(())
}

pub fn capture(
    dir: &Path,
    schema: &Schema,
    input: &[f64],
    target: Option<&[f64]>,
    episode: u64,
) -> Result<(), String> {
    let snapshot = Snapshot {
        schema: schema.clone(),
        values: input.iter().copied().map(Some).collect(),
    };
    update(
        dir,
        &snapshot,
        target.map(|t| Example {
            episode,
            input: input.to_vec(),
            target: t.to_vec(),
        }),
        false,
        None,
    )
}
pub fn offer(dir: &Path, snapshot: &Snapshot) -> Result<(), String> {
    update(dir, snapshot, None, false, None)
}
pub fn clear(dir: &Path, snapshot: &Snapshot) -> Result<(), String> {
    update(dir, snapshot, None, true, None)
}
/// Atomically offer both the readings and a worker-safe dynamics model.
/// Private document identities, owner permissions and edit handles stay local.
pub fn offer_motion(
    dir: &Path,
    plant: &super::scene::motion::Plant,
    period_ns: u64,
    horizon: u32,
) -> Result<(), String> {
    let snapshot = plant.project(period_ns, horizon)?.snapshot()?;
    update(
        dir,
        &snapshot,
        None,
        false,
        Some(encode(&(plant, period_ns, horizon))?),
    )
}

/// Read both products at one branch generation. A physical world must reproduce
/// the exact offered readings before any user can start a search on it.
pub fn recording_with_motion(
    dir: &Path,
) -> Result<(Recording, Option<super::project::Project>), String> {
    let path = dir.join("offers");
    let branch = Branch::open(&path)?;
    let (head, snapshot) = selection(&branch)?;
    let rows = decode(&branch.product(head, Product::Feedback)?)?;
    let motion = if branch
        .manifest(head)?
        .products
        .contains_key(&Product::Scene)
    {
        let (plant, period, horizon): (super::scene::motion::Plant, u64, u32) =
            decode(&branch.product(head, Product::Scene)?)?;
        let project = plant.project(period, horizon)?;
        if project.snapshot()? != snapshot {
            return Err("Motion and selection have different sources".into());
        }
        Some(project)
    } else {
        None
    };
    Ok((Recording { snapshot, rows }, motion))
}

pub fn offer_head(dir: &Path) -> Result<Option<Digest>, String> {
    Branch::open(&dir.join("offers"))?.head()
}

fn selection(branch: &Branch<'_>) -> Result<(Digest, Snapshot), String> {
    let head = branch
        .head()?
        .ok_or("Offer a selection from a Workspace feature first")?;
    let snapshot: Snapshot = decode(&branch.product(head, Product::State)?)?;
    snapshot.validate()?;
    if snapshot.schema.digest()? != branch.manifest(head)?.source {
        return Err("Selection changed".into());
    }
    Ok((head, snapshot))
}

pub fn recording(dir: &Path) -> Result<Recording, String> {
    let path = dir.join("offers");
    let branch = Branch::open(&path)?;
    let (head, snapshot) = selection(&branch)?;
    let rows = decode(&branch.product(head, Product::Feedback)?)?;
    Ok(Recording { snapshot, rows })
}

/// Pin a fresh observation without decoding the owner's demonstration history.
/// Equal readings may represent separate samples. The generation distinguishes them.
pub fn reading(dir: &Path) -> Result<(Digest, Snapshot), String> {
    selection(&Branch::open(&dir.join("offers"))?)
}

pub fn offered(dir: &Path) -> Result<Snapshot, String> {
    Ok(reading(dir)?.1)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub policy: Digest,
    pub values: Vec<Option<f64>>,
    pub input: Vec<f64>,
    pub output: Vec<f64>,
    pub commands: Vec<Command>,
    pub decision: Decision,
}
impl Preview {
    pub fn run(d: &Deployment, snap: &Snapshot) -> Result<Self, String> {
        let mut feature = snap.clone();
        let mut c = Controller::new(d, &feature, Mode::Shadow)?;
        let decision = c.tick(&mut feature, 0)?;
        Ok(Self {
            policy: d.digest()?,
            values: snap.values.clone(),
            input: c.input().to_vec(),
            output: c.output().to_vec(),
            commands: c.commands().to_vec(),
            decision,
        })
    }
    fn verify(&self, d: &Deployment) -> Result<(), String> {
        let snap = Snapshot {
            schema: d.schema.clone(),
            values: self.values.clone(),
        };
        if &Self::run(d, &snap)? != self {
            return Err("The controller or preview has changed".into());
        }
        Ok(())
    }
}

/// An external mapping saves a checked example, never a socket address,
/// ticket, live authority, or local model standing in for a remote one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServicePreview {
    pub snapshot: Snapshot,
    pub binding: Binding,
    pub input: Vec<f64>,
    pub action: Response,
    pub commands: Vec<Command>,
    pub decision: Decision,
}

impl ServicePreview {
    /// Replay a reviewed reply against the exact local decoder. This private
    /// router has no transport and its ticket is never sent or persisted.
    pub fn run(snap: &Snapshot, binding: &Binding, action: Response) -> Result<Self, String> {
        let mut feature = snap.clone();
        let mut router = Router::new(snap.schema.clone(), binding.clone(), &feature, Mode::Shadow)?;
        let request = router
            .request(&mut feature, 0, [0; 32])?
            .ok_or("Missing observation for external mapping")?;
        let decision = router.reply(
            &mut feature,
            0,
            Reply {
                ticket: request.ticket,
                action: action.clone(),
            },
        )?;
        Ok(Self {
            snapshot: feature,
            binding: binding.clone(),
            input: request.input,
            action,
            commands: router.commands().to_vec(),
            decision,
        })
    }
    fn verify(&self) -> Result<(), String> {
        if &Self::run(&self.snapshot, &self.binding, self.action.clone())? != self {
            return Err("External mapping or example changed. Preview again".into());
        }
        Ok(())
    }
}

pub enum Installed {
    Local(Box<Deployment>, Preview, String),
    Service(Box<ServicePreview>),
}

impl Installed {
    pub fn schema(&self) -> &Schema {
        match self {
            Self::Local(d, ..) => &d.schema,
            Self::Service(p) => &p.snapshot.schema,
        }
    }
    pub fn binding(&self) -> &Binding {
        match self {
            Self::Local(d, ..) => &d.binding,
            Self::Service(p) => &p.binding,
        }
    }
    fn local(self) -> Result<(Deployment, Preview, String), String> {
        match self {
            Self::Local(d, p, notes) => Ok((*d, p, notes)),
            Self::Service(_) => Err("This mapping needs an explicit model socket".into()),
        }
    }
}

pub fn head(dir: &Path) -> Result<Option<Digest>, String> {
    Branch::open(&dir.join("controls"))?.head()
}

/// A new Keep replaces just this target. Other features retain their last
/// deployment. Undo switches the whole index in the same atomic decision.
pub fn keep(
    dir: &Path,
    expected: Option<Digest>,
    d: &Deployment,
    receipt: &Preview,
    provenance: &str,
    stop: impl Fn() -> bool,
) -> Result<Digest, String> {
    if provenance.len() > 16384 {
        return Err("Controller notes too long".into());
    }
    receipt.verify(d)?;
    install(
        dir,
        expected,
        &d.schema,
        &d.binding,
        [
            (Product::Policy, d.model.bytes()?),
            (Product::Evidence, encode(&(1u8, receipt, provenance))?),
        ]
        .into(),
        stop,
    )
}

pub fn keep_service(
    dir: &Path,
    expected: Option<Digest>,
    receipt: &ServicePreview,
    stop: impl Fn() -> bool,
) -> Result<Digest, String> {
    receipt.verify()?;
    install(
        dir,
        expected,
        &receipt.snapshot.schema,
        &receipt.binding,
        // The schema and mapping are already stored in Binding. Recreate
        // the decoded commands on reopen and compare the complete receipt.
        [(
            Product::Evidence,
            encode(&(
                2u8,
                &receipt.snapshot.values,
                &receipt.action,
                fingerprint(receipt, 64 << 20)?.0,
            ))?,
        )]
        .into(),
        stop,
    )
}

fn install(
    dir: &Path,
    expected: Option<Digest>,
    schema: &Schema,
    binding: &Binding,
    mut products: BTreeMap<Product, Vec<u8>>,
    stop: impl Fn() -> bool,
) -> Result<Digest, String> {
    let source = schema.digest()?;
    let path = dir.join("controls");
    let mut branch = Branch::open(&path)?;
    if branch.head()? != expected {
        return Err("Controller library changed. Preview again".into());
    }
    let mut index = BTreeMap::<String, Digest>::new();
    if let Some(prev) = expected {
        let m = branch.manifest(prev)?;
        if m.products.contains_key(&Product::Binding) {
            index = decode(&branch.product(prev, Product::Selection)?)?;
            index.insert(key(m.source), prev);
        }
    }
    index.remove(&key(source));
    products.insert(Product::Binding, encode(&(schema, binding))?);
    products.insert(Product::Selection, encode(&index)?);
    publish(&mut branch, source, products, stop)
}

fn read(branch: &Branch<'_>, h: Digest) -> Result<Installed, String> {
    let (schema, binding): (Schema, Binding) = decode(&branch.product(h, Product::Binding)?)?;
    let manifest = branch.manifest(h)?;
    if schema.digest()? != manifest.source {
        return Err("Invalid saved controller".into());
    }
    if !manifest.products.contains_key(&Product::Policy) {
        let (version, values, action, expected): (u8, Vec<Option<f64>>, Response, Digest) =
            decode(&branch.product(h, Product::Evidence)?)?;
        let p = ServicePreview::run(&Snapshot { schema, values }, &binding, action)?;
        if version != 2 || fingerprint(&p, 64 << 20)?.0 != expected {
            return Err("Invalid saved service mapping".into());
        }
        return Ok(Installed::Service(Box::new(p)));
    }
    let model = super::model::Model::open(&branch.product(h, Product::Policy)?)?;
    let d = Deployment {
        schema,
        binding,
        model,
    };
    let (version, p, notes): (u8, Preview, String) =
        decode(&branch.product(h, Product::Evidence)?)?;
    if version != 1 {
        return Err("Invalid saved controller".into());
    }
    p.verify(&d)?;
    Ok(Installed::Local(Box::new(d), p, notes))
}

pub fn reopen(dir: &Path) -> Result<(Deployment, Preview, String), String> {
    latest(dir)?.local()
}
pub fn latest(dir: &Path) -> Result<Installed, String> {
    let path = dir.join("controls");
    let b = Branch::open(&path)?;
    let head = b.head()?.ok_or("No saved controller")?;
    if !b.manifest(head)?.products.contains_key(&Product::Binding) {
        return Err("No saved controller".into());
    }
    read(&b, head)
}
pub fn load(dir: &Path) -> Result<Deployment, String> {
    Ok(reopen(dir)?.0)
}
pub fn load_for(dir: &Path, schema: &Schema) -> Result<Deployment, String> {
    Ok(reopen_for(dir, schema)?.0)
}
pub fn reopen_for(dir: &Path, schema: &Schema) -> Result<(Deployment, Preview, String), String> {
    attached(dir, schema)?.local()
}
pub fn attached(dir: &Path, schema: &Schema) -> Result<Installed, String> {
    let path = dir.join("controls");
    let b = Branch::open(&path)?;
    let head = b.head()?.ok_or("No saved controller")?;
    let m = b.manifest(head)?;
    if !m.products.contains_key(&Product::Binding) {
        return Err("No saved controller".into());
    }
    let id = schema.digest()?;
    let h = if id == m.source {
        head
    } else {
        let index: BTreeMap<String, Digest> = decode(&b.product(head, Product::Selection)?)?;
        *index
            .get(&key(id))
            .ok_or("No saved controller for this offer")?
    };
    let result = read(&b, h)?;
    if result.schema() != schema {
        return Err("Offer changed".into());
    }
    Ok(result)
}

pub fn undo(dir: &Path, expected: Digest) -> Result<Digest, String> {
    let path = dir.join("controls");
    let mut b = Branch::open(&path)?;
    b.restore(
        expected,
        actor(),
        digest(&encode(&("undo/1", expected))?),
        |_| Ok(()),
    )
}

/// Private restart files use the same atomic publication path, separately
/// from installed controllers. Exporting a model never exports this state.
pub fn save_session(dir: &Path, data: &[u8], stop: impl Fn() -> bool) -> Result<Digest, String> {
    let path = dir.join("sessions");
    let mut b = Branch::open(&path)?;
    let id = digest(data);
    publish(
        &mut b,
        id,
        [
            (Product::State, data.to_vec()),
            (Product::Evidence, encode(&(1, id))?),
        ]
        .into(),
        stop,
    )
}
pub fn session(dir: &Path) -> Result<Vec<u8>, String> {
    let path = dir.join("sessions");
    let b = Branch::open(&path)?;
    b.product(
        b.head()?.ok_or("No saved learning session")?,
        Product::State,
    )
}
