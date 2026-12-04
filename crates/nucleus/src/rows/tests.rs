use std::sync::Arc;

use serde_json::{Value, json};

use super::*;

/// A small deterministic generator for randomised cases.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound.max(1) as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

fn record(index: usize, version: usize) -> Value {
    json!({
        "uid": format!("r_{index}"),
        "head": format!("Record {index} v{version}"),
        "quantity": (index * 7 + version) as i64 - 50,
        "kind": if index.is_multiple_of(3) { "task" } else { "plain" },
    })
}

/// A random next result: some rows leave, some arrive, some change, and the
/// order is sometimes shuffled locally, sometimes reversed.
fn evolve(dice: &mut Dice, rows: &[Value], universe: usize) -> Vec<Value> {
    let mut next: Vec<Value> = rows
        .iter()
        .filter_map(|row| {
            if dice.chance(8) {
                return None;
            }
            if dice.chance(15) {
                let index: usize = row["uid"].as_str().unwrap()[2..].parse().unwrap();
                let mut changed = record(index, dice.below(1000));
                if dice.chance(20) {
                    changed.as_object_mut().unwrap().remove("kind");
                }
                Some(changed)
            } else {
                Some(row.clone())
            }
        })
        .collect();
    for _ in 0..dice.below(6) {
        let index = dice.below(universe);
        let uid = format!("r_{index}");
        if next.iter().all(|row| row["uid"] != uid.as_str()) {
            let at = dice.below(next.len() + 1);
            next.insert(at, record(index, 0));
        }
    }
    match dice.below(10) {
        0 => next.reverse(),
        1 | 2 if next.len() > 1 => {
            for _ in 0..dice.below(4) {
                let from = dice.below(next.len());
                let row = next.remove(from);
                let to = dice.below(next.len() + 1);
                next.insert(to, row);
            }
        }
        _ => {}
    }
    next
}

fn set(rows: &[Value], epoch: u64) -> ResultSet {
    ResultSet::new(Arc::new(rows.to_vec()), epoch)
}

fn apply(mirror: &mut Mirror, output: &Output) -> Result<(), Gap> {
    match output {
        Output::Snapshot(snapshot) => {
            mirror.apply_snapshot(snapshot);
            Ok(())
        }
        Output::Delta(delta) => mirror.apply_delta(delta),
    }
}

#[test]
fn deltas_rebuild_every_result_exactly() {
    for seed in 1..40u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut rows: Vec<Value> = (0..dice.below(60)).map(|index| record(index, 0)).collect();
        let mut feed = Feed::new(Demand::everything());
        let mut mirror = Mirror::new();
        for epoch in 1..60u64 {
            let current = set(&rows, epoch);
            if let Some(output) = feed.offer(&current) {
                apply(&mut mirror, &output).expect("a chained change applies");
                feed.acknowledge(output.revision());
            }
            assert_eq!(
                mirror.values().as_deref(),
                Some(rows.as_slice()),
                "seed {seed}"
            );
            assert_eq!(mirror.revision(), Some(feed.revision()));
            rows = evolve(&mut dice, &rows, 120);
        }
    }
}

#[test]
fn windows_and_field_masks_hold_exactly_the_demanded_rows() {
    for seed in 1..30u64 {
        let mut dice = Dice(seed.wrapping_mul(0xbf58_476d_1ce4_e5b9));
        let mut rows: Vec<Value> = (0..40).map(|index| record(index, 0)).collect();
        let mut feed = Feed::new(Demand {
            window: Some(5..20),
            fields: Some(Arc::from(["head".to_string(), "uid".to_string()])),
            ..Demand::everything()
        });
        let mut mirror = Mirror::new();
        for epoch in 1..50u64 {
            if dice.chance(15) {
                let start = dice.below(30) as u32;
                let fields: Option<Arc<[String]>> = if dice.chance(50) {
                    None
                } else {
                    Some(Arc::from(["quantity".to_string()]))
                };
                feed.set_demand(Demand {
                    window: Some(start..start + dice.below(25) as u32),
                    fields,
                    ..Demand::everything()
                });
            }
            let current = set(&rows, epoch);
            if let Some(output) = feed.offer(&current) {
                apply(&mut mirror, &output).expect("a chained change applies");
                feed.acknowledge(output.revision());
            }
            let demand = feed.demand().clone();
            let window = demand.window_of(rows.len() as u32);
            assert_eq!(mirror.window(), window, "seed {seed} epoch {epoch}");
            let expected: Vec<Value> = rows[window.start as usize..window.end as usize]
                .iter()
                .map(|row| {
                    let mut row = row.as_object().unwrap().clone();
                    row.retain(|name, _| demand.wants(name));
                    Value::Object(row)
                })
                .collect();
            let held: Vec<Value> = mirror.rows().map(Row::to_value).collect();
            assert_eq!(held, expected, "seed {seed} epoch {epoch}");
            assert_eq!(mirror.keys(), current.keys().as_ref());
            rows = evolve(&mut dice, &rows, 80);
        }
    }
}

