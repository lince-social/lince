//! Private, append-only scenario postings. All quantities are grams, all clocks
//! are monotone scenario seconds. No simulated transfer reaches a live Organ.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Component {
    DryWood,
    Mineral,
    Topsoil,
    Water,
    Metal,
    Rubber,
    Glass,
    Stone,
    /// The key points to a persistent component definition in the scenario.
    /// The grams of each new component close independently.
    Custom(u64),
}

impl From<Component> for String {
    fn from(key: Component) -> String {
        match key {
            Component::DryWood => "DryWood".into(),
            Component::Mineral => "Mineral".into(),
            Component::Topsoil => "Topsoil".into(),
            Component::Water => "Water".into(),
            Component::Metal => "Metal".into(),
            Component::Rubber => "Rubber".into(),
            Component::Glass => "Glass".into(),
            Component::Stone => "Stone".into(),
            Component::Custom(id) => format!("component/{id}"),
        }
    }
}

impl TryFrom<String> for Component {
    type Error = &'static str;

    fn try_from(key: String) -> Result<Self, Self::Error> {
        Ok(match key.as_str() {
            "DryWood" => Self::DryWood,
            "Mineral" => Self::Mineral,
            "Topsoil" => Self::Topsoil,
            "Water" => Self::Water,
            "Metal" => Self::Metal,
            "Rubber" => Self::Rubber,
            "Glass" => Self::Glass,
            "Stone" => Self::Stone,
            _ => Self::Custom(
                key.strip_prefix("component/")
                    .and_then(|v| v.parse::<u64>().ok())
                    .filter(|&id| id != 0 && key == format!("component/{id}"))
                    .ok_or("unrecognized material component")?,
            ),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Location {
    pub name: String,
    pub east_north_mm: [i64; 2],
    pub capacity_g: u64,
    pub custodian: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Lot {
    pub id: u64,
    pub name: String,
    pub at: u64,
    pub grams: BTreeMap<Component, u64>,
    /// Absolute measurement bound at issuance. For the remaining fraction
    /// use Ledger::portion_uncertainty_g, independently of spend order.
    pub uncertainty_g: u64,
}

impl Lot {
    pub fn single(id: u64, name: &str, at: u64, component: Component, grams: u64) -> Self {
        Self {
            id,
            name: name.into(),
            at,
            grams: BTreeMap::from([(component, grams)]),
            uncertainty_g: 0,
        }
    }

    pub fn mass(&self) -> Result<u64, String> {
        if self.id == 0
            || self.name.is_empty()
            || self.grams.is_empty()
            || self.grams.contains_key(&Component::Custom(0))
            || self.grams.values().any(|&g| g == 0)
        {
            return Err("empty lot or component".into());
        }
        self.grams.values().try_fold(0u64, |s, &g| {
            s.checked_add(g).ok_or("lot mass overflow".into())
        })
    }
}

/// A whole-gram edge. Multiple edges per product preserve exact source fractions.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Portion {
    pub lot: u64,
    pub component: Component,
    pub grams: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Product {
    pub lot: Lot,
    pub from: Vec<Portion>,
}

impl Product {
    pub fn split(source: u64, lot: Lot) -> Self {
        let from = lot
            .grams
            .iter()
            .map(|(&component, &grams)| Portion {
                lot: source,
                component,
                grams,
            })
            .collect();
        Self { lot, from }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Boundary {
    Internal,
    Import {
        shipment: u64,
    },
    Export {
        shipment: u64,
    },
    /// An explicit exception in a fictional scenario. The owner must re-derive
    /// mass and inertia on adoption using the referenced geometry revision.
    Create {
        permit: u64,
    },
    Remove {
        permit: u64,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub transaction: u64,
    pub holder: u64,
    pub geometry: u64,
    pub until_s: u64,
    pub inputs: Vec<Portion>,
    pub outputs: Vec<Product>,
    pub boundary: Boundary,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub change: Change,
    pub at_s: u64,
    pub branch: u64,
    pub revision: u64,
}

/// Per-component quantities, including transfers across the simulation
/// boundary. Reserved grams are part of the closing balance until consumed.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Balance {
    #[serde(with = "total")]
    pub opening_g: u128,
    #[serde(with = "total")]
    pub incoming_g: u128,
    #[serde(with = "total")]
    pub created_g: u128,
    #[serde(with = "total")]
    pub outgoing_g: u128,
    #[serde(with = "total")]
    pub removed_g: u128,
    #[serde(with = "total")]
    pub closing_g: u128,
    #[serde(with = "total")]
    pub reserved_g: u128,
}

/// A cumulative flow can exceed one lot's u64 range. Keep such totals
/// lossless through both serde_json::Value and the native read envelope.
mod total {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(value: &u128, writer: S) -> Result<S::Ok, S::Error> {
        if let Ok(n) = u64::try_from(*value) {
            writer.serialize_u64(n)
        } else {
            writer.serialize_str(&value.to_string())
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(reader: D) -> Result<u128, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Number {
            Small(u64),
            Large(String),
        }
        match Number::deserialize(reader)? {
            Number::Small(n) => Ok(u128::from(n)),
            Number::Large(text) => text.parse().map_err(serde::de::Error::custom),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    /// Spent lots retain their identity with an empty composition.
    lots: BTreeMap<u64, Lot>,
    /// Original nominal masses of uncertain lots. Reconstruct from immutable
    /// opening balances and first receipts. Never trust an imported cache.
    #[serde(skip)]
    issued_g: BTreeMap<u64,u64>,
    used: BTreeMap<u64, u64>,
    postings: Vec<Receipt>,
    transactions: BTreeMap<u64, usize>,
    parents: BTreeMap<u64, BTreeSet<u64>>,
    children: BTreeMap<u64, BTreeSet<u64>>,
}

mod snapshot {
    use super::Book;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub(super) fn serialize<S: Serializer>(book: &Book, serializer: S) -> Result<S::Ok, S::Error> {
        book.serialize(serializer)
    }
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Book>, D::Error> {
        Book::deserialize(d).map(Arc::new)
    }
}

/// A fork may inherit receipts from differently authorized branches without
/// inheriting the right to make the same boundary changes again.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Segment {
    end: usize,
    branch: u64,
    imports: bool,
    exports: bool,
    permit: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "SavedLedger")]
pub struct Ledger {
    history: Vec<Segment>,
    time_s: u64,
    branch: u64,
    revision: u64,
    geometry: u64,
    locations: BTreeMap<u64, Location>,
    opening: Vec<Lot>,
    #[serde(with = "snapshot")]
    book: Arc<Book>,
    leases: BTreeMap<u64, Change>,
    retired: BTreeMap<u64, u64>,
    permit: Option<u64>,
    imports: bool,
    exports: bool,
}

// Do not allow deserialized indexes to reach a query or a mutation until
// replay has checked them against opening balances and the receipt stream.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedLedger {
    history: Vec<Segment>,
    time_s: u64,
    branch: u64,
    revision: u64,
    geometry: u64,
    locations: BTreeMap<u64, Location>,
    opening: Vec<Lot>,
    #[serde(deserialize_with = "snapshot::deserialize")]
    book: Arc<Book>,
    leases: BTreeMap<u64, Change>,
    retired: BTreeMap<u64, u64>,
    permit: Option<u64>,
    imports: bool,
    exports: bool,
}

impl TryFrom<SavedLedger> for Ledger {
    type Error = String;
    fn try_from(mut s: SavedLedger) -> Result<Self, String> {
        let mut issued_g=BTreeMap::new();
        let products=s.book.postings.iter().flat_map(|r|&r.change.outputs).map(|p|&p.lot);
        for lot in s.opening.iter().chain(products).filter(|l|l.uncertainty_g>0) {
            issued_g.entry(lot.id).or_insert(lot.mass()?);
        }
        Arc::make_mut(&mut s.book).issued_g=issued_g;
        let ledger = Self {
            history: s.history,
            time_s: s.time_s,
            branch: s.branch,
            revision: s.revision,
            geometry: s.geometry,
            locations: s.locations,
            opening: s.opening,
            book: s.book,
            leases: s.leases,
            retired: s.retired,
            permit: s.permit,
            imports: s.imports,
            exports: s.exports,
        };
        ledger.audit()?;
        Ok(ledger)
    }
}

type Amounts = BTreeMap<(u64, Component), u64>;

fn add<K: Ord>(map: &mut BTreeMap<K, u64>, key: K, grams: u64) -> Result<(), String> {
    let entry = map.entry(key).or_default();
    *entry = entry.checked_add(grams).ok_or("mass overflow")?;
    Ok(())
}

fn sum(parts: &[Portion]) -> Result<Amounts, String> {
    let mut amounts = Amounts::new();
    for p in parts {
        if p.grams == 0 || p.lot == 0 {
            return Err("zero component or missing identity".into());
        }
        add(&mut amounts, (p.lot, p.component), p.grams)?;
    }
    Ok(amounts)
}

pub(super) const MATERIAL_LIMIT: &str = "material budget exhausted";

/// One account per active alternative. Replaying a completed book and
/// admitting its next posting must use the same definition of consumption.
#[derive(Default)]
pub(super) struct Draw {
    total: u64,
    made: BTreeSet<u64>,
}

impl Draw {
    pub(super) fn charge(&mut self, c: &Change, ceiling: u64) -> Result<(), String> {
        let mut total = self.total;
        let mut add = |grams: u64| -> Result<(), String> {
            total = total
                .checked_add(grams)
                .filter(|n| *n <= ceiling)
                .ok_or(MATERIAL_LIMIT)?;
            Ok(())
        };
        for p in &c.inputs {
            if !self.made.contains(&p.lot) {
                add(p.grams)?;
            }
        }
        if matches!(
            c.boundary,
            Boundary::Import { .. } | Boundary::Create { .. }
        ) {
            for p in &c.outputs {
                add(p.lot.mass()?)?;
            }
        }
        self.made.extend(c.outputs.iter().map(|p| p.lot.id));
        self.total = total;
        Ok(())
    }
}

impl Ledger {
    pub fn new(
        branch: u64,
        geometry: u64,
        locations: BTreeMap<u64, Location>,
        opening: Vec<Lot>,
    ) -> Result<Self, String> {
        if branch == 0
            || geometry == 0
            || locations.is_empty()
            || locations.iter().any(|(&id, l)| {
                id == 0 || l.name.is_empty() || l.custodian == 0 || l.capacity_g == 0
            })
        {
            return Err("invalid branch, custody or location".into());
        }
        let mut lots = BTreeMap::new();
        let mut used = BTreeMap::new();
        let mut issued_g=BTreeMap::new();
        for lot in &opening {
            let location = locations.get(&lot.at).ok_or("missing opening location")?;
            let mass=lot.mass()?;
            if lot.uncertainty_g>0 {
                issued_g.insert(lot.id,mass);
            }
            add(&mut used, lot.at, mass)?;
            if used[&lot.at] > location.capacity_g || lots.insert(lot.id, lot.clone()).is_some() {
                return Err("opening capacity or duplicate lot".into());
            }
        }
        Ok(Self {
            history: Vec::new(),
            time_s: 0,
            branch,
            geometry,
            revision: 0,
            opening,
            locations,
            permit: None,
            imports: false,
            exports: false,
            book: Arc::new(Book {
                lots,
                issued_g,
                used,
                postings: Vec::new(),
                transactions: BTreeMap::new(),
                parents: BTreeMap::new(),
                children: BTreeMap::new(),
            }),
            leases: BTreeMap::new(),
            retired: BTreeMap::new(),
        })
    }

    /// Set by the branch owner at opening only. A branch fork does not carry this grant.
    pub fn authorize(
        &mut self,
        imports: bool,
        exports: bool,
        permit: Option<u64>,
    ) -> Result<(), String> {
        if self.revision != 0 || permit == Some(0) {
            return Err("expected a fresh branch and valid permit".into());
        }
        self.imports = imports;
        self.exports = exports;
        self.permit = permit;
        Ok(())
    }

    fn segment(&self) -> Segment {
        Segment {
            branch: self.branch,
            end: self.postings().len(),
            imports: self.imports,
            exports: self.exports,
            permit: self.permit,
        }
    }

    pub fn fork(&self, branch: u64) -> Result<Self, String> {
        if branch == 0
            || branch == self.branch
            || self.history.iter().any(|s| s.branch == branch)
            || self.history.len() >= 64
        {
            return Err("a fork needs a fresh branch identity and bounded history".into());
        }
        let mut history = self.history.clone();
        history.push(self.segment());
        Ok(Self {
            history,
            time_s: self.time_s,
            branch,
            revision: 0,
            leases: BTreeMap::new(),
            retired: BTreeMap::new(),
            permit: None,
            imports: false,
            exports: false,
            geometry: self.geometry,
            book: Arc::clone(&self.book),
            locations: self.locations.clone(),
            opening: self.opening.clone(),
        })
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn geometry(&self) -> u64 {
        self.geometry
    }

    pub fn branch(&self) -> u64 {
        self.branch
    }

    pub fn time_s(&self) -> u64 {
        self.time_s
    }

    pub fn balances(&self) -> Result<BTreeMap<Component, Balance>, String> {
        let mut totals = BTreeMap::<Component, Balance>::new();
        for lot in &self.opening {
            for (&component, &grams) in &lot.grams {
                totals.entry(component).or_default().opening_g += u128::from(grams);
            }
        }
        for receipt in self.postings() {
            let c = &receipt.change;
            match c.boundary {
                Boundary::Internal => {}
                Boundary::Import { .. } | Boundary::Create { .. } => {
                    for product in &c.outputs {
                        for (&component, &grams) in &product.lot.grams {
                            let row = totals.entry(component).or_default();
                            if matches!(c.boundary, Boundary::Import { .. }) {
                                row.incoming_g += u128::from(grams);
                            } else {
                                row.created_g += u128::from(grams);
                            }
                        }
                    }
                }
                Boundary::Export { .. } | Boundary::Remove { .. } => {
                    for p in &c.inputs {
                        let row = totals.entry(p.component).or_default();
                        if matches!(c.boundary, Boundary::Export { .. }) {
                            row.outgoing_g += u128::from(p.grams);
                        } else {
                            row.removed_g += u128::from(p.grams);
                        }
                    }
                }
            }
        }
        for lot in self.stock() {
            for (&component, &grams) in &lot.grams {
                totals.entry(component).or_default().closing_g += u128::from(grams);
            }
        }
        for p in self.pending().flat_map(|c| &c.inputs) {
            totals.entry(p.component).or_default().reserved_g += u128::from(p.grams);
        }
        if totals.values().any(|b| {
            b.opening_g + b.incoming_g + b.created_g != b.closing_g + b.outgoing_g + b.removed_g
                || b.reserved_g > b.closing_g
        }) {
            return Err("component balance disagrees with stock or reservations".into());
        }
        Ok(totals)
    }

    pub fn location(&self, id: u64) -> Option<&Location> {
        self.locations.get(&id)
    }

    pub fn lot(&self, id: u64) -> Option<&Lot> {
        self.book.lots.get(&id).filter(|l| !l.grams.is_empty())
    }

    pub fn stock(&self) -> impl Iterator<Item = &Lot> {
        self.book.lots.values().filter(|l| !l.grams.is_empty())
    }

    pub(super) fn opening(&self) -> &[Lot] {
        &self.opening
    }

    /// A historical inventory contains balances only. It cannot commit a
    /// reservation or acquire a parent's branch permissions.
    pub fn stock_at(&self, at_s: u64) -> Result<BTreeMap<u64, Lot>, String> {
        let mut inventory: BTreeMap<_, _> =
            self.opening.iter().map(|l| (l.id, l.clone())).collect();
        for receipt in self.postings().iter().take_while(|r| r.at_s <= at_s) {
            for input in &receipt.change.inputs {
                let lot = inventory
                    .get_mut(&input.lot)
                    .ok_or("missing historical input")?;
                let grams = lot
                    .grams
                    .get_mut(&input.component)
                    .ok_or("missing historical component")?;
                *grams = grams
                    .checked_sub(input.grams)
                    .ok_or("invalid historical balance")?;
                if *grams == 0 {
                    lot.grams.remove(&input.component);
                }
                if lot.grams.is_empty() {
                    inventory.remove(&input.lot);
                }
            }
            for product in &receipt.change.outputs {
                if inventory
                    .insert(product.lot.id, product.lot.clone())
                    .is_some()
                {
                    return Err("historical identity conflict".into());
                }
            }
        }
        Ok(inventory)
    }

    pub fn postings(&self) -> &[Receipt] {
        &self.book.postings
    }

    pub fn pending(&self) -> impl Iterator<Item = &Change> {
        self.leases.values()
    }

    pub fn available(&self, id: u64, component: Component) -> u64 {
        let total = self
            .lot(id)
            .and_then(|l| l.grams.get(&component))
            .copied()
            .unwrap_or(0);
        self.leases
            .values()
            .flat_map(|c| &c.inputs)
            .filter(|p| p.lot == id && p.component == component)
            .fold(total, |n, p| n.saturating_sub(p.grams))
    }

    /// A partial draw changes stock, not the denominator of its original
    /// measurement. Otherwise committing one reservation could invalidate
    /// an independent reservation for the very same remaining grams.
    pub(super) fn portion_uncertainty_g(&self,lot:&Lot,grams:u64)->Result<u64,String> {
        if lot.uncertainty_g==0 {
            return Ok(0);
        }
        let original=*self.book.issued_g.get(&lot.id).ok_or("missing measurement basis")?;
        let weight=u128::from(lot.uncertainty_g)*u128::from(grams);
        u64::try_from(weight.div_ceil(u128::from(original))).map_err(|_|"uncertainty overflow".into())
    }

    /// The measured mass error follows all components in proportion to
    /// their nominal source mass. Sum absolute bounds across inputs, rounding
    /// each outwards. Unlike quantities these bounds do not represent stock.
    pub fn uncertainty_g(&self, sources: &[Portion]) -> Result<u64, String> {
        sources.iter().try_fold(0u64, |total, source| {
            let lot = self
                .lot(source.lot)
                .ok_or("unavailable uncertainty source")?;
            total
                .checked_add(self.portion_uncertainty_g(lot,source.grams)?)
                .ok_or_else(|| "uncertainty overflow".to_string())
        })
    }

    fn verify(&self, c: &Change) -> Result<(), String> {
        let incoming = matches!(
            c.boundary,
            Boundary::Import { .. } | Boundary::Create { .. }
        );
        let outgoing = matches!(
            c.boundary,
            Boundary::Export { .. } | Boundary::Remove { .. }
        );
        match c.boundary {
            Boundary::Internal => {}
            Boundary::Import { shipment } if self.imports && shipment != 0 => {}
            Boundary::Export { shipment } if self.exports && shipment != 0 => {}
            Boundary::Create { permit } | Boundary::Remove { permit }
                if self.permit == Some(permit) => {}
            _ => return Err("undeclared boundary transfer".into()),
        }
        if c.transaction == 0
            || c.holder == 0
            || c.geometry != self.geometry
            || (incoming != c.inputs.is_empty())
            || (outgoing != c.outputs.is_empty())
            || c.inputs.len() > 4096
            || c.outputs.len() > 4096
        {
            return Err("invalid change shape or stale geometry".into());
        }
        let inputs = sum(&c.inputs)?;
        let mut edges = Amounts::new();
        let mut ids = BTreeSet::new();
        for input in &c.inputs {
            let lot = self.lot(input.lot).ok_or("spent or unavailable lot")?;
            if self.locations[&lot.at].custodian != c.holder {
                return Err("stock is held by another custodian".into());
            }
        }
        for output in &c.outputs {
            let l = &output.lot;
            l.mass()?;
            if self
                .locations
                .get(&l.at)
                .is_none_or(|at| at.custodian != c.holder)
                || !ids.insert(l.id)
            {
                return Err("missing destination, wrong custody or duplicate lot".into());
            }
            if let Some(old) = self.book.lots.get(&l.id) {
                let mut moved = old.clone();
                moved.at = l.at;
                if incoming
                    || c.outputs.len() != 1
                    || moved != *l
                    || output.from.iter().any(|p| p.lot != l.id)
                    || l.at == old.at
                {
                    return Err("only a whole transfer can retain lot identity".into());
                }
            } else if output.from.len() <= 4096
                && l.uncertainty_g < self.uncertainty_g(&output.from)?
            {
                return Err("output discarded a source uncertainty".into());
            }
            if incoming != output.from.is_empty() || output.from.len() > 4096 {
                return Err("invalid source fractions".into());
            }
            let mut components = BTreeMap::new();
            for p in &output.from {
                if p.grams == 0 {
                    return Err("empty edge".into());
                }
                add(&mut components, p.component, p.grams)?;
                add(&mut edges, (p.lot, p.component), p.grams)?;
            }
            if !incoming && components != l.grams {
                return Err("output components do not balance".into());
            }
        }
        if !outgoing && edges != inputs {
            return Err("inputs do not match provenance".into());
        }
        Ok(())
    }

    /// Reserve only positive net storage per transaction. A pending departure
    /// cannot be relied upon to make room for a different pending arrival.
    fn check_capacity(&self, change: &Change) -> Result<(), String> {
        let mut used = self.book.used.clone();
        let mut reserved = Amounts::new();
        let mut ids = BTreeSet::new();
        for c in self
            .leases
            .values()
            .filter(|c| c.transaction != change.transaction)
            .chain(std::iter::once(change))
        {
            let mut moves = BTreeMap::<u64, i128>::new();
            for input in &c.inputs {
                let key = (input.lot, input.component);
                add(&mut reserved, key, input.grams)?;
                let stock = self.lot(input.lot).ok_or("unavailable lot")?;
                if reserved[&key] > stock.grams.get(&input.component).copied().unwrap_or(0) {
                    return Err("not enough unreserved stock".into());
                }
                *moves.entry(stock.at).or_default() -= i128::from(input.grams);
            }
            for p in &c.outputs {
                if !ids.insert(p.lot.id) {
                    return Err("output identity already reserved".into());
                }
                *moves.entry(p.lot.at).or_default() += i128::from(p.lot.mass()?);
            }
            for (at, diff) in moves {
                if diff > 0 {
                    add(
                        &mut used,
                        at,
                        u64::try_from(diff).map_err(|_| "capacity overflow")?,
                    )?;
                    if used[&at] > self.locations[&at].capacity_g {
                        return Err(format!("{} capacity exceeded", self.locations[&at].name));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn reserve(&mut self, expected: u64, now_s: u64, change: Change) -> Result<(), String> {
        let id = change.transaction;
        if let Some(&i) = self.book.transactions.get(&id) {
            let old = &self.book.postings[i];
            return if old.branch == self.branch && old.change == change {
                Ok(())
            } else {
                Err("transaction branch or payload changed".into())
            };
        }
        if let Some(old) = self.leases.get(&id) {
            return if old == &change && now_s >= self.time_s && now_s < old.until_s {
                Ok(())
            } else {
                Err("lease expired or transaction payload changed".into())
            };
        }
        if self.revision != expected
            || now_s >= change.until_s
            || now_s < self.time_s
            || self.retired.contains_key(&id)
            || self.leases.len() >= 256
            || self.leases.values().any(|c| c.until_s <= now_s)
        {
            return Err("stale, expired, retired or too many leases".into());
        }
        self.verify(&change)?;
        self.check_capacity(&change)?;
        self.revision = expected.checked_add(1).ok_or("revision overflow")?;
        self.time_s = now_s;
        self.leases.insert(id, change);
        Ok(())
    }

    pub fn abandon(&mut self, transaction: u64, holder: u64) -> Result<(), String> {
        if let Some(&old) = self.retired.get(&transaction) {
            return if old == holder {
                Ok(())
            } else {
                Err("unavailable lease".into())
            };
        }
        if self
            .leases
            .get(&transaction)
            .is_none_or(|l| l.holder != holder)
        {
            return Err("unavailable lease".into());
        }
        self.revision = self.revision.checked_add(1).ok_or("revision overflow")?;
        self.leases.remove(&transaction);
        self.retired.insert(transaction, holder);
        Ok(())
    }

    pub fn expire(&mut self, now_s: u64) -> Result<(), String> {
        if now_s < self.time_s {
            return Err("scenario time ran backwards".into());
        }
        self.time_s = now_s;
        let expired: Vec<_> = self
            .leases
            .values()
            .filter(|c| now_s >= c.until_s)
            .map(|c| (c.transaction, c.holder))
            .collect();
        for (id, holder) in expired {
            self.abandon(id, holder)?;
        }
        Ok(())
    }

    /// Called by the serial branch owner under its current geometry guard.
    pub fn commit(&mut self, c: &Change, geometry: u64, now_s: u64) -> Result<Receipt, String> {
        if let Some(&i) = self.book.transactions.get(&c.transaction) {
            let r = &self.book.postings[i];
            return if r.branch == self.branch && &r.change == c {
                Ok(r.clone())
            } else {
                Err("transaction payload changed".into())
            };
        }
        if self.leases.get(&c.transaction) != Some(c)
            || now_s < self.time_s
            || now_s >= c.until_s
            || self.leases.values().any(|l| l.until_s <= now_s)
            || geometry != self.geometry
        {
            return Err("missing lease, changed geometry or expired".into());
        }
        self.verify(c)?;
        self.check_capacity(c)?;
        let revision = self.revision.checked_add(1).ok_or("revision overflow")?;
        let receipt = Receipt {
            change: c.clone(),
            at_s: now_s,
            revision,
            branch: self.branch,
        };
        let book = Arc::make_mut(&mut self.book);
        for p in &c.inputs {
            let lot = book.lots.get_mut(&p.lot).expect("checked source");
            let grams = lot.grams.get_mut(&p.component).expect("checked component");
            *grams -= p.grams;
            if *grams == 0 {
                lot.grams.remove(&p.component);
            }
            *book.used.entry(lot.at).or_default() -= p.grams;
        }
        for out in &c.outputs {
            let l = &out.lot;
            let grams=l.grams.values().sum::<u64>();
            if l.uncertainty_g>0 {
                book.issued_g.entry(l.id).or_insert(grams);
            }
            book.lots.insert(l.id, l.clone());
            *book.used.entry(l.at).or_default() += grams;
            for p in &out.from {
                if l.id != p.lot {
                    book.parents.entry(l.id).or_default().insert(p.lot);
                    book.children.entry(p.lot).or_default().insert(l.id);
                }
            }
        }
        book.transactions.insert(c.transaction, book.postings.len());
        book.postings.push(receipt.clone());
        self.revision = revision;
        self.leases.remove(&c.transaction);
        self.time_s = now_s;
        Ok(receipt)
    }

    fn walk(&self, seeds: impl IntoIterator<Item = u64>, backward: bool) -> Vec<u64> {
        let map = if backward {
            &self.book.parents
        } else {
            &self.book.children
        };
        let mut stack: Vec<_> = seeds
            .into_iter()
            .filter(|id| self.book.lots.contains_key(id))
            .collect();
        let mut visited = BTreeSet::new();
        let mut leaves = Vec::new();
        while let Some(id) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }
            if let Some(more) = map.get(&id) {
                stack.extend(more);
            }
            if !map.contains_key(&id) || (!backward && self.lot(id).is_some()) {
                leaves.push(id);
            }
        }
        leaves.sort_unstable();
        leaves
    }

    pub fn origins(&self, lot: u64) -> Vec<u64> {
        self.origins_of([lot])
    }

    /// Shared ancestors of a multi-lot posting are visited just once.
    pub(super) fn origins_of(&self, lots: impl IntoIterator<Item = u64>) -> Vec<u64> {
        self.walk(lots, true)
    }

    pub fn destinations(&self, lot: u64) -> Vec<u64> {
        self.walk([lot], false)
    }

    /// Charge opening stock once as it first enters work and charge all imports.
    /// Subsequent moves and splits keep their mass but add no new material.
    pub fn drawn_g(&self) -> Result<u64, String> {
        let mut draw = Draw::default();
        for receipt in self.postings() {
            draw.charge(&receipt.change, u64::MAX)?;
        }
        Ok(draw.total)
    }

    /// Check every persisted edge, custodian, destination, receipt and historical
    /// grant by rebuilding a new book from the opening lots. Reservations can be
    /// interleaved, so receipt revisions need not advance by exactly two.
    pub fn audit(&self) -> Result<(), String> {
        if self.history.len() > 64 || self.leases.len() > 256 {
            return Err("stock history limit".into());
        }
        let mut replay = Self::new(
            self.branch,
            self.geometry,
            self.locations.clone(),
            self.opening.clone(),
        )?;
        let mut seen = BTreeSet::new();
        let mut first = 0;
        let current = self.segment();
        for segment in self.history.iter().chain([&current]) {
            if segment.branch == 0
                || !seen.insert(segment.branch)
                || segment.permit == Some(0)
                || !(first..=self.postings().len()).contains(&segment.end)
            {
                return Err("invalid stock branch history".into());
            }
            replay.branch = segment.branch;
            replay.revision = 0;
            replay.authorize(segment.imports, segment.exports, segment.permit)?;
            let mut prior = 0;
            for r in &self.postings()[first..segment.end] {
                if r.branch != segment.branch
                    || r.revision <= prior
                    || r.at_s < replay.time_s
                    || replay.book.transactions.contains_key(&r.change.transaction)
                {
                    return Err("receipt ordering or identity changed".into());
                }
                replay.reserve(replay.revision, r.at_s, r.change.clone())?;
                replay.commit(&r.change, self.geometry, r.at_s)?;
                if r.revision < replay.revision
                    || (r.branch == self.branch && r.revision > self.revision)
                {
                    return Err("unreachable receipt revision".into());
                }
                if let Some(last) = Arc::make_mut(&mut replay.book).postings.last_mut() {
                    last.revision = r.revision;
                }
                prior = r.revision;
            }
            first = segment.end;
        }
        let operations = replay.revision + self.leases.len() as u64 + 2 * self.retired.len() as u64;
        if operations != self.revision
            || replay.book != self.book
            || replay.time_s > self.time_s
            || self.retired.iter().any(|(&id, &holder)| {
                id == 0
                    || holder == 0
                    || self.book.transactions.contains_key(&id)
                    || self.leases.contains_key(&id)
            })
        {
            return Err("stock indexes disagree with replay".into());
        }
        replay.time_s = self.time_s;
        for (&id, lease) in &self.leases {
            if id != lease.transaction || self.book.transactions.contains_key(&id) {
                return Err("invalid pending lease".into());
            }
            replay.reserve(replay.revision, replay.time_s, lease.clone())?;
        }
        self.balance()
    }

    /// A separate fold of boundary components used at each trusted step.
    pub(super) fn balance(&self) -> Result<(), String> {
        let mut balance = BTreeMap::<Component, i128>::new();
        let mut used = BTreeMap::new();
        for lot in &self.opening {
            for (&component, &g) in &lot.grams {
                *balance.entry(component).or_default() += i128::from(g);
            }
        }
        for receipt in self.postings() {
            let c = &receipt.change;
            match c.boundary {
                Boundary::Internal => {}
                Boundary::Import { .. } | Boundary::Create { .. } => {
                    for p in &c.outputs {
                        for (&component, &g) in &p.lot.grams {
                            *balance.entry(component).or_default() += i128::from(g);
                        }
                    }
                }
                Boundary::Export { .. } | Boundary::Remove { .. } => {
                    for p in &c.inputs {
                        *balance.entry(p.component).or_default() -= i128::from(p.grams);
                    }
                }
            }
        }
        for l in self.stock() {
            add(&mut used, l.at, l.mass()?)?;
            for (&component, &g) in &l.grams {
                *balance.entry(component).or_default() -= i128::from(g);
            }
        }
        if balance.values().any(|&n| n != 0)
            || self
                .book
                .used
                .iter()
                .any(|(at, g)| used.get(at).copied().unwrap_or(0) != *g)
            || used.iter().any(|(at, g)| self.book.used.get(at) != Some(g))
        {
            return Err("stock differs from postings".into());
        }
        Ok(())
    }
}

/// Allocate indivisible minor units by largest fractional remainder and stable lot ID.
pub fn allocate(total: u64, weights: &[(u64, u64)]) -> Result<BTreeMap<u64, u64>, String> {
    let denominator = weights
        .iter()
        .try_fold(0u64, |s, &(_, w)| s.checked_add(w))
        .filter(|&n| n > 0)
        .ok_or("invalid weight total")?;
    let mut result = BTreeMap::new();
    let mut fractions = Vec::new();
    let mut left = total;
    for &(id, weight) in weights {
        let numerator = u128::from(total) * u128::from(weight);
        let grams = (numerator / u128::from(denominator)) as u64;
        if id == 0 || result.insert(id, grams).is_some() {
            return Err("missing or duplicate allocation lot".into());
        }
        left -= grams;
        fractions.push((std::cmp::Reverse(numerator % u128::from(denominator)), id));
    }
    fractions.sort_unstable();
    for (_, id) in fractions.into_iter().take(left as usize) {
        *result.entry(id).or_default() += 1;
    }
    Ok(result)
}

#[cfg(test)]
mod measurement_tests {
    use super::*;

    fn draw(id:u64,grams:u64,error:u64)->Change {
        let mut output=Lot::single(id,"Measured beam",1,Component::DryWood,grams);
        output.uncertainty_g=error;
        let product=Product::split(1,output);
        Change{
            transaction:id,holder:1,geometry:1,until_s:60,
            inputs:product.from.clone(),outputs:vec![product],boundary:Boundary::Internal,
        }
    }

    #[test]
    fn disjoint_reservations_keep_their_measurement_basis_across_restart() {
        let place=Location{name:"Store".into(),east_north_mm:[0,0],capacity_g:1000,custodian:1};
        let mut stock=Lot::single(1,"Stock",1,Component::DryWood,1000);
        stock.uncertainty_g=40;
        let original=Ledger::new(1,1,[(1,place)].into(),vec![stock]).unwrap();
        for order in [[draw(2,200,8),draw(3,500,20)],[draw(3,500,20),draw(2,200,8)]] {
            let mut ledger=original.clone();
            ledger.reserve(0,0,order[0].clone()).unwrap();
            ledger.reserve(1,0,order[1].clone()).unwrap();
            ledger.commit(&order[0],1,1).unwrap();
            ledger.audit().unwrap();
            let encoded=serde_json::to_vec(&ledger).unwrap();
            let mut reopened:Ledger=serde_json::from_slice(&encoded).unwrap();
            assert_eq!(reopened,ledger);
            reopened.commit(&order[1],1,2).unwrap();
            reopened.audit().unwrap();
            assert_eq!(reopened.available(1,Component::DryWood),300);
            let remaining=reopened.lot(1).unwrap();
            assert_eq!(reopened.portion_uncertainty_g(remaining,remaining.mass().unwrap()).unwrap(),12);
            assert_eq!(reopened.portion_uncertainty_g(remaining,1).unwrap(),1);
            assert!(reopened.reserve(4,3,draw(4,300,11)).is_err());
            reopened.reserve(4,3,draw(4,300,12)).unwrap();
            reopened.commit(&draw(4,300,12),1,4).unwrap();
            assert_eq!(reopened.destinations(1),[2,3,4]);
            assert_eq!(reopened.origins(4),[1]);
            reopened.audit().unwrap();
        }
    }
}
