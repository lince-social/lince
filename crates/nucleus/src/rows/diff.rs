//! The change between what a consumer holds and a newer result.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{
    Delta, Demand, ListOp, Patch, RowKey, approximate_size,
    arrange::group_changes,
    feed::Held,
    set::{ResultSet, WHOLE_ROW},
};

/// The most element steps spent placing moved keys before one splice of the
/// whole list is sent instead.
const MOVE_WORK: usize = 4_000_000;

/// The list operations that turn `old` into `new`, both lists of distinct keys.
///
/// Removals come first (from the end), then moves of the keys outside a longest
/// run that kept its relative order, then insertions at their final positions.
/// When that would take more operations than a quarter of the list, the whole
/// list is sent as one splice.
pub(crate) fn list_ops(old: &[RowKey], new: &[RowKey]) -> Vec<ListOp> {
    if old == new {
        return Vec::new();
    }
    let new_positions: HashMap<RowKey, u32> = new
        .iter()
        .enumerate()
        .map(|(index, key)| (*key, index as u32))
        .collect();
    let kept: Vec<RowKey> = old
        .iter()
        .filter(|key| new_positions.contains_key(key))
        .copied()
        .collect();
    let targets: Vec<u32> = kept.iter().map(|key| new_positions[key]).collect();
    let staying = longest_increasing(&targets);
    let moves = staying.iter().filter(|stays| !**stays).count();
    let removals = old.len() - kept.len();
    let insertions = new.len() - kept.len();
    let limit = (old.len().max(new.len()) / 4).max(16);
    if removals + moves + insertions > limit || moves.saturating_mul(kept.len()) > MOVE_WORK {
        return vec![ListOp::Splice {
            at: 0,
            remove: old.len() as u32,
            insert: new.into(),
        }];
    }
    let mut ops = Vec::with_capacity(removals + moves + insertions);
    for (index, key) in old.iter().enumerate().rev() {
        if !new_positions.contains_key(key) {
            ops.push(ListOp::Remove { at: index as u32 });
        }
    }
    if moves > 0 {
        let settled: HashSet<RowKey> = kept
            .iter()
            .zip(&staying)
            .filter(|(_, stays)| **stays)
            .map(|(key, _)| *key)
            .collect();
        let old_keys: HashSet<RowKey> = kept.iter().copied().collect();
        let order: Vec<RowKey> = new
            .iter()
            .filter(|key| old_keys.contains(key))
            .copied()
            .collect();
        let mut current = kept;
        for (index, key) in order.iter().enumerate() {
            if settled.contains(key) {
                continue;
            }
            let Some(from) = current.iter().position(|held| held == key) else {
                continue;
            };
            current.remove(from);
            let to = match index
                .checked_sub(1)
                .and_then(|previous| order.get(previous))
            {
                None => 0,
                Some(previous) => current
                    .iter()
                    .position(|held| held == previous)
                    .map_or(0, |at| at + 1),
            };
            current.insert(to, *key);
            if from != to {
                ops.push(ListOp::Move {
                    from: from as u32,
                    to: to as u32,
                });
            }
        }
    }
    let old_keys: HashSet<&RowKey> = old.iter().collect();
    for (index, key) in new.iter().enumerate() {
        if !old_keys.contains(key) {
            ops.push(ListOp::Insert {
                at: index as u32,
                key: *key,
            });
        }
    }
    ops
}

/// Marks the members of one longest strictly increasing subsequence.
fn longest_increasing(values: &[u32]) -> Vec<bool> {
    let mut tails: Vec<usize> = Vec::new();
    let mut previous = vec![usize::MAX; values.len()];
    for (index, value) in values.iter().enumerate() {
        let length = tails.partition_point(|tail| values[*tail] < *value);
        if length > 0 {
            previous[index] = tails[length - 1];
        }
        if length == tails.len() {
            tails.push(index);
        } else {
            tails[length] = index;
        }
    }
    let mut members = vec![false; values.len()];
    let mut cursor = tails.last().copied();
    while let Some(index) = cursor {
        members[index] = true;
        cursor = (previous[index] != usize::MAX).then_some(previous[index]);
    }
    members
}