#[test]
fn one_changed_field_is_one_patch_and_an_unchanged_result_sends_nothing() {
    let mut rows: Vec<Value> = (0..200).map(|index| record(index, 0)).collect();
    let mut feed = Feed::new(Demand::everything());
    let mut mirror = Mirror::new();
    let first = feed.offer(&set(&rows, 1)).unwrap();
    apply(&mut mirror, &first).unwrap();
    assert!(feed.offer(&set(&rows, 2)).is_none());
    rows[17]["head"] = json!("Buy oat milk");
    let Some(Output::Delta(delta)) = feed.offer(&set(&rows, 3)) else {
        panic!("a delta");
    };
    assert!(delta.list.is_empty() && delta.rows.is_empty());
    assert_eq!(delta.patches.len(), 1);
    assert_eq!(delta.patches[0].key, key_of("r_17"));
    assert_eq!(delta.patches[0].field.as_ref(), "head");
    assert_eq!(delta.patches[0].rev, 3);
    assert_eq!((delta.base, delta.revision), (1, 2));
    mirror.apply_delta(&delta).unwrap();
    assert_eq!(mirror.values().unwrap(), rows);
}

#[test]
fn membership_changes_are_list_operations() {
    let old: Vec<RowKey> = (0..50).map(|index| key_of(&format!("r_{index}"))).collect();
    let mut moved = old.clone();
    let key = moved.remove(3);
    moved.insert(0, key);
    assert_eq!(
        diff::list_ops(&old, &moved),
        vec![ListOp::Move { from: 3, to: 0 }]
    );
    let mut inserted = old.clone();
    inserted.insert(12, key_of("r_new"));
    inserted.remove(41);
    assert_eq!(
        diff::list_ops(&old, &inserted),
        vec![
            ListOp::Remove { at: 40 },
            ListOp::Insert {
                at: 12,
                key: key_of("r_new")
            }
        ]
    );
    let mut reversed = old.clone();
    reversed.reverse();
    assert!(matches!(
        diff::list_ops(&old, &reversed).as_slice(),
        [ListOp::Splice {
            at: 0,
            remove: 50,
            ..
        }]
    ));
    for seed in 1..200u64 {
        let mut dice = Dice(seed);
        let mut new = old.clone();
        for _ in 0..dice.below(12) {
            match dice.below(3) {
                0 if !new.is_empty() => {
                    new.remove(dice.below(new.len()));
                }
                1 => {
                    let key = key_of(&format!("n_{}", dice.next()));
                    new.insert(dice.below(new.len() + 1), key);
                }
                _ if !new.is_empty() => {
                    let key = new.remove(dice.below(new.len()));
                    new.insert(dice.below(new.len() + 1), key);
                }
                _ => {}
            }
        }
        let mut keys = old.clone();
        diff::apply_list(&mut keys, &diff::list_ops(&old, &new)).unwrap();
        assert_eq!(keys, new, "seed {seed}");
    }
}

#[test]
fn a_paused_feed_sends_nothing_and_one_catch_up_when_live() {
    let mut rows: Vec<Value> = (0..30).map(|index| record(index, 0)).collect();
    let mut feed = Feed::new(Demand::everything());
    let mut mirror = Mirror::new();
    apply(&mut mirror, &feed.offer(&set(&rows, 1)).unwrap()).unwrap();
    feed.set_demand(Demand {
        live: false,
        ..Demand::everything()
    });
    for epoch in 2..10 {
        rows[epoch as usize]["head"] = json!(format!("hidden {epoch}"));
        rows.remove(20);
        assert!(feed.offer(&set(&rows, epoch)).is_none());
        assert!(!feed.is_open());
    }
    assert!(feed.set_demand(Demand::everything()));
    let catch_up = feed.offer(&set(&rows, 10)).unwrap();
    assert!(matches!(catch_up, Output::Delta(_)));
    apply(&mut mirror, &catch_up).unwrap();
    assert_eq!(mirror.values().unwrap(), rows);
}

#[test]
fn the_backlog_is_bounded_and_ends_in_one_catch_up() {
    let mut rows: Vec<Value> = (0..30).map(|index| record(index, 0)).collect();
    let mut feed = Feed::new(Demand::everything());
    let mut mirror = Mirror::new();
    let mut delivered = Vec::new();
    let snapshot = feed.offer(&set(&rows, 1)).unwrap();
    apply(&mut mirror, &snapshot).unwrap();
    feed.acknowledge(snapshot.revision());
    for epoch in 2..40u64 {
        rows[(epoch % 30) as usize]["head"] = json!(format!("burst {epoch}"));
        if let Some(output) = feed.offer(&set(&rows, epoch)) {
            delivered.push(output);
        }
    }
    assert_eq!(delivered.len(), BACKLOG_CHANGES);
    assert!(feed.is_lagging());
    for output in &delivered[..4] {
        apply(&mut mirror, output).unwrap();
    }
    assert!(!feed.acknowledge(delivered[2].revision()));
    assert!(feed.acknowledge(delivered[3].revision()));
    for output in &delivered[4..] {
        apply(&mut mirror, output).unwrap();
    }
    let catch_up = feed.offer(&set(&rows, 40)).unwrap();
    apply(&mut mirror, &catch_up).unwrap();
    assert_eq!(mirror.values().unwrap(), rows);
    assert_eq!(feed.outstanding(), 5);
}

