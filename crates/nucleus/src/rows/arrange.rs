//! Ordering a result by groups on two axes and by distance from a date.

use std::{cmp::Ordering, collections::HashMap, fmt::Write, sync::Arc};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::key::{RowKey, hash_text};

/// How a live query's result is ordered beyond the query's own order, and how
/// its rows are grouped. Applied by the Cell to the whole result, so that a
/// consumer holding only a window of rows can still group and page them.
///
/// The nearest-date order applies first; grouping then orders the rows by
/// vertical group, then horizontal group, then their previous order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Arrange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest: Option<Nearest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal: Option<GroupAxis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical: Option<GroupAxis>,
}

/// Order rows by the number of days between a date field and `today`, nearest
/// first, past and future alike; on a tie the earlier date first; rows without
/// the date last. The consumer owns what day it is and sends a new `today` at
/// its local midnight; the Cell answers with the moves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Nearest {
    #[serde(default = "due_date")]
    pub field: String,
    pub today: NaiveDate,
}

fn due_date() -> String {
    "due_date".into()
}

/// One grouping axis: a row property and the direction of the group order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupAxis {
    pub property: String,
    #[serde(default)]
    pub descending: bool,
}

/// A stable identity of a group: a hash of its key.
pub type GroupId = u64;

/// One group of an axis. A group is one exact value of the property; rows
/// without a value are in the group "Unset", which comes last in either
/// direction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: GroupId,
    pub key: String,
    pub title: String,
    pub missing: bool,
}

/// The groups of one axis, in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Axis {
    pub property: String,
    pub groups: Vec<Group>,
}

/// Both axes of a grouped result.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Axes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal: Option<Axis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical: Option<Axis>,
}

/// The groups one row is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupCell {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal: Option<GroupId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical: Option<GroupId>,
}

/// The groups of a whole result: both axes in order, and the cell of every
/// row, aligned with the result's keys.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Groups {
    pub axes: Axes,
    pub cells: Arc<[GroupCell]>,
}

impl Groups {
    pub(crate) fn size(&self) -> usize {
        16 * self.cells.len() + axes_size(&self.axes)
    }
}

/// How the groups changed between two revisions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupChanges {
    /// Both axes, when either changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axes: Option<Axes>,
    /// The rows that are new or changed group.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<(RowKey, GroupCell)>,
    /// The result is no longer grouped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cleared: bool,
}

impl GroupChanges {
    pub(crate) fn size(&self) -> usize {
        24 * self.cells.len() + self.axes.as_ref().map_or(0, axes_size)
    }
}

fn axes_size(axes: &Axes) -> usize {
    [&axes.horizontal, &axes.vertical]
        .into_iter()
        .flatten()
        .flat_map(|axis| &axis.groups)
        .map(|group| 16 + group.key.len() + group.title.len())
        .sum()
}

/// The groups as a consumer keeps them.
#[derive(Clone, Debug, Default)]
pub(crate) struct GroupState {
    pub(crate) axes: Axes,
    pub(crate) cells: HashMap<RowKey, GroupCell>,
}

impl GroupState {
    pub(crate) fn from_groups(groups: &Groups, keys: &[RowKey]) -> Self {
        Self {
            axes: groups.axes.clone(),
            cells: keys
                .iter()
                .copied()
                .zip(groups.cells.iter().copied())
                .collect(),
        }
    }

    /// Applies changes; returns `false` when the result is no longer grouped.
    pub(crate) fn apply(&mut self, changes: &GroupChanges) -> bool {
        if changes.cleared {
            return false;
        }
        if let Some(axes) = &changes.axes {
            self.axes = axes.clone();
        }
        self.cells.extend(changes.cells.iter().copied());
        true
    }
}

/// The group changes between two results, `None` when there are none.
pub(crate) fn group_changes(
    old: Option<&Groups>,
    old_keys: &[RowKey],
    new: Option<&Groups>,
    new_keys: &[RowKey],
) -> Option<GroupChanges> {
    let new = match (old, new) {
        (None, None) => return None,
        (Some(_), None) => {
            return Some(GroupChanges {
                cleared: true,
                ..GroupChanges::default()
            });
        }
        (_, Some(new)) => new,
    };
    let previous: HashMap<RowKey, GroupCell> = old
        .map(|old| {
            old_keys
                .iter()
                .copied()
                .zip(old.cells.iter().copied())
                .collect()
        })
        .unwrap_or_default();
    let cells: Vec<_> = new_keys
        .iter()
        .copied()
        .zip(new.cells.iter().copied())
        .filter(|(key, cell)| previous.get(key) != Some(cell))
        .collect();
    let axes = old.is_none_or(|old| old.axes != new.axes);
    (axes || !cells.is_empty()).then(|| GroupChanges {
        axes: axes.then(|| new.axes.clone()),
        cells,
        cleared: false,
    })
}

