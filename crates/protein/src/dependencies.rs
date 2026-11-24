//! Which live queries a commit can affect.
//!
//! A query's [`Footprint`] says which Record properties decide whether a Record
//! belongs to its result (`filter`), where it stands (`order`), what its row
//! shows (`row`), and which properties of *other* Records or shared tables its
//! result reads (`cross`). A batch of committed Facts becomes a [`Change`]: the
//! properties changed on each Record, or "everything" when a Fact is not one
//! of the well-understood kinds. [`Footprint::effect`] compares the two with the
//! query's current membership and answers: nothing to do, re-read these rows,
//! or run the query again.
//!
//! Both sides over-approximate: an unknown predicate, field, include or Fact
//! counts as reading or changing everything. A wrong answer can only cost a
//! needless run, never a missed change.

use std::{
    cmp::Ordering,
    ops::{BitOr, BitOrAssign},
};

use nucleus::{Fact, fact::zero_delta};
use serde_json::{Map, Value};

use crate::{
    DateComparison, Include, Order, Predicate, Protein, Source, WorkDateField, is_ephemeral,
    record_schema::selected_include,
};

/// The most Records a re-read of rows covers before the whole query runs.
pub const MAX_ROW_REREAD: usize = 16;

/// A set of Record properties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Props(u32);

impl Props {
    pub const NONE: Self = Self(0);
    pub const HEAD: Self = Self(1);
    pub const BODY: Self = Self(1 << 1);
    pub const KIND: Self = Self(1 << 2);
    pub const SLUG: Self = Self(1 << 3);
    pub const QUANTITY: Self = Self(1 << 4);
    /// The Record's identity concept and the concepts it is in.
    pub const CONCEPT: Self = Self(1 << 5);
    pub const UNIT: Self = Self(1 << 6);
    pub const ORGAN: Self = Self(1 << 7);
    /// The time of the last change.
    pub const UPDATED: Self = Self(1 << 8);
    pub const WORK_START: Self = Self(1 << 9);
    pub const WORK_DUE: Self = Self(1 << 10);
    pub const WORK_ESTIMATE: Self = Self(1 << 11);
    /// Work logs, time spent, a running timer.
    pub const WORK_LOGS: Self = Self(1 << 12);
    pub const WORK_OCCURRENCE: Self = Self(1 << 13);
    /// Assertions: relations, assignees, priorities, links.
    pub const ASSERTIONS: Self = Self(1 << 14);
    /// Names kept in shared tables: concept and vocabulary names, Organs.
    pub const NAMES: Self = Self(1 << 15);
    pub const ALL: Self = Self(u32::MAX);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for Props {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        self.union(other)
    }
}

impl BitOrAssign for Props {
    fn bitor_assign(&mut self, other: Self) {
        *self = self.union(other);
    }
}

/// Properties of the Record a row belongs to, and of anything else, that a
/// part of a query reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Reads {
    own: Props,
    cross: Props,
}

impl Reads {
    const NONE: Self = Self::own(Props::NONE);
    const ALL: Self = Self {
        own: Props::ALL,
        cross: Props::ALL,
    };

    const fn own(own: Props) -> Self {
        Self {
            own,
            cross: Props::NONE,
        }
    }

    const fn with(own: Props, cross: Props) -> Self {
        Self { own, cross }
    }
}

impl BitOr for Reads {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self {
            own: self.own | other.own,
            cross: self.cross | other.cross,
        }
    }
}

/// What a live query's result depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Footprint {
    opaque: bool,
    filter: Props,
    order: Props,
    row: Props,
    cross: Props,
    limited: bool,
    /// The result is in title order and its rows carry the title, so a row
    /// whose title changed can be put in place without running the query.
    titles: Option<TitleOrder>,
}

/// An order of Record rows that depends on their titles alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleOrder {
    /// The order every Record query starts from: by lowercase title, then id.
    Default,
    /// One explicit order by title, case-sensitive, over the default one.
    Head { descending: bool },
}