#[test]
fn a_gap_is_detected_and_repaired_by_a_snapshot() {
    let mut rows: Vec<Value> = (0..10).map(|index| record(index, 0)).collect();
    let mut feed = Feed::new(Demand::everything());
    let mut mirror = Mirror::new();
    apply(&mut mirror, &feed.offer(&set(&rows, 1)).unwrap()).unwrap();
    rows[1]["head"] = json!("lost");
    let _lost = feed.offer(&set(&rows, 2)).unwrap();
    rows[2]["head"] = json!("seen");
    let Some(Output::Delta(next)) = feed.offer(&set(&rows, 3)) else {
        panic!("a delta");
    };
    assert_eq!(
        mirror.apply_delta(&next),
        Err(Gap {
            held: Some(1),
            base: 2
        })
    );
    feed.resync();
    let repair = feed.offer(&set(&rows, 3)).unwrap();
    assert!(matches!(repair, Output::Snapshot(_)));
    apply(&mut mirror, &repair).unwrap();
    assert_eq!(mirror.values().unwrap(), rows);
}

#[test]
fn keys_only_sends_keys_and_totals_and_no_rows() {
    let mut rows: Vec<Value> = (0..1000).map(|index| record(index, 0)).collect();
    let mut feed = Feed::new(Demand {
        keys_only: true,
        ..Demand::everything()
    });
    let mut mirror = Mirror::new();
    let Some(Output::Snapshot(snapshot)) = feed.offer(&set(&rows, 1)) else {
        panic!("a snapshot");
    };
    assert!(snapshot.rows.is_empty());
    assert_eq!(snapshot.keys.len(), 1000);
    mirror.apply_snapshot(&snapshot);
    feed.acknowledge(snapshot.revision);
    rows.remove(500);
    rows[3]["head"] = json!("not sent");
    let Some(Output::Delta(delta)) = feed.offer(&set(&rows, 2)) else {
        panic!("a delta");
    };
    assert!(delta.rows.is_empty() && delta.patches.is_empty());
    assert_eq!(delta.list, vec![ListOp::Remove { at: 500 }]);
    mirror.apply_delta(&delta).unwrap();
    assert_eq!(mirror.total(), 999);
    assert!(!mirror.keys().contains(&key_of("r_500")));
    assert!(mirror.keys().contains(&key_of("r_501")));
}

#[test]
fn groups_follow_the_rows_through_deltas() {
    let arrange = Arrange {
        horizontal: Some(GroupAxis {
            property: "kind".into(),
            descending: false,
        }),
        ..Arrange::default()
    };
    let mut base: Vec<Value> = (0..12).map(|index| record(index, 0)).collect();
    let arranged = |rows: &[Value], epoch: u64| {
        let mut rows = rows.to_vec();
        let groups = arrange.apply(&mut rows).map(Arc::new);
        ResultSet::new(Arc::new(rows), epoch).with_groups(groups)
    };
    let mut feed = Feed::new(Demand {
        window: Some(0..4),
        ..Demand::everything()
    });
    let mut mirror = Mirror::new();
    apply(&mut mirror, &feed.offer(&arranged(&base, 1)).unwrap()).unwrap();
    base[1]["kind"] = json!("task");
    base[3]["kind"] = json!("idea");
    let current = arranged(&base, 2);
    apply(&mut mirror, &feed.offer(&current).unwrap()).unwrap();
    assert_eq!(mirror.keys(), current.keys().as_ref());
    let groups = current.groups().unwrap();
    for (key, cell) in current.keys().iter().zip(groups.cells.iter()) {
        assert_eq!(mirror.group(*key), Some(*cell));
    }
    assert_eq!(mirror.axes(), Some(&groups.axes));
    let titles: Vec<_> = groups
        .axes
        .horizontal
        .as_ref()
        .unwrap()
        .groups
        .iter()
        .map(|group| group.title.clone())
        .collect();
    assert_eq!(titles, ["idea", "plain", "task"]);
}

#[test]
fn messages_survive_the_wire() {
    let rows: Vec<Value> = (0..5).map(|index| record(index, 0)).collect();
    let mut feed = Feed::new(Demand {
        window: Some(1..3),
        ..Demand::everything()
    });
    let snapshot = feed.offer(&set(&rows, 1)).unwrap();
    let encoded = serde_json::to_string(&snapshot).unwrap();
    let decoded: Output = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, snapshot);
    let demand: Demand = serde_json::from_str(r#"{"window":{"start":0,"end":200}}"#).unwrap();
    assert!(demand.live && !demand.keys_only && demand.fields.is_none());
}