impl Arrange {
    /// Reports whether the arrangement changes anything.
    pub fn is_active(&self) -> bool {
        self.nearest.is_some() || self.horizontal.is_some() || self.vertical.is_some()
    }

    /// The row properties the arrangement reads; the query must return them.
    pub fn fields(&self) -> impl Iterator<Item = &str> {
        self.nearest
            .iter()
            .map(|nearest| nearest.field.as_str())
            .chain(
                [&self.horizontal, &self.vertical]
                    .into_iter()
                    .flatten()
                    .map(|axis| axis.property.as_str()),
            )
    }

    /// Reorders the rows and returns their groups when the result is grouped.
    pub fn apply(&self, rows: &mut Vec<Value>) -> Option<Groups> {
        if let Some(nearest) = &self.nearest {
            let keys: Vec<_> = rows.iter().map(|row| nearest.key(row)).collect();
            let mut order: Vec<usize> = (0..rows.len()).collect();
            order.sort_by(|left, right| keys[*left].cmp(&keys[*right]).then(left.cmp(right)));
            permute(rows, &order);
        }
        if self.horizontal.is_none() && self.vertical.is_none() {
            return None;
        }
        let horizontal: Vec<_> = rows
            .iter()
            .map(|row| self.horizontal.as_ref().map(|axis| Category::of(row, axis)))
            .collect();
        let vertical: Vec<_> = rows
            .iter()
            .map(|row| self.vertical.as_ref().map(|axis| Category::of(row, axis)))
            .collect();
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by(|left, right| {
            compare(&vertical[*left], &vertical[*right], self.vertical.as_ref())
                .then_with(|| {
                    compare(
                        &horizontal[*left],
                        &horizontal[*right],
                        self.horizontal.as_ref(),
                    )
                })
                .then(left.cmp(right))
        });
        permute(rows, &order);
        let cells = order
            .iter()
            .map(|index| GroupCell {
                horizontal: horizontal[*index].as_ref().map(Category::id),
                vertical: vertical[*index].as_ref().map(Category::id),
            })
            .collect();
        Some(Groups {
            axes: Axes {
                horizontal: self
                    .horizontal
                    .as_ref()
                    .map(|axis| catalogue(axis, &horizontal)),
                vertical: self
                    .vertical
                    .as_ref()
                    .map(|axis| catalogue(axis, &vertical)),
            },
            cells,
        })
    }
}

impl Nearest {
    fn key<'a>(&self, row: &'a Value) -> (u64, Option<NaiveDate>, &'a str) {
        let date = row
            .get(&self.field)
            .and_then(Value::as_str)
            .and_then(|text| text.get(..10))
            .and_then(|text| NaiveDate::parse_from_str(text, "%Y-%m-%d").ok());
        let distance = date.map_or(u64::MAX, |date| {
            date.signed_duration_since(self.today)
                .num_days()
                .unsigned_abs()
        });
        (distance, date, super::identity(row).unwrap_or_default())
    }
}

fn permute(rows: &mut Vec<Value>, order: &[usize]) {
    let mut taken: Vec<Option<Value>> = rows.drain(..).map(Some).collect();
    rows.extend(order.iter().filter_map(|index| taken[*index].take()));
}

fn catalogue(axis: &GroupAxis, categories: &[Option<Category>]) -> Axis {
    let mut unique: HashMap<&str, &Category> = HashMap::new();
    for category in categories.iter().flatten() {
        unique.entry(category.key.as_str()).or_insert(category);
    }
    let mut groups: Vec<&Category> = unique.into_values().collect();
    groups.sort_by(|left, right| compare_categories(left, right, axis));
    Axis {
        property: axis.property.clone(),
        groups: groups
            .into_iter()
            .map(|category| Group {
                id: category.id(),
                key: category.key.clone(),
                title: category.title.clone(),
                missing: category.missing,
            })
            .collect(),
    }
}

#[derive(Debug)]
struct Category {
    key: String,
    title: String,
    order: String,
    missing: bool,
}

const GROUP_DOMAIN: u8 = 0x47;