impl TitleOrder {
    /// Compares two rows as the query orders them: by their `head` and `uid`
    /// fields, the same keys the Record source sorts on.
    pub fn compare(self, left: &Value, right: &Value) -> Ordering {
        let text = |row: &'_ Value, field: &str| -> String {
            row.get(field)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let (left_head, right_head) = (text(left, "head"), text(right, "head"));
        let default = left_head
            .to_lowercase()
            .cmp(&right_head.to_lowercase())
            .then_with(|| text(left, "uid").cmp(&text(right, "uid")));
        match self {
            Self::Default => default,
            Self::Head { descending } => {
                let explicit = left_head.cmp(&right_head);
                if descending { explicit.reverse() } else { explicit }.then(default)
            }
        }
    }
}

/// What a change means for one live query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The result cannot have changed.
    None,
    /// Only the rows of these Records can have changed; membership and order
    /// cannot. Reading those rows again is enough.
    Rows(Vec<String>),
    /// Only the rows of these Records can have changed, and their titles may
    /// have: read them again and put them in their place in the
    /// [`TitleOrder`]. Membership cannot have changed.
    Place(Vec<String>, TitleOrder),
    /// The query must run again.
    Full,
}

impl Footprint {
    /// A footprint that every change affects.
    pub fn opaque() -> Self {
        Self {
            opaque: true,
            filter: Props::ALL,
            order: Props::ALL,
            row: Props::ALL,
            cross: Props::ALL,
            limited: true,
            titles: None,
        }
    }

    /// The footprint of a query read in the given scope.
    ///
    /// Only local Record queries are analysed. A read scoped to a subject is
    /// opaque, because what the subject may read can depend on any property;
    /// so are aggregates, includes, page cursors and every other source.
    pub fn of(protein: &Protein, subject: Option<&str>) -> Self {
        if subject.is_some()
            || protein.source != Source::Record
            || protein.aggregate.is_some()
            || is_ephemeral(protein)
            || *selected_include(protein) != Include::default()
        {
            return Self::opaque();
        }
        // The local Cell's own Record is excluded by its slug.
        let mut filter = Reads::own(Props::SLUG);
        for predicate in &protein.filter {
            filter = filter | predicate_reads(predicate);
        }
        let single = matches!(
            protein.filter.as_slice(),
            [Predicate::UidEq(_) | Predicate::SlugEq(_)]
        );
        // Records are ordered by title before any explicit order applies.
        let mut order = Reads::own(if single { Props::NONE } else { Props::HEAD });
        for key in &protein.order {
            order = order | order_reads(key);
        }
        let row = match &protein.fields {
            None => Reads::with(Props::ALL, Props::HEAD | Props::NAMES | Props::ASSERTIONS),
            Some(fields) => fields
                .iter()
                .fold(Reads::own(Props::KIND), |reads, field| {
                    reads | field_reads(field)
                }),
        };
        let carries_titles = protein
            .fields
            .as_ref()
            .is_some_and(|fields| fields.iter().any(|field| field == "head"));
        let titles = match protein.order.as_slice() {
            _ if single || !carries_titles => None,
            [] => Some(TitleOrder::Default),
            [Order::Asc(field)] if matches!(field.as_str(), "head" | "title") => {
                Some(TitleOrder::Head { descending: false })
            }
            [Order::Desc(field)] if matches!(field.as_str(), "head" | "title") => {
                Some(TitleOrder::Head { descending: true })
            }
            _ => None,
        };
        Self {
            opaque: false,
            filter: filter.own,
            order: order.own,
            row: row.own,
            cross: filter.cross | order.cross | row.cross,
            limited: protein.limit.is_some(),
            titles,
        }
    }

