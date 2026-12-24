pub mod shortages;
use std::collections::{BTreeMap, BTreeSet};

use lince_incremental::Digest;
use lince_incremental::counts::exact::compare;
use lince_incremental::counts::{Count, Quantity, Row, Table};
use lince_scene::ids::RevisionId;

use super::quantity::{Q, trimmed};

#[allow(
    dead_code,
    reason = "the fixture's recipe reads counts and areas; lengths and volumes are the same path"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    Count,
    Length,
    Area,
    Volume,
}

impl Basis {
    pub fn name(self) -> &'static str {
        match self {
            Basis::Count => "count",
            Basis::Length => "length",
            Basis::Area => "area",
            Basis::Volume => "volume",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Need,
    Task,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub kind: Kind,
    pub definition: RevisionId,
    pub basis: Basis,
    pub per: Q,
    pub unit: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recipe {
    pub name: String,
    pub revision: u64,
    pub items: Vec<Item>,
}

pub type Derived = Result<Q, String>;

fn exact(value: f64) -> Option<Q> {
    let scaled = (value * 1e6).round();
    if !scaled.is_finite() || scaled.abs() > 1e30 {
        return None;
    }
    Q::new(scaled as i128, 1_000_000)
}

fn derive(item: &Item, row: Option<&Row>) -> Derived {
    let Some(row) = row else {
        return Ok(Q::ZERO);
    };
    let base = match item.basis {
        Basis::Count => match row.count {
            Count::Exact(n) => Q::int(i128::from(n)),
            Count::AtLeast(n) => return Err(format!("count at least {n}, not exact")),
        },
        basis => {
            let quantity = match basis {
                Basis::Length => row.length,
                Basis::Area => row.area,
                _ => row.volume,
            };
            match quantity {
                Quantity::Known(value) => {
                    exact(value).ok_or_else(|| format!("{} out of range", basis.name()))?
                }
                Quantity::Unknown(missing) => {
                    return Err(format!("{} unknown ({missing:?})", basis.name()));
                }
            }
        }
    };
    base.times(item.per)
        .ok_or_else(|| "the amount left its exact range".to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Override {
    pub amount: Q,
    pub derived_then: Derived,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub derived: Derived,
    pub manual: Option<Override>,
    pub note: String,
    pub source: Digest,
    pub revision: u64,
    pub accepted: Option<Q>,
}

impl Draft {
    pub fn amount(&self) -> Option<Q> {
        self.accepted
            .or(self.manual.as_ref().map(|m| m.amount))
            .or(self.derived.as_ref().ok().copied())
    }

    pub fn stale_override(&self) -> bool {
        self.manual
            .as_ref()
            .is_some_and(|m| m.derived_then != self.derived)
    }
}

#[derive(Debug)]
pub struct Refresh {
    generation: u64,
    recipe: u64,
    table: Table,
    derived: BTreeMap<usize, Derived>,
}

impl Refresh {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn source(&self) -> Digest {
        self.table.revision
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub generation: u64,
    pub evaluated: usize,
    pub added: Vec<usize>,
    pub changed: Vec<usize>,
    pub held: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Superseded {
        generation: u64,
        latest: u64,
    },
    Cancelled(u64),
    Recipe,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Superseded { generation, latest } => {
                write!(f, "refresh {generation} is superseded by refresh {latest}")
            }
            Refused::Cancelled(generation) => write!(f, "refresh {generation} was cancelled"),
            Refused::Recipe => f.write_str("the recipe changed since the refresh began"),
        }
    }
}

#[derive(Debug)]
pub struct Drafts {
    recipe: Recipe,
    drafts: BTreeMap<usize, Draft>,
    revision: u64,
    started: u64,
    cancelled: BTreeSet<u64>,
    last: Option<Table>,
}

impl Drafts {
    pub fn new(recipe: Recipe) -> Drafts {
        Drafts {
            recipe,
            drafts: BTreeMap::new(),
            revision: 0,
            started: 0,
            cancelled: BTreeSet::new(),
            last: None,
        }
    }

    pub fn recipe(&self) -> &Recipe {
        &self.recipe
    }

    pub fn drafts(&self) -> &BTreeMap<usize, Draft> {
        &self.drafts
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn source(&self) -> Option<Digest> {
        self.last.as_ref().map(|t| t.revision)
    }

    pub fn begin(&mut self, table: &Table) -> Refresh {
        self.started = self.started.saturating_add(1);
        let changed: Option<BTreeSet<RevisionId>> = self
            .last
            .as_ref()
            .map(|last| compare(last, table).iter().map(|d| d.definition).collect());
        let mut derived = BTreeMap::new();
        for (index, item) in self.recipe.items.iter().enumerate() {
            let affected = changed
                .as_ref()
                .is_none_or(|c| c.contains(&item.definition))
                || !self.drafts.contains_key(&index);
            if affected {
                let row = table
                    .rows
                    .iter()
                    .find(|(key, _)| *key == item.definition)
                    .map(|(_, row)| row);
                derived.insert(index, derive(item, row));
            }
        }
        Refresh {
            generation: self.started,
            recipe: self.recipe.revision,
            table: table.clone(),
            derived,
        }
    }

    pub fn cancel(&mut self, refresh: &Refresh) {
        self.cancelled.insert(refresh.generation);
    }

    pub fn apply(&mut self, refresh: Refresh) -> Result<Applied, Refused> {
        if self.cancelled.contains(&refresh.generation) {
            return Err(Refused::Cancelled(refresh.generation));
        }
        if refresh.generation != self.started {
            return Err(Refused::Superseded {
                generation: refresh.generation,
                latest: self.started,
            });
        }
        if refresh.recipe != self.recipe.revision {
            return Err(Refused::Recipe);
        }
        self.revision = self.revision.saturating_add(1);
        let mut applied = Applied {
            generation: refresh.generation,
            evaluated: refresh.derived.len(),
            ..Applied::default()
        };
        let source = refresh.table.revision;
        for (index, derived) in refresh.derived {
            match self.drafts.get_mut(&index) {
                None => {
                    self.drafts.insert(
                        index,
                        Draft {
                            derived,
                            manual: None,
                            note: String::new(),
                            source,
                            revision: self.revision,
                            accepted: None,
                        },
                    );
                    applied.added.push(index);
                }
                Some(draft) => {
                    draft.source = source;
                    if draft.derived == derived {
                        continue;
                    }
                    draft.derived = derived;
                    draft.revision = self.revision;
                    if draft.accepted.is_some() {
                        applied.held.push(index);
                    } else {
                        applied.changed.push(index);
                    }
                }
            }
        }
        self.last = Some(refresh.table);
        Ok(applied)
    }

    fn draft(&mut self, index: usize) -> Result<&mut Draft, String> {
        self.drafts
            .get_mut(&index)
            .ok_or_else(|| "no such draft".to_owned())
    }

    pub fn set_override(&mut self, index: usize, amount: Q, note: &str) -> Result<(), String> {
        let draft = self.draft(index)?;
        if draft.accepted.is_some() {
            return Err("an accepted draft changes through reconciliation".into());
        }
        draft.manual = Some(Override {
            amount,
            derived_then: draft.derived.clone(),
        });
        draft.note = note.to_owned();
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    pub fn accept(&mut self, index: usize) -> Result<Q, String> {
        let draft = self.draft(index)?;
        let amount = draft
            .amount()
            .ok_or_else(|| "a draft with a missing amount cannot be accepted".to_owned())?;
        draft.accepted = Some(amount);
        self.revision = self.revision.saturating_add(1);
        Ok(amount)
    }
}

pub const PAINT: usize = 1;
pub const BRACKETS: usize = 2;

pub fn door_set_recipe(
    panel: RevisionId,
    bracket: RevisionId,
    handle: RevisionId,
) -> Option<Recipe> {
    let item = |name: &str, kind, definition, basis, per, unit: &str| Item {
        name: name.into(),
        kind,
        definition,
        basis,
        per,
        unit: unit.into(),
    };
    Some(Recipe {
        name: "Door set installation".into(),
        revision: 1,
        items: vec![
            item(
                "Hang door panels",
                Kind::Task,
                panel,
                Basis::Count,
                Q::new(3, 4)?,
                "h",
            ),
            item("Paint", Kind::Need, panel, Basis::Area, Q::new(1, 10)?, "L"),
            item(
                "Mounting brackets",
                Kind::Need,
                bracket,
                Basis::Count,
                Q::int(1),
                "ea",
            ),
            item("Screws", Kind::Need, bracket, Basis::Count, Q::int(2), "ea"),
            item("Handles", Kind::Need, handle, Basis::Count, Q::int(1), "ea"),
        ],
    })
}

pub fn signed(kind: Kind, amount: Q) -> String {
    let shown = match kind {
        Kind::Need => amount.times(Q::int(-1)).unwrap_or(amount),
        Kind::Task => amount,
    };
    trimmed(shown.fixed(3))
}

#[cfg(test)]
mod tests;