/// Applies list operations to a key list. Returns `None` when an operation
/// does not fit the list.
pub(crate) fn apply_list(keys: &mut Vec<RowKey>, ops: &[ListOp]) -> Option<()> {
    for op in ops {
        match op {
            ListOp::Insert { at, key } => {
                let at = *at as usize;
                (at <= keys.len()).then_some(())?;
                keys.insert(at, *key);
            }
            ListOp::Remove { at } => {
                let at = *at as usize;
                (at < keys.len()).then_some(())?;
                keys.remove(at);
            }
            ListOp::Move { from, to } => {
                let (from, to) = (*from as usize, *to as usize);
                (from < keys.len() && to < keys.len()).then_some(())?;
                let key = keys.remove(from);
                keys.insert(to, key);
            }
            ListOp::Splice { at, remove, insert } => {
                let at = *at as usize;
                let end = at.checked_add(*remove as usize)?;
                (end <= keys.len()).then_some(())?;
                keys.splice(at..end, insert.iter().copied());
            }
        }
    }
    Some(())
}

/// The delta from what `held` describes to `current` under `demand`, with an
/// estimate of its size in bytes.
pub(crate) fn delta(
    held: &Held,
    current: &ResultSet,
    demand: &Demand,
    base: u64,
    revision: u64,
) -> (Delta, usize) {
    let list = list_ops(held.set.keys(), current.keys());
    let total = current.len() as u32;
    let window = demand.window_of(total);
    let comparable = !held.demand.keys_only && held.demand.fields == demand.fields;
    let held_keys: HashSet<RowKey> = if comparable {
        held.set.keys()[held.window.start as usize..held.window.end as usize]
            .iter()
            .copied()
            .collect()
    } else {
        HashSet::new()
    };
    let mut bytes = 32 + list.iter().map(list_op_size).sum::<usize>();
    let mut rows = Vec::new();
    let mut patches = Vec::new();
    for position in window.start as usize..window.end as usize {
        let key = current.keys()[position];
        let old = held_keys
            .contains(&key)
            .then(|| held.set.position(key))
            .flatten();
        let Some(old) = old else {
            bytes += current.row_size(position, demand);
            rows.push(current.row(position, demand));
            continue;
        };
        if held.set.print(old) == current.print(position) {
            continue;
        }
        field_patches(
            &held.set.rows()[old],
            &current.rows()[position],
            key,
            current.epoch(),
            demand,
            &mut patches,
        );
    }
    bytes += patches
        .iter()
        .map(|patch: &Patch| {
            24 + patch.field.len() + patch.value.as_ref().map_or(0, approximate_size)
        })
        .sum::<usize>();
    let groups = group_changes(
        held.set.groups().map(AsRef::as_ref),
        held.set.keys(),
        current.groups().map(AsRef::as_ref),
        current.keys(),
    );
    if let Some(groups) = &groups {
        bytes += groups.size();
    }
    (
        Delta {
            base,
            revision,
            total,
            window,
            list,
            rows,
            patches,
            groups,
        },
        bytes,
    )
}

fn field_patches(
    old: &Value,
    new: &Value,
    key: RowKey,
    rev: u64,
    demand: &Demand,
    patches: &mut Vec<Patch>,
) {
    let (Value::Object(old), Value::Object(new)) = (old, new) else {
        if old != new {
            patches.push(Patch {
                key,
                rev,
                field: WHOLE_ROW.into(),
                value: Some(new.clone()),
            });
        }
        return;
    };
    for (field, value) in new {
        if demand.wants(field) && old.get(field) != Some(value) {
            patches.push(Patch {
                key,
                rev,
                field: field.as_str().into(),
                value: Some(value.clone()),
            });
        }
    }
    for field in old.keys() {
        if demand.wants(field) && !new.contains_key(field) {
            patches.push(Patch {
                key,
                rev,
                field: field.as_str().into(),
                value: None,
            });
        }
    }
}

fn list_op_size(op: &ListOp) -> usize {
    match op {
        ListOp::Splice { insert, .. } => 16 + 8 * insert.len(),
        _ => 16,
    }
}