    /// Adds fields the result is further ordered or grouped by.
    pub fn ordered_by<'a>(mut self, fields: impl IntoIterator<Item = &'a str>) -> Self {
        for field in fields {
            let reads = field_reads(field);
            self.order |= reads.own;
            self.row |= reads.own;
            self.cross |= reads.cross;
            self.titles = None;
        }
        self
    }

    pub fn is_opaque(&self) -> bool {
        self.opaque
    }

    /// What the change means for the query. `contains` reports whether a
    /// Record is in the query's current result.
    pub fn effect(&self, change: &Change, contains: impl Fn(&str) -> bool) -> Effect {
        if self.opaque || change.everything {
            return Effect::Full;
        }
        let reads = self.filter | self.order | self.row | self.cross;
        if change.anywhere.intersects(reads) {
            return Effect::Full;
        }
        let placeable = self.titles.filter(|_| !self.limited);
        let mut rows = Vec::new();
        let mut place = false;
        for (record, props) in &change.records {
            if props.intersects(self.cross) {
                return Effect::Full;
            }
            if contains(record) {
                if props.intersects(self.filter) {
                    return Effect::Full;
                }
                if props.intersects(self.order) {
                    // Only a title moves a row of a title-ordered result.
                    if placeable.is_none() || props.without(Props::HEAD).intersects(self.order) {
                        return Effect::Full;
                    }
                    place = true;
                }
                if props.intersects(self.row | self.order) && !rows.contains(record) {
                    rows.push(record.clone());
                }
            } else if props.intersects(self.filter)
                || (self.limited && props.intersects(self.order))
            {
                return Effect::Full;
            }
        }
        match (rows.len(), placeable) {
            (0, _) => Effect::None,
            (count, Some(order)) if place && count <= MAX_ROW_REREAD => Effect::Place(rows, order),
            (count, _) if !place && count <= MAX_ROW_REREAD => Effect::Rows(rows),
            _ => Effect::Full,
        }
    }
}

fn predicate_reads(predicate: &Predicate) -> Reads {
    match predicate {
        Predicate::All(children) | Predicate::Any(children) => children
            .iter()
            .fold(Reads::NONE, |reads, child| reads | predicate_reads(child)),
        Predicate::Not(child) => predicate_reads(child),
        Predicate::QuantityLt(_)
        | Predicate::QuantityLte(_)
        | Predicate::QuantityGt(_)
        | Predicate::QuantityGte(_)
        | Predicate::QuantityEq(_) => Reads::own(Props::QUANTITY),
        Predicate::UidEq(_) => Reads::NONE,
        Predicate::KindEq(_) => Reads::own(Props::KIND),
        Predicate::SlugEq(_) => Reads::own(Props::SLUG),
        Predicate::ConceptIn(_) => Reads::with(Props::CONCEPT | Props::ASSERTIONS, Props::NAMES),
        Predicate::Relation { .. } | Predicate::Under { .. } => {
            Reads::with(Props::ASSERTIONS, Props::ASSERTIONS | Props::NAMES)
        }
        Predicate::TextContains(_) => Reads::own(Props::HEAD | Props::BODY),
        Predicate::WorkDate { field, op, .. } => {
            let date = match field {
                WorkDateField::Start => Props::WORK_START,
                WorkDateField::Due => Props::WORK_DUE,
            };
            match op {
                DateComparison::Eq
                | DateComparison::Lt
                | DateComparison::Lte
                | DateComparison::Gt
                | DateComparison::Gte
                | DateComparison::Exists => Reads::own(date),
            }
        }
        Predicate::OrganEq(_) | Predicate::OrganIn(_) => Reads::with(Props::ORGAN, Props::NAMES),
        _ => Reads::ALL,
    }
}

fn order_reads(order: &Order) -> Reads {
    match order {
        Order::Link(_) => Reads::with(Props::ASSERTIONS, Props::ASSERTIONS | Props::NAMES),
        Order::Asc(field) | Order::Desc(field) => match field.as_str() {
            "created_hlc" | "created_at" | "uid" => Reads::NONE,
            field if field.starts_with('#') => Reads::with(Props::ASSERTIONS, Props::NAMES),
            field => field_reads(field),
        },
    }
}

fn field_reads(field: &str) -> Reads {
    match field {
        "uid" | "created_at" | "created_hlc" => Reads::NONE,
        "kind" => Reads::own(Props::KIND),
        "slug" => Reads::own(Props::SLUG),
        "head" | "title" => Reads::own(Props::HEAD),
        "body" | "description" => Reads::own(Props::BODY),
        "quantity" => Reads::own(Props::QUANTITY),
        "concept" => Reads::own(Props::CONCEPT),
        "concept_name" => Reads::with(Props::CONCEPT, Props::NAMES),
        "unit" => Reads::own(Props::UNIT),
        "organ" => Reads::own(Props::ORGAN),
        "updated_at" => Reads::own(Props::UPDATED),
        "start_date" => Reads::own(Props::WORK_START),
        "due_date" => Reads::own(Props::WORK_DUE),
        "estimate_min" => Reads::own(Props::WORK_ESTIMATE),
        "work_logs" | "spent_seconds" | "running_since" | "work_timer" => {
            Reads::own(Props::WORK_LOGS)
        }
        "assertions" => Reads::with(Props::ASSERTIONS | Props::CONCEPT, Props::NAMES),
        "assignees" | "assignee" | "assignee_name" => Reads::with(
            Props::ASSERTIONS,
            Props::HEAD | Props::NAMES | Props::ASSERTIONS,
        ),
        _ => Reads::ALL,
    }
}