impl Category {
    fn of(row: &Value, axis: &GroupAxis) -> Self {
        let value = row.get(&axis.property).unwrap_or(&Value::Null);
        let (key, title) = match axis.property.as_str() {
            "assignees" => assignees(value),
            "assertions" => assertions(value),
            _ => {
                let title = display(value);
                (title.clone(), title)
            }
        };
        let missing = value.is_null() || title.trim().is_empty();
        Self {
            key: if missing {
                "null".into()
            } else {
                format!("value:{key}")
            },
            order: if missing {
                "unset".into()
            } else {
                title.to_lowercase()
            },
            title: if missing { "Unset".into() } else { title },
            missing,
        }
    }

    fn id(&self) -> GroupId {
        hash_text(GROUP_DOMAIN, self.key.as_bytes())
    }
}

fn compare(
    left: &Option<Category>,
    right: &Option<Category>,
    axis: Option<&GroupAxis>,
) -> Ordering {
    match (left, right, axis) {
        (Some(left), Some(right), Some(axis)) => compare_categories(left, right, axis),
        _ => Ordering::Equal,
    }
}

fn compare_categories(left: &Category, right: &Category, axis: &GroupAxis) -> Ordering {
    if left.missing != right.missing {
        return left.missing.cmp(&right.missing);
    }
    let order = if matches!(
        axis.property.as_str(),
        "quantity" | "estimate_min" | "spent_seconds"
    ) {
        decimal_order(&left.title, &right.title)
    } else {
        left.order.cmp(&right.order)
    }
    .then_with(|| left.key.cmp(&right.key));
    if axis.descending {
        order.reverse()
    } else {
        order
    }
}

/// Orders two decimal numbers written in text, exactly, without parsing them.
fn decimal_order(left: &str, right: &str) -> Ordering {
    fn parts(value: &str) -> (&str, &str) {
        let value = value.trim_start_matches('-');
        let (integer, fraction) = value.split_once('.').unwrap_or((value, ""));
        (
            integer.trim_start_matches('0'),
            fraction.trim_end_matches('0'),
        )
    }
    let (left_parts, right_parts) = (parts(left), parts(right));
    let negative_left =
        left.starts_with('-') && (!left_parts.0.is_empty() || !left_parts.1.is_empty());
    let negative_right =
        right.starts_with('-') && (!right_parts.0.is_empty() || !right_parts.1.is_empty());
    let magnitude = left_parts
        .0
        .len()
        .cmp(&right_parts.0.len())
        .then(left_parts.0.cmp(right_parts.0))
        .then(left_parts.1.cmp(right_parts.1));
    match (negative_left, negative_right) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (true, true) => magnitude.reverse(),
        _ => magnitude,
    }
}

/// The text a value is shown as, which is also what it is grouped by.
fn display(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(values) => display_list(values),
        other => other.to_string(),
    }
}

fn display_list(values: &[Value]) -> String {
    let mut text = String::new();
    for (index, value) in values.iter().enumerate() {
        if index != 0 {
            text.push('\n');
        }
        if let Some(head) = value.get("head").and_then(Value::as_str) {
            text.push_str(head);
        } else if let Some(predicate) = value.get("predicate").and_then(Value::as_str) {
            text.push('#');
            text.push_str(predicate);
            if let Some(quantity) = value.get("quantity").and_then(Value::as_str) {
                text.push_str(": ");
                text.push_str(quantity);
            }
            if let Some(object) = value.get("object").and_then(Value::as_str) {
                text.push_str(" → ");
                text.push_str(object);
            }
        } else {
            let _ = write!(text, "{value}");
        }
    }
    text
}

fn assignees(value: &Value) -> (String, String) {
    let mut people: Vec<(&str, &str)> = value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|person| {
            Some((
                person.get("uid")?.as_str()?,
                person
                    .get("head")
                    .and_then(Value::as_str)
                    .unwrap_or("Person"),
            ))
        })
        .collect();
    people.sort_by_key(|person| person.0);
    people.dedup_by_key(|person| person.0);
    let key = encode(&people.iter().map(|person| person.0).collect::<Vec<_>>());
    people.sort_by_cached_key(|&(uid, name)| (name.to_lowercase(), uid));
    let title = people
        .into_iter()
        .map(|(_, name)| name)
        .collect::<Vec<_>>()
        .join(", ");
    (key, title)
}

fn assertions(value: &Value) -> (String, String) {
    let (mut keys, mut titles): (Vec<_>, Vec<_>) = value
        .as_array()
        .into_iter()
        .flatten()
        .map(|assertion| {
            let fields = ["predicate_uid", "object", "quantity", "unit"]
                .map(|field| assertion.get(field).unwrap_or(&Value::Null));
            (
                encode(&fields),
                display_list(std::slice::from_ref(assertion)),
            )
        })
        .unzip();
    keys.sort();
    keys.dedup();
    titles.sort();
    titles.dedup();
    (encode(&keys), titles.join(", "))
}