/// What a batch of committed Facts changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    everything: bool,
    records: Vec<(String, Props)>,
    anywhere: Props,
}

impl Change {
    /// A change that affects every query, as after missed events or an action
    /// that committed no Fact.
    pub fn everything() -> Self {
        Self {
            everything: true,
            ..Self::default()
        }
    }

    pub fn is_everything(&self) -> bool {
        self.everything
    }

    /// The change a batch of committed Facts made.
    ///
    /// Three kinds of Fact are understood: a collaborative text edit, changes
    /// of named Record properties, and an Assertion added, renumbered or
    /// removed. Any other Fact (a new or deleted Record among them) changes
    /// everything.
    pub fn of_facts(facts: &[Fact]) -> Self {
        let mut change = Self::default();
        for fact in facts {
            let Some((props, anywhere)) = classify(fact) else {
                return Self::everything();
            };
            change.anywhere |= anywhere;
            if props.is_empty() {
                continue;
            }
            match change
                .records
                .iter_mut()
                .find(|(record, _)| *record == fact.record_uid)
            {
                Some((_, known)) => *known |= props,
                None => change.records.push((fact.record_uid.clone(), props)),
            }
        }
        change
    }

    /// The Records the change touched and the properties changed on each.
    pub fn records(&self) -> impl Iterator<Item = (&str, Props)> {
        self.records
            .iter()
            .map(|(record, props)| (record.as_str(), *props))
    }
}

fn classify(fact: &Fact) -> Option<(Props, Props)> {
    if fact.record_uid.is_empty() {
        return None;
    }
    let payload: Value = serde_json::from_str(fact.payload.as_deref()?).ok()?;
    let payload = payload.as_object()?;
    let quantity = if fact.delta == zero_delta() {
        Props::NONE
    } else {
        Props::QUANTITY | Props::UPDATED
    };
    if payload.get("collab") == Some(&Value::Bool(true))
        && payload.keys().all(|key| matches!(key.as_str(), "collab" | "fiote"))
    {
        return Some((Props::HEAD | Props::BODY | Props::UPDATED | quantity, Props::NONE));
    }
    payload.get("change_id")?.as_str()?;
    if let Some(changes) = payload.get("changes") {
        let (props, anywhere) = property_changes(changes.as_array()?)?;
        return Some((props | quantity, anywhere));
    }
    if payload.contains_key("assertion") && payload.contains_key("operation") {
        return Some((
            Props::ASSERTIONS | Props::CONCEPT | Props::UPDATED | quantity,
            Props::NAMES,
        ));
    }
    None
}

fn property_changes(changes: &[Value]) -> Option<(Props, Props)> {
    let mut props = Props::NONE;
    let mut anywhere = Props::NONE;
    for change in changes {
        let property = change.as_object().and_then(property_name)?;
        match property {
            "quantity" => props |= Props::QUANTITY | Props::UPDATED,
            // A slug is claimed: changing one can move it between Records.
            "slug" => anywhere |= Props::SLUG | Props::UPDATED,
            "work.start" => props |= Props::WORK_START | Props::UPDATED,
            "work.due" => props |= Props::WORK_DUE | Props::UPDATED,
            "work.estimate_min" => props |= Props::WORK_ESTIMATE | Props::UPDATED,
            "work.projection_occurrence" => props |= Props::WORK_OCCURRENCE | Props::UPDATED,
            property if property.starts_with("work.log:") => {
                props |= Props::WORK_LOGS | Props::UPDATED;
            }
            _ => props |= Props::ALL,
        }
    }
    Some((props, anywhere))
}

fn property_name(change: &Map<String, Value>) -> Option<&str> {
    change.get("property")?.as_str()
}

#[cfg(test)]
mod tests;