fn encode(value: &impl Serialize) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn axis(property: &str) -> GroupAxis {
        GroupAxis {
            property: property.into(),
            descending: false,
        }
    }

    fn uids(rows: &[Value]) -> Vec<&str> {
        rows.iter()
            .map(|row| row["uid"].as_str().unwrap_or_default())
            .collect()
    }

    #[test]
    fn nearest_dates_come_first_with_earlier_dates_on_ties_and_missing_last() {
        let today = NaiveDate::from_ymd_opt(2026, 9, 13).unwrap();
        let mut rows = vec![
            json!({"uid": "far-past", "due_date": "2025-01-01"}),
            json!({"uid": "missing"}),
            json!({"uid": "tomorrow", "due_date": "2026-09-14"}),
            json!({"uid": "yesterday", "due_date": "2026-09-12T08:00:00Z"}),
            json!({"uid": "today", "due_date": "2026-09-13"}),
        ];
        let arrange = Arrange {
            nearest: Some(Nearest {
                field: "due_date".into(),
                today,
            }),
            ..Arrange::default()
        };
        assert!(arrange.apply(&mut rows).is_none());
        assert_eq!(
            uids(&rows),
            ["today", "yesterday", "tomorrow", "far-past", "missing"]
        );
    }

    #[test]
    fn grouping_orders_by_vertical_then_horizontal_group_and_keeps_unset_last() {
        let mut rows = vec![
            json!({"uid": "a", "kind": "task", "due_date": "2026-11-30"}),
            json!({"uid": "b", "kind": "idea", "due_date": null}),
            json!({"uid": "c", "kind": "idea", "due_date": "2026-11-24"}),
            json!({"uid": "d", "kind": "note", "due_date": "2026-11-24"}),
            json!({"uid": "e", "kind": "task", "due_date": "2026-11-24"}),
        ];
        let arrange = Arrange {
            horizontal: Some(axis("kind")),
            vertical: Some(axis("due_date")),
            ..Arrange::default()
        };
        let groups = arrange.apply(&mut rows).unwrap();
        assert_eq!(uids(&rows), ["c", "d", "e", "a", "b"]);
        let vertical = groups.axes.vertical.as_ref().unwrap();
        let titles: Vec<_> = vertical
            .groups
            .iter()
            .map(|group| group.title.as_str())
            .collect();
        assert_eq!(titles, ["2026-11-24", "2026-11-30", "Unset"]);
        let horizontal = groups.axes.horizontal.as_ref().unwrap();
        let titles: Vec<_> = horizontal
            .groups
            .iter()
            .map(|group| group.title.as_str())
            .collect();
        assert_eq!(titles, ["idea", "note", "task"]);
        assert_eq!(groups.cells[4].vertical, Some(vertical.groups[2].id));
        assert_eq!(groups.cells[0].horizontal, Some(horizontal.groups[0].id));
        let mut descending = arrange.clone();
        if let Some(axis) = &mut descending.vertical {
            axis.descending = true;
        }
        descending.apply(&mut rows);
        assert_eq!(uids(&rows), ["a", "c", "d", "e", "b"]);
    }

    #[test]
    fn exact_decimals_and_people_group_by_value() {
        let quantity = axis("quantity");
        let large = Category::of(&json!({"quantity": "9007199254740993"}), &quantity);
        let lower = Category::of(&json!({"quantity": "9007199254740992"}), &quantity);
        let unset = Category::of(&json!({}), &quantity);
        assert_eq!(
            compare_categories(&large, &lower, &quantity),
            Ordering::Greater
        );
        assert_eq!(
            compare_categories(&large, &unset, &quantity),
            Ordering::Less
        );
        assert_eq!(decimal_order("-0.000", "000.0"), Ordering::Equal);
        assert_eq!(decimal_order("-2", "-10"), Ordering::Greater);
        let people = Category::of(
            &json!({"assignees": [
                {"uid": "b", "head": "alice"},
                {"uid": "a", "head": "ALICE"},
                {"uid": "b", "head": "later duplicate"},
                {"uid": "c"},
            ]}),
            &axis("assignees"),
        );
        assert_eq!(people.key, r#"value:["a","b","c"]"#);
        assert_eq!(people.title, "ALICE, alice, Person");
    }
}
